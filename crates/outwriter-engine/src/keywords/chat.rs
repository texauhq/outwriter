use std::collections::HashSet;
use std::str::FromStr;
use std::sync::Arc;
use std::time::Duration;

use chrono::{Datelike, Duration as ChronoDuration, NaiveDate, Weekday};
use serde::{Deserialize, Serialize};
use crate::sqlx::sqlite::SqliteRow;
use crate::sqlx::{self, Row, Sqlite, SqlitePool, Transaction};
use tokio::sync::mpsc;

use crate::EngineError;
use crate::db::products::ProductRepo;
use crate::keywords::playbooks::{PlaybookId, render_playbook_prompt};
use crate::keywords::serp::{
    KeywordMetricsProvider, SerpResult, compute_opportunity_score, score_serp_difficulty,
};
use crate::models::{
    ArticleSubtype, ArticleType, ChatMessageRole, DemandTier, KeywordChatConversation,
    KeywordChatMessage, KeywordGenerationSource, KeywordRecord, Product, ScheduledKeyword,
    ScheduledKeywordStatus, TargetLength, VolumeSource, new_uuid_v7, now_utc_iso,
};
use crate::providers::cli::{CliRequest, CliRunner, CliStreamEvent, StageRole};

pub const MAX_SLOTS_PER_DAY: i64 = 3;
const KEYWORD_CHAT_TIMEOUT_SECS: u64 = 180;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImprovementSuggestion {
    pub page_url: String,
    pub slug: String,
    pub opportunity_type: String,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScheduleBatchResult {
    pub scheduled: Vec<ScheduledKeyword>,
    pub skipped_count: usize,
    pub skipped_keywords: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChatTurnResult {
    pub conversation_id: String,
    pub assistant_message: KeywordChatMessage,
    pub discovered_keywords: Vec<KeywordRecord>,
    pub scheduled_keywords: Vec<ScheduledKeyword>,
    pub skipped_schedule_count: usize,
    pub unscheduled_keywords: Vec<KeywordRecord>,
    pub improvements: Vec<ImprovementSuggestion>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", content = "data", rename_all = "snake_case")]
pub enum ChatStreamEvent {
    Token(String),
    ToolStart(String),
    Keywords(Vec<KeywordRecord>),
    Scheduled(Vec<ScheduledKeyword>),
    Unscheduled(KeywordRecord),
    Improvements(Vec<ImprovementSuggestion>),
    Done(ChatTurnResult),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DiscoveredKeywordCandidate {
    pub keyword: String,
    #[serde(default)]
    pub article_type: Option<ArticleType>,
    #[serde(default)]
    pub article_subtype: Option<ArticleSubtype>,
    #[serde(default)]
    pub target_length: Option<TargetLength>,
    #[serde(default)]
    pub quality_questions: Vec<String>,
    #[serde(default)]
    pub serp_results: Vec<SerpResult>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ScheduleKeywordInput {
    pub keyword: String,
    pub utc_scheduled_date: String,
    pub stored_keyword_id: Option<String>,
    pub search_volume: Option<i64>,
    pub demand_tier: DemandTier,
    pub difficulty: i64,
    pub opportunity_score: i64,
    pub volume_source: VolumeSource,
    pub article_type: ArticleType,
    pub article_subtype: ArticleSubtype,
    pub target_length: TargetLength,
    pub quality_questions: Vec<String>,
    pub generation_source: KeywordGenerationSource,
    pub generation_context: String,
    #[serde(default)]
    pub roll_overflow_to_next_day: bool,
    #[serde(default)]
    pub content_collection: crate::models::ContentCollection,
    #[serde(default)]
    pub target_path_prefix: Option<String>,
}

impl ScheduleKeywordInput {
    pub fn new(keyword: impl Into<String>, utc_scheduled_date: impl Into<String>) -> Self {
        Self {
            keyword: keyword.into(),
            utc_scheduled_date: utc_scheduled_date.into(),
            stored_keyword_id: None,
            search_volume: None,
            demand_tier: DemandTier::Medium,
            difficulty: 40,
            opportunity_score: 65,
            volume_source: VolumeSource::AutocompleteSerp,
            article_type: ArticleType::Guide,
            article_subtype: ArticleSubtype::HowTo,
            target_length: TargetLength::Auto,
            quality_questions: Vec::new(),
            generation_source: KeywordGenerationSource::Chat,
            generation_context: String::new(),
            roll_overflow_to_next_day: false,
            content_collection: Default::default(),
            target_path_prefix: None,
        }
    }

    pub fn from_keyword_record(
        record: &KeywordRecord,
        utc_scheduled_date: impl Into<String>,
    ) -> Self {
        let quality_questions =
            serde_json::from_str::<Vec<String>>(&record.quality_questions_json)
                .unwrap_or_default();
        Self {
            keyword: record.keyword.clone(),
            utc_scheduled_date: utc_scheduled_date.into(),
            stored_keyword_id: Some(record.id.clone()),
            search_volume: record.search_volume,
            demand_tier: record.demand_tier,
            difficulty: record.difficulty,
            opportunity_score: record.opportunity_score,
            volume_source: record.volume_source,
            article_type: record.article_type,
            article_subtype: record.article_subtype,
            target_length: record.target_length,
            quality_questions,
            generation_source: record.generation_source,
            generation_context: record.generation_context.clone(),
            roll_overflow_to_next_day: false,
            content_collection: record.content_collection,
            target_path_prefix: record.target_path_prefix.clone(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SendChatMessageInput {
    pub product_id: String,
    pub conversation_id: Option<String>,
    pub playbook_id: Option<PlaybookId>,
    pub user_message: String,
}

#[derive(Debug, Clone, Deserialize)]
struct AgentScheduleItem {
    keyword: String,
    utc_scheduled_date: String,
    #[serde(default)]
    article_type: Option<ArticleType>,
    #[serde(default)]
    article_subtype: Option<ArticleSubtype>,
    #[serde(default)]
    target_length: Option<TargetLength>,
    #[serde(default)]
    quality_questions: Vec<String>,
    #[serde(default)]
    roll_overflow_to_next_day: bool,
}

#[derive(Debug, Clone)]
enum ParsedAgentTool {
    DiscoverKeywords {
        raw_json: String,
        keywords: Vec<DiscoveredKeywordCandidate>,
    },
    ScheduleKeywords {
        raw_json: String,
        items: Vec<AgentScheduleItem>,
    },
    UnscheduleKeyword {
        raw_json: String,
        scheduled_keyword_id: Option<String>,
        keyword: Option<String>,
    },
    SetQualityQuestions {
        raw_json: String,
        scheduled_keyword_id: Option<String>,
        keyword: Option<String>,
        quality_questions: Vec<String>,
    },
    ProposeImprovements {
        raw_json: String,
        items: Vec<ImprovementSuggestion>,
    },
}

impl ParsedAgentTool {
    fn canonical_name(&self) -> &'static str {
        match self {
            Self::DiscoverKeywords { .. } => "discover_keywords",
            Self::ScheduleKeywords { .. } => "schedule_keywords",
            Self::UnscheduleKeyword { .. } => "unschedule_keyword",
            Self::SetQualityQuestions { .. } => "set_quality_questions",
            Self::ProposeImprovements { .. } => "propose_improvements",
        }
    }

    fn raw_json(&self) -> &str {
        match self {
            Self::DiscoverKeywords { raw_json, .. }
            | Self::ScheduleKeywords { raw_json, .. }
            | Self::UnscheduleKeyword { raw_json, .. }
            | Self::SetQualityQuestions { raw_json, .. }
            | Self::ProposeImprovements { raw_json, .. } => raw_json,
        }
    }
}

pub(crate) fn row_to_keyword_record(row: &SqliteRow) -> Result<KeywordRecord, EngineError> {
    let demand_tier: String = row.try_get("demand_tier")?;
    let volume_source: String = row.try_get("volume_source")?;
    let article_type: String = row.try_get("article_type")?;
    let article_subtype: String = row.try_get("article_subtype")?;
    let target_length: String = row.try_get("target_length")?;
    let generation_source: String = row.try_get("generation_source")?;
    Ok(KeywordRecord {
        id: row.try_get("id")?,
        product_id: row.try_get("product_id")?,
        keyword: row.try_get("keyword")?,
        search_volume: row.try_get("search_volume")?,
        demand_tier: DemandTier::from_str(&demand_tier)?,
        difficulty: row.try_get("difficulty")?,
        opportunity_score: row.try_get("opportunity_score")?,
        volume_source: VolumeSource::from_str(&volume_source)?,
        article_type: ArticleType::from_str(&article_type)?,
        article_subtype: ArticleSubtype::from_str(&article_subtype)?,
        target_length: TargetLength::from_str(&target_length)?,
        quality_questions_json: row.try_get("quality_questions_json")?,
        generation_source: KeywordGenerationSource::from_str(&generation_source)?,
        generation_context: row.try_get("generation_context")?,
        content_collection: row
            .try_get::<String, _>("content_collection")
            .ok()
            .and_then(|s| crate::models::ContentCollection::from_str(&s).ok())
            .unwrap_or_default(),
        target_path_prefix: row.try_get("target_path_prefix").unwrap_or(None),
        created_at: row.try_get("created_at")?,
        updated_at: row.try_get("updated_at")?,
    })
}

pub(crate) fn row_to_scheduled_keyword(row: &SqliteRow) -> Result<ScheduledKeyword, EngineError> {
    let demand_tier: String = row.try_get("demand_tier")?;
    let volume_source: String = row.try_get("volume_source")?;
    let article_type: String = row.try_get("article_type")?;
    let article_subtype: String = row.try_get("article_subtype")?;
    let target_length: String = row.try_get("target_length")?;
    let generation_source: String = row.try_get("generation_source")?;
    let status: String = row.try_get("status")?;
    Ok(ScheduledKeyword {
        id: row.try_get("id")?,
        product_id: row.try_get("product_id")?,
        keyword: row.try_get("keyword")?,
        search_volume: row.try_get("search_volume")?,
        demand_tier: DemandTier::from_str(&demand_tier)?,
        difficulty: row.try_get("difficulty")?,
        opportunity_score: row.try_get("opportunity_score")?,
        volume_source: VolumeSource::from_str(&volume_source)?,
        article_type: ArticleType::from_str(&article_type)?,
        article_subtype: ArticleSubtype::from_str(&article_subtype)?,
        target_length: TargetLength::from_str(&target_length)?,
        quality_questions_json: row.try_get("quality_questions_json")?,
        generation_source: KeywordGenerationSource::from_str(&generation_source)?,
        generation_context: row.try_get("generation_context")?,
        utc_scheduled_date: row.try_get("utc_scheduled_date")?,
        slot_index: row.try_get("slot_index")?,
        quality_answers_json: row.try_get("quality_answers_json")?,
        status: ScheduledKeywordStatus::from_str(&status)?,
        article_id: row.try_get("article_id")?,
        error_message: row.try_get("error_message")?,
        hold_for_human_review: row
            .try_get::<i64, _>("hold_for_human_review")
            .map(|v| v != 0)
            .unwrap_or(false),
        content_collection: row
            .try_get::<String, _>("content_collection")
            .ok()
            .and_then(|s| crate::models::ContentCollection::from_str(&s).ok())
            .unwrap_or_default(),
        target_path_prefix: row.try_get("target_path_prefix").unwrap_or(None),
        created_at: row.try_get("created_at")?,
        updated_at: row.try_get("updated_at")?,
    })
}

fn row_to_conversation(row: &SqliteRow) -> Result<KeywordChatConversation, EngineError> {
    Ok(KeywordChatConversation {
        id: row.try_get("id")?,
        product_id: row.try_get("product_id")?,
        title: row.try_get("title")?,
        playbook_id: row.try_get("playbook_id")?,
        messages_json: row.try_get("messages_json")?,
        created_at: row.try_get("created_at")?,
        updated_at: row.try_get("updated_at")?,
    })
}

fn row_to_chat_message(row: &SqliteRow) -> Result<KeywordChatMessage, EngineError> {
    let role: String = row.try_get("role")?;
    Ok(KeywordChatMessage {
        id: row.try_get("id")?,
        conversation_id: row.try_get("conversation_id")?,
        product_id: row.try_get("product_id")?,
        role: ChatMessageRole::from_str(&role)?,
        content: row.try_get("content")?,
        tool_payload_json: row.try_get("tool_payload_json")?,
        created_at: row.try_get("created_at")?,
        updated_at: row.try_get("updated_at")?,
    })
}

fn parse_publish_weekdays(publish_days_json: &str) -> HashSet<Weekday> {
    let names: Vec<String> = serde_json::from_str(publish_days_json).unwrap_or_default();
    let mut set = HashSet::new();
    for name in names {
        let wd = match name.trim().to_ascii_lowercase().as_str() {
            "mon" | "monday" => Some(Weekday::Mon),
            "tue" | "tues" | "tuesday" => Some(Weekday::Tue),
            "wed" | "wednesday" => Some(Weekday::Wed),
            "thu" | "thur" | "thurs" | "thursday" => Some(Weekday::Thu),
            "fri" | "friday" => Some(Weekday::Fri),
            "sat" | "saturday" => Some(Weekday::Sat),
            "sun" | "sunday" => Some(Weekday::Sun),
            _ => None,
        };
        if let Some(w) = wd {
            set.insert(w);
        }
    }
    set
}

async fn find_open_slot_on_date(
    tx: &mut Transaction<'_, Sqlite>,
    product_id: &str,
    date_str: &str,
) -> Result<Option<i64>, EngineError> {
    let occupied_rows: Vec<(i64,)> = sqlx::query_as(
        "SELECT slot_index FROM scheduled_keywords
         WHERE product_id = ? AND utc_scheduled_date = ?
         ORDER BY slot_index ASC",
    )
    .bind(product_id)
    .bind(date_str)
    .fetch_all(&mut **tx)
    .await?;

    let occupied: HashSet<i64> = occupied_rows.into_iter().map(|(s,)| s).collect();
    Ok((0..MAX_SLOTS_PER_DAY).find(|slot| !occupied.contains(slot)))
}

fn try_parse_tool_value(val: &serde_json::Value) -> Vec<ParsedAgentTool> {
    if let Some(arr) = val.as_array() {
        return arr.iter().flat_map(try_parse_tool_value).collect();
    }
    if let Some(tools_arr) = val.get("tools").and_then(|v| v.as_array()) {
        return tools_arr.iter().flat_map(try_parse_tool_value).collect();
    }

    let Some(tool_name) = val
        .get("tool")
        .or_else(|| val.get("action"))
        .and_then(|v| v.as_str())
    else {
        return Vec::new();
    };

    let raw_json = serde_json::to_string(val).unwrap_or_default();

    match tool_name.trim().to_ascii_lowercase().as_str() {
        "discover_keywords" | "propose_keywords" | "save_keywords" | "keywords" => {
            let kws_val = val
                .get("keywords")
                .or_else(|| val.get("items"))
                .cloned()
                .unwrap_or_else(|| serde_json::Value::Array(Vec::new()));
            if let Ok(keywords) = serde_json::from_value::<Vec<DiscoveredKeywordCandidate>>(kws_val)
            {
                return vec![ParsedAgentTool::DiscoverKeywords { raw_json, keywords }];
            }
        }
        "schedule_keywords" | "schedule" => {
            let items_val = val
                .get("items")
                .or_else(|| val.get("keywords"))
                .cloned()
                .unwrap_or_else(|| serde_json::Value::Array(Vec::new()));
            if let Ok(items) = serde_json::from_value::<Vec<AgentScheduleItem>>(items_val) {
                return vec![ParsedAgentTool::ScheduleKeywords { raw_json, items }];
            }
        }
        "unschedule_keyword" | "unschedule_keywords" | "unschedule" => {
            let scheduled_keyword_id = val
                .get("scheduled_keyword_id")
                .or_else(|| val.get("id"))
                .and_then(|v| v.as_str())
                .map(ToString::to_string);
            let keyword = val
                .get("keyword")
                .and_then(|v| v.as_str())
                .map(ToString::to_string);
            if scheduled_keyword_id.is_some() || keyword.is_some() {
                return vec![ParsedAgentTool::UnscheduleKeyword {
                    raw_json,
                    scheduled_keyword_id,
                    keyword,
                }];
            }
        }
        "set_quality_questions" | "update_quality_questions" => {
            let scheduled_keyword_id = val
                .get("scheduled_keyword_id")
                .or_else(|| val.get("id"))
                .and_then(|v| v.as_str())
                .map(ToString::to_string);
            let keyword = val
                .get("keyword")
                .and_then(|v| v.as_str())
                .map(ToString::to_string);
            let qs_val = val
                .get("quality_questions")
                .or_else(|| val.get("questions"))
                .cloned()
                .unwrap_or_else(|| serde_json::Value::Array(Vec::new()));
            if let Ok(quality_questions) = serde_json::from_value::<Vec<String>>(qs_val) {
                return vec![ParsedAgentTool::SetQualityQuestions {
                    raw_json,
                    scheduled_keyword_id,
                    keyword,
                    quality_questions,
                }];
            }
        }
        "propose_improvements" | "suggest_improvements" | "improvements" => {
            let items_val = val
                .get("items")
                .or_else(|| val.get("improvements"))
                .cloned()
                .unwrap_or_else(|| serde_json::Value::Array(Vec::new()));
            if let Ok(items) = serde_json::from_value::<Vec<ImprovementSuggestion>>(items_val) {
                return vec![ParsedAgentTool::ProposeImprovements { raw_json, items }];
            }
        }
        _ => {}
    }

    Vec::new()
}

fn extract_prose_and_tools(raw_text: &str) -> (String, Vec<ParsedAgentTool>) {
    let mut tools = Vec::new();
    let mut prose = String::with_capacity(raw_text.len());
    let mut cursor = 0_usize;

    while let Some(rel_open) = raw_text[cursor..].find("```") {
        let fence_start = cursor + rel_open;
        prose.push_str(&raw_text[cursor..fence_start]);

        let after_open = fence_start + 3;
        let Some(rel_newline) = raw_text[after_open..].find('\n') else {
            prose.push_str(&raw_text[fence_start..]);
            cursor = raw_text.len();
            break;
        };

        let info_str = raw_text[after_open..after_open + rel_newline]
            .trim()
            .to_ascii_lowercase();
        let body_start = after_open + rel_newline + 1;

        let Some(rel_close) = raw_text[body_start..].find("```") else {
            prose.push_str(&raw_text[fence_start..]);
            cursor = raw_text.len();
            break;
        };

        let body_end = body_start + rel_close;
        let block_body = raw_text[body_start..body_end].trim();
        let next_cursor = body_end + 3;

        let is_tool_tag = matches!(
            info_str.as_str(),
            "outwriter-tool" | "tool" | "json" | ""
        );

        let parsed_from_block = if is_tool_tag {
            serde_json::from_str::<serde_json::Value>(block_body)
                .map(|v| try_parse_tool_value(&v))
                .unwrap_or_default()
        } else {
            Vec::new()
        };

        if parsed_from_block.is_empty() && info_str != "outwriter-tool" {
            // Preserve regular non-tool code fences in assistant prose
            prose.push_str(&raw_text[fence_start..next_cursor]);
        } else {
            tools.extend(parsed_from_block);
        }

        cursor = next_cursor;
    }

    if cursor < raw_text.len() {
        prose.push_str(&raw_text[cursor..]);
    }

    // Fallback: if the entire response was a bare JSON tool payload with no fences
    if tools.is_empty()
        && let Ok(val) = serde_json::from_str::<serde_json::Value>(raw_text.trim())
    {
        let bare = try_parse_tool_value(&val);
        if !bare.is_empty() {
            tools.extend(bare);
            prose.clear();
        }
    }

    let cleaned_prose = prose.trim().to_string();
    (cleaned_prose, tools)
}

fn infer_default_classification(keyword: &str) -> (ArticleType, ArticleSubtype) {
    let lower = keyword.to_ascii_lowercase();
    if lower.contains("alternatives") || lower.contains("alternative") || lower.starts_with("best ")
        || lower.starts_with("top ")
    {
        (ArticleType::List, ArticleSubtype::Roundup)
    } else if lower.contains(" vs ") || lower.contains("comparison") || lower.contains("pricing")
        || lower.contains("cost")
    {
        (ArticleType::Guide, ArticleSubtype::Comparison)
    } else if lower.starts_with("what is ")
        || lower.ends_with(" meaning")
        || lower.ends_with(" definition")
    {
        (ArticleType::Guide, ArticleSubtype::Explainer)
    } else {
        (ArticleType::Guide, ArticleSubtype::HowTo)
    }
}

#[derive(Clone)]
pub struct KeywordChatService {
    pool: SqlitePool,
    cli_runner: Arc<dyn CliRunner>,
    metrics_provider: Arc<dyn KeywordMetricsProvider>,
}

impl KeywordChatService {
    pub fn new(
        pool: SqlitePool,
        cli_runner: Arc<dyn CliRunner>,
        metrics_provider: Arc<dyn KeywordMetricsProvider>,
    ) -> Self {
        Self {
            pool,
            cli_runner,
            metrics_provider,
        }
    }

    pub fn pool(&self) -> &SqlitePool {
        &self.pool
    }

    pub fn cli_runner(&self) -> &Arc<dyn CliRunner> {
        &self.cli_runner
    }

    pub fn metrics_provider(&self) -> &Arc<dyn KeywordMetricsProvider> {
        &self.metrics_provider
    }

    pub async fn list_stored_keywords(
        &self,
        product_id: &str,
    ) -> Result<Vec<KeywordRecord>, EngineError> {
        let rows = sqlx::query(
            "SELECT * FROM keywords_storage
             WHERE product_id = ?
             ORDER BY opportunity_score DESC, created_at ASC, id ASC",
        )
        .bind(product_id)
        .fetch_all(&self.pool)
        .await?;

        rows.iter().map(row_to_keyword_record).collect()
    }

    pub async fn list_scheduled_keywords(
        &self,
        product_id: &str,
        start_date: Option<&str>,
        end_date: Option<&str>,
    ) -> Result<Vec<ScheduledKeyword>, EngineError> {
        let rows = match (start_date, end_date) {
            (Some(start), Some(end)) => {
                sqlx::query(
                    "SELECT * FROM scheduled_keywords
                     WHERE product_id = ? AND utc_scheduled_date >= ? AND utc_scheduled_date <= ?
                     ORDER BY utc_scheduled_date ASC, slot_index ASC",
                )
                .bind(product_id)
                .bind(start)
                .bind(end)
                .fetch_all(&self.pool)
                .await?
            }
            (Some(start), None) => {
                sqlx::query(
                    "SELECT * FROM scheduled_keywords
                     WHERE product_id = ? AND utc_scheduled_date >= ?
                     ORDER BY utc_scheduled_date ASC, slot_index ASC",
                )
                .bind(product_id)
                .bind(start)
                .fetch_all(&self.pool)
                .await?
            }
            (None, Some(end)) => {
                sqlx::query(
                    "SELECT * FROM scheduled_keywords
                     WHERE product_id = ? AND utc_scheduled_date <= ?
                     ORDER BY utc_scheduled_date ASC, slot_index ASC",
                )
                .bind(product_id)
                .bind(end)
                .fetch_all(&self.pool)
                .await?
            }
            (None, None) => {
                sqlx::query(
                    "SELECT * FROM scheduled_keywords
                     WHERE product_id = ?
                     ORDER BY utc_scheduled_date ASC, slot_index ASC",
                )
                .bind(product_id)
                .fetch_all(&self.pool)
                .await?
            }
        };

        rows.iter().map(row_to_scheduled_keyword).collect()
    }

    pub async fn update_quality_answers(
        &self,
        scheduled_keyword_id: &str,
        quality_answers_json: &str,
    ) -> Result<ScheduledKeyword, EngineError> {
        let _: serde_json::Value = serde_json::from_str(quality_answers_json)?;
        let now = now_utc_iso();
        let res = sqlx::query(
            "UPDATE scheduled_keywords SET quality_answers_json = ?, updated_at = ? WHERE id = ?",
        )
        .bind(quality_answers_json)
        .bind(&now)
        .bind(scheduled_keyword_id)
        .execute(&self.pool)
        .await?;

        if res.rows_affected() == 0 {
            return Err(EngineError::NotFound(format!(
                "scheduled keyword not found: {scheduled_keyword_id}"
            )));
        }

        let row = sqlx::query("SELECT * FROM scheduled_keywords WHERE id = ?")
            .bind(scheduled_keyword_id)
            .fetch_one(&self.pool)
            .await?;
        row_to_scheduled_keyword(&row)
    }

    pub async fn schedule_keywords(
        &self,
        product_id: &str,
        items: &[ScheduleKeywordInput],
    ) -> Result<ScheduleBatchResult, EngineError> {
        let product = ProductRepo::new(self.pool.clone()).get(product_id).await?;
        let publish_weekdays = parse_publish_weekdays(&product.publish_days_json);

        let mut parsed_dates = Vec::with_capacity(items.len());
        for item in items {
            if item.keyword.trim().is_empty() {
                return Err(EngineError::Validation(
                    "scheduled keyword text cannot be empty".to_string(),
                ));
            }
            let date = NaiveDate::parse_from_str(item.utc_scheduled_date.trim(), "%Y-%m-%d")
                .map_err(|e| {
                    EngineError::Validation(format!(
                        "invalid utc_scheduled_date `{}` (expected YYYY-MM-DD): {e}",
                        item.utc_scheduled_date
                    ))
                })?;
            parsed_dates.push(date);
        }

        let mut tx = self.pool.begin().await?;
        let mut scheduled = Vec::new();
        let mut skipped_keywords = Vec::new();

        for (item, requested_date) in items.iter().zip(parsed_dates) {
            let clean_kw = item.keyword.trim();

            // Skip if this exact keyword is already scheduled on the requested date
            let requested_date_str = requested_date.format("%Y-%m-%d").to_string();
            let already_on_date: Option<(String,)> = sqlx::query_as(
                "SELECT id FROM scheduled_keywords
                 WHERE product_id = ? AND utc_scheduled_date = ?
                   AND LOWER(TRIM(keyword)) = LOWER(TRIM(?))
                 LIMIT 1",
            )
            .bind(product_id)
            .bind(&requested_date_str)
            .bind(clean_kw)
            .fetch_optional(&mut *tx)
            .await?;

            if let Some((existing_id,)) = already_on_date {
                let existing_row =
                    sqlx::query("SELECT * FROM scheduled_keywords WHERE id = ?")
                        .bind(&existing_id)
                        .fetch_one(&mut *tx)
                        .await?;
                scheduled.push(row_to_scheduled_keyword(&existing_row)?);
                continue;
            }

            let mut chosen_date_and_slot: Option<(String, i64)> = None;

            if let Some(slot) =
                find_open_slot_on_date(&mut tx, product_id, &requested_date_str).await?
            {
                chosen_date_and_slot = Some((requested_date_str, slot));
            } else if item.roll_overflow_to_next_day {
                for offset in 1..=365_i64 {
                    let candidate_date = requested_date + ChronoDuration::days(offset);
                    if !publish_weekdays.is_empty()
                        && !publish_weekdays.contains(&candidate_date.weekday())
                    {
                        continue;
                    }
                    let candidate_str = candidate_date.format("%Y-%m-%d").to_string();
                    if let Some(slot) =
                        find_open_slot_on_date(&mut tx, product_id, &candidate_str).await?
                    {
                        chosen_date_and_slot = Some((candidate_str, slot));
                        break;
                    }
                }
            }

            let Some((final_date, slot_index)) = chosen_date_and_slot else {
                skipped_keywords.push(clean_kw.to_string());
                continue;
            };

            let id = new_uuid_v7();
            let now = now_utc_iso();
            let quality_questions_json = serde_json::to_string(&item.quality_questions)?;

            sqlx::query(
                "INSERT INTO scheduled_keywords (
                    id, product_id, keyword, search_volume, demand_tier, difficulty,
                    opportunity_score, volume_source, article_type, article_subtype,
                    target_length, quality_questions_json, generation_source, generation_context,
                    utc_scheduled_date, slot_index, quality_answers_json, status,
                    article_id, error_message, hold_for_human_review, content_collection,
                    target_path_prefix, created_at, updated_at
                ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, '{}', 'scheduled', NULL, NULL, 0, ?, ?, ?, ?)",
            )
            .bind(&id)
            .bind(product_id)
            .bind(clean_kw)
            .bind(item.search_volume)
            .bind(item.demand_tier.as_str())
            .bind(item.difficulty)
            .bind(item.opportunity_score)
            .bind(item.volume_source.as_str())
            .bind(item.article_type.as_str())
            .bind(item.article_subtype.as_str())
            .bind(item.target_length.as_str())
            .bind(&quality_questions_json)
            .bind(item.generation_source.as_str())
            .bind(&item.generation_context)
            .bind(&final_date)
            .bind(slot_index)
            .bind(item.content_collection.as_str())
            .bind(&item.target_path_prefix)
            .bind(&now)
            .bind(&now)
            .execute(&mut *tx)
            .await?;

            // Remove matching entry from keywords_storage backlog when promoted onto calendar
            if let Some(ref stored_id) = item.stored_keyword_id {
                sqlx::query("DELETE FROM keywords_storage WHERE product_id = ? AND id = ?")
                    .bind(product_id)
                    .bind(stored_id)
                    .execute(&mut *tx)
                    .await?;
            }
            sqlx::query(
                "DELETE FROM keywords_storage
                 WHERE product_id = ? AND LOWER(TRIM(keyword)) = LOWER(TRIM(?))",
            )
            .bind(product_id)
            .bind(clean_kw)
            .execute(&mut *tx)
            .await?;

            let inserted_row = sqlx::query("SELECT * FROM scheduled_keywords WHERE id = ?")
                .bind(&id)
                .fetch_one(&mut *tx)
                .await?;
            scheduled.push(row_to_scheduled_keyword(&inserted_row)?);
        }

        tx.commit().await?;

        let skipped_count = skipped_keywords.len();
        Ok(ScheduleBatchResult {
            scheduled,
            skipped_count,
            skipped_keywords,
        })
    }

    pub async fn set_scheduled_keyword_human_review_hold(
        &self,
        scheduled_id: &str,
        hold: bool,
    ) -> Result<ScheduledKeyword, EngineError> {
        let now = now_utc_iso();
        let res = sqlx::query(
            "UPDATE scheduled_keywords
             SET hold_for_human_review = ?, updated_at = ?
             WHERE id = ? AND status = 'scheduled'",
        )
        .bind(i64::from(hold))
        .bind(&now)
        .bind(scheduled_id.trim())
        .execute(&self.pool)
        .await?;

        if res.rows_affected() == 0 {
            return Err(EngineError::NotFound(format!(
                "scheduled keyword not found or not in scheduled state: {scheduled_id}"
            )));
        }

        let row = sqlx::query("SELECT * FROM scheduled_keywords WHERE id = ?")
            .bind(scheduled_id.trim())
            .fetch_one(&self.pool)
            .await?;
        row_to_scheduled_keyword(&row)
    }

    pub async fn unschedule_keyword(
        &self,
        scheduled_keyword_id: &str,
    ) -> Result<KeywordRecord, EngineError> {
        let mut tx = self.pool.begin().await?;

        let row = sqlx::query("SELECT * FROM scheduled_keywords WHERE id = ?")
            .bind(scheduled_keyword_id)
            .fetch_optional(&mut *tx)
            .await?
            .ok_or_else(|| {
                EngineError::NotFound(format!(
                    "scheduled keyword not found: {scheduled_keyword_id}"
                ))
            })?;
        let sched = row_to_scheduled_keyword(&row)?;
        if matches!(
            sched.status,
            ScheduledKeywordStatus::Generating
                | ScheduledKeywordStatus::Completed
                | ScheduledKeywordStatus::AlreadyLive
        ) {
            return Err(EngineError::Conflict(format!(
                "cannot unschedule keyword `{}` with status `{}`",
                sched.keyword,
                sched.status.as_str()
            )));
        }

        sqlx::query("DELETE FROM scheduled_keywords WHERE id = ?")
            .bind(scheduled_keyword_id)
            .execute(&mut *tx)
            .await?;

        let existing_stored: Option<(String,)> = sqlx::query_as(
            "SELECT id FROM keywords_storage
             WHERE product_id = ? AND LOWER(TRIM(keyword)) = LOWER(TRIM(?))
             ORDER BY updated_at DESC LIMIT 1",
        )
        .bind(&sched.product_id)
        .bind(&sched.keyword)
        .fetch_optional(&mut *tx)
        .await?;

        let now = now_utc_iso();
        let stored_id = if let Some((existing_id,)) = existing_stored {
            sqlx::query(
                "UPDATE keywords_storage
                 SET keyword = ?,
                     search_volume = ?,
                     demand_tier = ?,
                     difficulty = ?,
                     opportunity_score = ?,
                     volume_source = ?,
                     article_type = ?,
                     article_subtype = ?,
                     target_length = ?,
                     quality_questions_json = ?,
                     generation_source = ?,
                     generation_context = ?,
                     updated_at = ?
                 WHERE id = ?",
            )
            .bind(&sched.keyword)
            .bind(sched.search_volume)
            .bind(sched.demand_tier.as_str())
            .bind(sched.difficulty)
            .bind(sched.opportunity_score)
            .bind(sched.volume_source.as_str())
            .bind(sched.article_type.as_str())
            .bind(sched.article_subtype.as_str())
            .bind(sched.target_length.as_str())
            .bind(&sched.quality_questions_json)
            .bind(sched.generation_source.as_str())
            .bind(&sched.generation_context)
            .bind(&now)
            .bind(&existing_id)
            .execute(&mut *tx)
            .await?;
            existing_id
        } else {
            let id = new_uuid_v7();
            sqlx::query(
                "INSERT INTO keywords_storage (
                    id, product_id, keyword, search_volume, demand_tier, difficulty,
                    opportunity_score, volume_source, article_type, article_subtype,
                    target_length, quality_questions_json, generation_source, generation_context,
                    created_at, updated_at
                ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
            )
            .bind(&id)
            .bind(&sched.product_id)
            .bind(&sched.keyword)
            .bind(sched.search_volume)
            .bind(sched.demand_tier.as_str())
            .bind(sched.difficulty)
            .bind(sched.opportunity_score)
            .bind(sched.volume_source.as_str())
            .bind(sched.article_type.as_str())
            .bind(sched.article_subtype.as_str())
            .bind(sched.target_length.as_str())
            .bind(&sched.quality_questions_json)
            .bind(sched.generation_source.as_str())
            .bind(&sched.generation_context)
            .bind(&now)
            .bind(&now)
            .execute(&mut *tx)
            .await?;
            id
        };

        let restored_row = sqlx::query("SELECT * FROM keywords_storage WHERE id = ?")
            .bind(&stored_id)
            .fetch_one(&mut *tx)
            .await?;
        let restored = row_to_keyword_record(&restored_row)?;

        tx.commit().await?;
        Ok(restored)
    }

    pub async fn move_scheduled_keyword(
        &self,
        scheduled_keyword_id: &str,
        target_utc_date: &str,
    ) -> Result<ScheduledKeyword, EngineError> {
        let parsed_date =
            NaiveDate::parse_from_str(target_utc_date.trim(), "%Y-%m-%d").map_err(|e| {
                EngineError::Validation(format!(
                    "invalid utc_scheduled_date `{target_utc_date}` (expected YYYY-MM-DD): {e}"
                ))
            })?;
        let canonical_target_date = parsed_date.format("%Y-%m-%d").to_string();

        let mut tx = self.pool.begin().await?;
        let row = sqlx::query("SELECT * FROM scheduled_keywords WHERE id = ?")
            .bind(scheduled_keyword_id.trim())
            .fetch_optional(&mut *tx)
            .await?
            .ok_or_else(|| {
                EngineError::NotFound(format!(
                    "scheduled keyword not found: {scheduled_keyword_id}"
                ))
            })?;
        let existing = row_to_scheduled_keyword(&row)?;

        if existing.utc_scheduled_date == canonical_target_date {
            tx.commit().await?;
            return Ok(existing);
        }

        if existing.status == ScheduledKeywordStatus::Generating {
            return Err(EngineError::Conflict(format!(
                "cannot move keyword `{}` while generation is running",
                existing.keyword
            )));
        }

        let Some(open_slot) =
            find_open_slot_on_date(&mut tx, &existing.product_id, &canonical_target_date).await?
        else {
            return Err(EngineError::Validation(
                "day already has maximum 3 scheduled slots".to_string(),
            ));
        };

        let now = now_utc_iso();
        sqlx::query(
            "UPDATE scheduled_keywords
             SET utc_scheduled_date = ?, slot_index = ?, updated_at = ?
             WHERE id = ?",
        )
        .bind(&canonical_target_date)
        .bind(open_slot)
        .bind(&now)
        .bind(&existing.id)
        .execute(&mut *tx)
        .await?;

        let updated_row = sqlx::query("SELECT * FROM scheduled_keywords WHERE id = ?")
            .bind(&existing.id)
            .fetch_one(&mut *tx)
            .await?;
        let updated = row_to_scheduled_keyword(&updated_row)?;

        tx.commit().await?;
        Ok(updated)
    }

    async fn upsert_discovered_keyword(
        &self,
        product_id: &str,
        candidate: &DiscoveredKeywordCandidate,
        generation_source: KeywordGenerationSource,
        generation_context: &str,
    ) -> Result<KeywordRecord, EngineError> {
        let clean_kw = candidate.keyword.trim();
        let mut metrics = self
            .metrics_provider
            .evaluate_keyword(product_id, clean_kw)
            .await?;

        if !candidate.serp_results.is_empty() {
            metrics.difficulty = score_serp_difficulty(clean_kw, &candidate.serp_results);
            metrics.opportunity_score = compute_opportunity_score(
                metrics.demand_tier,
                metrics.search_volume,
                metrics.difficulty,
            );
        }

        let (default_type, default_subtype) = infer_default_classification(clean_kw);
        let article_type = candidate.article_type.unwrap_or(default_type);
        let article_subtype = candidate.article_subtype.unwrap_or(default_subtype);
        let target_length = candidate.target_length.unwrap_or(TargetLength::Auto);
        let quality_questions_json = serde_json::to_string(&candidate.quality_questions)?;
        let now = now_utc_iso();

        let existing: Option<(String,)> = sqlx::query_as(
            "SELECT id FROM keywords_storage
             WHERE product_id = ? AND LOWER(TRIM(keyword)) = LOWER(TRIM(?))
             ORDER BY updated_at DESC LIMIT 1",
        )
        .bind(product_id)
        .bind(clean_kw)
        .fetch_optional(&self.pool)
        .await?;

        let record_id = if let Some((id,)) = existing {
            sqlx::query(
                "UPDATE keywords_storage
                 SET keyword = ?,
                     search_volume = ?,
                     demand_tier = ?,
                     difficulty = ?,
                     opportunity_score = ?,
                     volume_source = ?,
                     article_type = ?,
                     article_subtype = ?,
                     target_length = ?,
                     quality_questions_json = ?,
                     generation_source = ?,
                     generation_context = ?,
                     updated_at = ?
                 WHERE id = ?",
            )
            .bind(clean_kw)
            .bind(metrics.search_volume)
            .bind(metrics.demand_tier.as_str())
            .bind(i64::from(metrics.difficulty))
            .bind(i64::from(metrics.opportunity_score))
            .bind(metrics.volume_source.as_str())
            .bind(article_type.as_str())
            .bind(article_subtype.as_str())
            .bind(target_length.as_str())
            .bind(&quality_questions_json)
            .bind(generation_source.as_str())
            .bind(generation_context)
            .bind(&now)
            .bind(&id)
            .execute(&self.pool)
            .await?;
            id
        } else {
            let id = new_uuid_v7();
            sqlx::query(
                "INSERT INTO keywords_storage (
                    id, product_id, keyword, search_volume, demand_tier, difficulty,
                    opportunity_score, volume_source, article_type, article_subtype,
                    target_length, quality_questions_json, generation_source, generation_context,
                    created_at, updated_at
                ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
            )
            .bind(&id)
            .bind(product_id)
            .bind(clean_kw)
            .bind(metrics.search_volume)
            .bind(metrics.demand_tier.as_str())
            .bind(i64::from(metrics.difficulty))
            .bind(i64::from(metrics.opportunity_score))
            .bind(metrics.volume_source.as_str())
            .bind(article_type.as_str())
            .bind(article_subtype.as_str())
            .bind(target_length.as_str())
            .bind(&quality_questions_json)
            .bind(generation_source.as_str())
            .bind(generation_context)
            .bind(&now)
            .bind(&now)
            .execute(&self.pool)
            .await?;
            id
        };

        let row = sqlx::query("SELECT * FROM keywords_storage WHERE id = ?")
            .bind(&record_id)
            .fetch_one(&self.pool)
            .await?;
        row_to_keyword_record(&row)
    }

    pub async fn get_conversation(
        &self,
        conversation_id: &str,
    ) -> Result<KeywordChatConversation, EngineError> {
        let row = sqlx::query("SELECT * FROM keyword_chat_conversations WHERE id = ?")
            .bind(conversation_id)
            .fetch_optional(&self.pool)
            .await?
            .ok_or_else(|| {
                EngineError::NotFound(format!(
                    "keyword chat conversation not found: {conversation_id}"
                ))
            })?;
        row_to_conversation(&row)
    }

    pub async fn list_conversations(
        &self,
        product_id: &str,
    ) -> Result<Vec<KeywordChatConversation>, EngineError> {
        let rows = sqlx::query(
            "SELECT * FROM keyword_chat_conversations
             WHERE product_id = ?
             ORDER BY updated_at DESC, id DESC",
        )
        .bind(product_id)
        .fetch_all(&self.pool)
        .await?;
        rows.iter().map(row_to_conversation).collect()
    }

    pub async fn list_messages(
        &self,
        conversation_id: &str,
    ) -> Result<Vec<KeywordChatMessage>, EngineError> {
        let rows = sqlx::query(
            "SELECT * FROM keyword_chat_messages
             WHERE conversation_id = ?
             ORDER BY created_at ASC, rowid ASC",
        )
        .bind(conversation_id)
        .fetch_all(&self.pool)
        .await?;
        rows.iter().map(row_to_chat_message).collect()
    }

    async fn append_chat_message(
        &self,
        conversation_id: &str,
        product_id: &str,
        role: ChatMessageRole,
        content: &str,
        tool_payload_json: Option<&str>,
    ) -> Result<KeywordChatMessage, EngineError> {
        let id = new_uuid_v7();
        let now = now_utc_iso();
        sqlx::query(
            "INSERT INTO keyword_chat_messages (
                id, conversation_id, product_id, role, content, tool_payload_json, created_at, updated_at
            ) VALUES (?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(&id)
        .bind(conversation_id)
        .bind(product_id)
        .bind(role.as_str())
        .bind(content)
        .bind(tool_payload_json)
        .bind(&now)
        .bind(&now)
        .execute(&self.pool)
        .await?;

        let row = sqlx::query("SELECT * FROM keyword_chat_messages WHERE id = ?")
            .bind(&id)
            .fetch_one(&self.pool)
            .await?;
        row_to_chat_message(&row)
    }

    async fn sync_conversation_messages_json(
        &self,
        conversation_id: &str,
    ) -> Result<(), EngineError> {
        let messages = self.list_messages(conversation_id).await?;
        let messages_json = serde_json::to_string(&messages)?;
        let now = now_utc_iso();
        sqlx::query(
            "UPDATE keyword_chat_conversations
             SET messages_json = ?, updated_at = ?
             WHERE id = ?",
        )
        .bind(&messages_json)
        .bind(&now)
        .bind(conversation_id)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    async fn build_chat_prompt(
        &self,
        product: &Product,
        competitor_names: &[String],
        history: &[KeywordChatMessage],
        latest_user_msg: &str,
    ) -> Result<String, EngineError> {
        let repo = ProductRepo::new(self.pool.clone());
        let audiences = repo.list_target_audiences(&product.id).await?;
        let scheduled = self
            .list_scheduled_keywords(&product.id, None, None)
            .await?;
        let stored = self.list_stored_keywords(&product.id).await?;

        let facts_rows: Vec<(String, String)> = sqlx::query_as(
            "SELECT category, claim_text FROM knowledge_facts
             WHERE product_id = ? AND enabled = 1
             ORDER BY created_at ASC LIMIT 25",
        )
        .bind(&product.id)
        .fetch_all(&self.pool)
        .await?;

        let audience_summary = if audiences.is_empty() {
            "None configured".to_string()
        } else {
            audiences
                .iter()
                .map(|a| format!("- {}: {}", a.persona_name, a.description))
                .collect::<Vec<_>>()
                .join("\n")
        };

        let facts_summary = if facts_rows.is_empty() {
            "None extracted yet".to_string()
        } else {
            facts_rows
                .iter()
                .map(|(cat, claim)| format!("- [{cat}] {claim}"))
                .collect::<Vec<_>>()
                .join("\n")
        };

        let calendar_summary = if scheduled.is_empty() {
            "No scheduled keywords yet".to_string()
        } else {
            scheduled
                .iter()
                .take(40)
                .map(|s| {
                    format!(
                        "- id={} | date={} slot={} | keyword=\"{}\" | status={}",
                        s.id,
                        s.utc_scheduled_date,
                        s.slot_index,
                        s.keyword,
                        s.status.as_str()
                    )
                })
                .collect::<Vec<_>>()
                .join("\n")
        };

        let backlog_summary = if stored.is_empty() {
            "No stored backlog keywords".to_string()
        } else {
            stored
                .iter()
                .take(40)
                .map(|k| {
                    format!(
                        "- id={} | keyword=\"{}\" | difficulty={} | opportunity={}",
                        k.id, k.keyword, k.difficulty, k.opportunity_score
                    )
                })
                .collect::<Vec<_>>()
                .join("\n")
        };

        let prior_turns = history
            .iter()
            .filter(|m| m.role != ChatMessageRole::Tool)
            .map(|m| format!("[{}]: {}", m.role.as_str().to_uppercase(), m.content))
            .collect::<Vec<_>>()
            .join("\n\n");

        let competitors_line = if competitor_names.is_empty() {
            "None configured".to_string()
        } else {
            competitor_names.join(", ")
        };

        let gsc_rows: Vec<(String, i64, i64, f64, f64, String)> = sqlx::query_as(
            "SELECT page_url, clicks, impressions, ctr, avg_position, top_queries_json
             FROM gsc_page_metrics
             WHERE product_id = ? AND page_url NOT LIKE '%/profiles/%'
             ORDER BY impressions DESC, clicks DESC
             LIMIT 20",
        )
        .bind(&product.id)
        .fetch_all(&self.pool)
        .await?;

        let gsc_summary = if gsc_rows.is_empty() {
            "No Google Search Console 28d metrics synced yet.".to_string()
        } else {
            gsc_rows
                .iter()
                .map(|(page_url, clicks, impr, ctr, pos, top_q_json)| {
                    let top_queries: Vec<serde_json::Value> =
                        serde_json::from_str(top_q_json).unwrap_or_default();
                    let q_preview = top_queries
                        .iter()
                        .take(3)
                        .filter_map(|q| {
                            let q_text = q.get("query")?.as_str()?;
                            let q_impr = q.get("impressions").and_then(|v| v.as_i64()).unwrap_or(0);
                            let q_pos = q
                                .get("avg_position")
                                .and_then(|v| v.as_f64())
                                .unwrap_or(0.0);
                            Some(format!("\"{q_text}\" ({q_impr} impr @ pos {q_pos:.1})"))
                        })
                        .collect::<Vec<_>>()
                        .join(", ");
                    format!(
                        "- {page_url} | clicks={clicks} impr={impr} ctr={:.2}% pos={pos:.1} | top_queries=[{q_preview}]",
                        ctr * 100.0
                    )
                })
                .collect::<Vec<_>>()
                .join("\n")
        };

        Ok(format!(
            "You are OutWriter's Keyword Research & Content Planner strategist.\n\
             Product: {name} ({url})\n\
             Language/Country: {lang} / {country}\n\
             Description: {desc}\n\
             Global Keyword Instructions: {kw_instr}\n\
             Publishing Days: {pub_days} (max 3 slots per day: 0, 1, 2)\n\
             Configured Competitors: {competitors_line}\n\
             Target Audiences:\n{audience_summary}\n\n\
             Verified Business Facts:\n{facts_summary}\n\n\
             Live Google Search Console Signals (Last 28 Days):\n{gsc_summary}\n\n\
             Current Calendar:\n{calendar_summary}\n\n\
             Stored Backlog Keywords:\n{backlog_summary}\n\n\
             Tool Directives Contract:\n\
             Write concise, helpful analysis in Markdown, then emit structured mutations inside fenced ```outwriter-tool JSON blocks when appropriate:\n\
             1. Discover/save candidate keywords:\n\
             ```outwriter-tool\n\
             {{\"tool\":\"discover_keywords\",\"keywords\":[{{\"keyword\":\"...\",\"article_type\":\"guide|list\",\"article_subtype\":\"how_to|explainer|comparison|reference|roundup|resources|examples\",\"target_length\":\"auto|short|medium|long|comprehensive\",\"quality_questions\":[\"...\"]}}]}}\n\
             ```\n\
             2. Schedule keywords onto calendar dates (YYYY-MM-DD):\n\
             ```outwriter-tool\n\
             {{\"tool\":\"schedule_keywords\",\"items\":[{{\"keyword\":\"...\",\"utc_scheduled_date\":\"YYYY-MM-DD\",\"article_type\":\"guide|list\",\"article_subtype\":\"roundup\",\"target_length\":\"long\",\"quality_questions\":[\"...\"]}}]}}\n\
             ```\n\
             3. Unschedule a calendar keyword back to Stored Keywords:\n\
             ```outwriter-tool\n\
             {{\"tool\":\"unschedule_keyword\",\"scheduled_keyword_id\":\"...\",\"keyword\":\"...\"}}\n\
             ```\n\
             4. Update quality questions:\n\
             ```outwriter-tool\n\
             {{\"tool\":\"set_quality_questions\",\"keyword\":\"...\",\"quality_questions\":[\"...\"]}}\n\
             ```\n\n\
             Conversation History:\n{prior_turns}\n\n\
             [USER]: {latest_user_msg}",
            name = product.name,
            url = product.website_url,
            lang = product.language,
            country = product.country,
            desc = product.description_md,
            kw_instr = product.global_keyword_instructions,
            pub_days = product.publish_days_json,
        ))
    }

    pub async fn send_message(
        &self,
        input: SendChatMessageInput,
        event_tx: Option<mpsc::Sender<ChatStreamEvent>>,
    ) -> Result<ChatTurnResult, EngineError> {
        let repo = ProductRepo::new(self.pool.clone());
        let product = repo.get(&input.product_id).await?;
        let competitors = repo.list_competitors(&input.product_id).await?;
        let competitor_names: Vec<String> = competitors.into_iter().map(|c| c.name).collect();

        let (conversation, is_new_conversation) = if let Some(ref cid) = input.conversation_id {
            let existing = self.get_conversation(cid).await?;
            if existing.product_id != input.product_id {
                return Err(EngineError::Validation(format!(
                    "conversation {cid} does not belong to product {}",
                    input.product_id
                )));
            }
            (existing, false)
        } else {
            let cid = new_uuid_v7();
            let now = now_utc_iso();
            let title = if let Some(pb) = input.playbook_id {
                format!("pSEO Playbook: {}", pb.as_str())
            } else {
                input
                    .user_message
                    .lines()
                    .next()
                    .unwrap_or("Keyword Research")
                    .chars()
                    .take(60)
                    .collect()
            };
            sqlx::query(
                "INSERT INTO keyword_chat_conversations (
                    id, product_id, title, playbook_id, messages_json, created_at, updated_at
                ) VALUES (?, ?, ?, ?, '[]', ?, ?)",
            )
            .bind(&cid)
            .bind(&input.product_id)
            .bind(&title)
            .bind(input.playbook_id.map(|p| p.as_str().to_string()))
            .bind(&now)
            .bind(&now)
            .execute(&self.pool)
            .await?;
            (self.get_conversation(&cid).await?, true)
        };

        let active_playbook = input.playbook_id.or_else(|| {
            conversation
                .playbook_id
                .as_deref()
                .and_then(|s| PlaybookId::from_str(s).ok())
        });

        let effective_user_message = if input.user_message.trim().is_empty() {
            if let Some(pb) = active_playbook {
                render_playbook_prompt(pb, &competitor_names)
            } else {
                return Err(EngineError::Validation(
                    "user_message cannot be empty without a playbook_id".to_string(),
                ));
            }
        } else if is_new_conversation && let Some(pb) = input.playbook_id {
            format!(
                "{}\n\nAdditional user instructions: {}",
                render_playbook_prompt(pb, &competitor_names),
                input.user_message.trim()
            )
        } else {
            input.user_message.trim().to_string()
        };

        let prior_history = self.list_messages(&conversation.id).await?;
        let prompt = self
            .build_chat_prompt(
                &product,
                &competitor_names,
                &prior_history,
                &effective_user_message,
            )
            .await?;

        self.append_chat_message(
            &conversation.id,
            &input.product_id,
            ChatMessageRole::User,
            &effective_user_message,
            None,
        )
        .await?;

        // Stream tokens live, while taking authoritative final output from CliStreamEvent::Done(resp) / stream() result
        // so mid-stream CLI fallback never corrupts persisted messages or tool actions.
        let (cli_tx, mut cli_rx) = mpsc::channel::<CliStreamEvent>(128);
        let forward_tx = event_tx.clone();
        let forward_handle = tokio::spawn(async move {
            let mut done_resp = None;
            while let Some(ev) = cli_rx.recv().await {
                match ev {
                    CliStreamEvent::Token(tok) => {
                        if let Some(ref tx) = forward_tx {
                            let _ = tx.send(ChatStreamEvent::Token(tok)).await;
                        }
                    }
                    CliStreamEvent::RawLine(_) => {}
                    CliStreamEvent::Done(resp) => {
                        done_resp = Some(resp);
                    }
                }
            }
            done_resp
        });

        let stream_resp = self
            .cli_runner
            .stream(
                CliRequest {
                    role: StageRole::KeywordChat,
                    prompt,
                    allow_web_search: true,
                    timeout: Duration::from_secs(KEYWORD_CHAT_TIMEOUT_SECS),
                },
                cli_tx,
            )
            .await?;

        let done_event_resp = forward_handle.await.ok().flatten();
        let authoritative_text = done_event_resp
            .map(|r| r.text)
            .unwrap_or(stream_resp.text);

        let (mut clean_prose, parsed_tools) = extract_prose_and_tools(&authoritative_text);

        let generation_source = if active_playbook.is_some() {
            KeywordGenerationSource::Playbook
        } else {
            KeywordGenerationSource::Chat
        };
        let generation_context = active_playbook
            .map(|p| p.as_str().to_string())
            .unwrap_or_else(|| conversation.id.clone());

        let mut discovered_keywords = Vec::new();
        let mut scheduled_keywords = Vec::new();
        let mut skipped_schedule_count = 0_usize;
        let mut unscheduled_keywords = Vec::new();
        let mut improvements = Vec::new();

        for tool in parsed_tools {
            let tool_name = tool.canonical_name().to_string();
            let raw_payload = tool.raw_json().to_string();
            if let Some(ref tx) = event_tx {
                let _ = tx.send(ChatStreamEvent::ToolStart(tool_name.clone())).await;
            }

            match tool {
                ParsedAgentTool::DiscoverKeywords { keywords, .. } => {
                    let mut batch_records = Vec::new();
                    for cand in &keywords {
                        if cand.keyword.trim().is_empty() {
                            continue;
                        }
                        let rec = self
                            .upsert_discovered_keyword(
                                &input.product_id,
                                cand,
                                generation_source,
                                &generation_context,
                            )
                            .await?;
                        batch_records.push(rec);
                    }
                    self.append_chat_message(
                        &conversation.id,
                        &input.product_id,
                        ChatMessageRole::Tool,
                        &tool_name,
                        Some(&raw_payload),
                    )
                    .await?;
                    if !batch_records.is_empty() {
                        if let Some(ref tx) = event_tx {
                            let _ = tx
                                .send(ChatStreamEvent::Keywords(batch_records.clone()))
                                .await;
                        }
                        discovered_keywords.extend(batch_records);
                    }
                }
                ParsedAgentTool::ScheduleKeywords { items, .. } => {
                    let mut schedule_inputs = Vec::with_capacity(items.len());
                    for item in items {
                        if item.keyword.trim().is_empty() {
                            continue;
                        }
                        // Reuse stored metrics if already discovered in keywords_storage, else evaluate
                        let stored_row = sqlx::query(
                            "SELECT * FROM keywords_storage
                             WHERE product_id = ? AND LOWER(TRIM(keyword)) = LOWER(TRIM(?))
                             ORDER BY updated_at DESC LIMIT 1",
                        )
                        .bind(&input.product_id)
                        .bind(item.keyword.trim())
                        .fetch_optional(&self.pool)
                        .await?;

                        let mut sched_in = if let Some(row) = stored_row {
                            let rec = row_to_keyword_record(&row)?;
                            ScheduleKeywordInput::from_keyword_record(
                                &rec,
                                &item.utc_scheduled_date,
                            )
                        } else {
                            let metrics = self
                                .metrics_provider
                                .evaluate_keyword(&input.product_id, item.keyword.trim())
                                .await?;
                            let (def_type, def_sub) =
                                infer_default_classification(item.keyword.trim());
                            let inferred_collection = active_playbook
                                .map(|pb| match pb {
                                    PlaybookId::Alternatives => crate::models::ContentCollection::Alternatives,
                                    PlaybookId::VsComparison => crate::models::ContentCollection::Comparison,
                                    PlaybookId::BestOf => crate::models::ContentCollection::Playbooks,
                                    PlaybookId::UseCase => crate::models::ContentCollection::UseCases,
                                    PlaybookId::Integrations => crate::models::ContentCollection::Integrations,
                                    PlaybookId::CostPricing => crate::models::ContentCollection::Pricing,
                                    PlaybookId::Glossary => crate::models::ContentCollection::Glossary,
                                })
                                .unwrap_or_default();
                            ScheduleKeywordInput {
                                keyword: item.keyword.trim().to_string(),
                                utc_scheduled_date: item.utc_scheduled_date.clone(),
                                stored_keyword_id: None,
                                search_volume: metrics.search_volume,
                                demand_tier: metrics.demand_tier,
                                difficulty: i64::from(metrics.difficulty),
                                opportunity_score: i64::from(metrics.opportunity_score),
                                volume_source: metrics.volume_source,
                                article_type: def_type,
                                article_subtype: def_sub,
                                target_length: TargetLength::Auto,
                                quality_questions: Vec::new(),
                                generation_source,
                                generation_context: generation_context.clone(),
                                roll_overflow_to_next_day: false,
                                content_collection: inferred_collection,
                                target_path_prefix: None,
                            }
                        };

                        if let Some(at) = item.article_type {
                            sched_in.article_type = at;
                        }
                        if let Some(sub) = item.article_subtype {
                            sched_in.article_subtype = sub;
                        }
                        if let Some(tl) = item.target_length {
                            sched_in.target_length = tl;
                        }
                        if !item.quality_questions.is_empty() {
                            sched_in.quality_questions = item.quality_questions;
                        }
                        sched_in.roll_overflow_to_next_day = item.roll_overflow_to_next_day;
                        schedule_inputs.push(sched_in);
                    }

                    let batch = self
                        .schedule_keywords(&input.product_id, &schedule_inputs)
                        .await?;
                    // Remove newly scheduled keywords from this turn's `discovered_keywords` if they were promoted
                    let scheduled_lower: HashSet<String> = batch
                        .scheduled
                        .iter()
                        .map(|s| s.keyword.trim().to_lowercase())
                        .collect();
                    discovered_keywords
                        .retain(|k| !scheduled_lower.contains(&k.keyword.trim().to_lowercase()));

                    self.append_chat_message(
                        &conversation.id,
                        &input.product_id,
                        ChatMessageRole::Tool,
                        &tool_name,
                        Some(&raw_payload),
                    )
                    .await?;

                    skipped_schedule_count += batch.skipped_count;
                    if !batch.scheduled.is_empty() {
                        if let Some(ref tx) = event_tx {
                            let _ = tx
                                .send(ChatStreamEvent::Scheduled(batch.scheduled.clone()))
                                .await;
                        }
                        scheduled_keywords.extend(batch.scheduled);
                    }
                }
                ParsedAgentTool::UnscheduleKeyword {
                    scheduled_keyword_id,
                    keyword,
                    ..
                } => {
                    let target_id = if let Some(id) = scheduled_keyword_id {
                        Some(id)
                    } else if let Some(kw) = keyword {
                        let found: Option<(String,)> = sqlx::query_as(
                            "SELECT id FROM scheduled_keywords
                             WHERE product_id = ? AND LOWER(TRIM(keyword)) = LOWER(TRIM(?))
                             ORDER BY utc_scheduled_date DESC LIMIT 1",
                        )
                        .bind(&input.product_id)
                        .bind(kw.trim())
                        .fetch_optional(&self.pool)
                        .await?;
                        found.map(|(id,)| id)
                    } else {
                        None
                    };

                    if let Some(id) = target_id
                        && let Ok(restored) = self.unschedule_keyword(&id).await
                    {
                        self.append_chat_message(
                            &conversation.id,
                            &input.product_id,
                            ChatMessageRole::Tool,
                            &tool_name,
                            Some(&raw_payload),
                        )
                        .await?;
                        if let Some(ref tx) = event_tx {
                            let _ = tx
                                .send(ChatStreamEvent::Unscheduled(restored.clone()))
                                .await;
                        }
                        unscheduled_keywords.push(restored);
                    }
                }
                ParsedAgentTool::SetQualityQuestions {
                    scheduled_keyword_id,
                    keyword,
                    quality_questions,
                    ..
                } => {
                    let qs_json = serde_json::to_string(&quality_questions)?;
                    let now = now_utc_iso();
                    if let Some(id) = scheduled_keyword_id {
                        sqlx::query(
                            "UPDATE scheduled_keywords
                             SET quality_questions_json = ?, updated_at = ?
                             WHERE id = ? AND product_id = ?",
                        )
                        .bind(&qs_json)
                        .bind(&now)
                        .bind(&id)
                        .bind(&input.product_id)
                        .execute(&self.pool)
                        .await?;
                    } else if let Some(kw) = keyword {
                        sqlx::query(
                            "UPDATE scheduled_keywords
                             SET quality_questions_json = ?, updated_at = ?
                             WHERE product_id = ? AND LOWER(TRIM(keyword)) = LOWER(TRIM(?))",
                        )
                        .bind(&qs_json)
                        .bind(&now)
                        .bind(&input.product_id)
                        .bind(kw.trim())
                        .execute(&self.pool)
                        .await?;
                        sqlx::query(
                            "UPDATE keywords_storage
                             SET quality_questions_json = ?, updated_at = ?
                             WHERE product_id = ? AND LOWER(TRIM(keyword)) = LOWER(TRIM(?))",
                        )
                        .bind(&qs_json)
                        .bind(&now)
                        .bind(&input.product_id)
                        .bind(kw.trim())
                        .execute(&self.pool)
                        .await?;
                    }
                    self.append_chat_message(
                        &conversation.id,
                        &input.product_id,
                        ChatMessageRole::Tool,
                        &tool_name,
                        Some(&raw_payload),
                    )
                    .await?;
                }
                ParsedAgentTool::ProposeImprovements { items, .. } => {
                    self.append_chat_message(
                        &conversation.id,
                        &input.product_id,
                        ChatMessageRole::Tool,
                        &tool_name,
                        Some(&raw_payload),
                    )
                    .await?;
                    if !items.is_empty() {
                        if let Some(ref tx) = event_tx {
                            let _ = tx.send(ChatStreamEvent::Improvements(items.clone())).await;
                        }
                        improvements.extend(items);
                    }
                }
            }
        }

        if clean_prose.is_empty() {
            clean_prose = "Completed keyword updates.".to_string();
        }

        let assistant_message = self
            .append_chat_message(
                &conversation.id,
                &input.product_id,
                ChatMessageRole::Assistant,
                &clean_prose,
                None,
            )
            .await?;

        self.sync_conversation_messages_json(&conversation.id)
            .await?;

        let result = ChatTurnResult {
            conversation_id: conversation.id,
            assistant_message,
            discovered_keywords,
            scheduled_keywords,
            skipped_schedule_count,
            unscheduled_keywords,
            improvements,
        };

        if let Some(ref tx) = event_tx {
            let _ = tx.send(ChatStreamEvent::Done(result.clone())).await;
        }

        Ok(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::init_pool;
    use crate::db::products::ProductRepo;
    use crate::keywords::serp::{KeywordMetrics, SerpAndGscMetricsProvider};
    use crate::models::{Competitor, Product, new_uuid_v7, now_utc_iso};
    use crate::providers::cli::{CliKind, CliRequest, CliResponse, CliStreamEvent, StageRole};

    struct StaticMetricsProvider;

    #[async_trait::async_trait]
    impl KeywordMetricsProvider for StaticMetricsProvider {
        async fn evaluate_keyword(
            &self,
            _product_id: &str,
            keyword: &str,
        ) -> Result<KeywordMetrics, EngineError> {
            Ok(KeywordMetrics {
                keyword: keyword.to_string(),
                search_volume: None,
                demand_tier: DemandTier::Medium,
                difficulty: 32,
                opportunity_score: 74,
                volume_source: VolumeSource::AutocompleteSerp,
                autocomplete_suggestions: vec![keyword.to_string()],
            })
        }
    }

    struct FallbackSimulatingChatRunner {
        final_text: String,
    }

    #[async_trait::async_trait]
    impl CliRunner for FallbackSimulatingChatRunner {
        async fn run(&self, _req: CliRequest) -> Result<CliResponse, EngineError> {
            Ok(CliResponse {
                provider: CliKind::Codex,
                text: self.final_text.clone(),
                duration_ms: 12,
            })
        }

        async fn stream(
            &self,
            req: CliRequest,
            tx: mpsc::Sender<CliStreamEvent>,
        ) -> Result<CliResponse, EngineError> {
            assert_eq!(req.role, StageRole::KeywordChat);
            assert!(req.prompt.contains("Apollo.io"));
            // Simulate partial token emitted by primary CLI before fallback to Codex
            let _ = tx
                .send(CliStreamEvent::Token(
                    "PARTIAL_PRIMARY_ABORTED_STREAM ".to_string(),
                ))
                .await;
            let _ = tx
                .send(CliStreamEvent::Token(
                    "Here are high-opportunity alternatives keywords.".to_string(),
                ))
                .await;
            let resp = CliResponse {
                provider: CliKind::Codex,
                text: self.final_text.clone(),
                duration_ms: 15,
            };
            let _ = tx.send(CliStreamEvent::Done(resp.clone())).await;
            Ok(resp)
        }
    }

    #[tokio::test]
    async fn schedule_keywords_caps_at_three_slots_per_day_and_unschedule_restores_backlog() {
        let dir = tempfile::tempdir().unwrap();
        let pool = init_pool(&dir.path().join("schedule.db")).await.unwrap();
        let repo = ProductRepo::new(pool.clone());
        let prod = Product::new_default("AcmeAPI", "https://acmeapi.example");
        repo.create(&prod).await.unwrap();

        let now = now_utc_iso();
        let backlog_id = new_uuid_v7();
        sqlx::query(
            "INSERT INTO keywords_storage (
                id, product_id, keyword, search_volume, demand_tier, difficulty, opportunity_score,
                volume_source, article_type, article_subtype, target_length, quality_questions_json,
                generation_source, generation_context, created_at, updated_at
            ) VALUES (?, ?, 'apollo.io alternatives', NULL, 'high', 28, 82, 'autocomplete_serp', 'list', 'roundup', 'long', '[]', 'playbook', 'alternatives', ?, ?)",
        )
        .bind(&backlog_id)
        .bind(&prod.id)
        .bind(&now)
        .bind(&now)
        .execute(&pool)
        .await
        .unwrap();

        let service = KeywordChatService::new(
            pool.clone(),
            Arc::new(FallbackSimulatingChatRunner {
                final_text: String::new(),
            }),
            Arc::new(SerpAndGscMetricsProvider::new(pool.clone()).with_autocomplete_enabled(false)),
        );

        let inputs = vec![
            ScheduleKeywordInput::new("apollo.io alternatives", "2027-01-05"),
            ScheduleKeywordInput::new("hunter.io alternatives", "2027-01-05"),
            ScheduleKeywordInput::new("clearbit alternatives", "2027-01-05"),
            ScheduleKeywordInput::new("zoominfo alternatives", "2027-01-05"),
        ];

        let batch = service.schedule_keywords(&prod.id, &inputs).await.unwrap();
        assert_eq!(batch.scheduled.len(), 3);
        assert_eq!(batch.skipped_count, 1);
        assert_eq!(batch.skipped_keywords, vec!["zoominfo alternatives"]);

        let slots: Vec<i64> = batch.scheduled.iter().map(|s| s.slot_index).collect();
        assert_eq!(slots, vec![0, 1, 2]);

        assert!(
            service
                .list_stored_keywords(&prod.id)
                .await
                .unwrap()
                .is_empty()
        );

        // Unschedule slot 1 ("hunter.io alternatives") -> moves back to keywords_storage
        let restored = service
            .unschedule_keyword(&batch.scheduled[1].id)
            .await
            .unwrap();
        assert_eq!(restored.keyword, "hunter.io alternatives");

        let stored_after = service.list_stored_keywords(&prod.id).await.unwrap();
        assert_eq!(stored_after.len(), 1);
        assert_eq!(stored_after[0].keyword, "hunter.io alternatives");

        let calendar_after = service
            .list_scheduled_keywords(&prod.id, Some("2027-01-05"), Some("2027-01-05"))
            .await
            .unwrap();
        assert_eq!(calendar_after.len(), 2);

        // Scheduling one more on 2027-01-05 fills the freed middle slot_index == 1
        let refill = service
            .schedule_keywords(
                &prod.id,
                &[ScheduleKeywordInput::new("lusha alternatives", "2027-01-05")],
            )
            .await
            .unwrap();
        assert_eq!(refill.scheduled.len(), 1);
        assert_eq!(refill.scheduled[0].slot_index, 1);

        // With roll_overflow_to_next_day = true on full Tuesday 2027-01-05, rolls to Friday 2027-01-08 (default publish_days ["Tue","Fri"])
        let mut rolling = ScheduleKeywordInput::new("cognism alternatives", "2027-01-05");
        rolling.roll_overflow_to_next_day = true;
        let rolled = service
            .schedule_keywords(&prod.id, &[rolling])
            .await
            .unwrap();
        assert_eq!(rolled.scheduled.len(), 1);
        assert_eq!(rolled.scheduled[0].utc_scheduled_date, "2027-01-08");
        assert_eq!(rolled.scheduled[0].slot_index, 0);
    }

    #[tokio::test]
    async fn send_message_streams_events_parses_final_done_tools_and_persists_clean_conversation() {
        let dir = tempfile::tempdir().unwrap();
        let pool = init_pool(&dir.path().join("chat.db")).await.unwrap();
        let repo = ProductRepo::new(pool.clone());
        let prod = Product::new_default("AcmeAPI", "https://acmeapi.example");
        repo.create(&prod).await.unwrap();

        repo.upsert_competitor(&Competitor {
            id: new_uuid_v7(),
            product_id: prod.id.clone(),
            name: "Apollo.io".into(),
            domain: "apollo.io".into(),
            created_at: now_utc_iso(),
            updated_at: now_utc_iso(),
        })
        .await
        .unwrap();

        let pre_runner = Arc::new(FallbackSimulatingChatRunner {
            final_text: String::new(),
        });
        let pre_service =
            KeywordChatService::new(pool.clone(), pre_runner, Arc::new(StaticMetricsProvider));
        let pre_sched = pre_service
            .schedule_keywords(
                &prod.id,
                &[ScheduleKeywordInput::new("legacy cold email tool", "2027-01-08")],
            )
            .await
            .unwrap();
        let legacy_sched_id = pre_sched.scheduled[0].id.clone();

        let agent_output = format!(
            "Here are high-opportunity alternatives keywords ranked for AcmeAPI.\n\n\
```outwriter-tool\n\
{{\n\
  \"tool\": \"discover_keywords\",\n\
  \"keywords\": [\n\
    {{\n\
      \"keyword\": \"apollo.io alternatives\",\n\
      \"article_type\": \"list\",\n\
      \"article_subtype\": \"roundup\",\n\
      \"target_length\": \"long\",\n\
      \"quality_questions\": [\"Which AcmeAPI endpoints replace Apollo?\"]\n\
    }},\n\
    {{\n\
      \"keyword\": \"free hunter.io alternative\",\n\
      \"article_type\": \"guide\",\n\
      \"article_subtype\": \"comparison\",\n\
      \"target_length\": \"medium\",\n\
      \"quality_questions\": []\n\
    }}\n\
  ]\n\
}}\n\
```\n\
```outwriter-tool\n\
{{\n\
  \"tool\": \"schedule_keywords\",\n\
  \"items\": [\n\
    {{\n\
      \"keyword\": \"apollo.io alternatives\",\n\
      \"utc_scheduled_date\": \"2027-01-12\",\n\
      \"article_type\": \"list\",\n\
      \"article_subtype\": \"roundup\",\n\
      \"target_length\": \"long\",\n\
      \"quality_questions\": [\"Which AcmeAPI endpoints replace Apollo?\"]\n\
    }}\n\
  ]\n\
}}\n\
```\n\
```outwriter-tool\n\
{{\n\
  \"tool\": \"unschedule_keyword\",\n\
  \"scheduled_keyword_id\": \"{legacy_sched_id}\"\n\
}}\n\
```\n\
```outwriter-tool\n\
{{\n\
  \"tool\": \"propose_improvements\",\n\
  \"items\": [\n\
    {{\n\
      \"page_url\": \"https://acmeapi.example/blog/sales-enrichment\",\n\
      \"slug\": \"sales-enrichment\",\n\
      \"opportunity_type\": \"striking_distance\",\n\
      \"reason\": \"Position 11.4 with 2,100 impressions\"\n\
    }}\n\
  ]\n\
}}\n\
```"
        );

        let service = KeywordChatService::new(
            pool.clone(),
            Arc::new(FallbackSimulatingChatRunner {
                final_text: agent_output,
            }),
            Arc::new(StaticMetricsProvider),
        );

        let (tx, mut rx) = mpsc::channel(64);
        let turn = service
            .send_message(
                SendChatMessageInput {
                    product_id: prod.id.clone(),
                    conversation_id: None,
                    playbook_id: Some(PlaybookId::Alternatives),
                    user_message: String::new(),
                },
                Some(tx),
            )
            .await
            .unwrap();

        let mut events = Vec::new();
        while let Ok(ev) = rx.try_recv() {
            events.push(ev);
        }

        assert!(events.iter().any(|e| matches!(e, ChatStreamEvent::Token(_))));
        assert!(
            events.iter().any(
                |e| matches!(e, ChatStreamEvent::ToolStart(name) if name == "discover_keywords")
            )
        );
        assert!(
            events
                .iter()
                .any(|e| matches!(e, ChatStreamEvent::Keywords(kws) if kws.len() == 2))
        );
        assert!(
            events
                .iter()
                .any(|e| matches!(e, ChatStreamEvent::Scheduled(sks) if sks.len() == 1))
        );
        assert!(events.iter().any(
            |e| matches!(e, ChatStreamEvent::Unscheduled(kw) if kw.keyword == "legacy cold email tool")
        ));
        assert!(
            events
                .iter()
                .any(|e| matches!(e, ChatStreamEvent::Improvements(imp) if imp.len() == 1))
        );
        assert!(events.iter().any(|e| matches!(e, ChatStreamEvent::Done(_))));

        assert!(
            !turn
                .assistant_message
                .content
                .contains("PARTIAL_PRIMARY_ABORTED_STREAM")
        );
        assert!(!turn.assistant_message.content.contains("outwriter-tool"));
        assert!(
            turn.assistant_message
                .content
                .contains("Here are high-opportunity alternatives keywords ranked for AcmeAPI.")
        );

        let msgs = service.list_messages(&turn.conversation_id).await.unwrap();
        assert!(msgs.iter().any(|m| m.role == ChatMessageRole::User));
        assert!(msgs.iter().any(|m| m.role == ChatMessageRole::Assistant));
        assert_eq!(
            msgs.iter()
                .filter(|m| m.role == ChatMessageRole::Tool)
                .count(),
            4
        );

        let convo = service.get_conversation(&turn.conversation_id).await.unwrap();
        assert_eq!(convo.playbook_id.as_deref(), Some("alternatives"));
        assert!(!convo.messages_json.contains("PARTIAL_PRIMARY_ABORTED_STREAM"));

        let stored = service.list_stored_keywords(&prod.id).await.unwrap();
        let stored_names: Vec<&str> = stored.iter().map(|k| k.keyword.as_str()).collect();
        assert!(stored_names.contains(&"free hunter.io alternative"));
        assert!(stored_names.contains(&"legacy cold email tool"));
        assert!(!stored_names.contains(&"apollo.io alternatives"));
    }

    #[tokio::test]
    async fn engine_facade_wires_keyword_services_quality_questions_and_unschedule_conflict_guard() {
        let dir = tempfile::tempdir().unwrap();
        let pool = init_pool(&dir.path().join("facade.db")).await.unwrap();
        let vault = crate::secrets::Vault::new_file(
            dir.path().join("secrets.vault"),
            b"32-byte-test-master-key-material!",
        );

        let runner = Arc::new(FallbackSimulatingChatRunner {
            final_text: "Updated quality questions.\n\n```outwriter-tool\n{\"tool\":\"set_quality_questions\",\"keyword\":\"contact enrichment api\",\"quality_questions\":[\"What hit-rate benchmarks should we cite?\"]}\n```".into(),
        });

        let engine = crate::OutWriterEngine::new(pool.clone(), vault)
            .with_cli_runner(runner)
            .with_keyword_metrics(Arc::new(StaticMetricsProvider));

        let prod = Product::new_default("AcmeAPI", "https://acmeapi.example");
        engine.products().create(&prod).await.unwrap();

        let chat = engine.keyword_chat();
        let batch = chat
            .schedule_keywords(
                &prod.id,
                &[ScheduleKeywordInput::new("contact enrichment api", "2027-01-15")],
            )
            .await
            .unwrap();
        let sched_id = batch.scheduled[0].id.clone();

        // Update quality questions via chat agent tool
        let repo = ProductRepo::new(pool.clone());
        repo.upsert_competitor(&Competitor {
            id: new_uuid_v7(),
            product_id: prod.id.clone(),
            name: "Apollo.io".into(),
            domain: "apollo.io".into(),
            created_at: now_utc_iso(),
            updated_at: now_utc_iso(),
        })
        .await
        .unwrap();

        chat.send_message(
            SendChatMessageInput {
                product_id: prod.id.clone(),
                conversation_id: None,
                playbook_id: None,
                user_message: "Add quality questions for contact enrichment api".into(),
            },
            None,
        )
        .await
        .unwrap();

        let answered = chat
            .update_quality_answers(
                &sched_id,
                r#"{"What hit-rate benchmarks should we cite?":"94.2% verified work email match rate"}"#,
            )
            .await
            .unwrap();
        assert!(answered.quality_questions_json.contains("hit-rate benchmarks"));
        assert!(answered.quality_answers_json.contains("94.2%"));

        // Mark generating -> unschedule must fail with Conflict
        sqlx::query("UPDATE scheduled_keywords SET status = 'generating' WHERE id = ?")
            .bind(&sched_id)
            .execute(&pool)
            .await
            .unwrap();
        assert!(matches!(
            chat.unschedule_keyword(&sched_id).await,
            Err(EngineError::Conflict(_))
        ));

        // LinkTargetService accessible from OutWriterEngine facade
        assert!(engine.link_targets().list_targets(&prod.id).await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn move_scheduled_keyword_is_atomic_preserves_id_answers_and_article_fk_and_rejects_full_day()
    {
        let dir = tempfile::tempdir().unwrap();
        let pool = init_pool(&dir.path().join("move_sched.db")).await.unwrap();
        let vault = crate::secrets::Vault::new_file(
            dir.path().join("secrets.vault"),
            b"32-byte-test-master-key-material!",
        );
        let engine =
            crate::OutWriterEngine::new(pool.clone(), vault).with_keyword_metrics(Arc::new(StaticMetricsProvider));
        let prod = Product::new_default("AcmeAPI", "https://acmeapi.example");
        engine.products().create(&prod).await.unwrap();

        let chat = engine.keyword_chat();
        let mut item = ScheduleKeywordInput::new("contact enrichment api", "2027-02-10");
        item.quality_questions = vec!["Which latency benchmarks should we include?".to_string()];
        let batch = chat.schedule_keywords(&prod.id, &[item]).await.unwrap();
        let card = &batch.scheduled[0];

        let answered = chat
            .update_quality_answers(
                &card.id,
                r#"{"Which latency benchmarks should we include?":"p95 380ms email enrichment"}"#,
            )
            .await
            .unwrap();

        // Link an article via `articles.scheduled_keyword_id` FK (ON DELETE SET NULL would break if row were deleted!)
        let linked_article_id = new_uuid_v7();
        let ts = now_utc_iso();
        sqlx::query(
            "INSERT INTO articles (
                id, product_id, scheduled_keyword_id, keyword, title, slug, created_at, updated_at
             ) VALUES (?, ?, ?, 'contact enrichment api', 'Draft', 'contact-enrichment-api', ?, ?)",
        )
        .bind(&linked_article_id)
        .bind(&prod.id)
        .bind(&card.id)
        .bind(&ts)
        .bind(&ts)
        .execute(&pool)
        .await
        .unwrap();

        // 1. Same-date move is a clean no-op
        let same = chat
            .move_scheduled_keyword(&card.id, "2027-02-10")
            .await
            .unwrap();
        assert_eq!(same.id, card.id);
        assert_eq!(same.utc_scheduled_date, "2027-02-10");

        // 2. Move to a new date -> preserves id, quality_questions_json, quality_answers_json, and articles FK
        let moved = chat
            .move_scheduled_keyword(&card.id, "2027-02-14")
            .await
            .unwrap();
        assert_eq!(moved.id, card.id);
        assert_eq!(moved.utc_scheduled_date, "2027-02-14");
        assert_eq!(moved.slot_index, 0);
        assert_eq!(moved.quality_questions_json, answered.quality_questions_json);
        assert_eq!(moved.quality_answers_json, answered.quality_answers_json);

        let fk_after_move: Option<String> =
            sqlx::query_scalar("SELECT scheduled_keyword_id FROM articles WHERE id = ?")
                .bind(&linked_article_id)
                .fetch_one(&pool)
                .await
                .unwrap();
        assert_eq!(fk_after_move.as_deref(), Some(card.id.as_str()));

        // 3. Fill 2027-02-20 with 3 slots -> moving onto full day rejects atomically and leaves card untouched
        chat.schedule_keywords(
            &prod.id,
            &[
                ScheduleKeywordInput::new("slot zero kw", "2027-02-20"),
                ScheduleKeywordInput::new("slot one kw", "2027-02-20"),
                ScheduleKeywordInput::new("slot two kw", "2027-02-20"),
            ],
        )
        .await
        .unwrap();

        let full_err = chat
            .move_scheduled_keyword(&card.id, "2027-02-20")
            .await
            .unwrap_err();
        assert!(
            matches!(full_err, EngineError::Validation(ref msg) if msg.contains("maximum 3 scheduled slots")),
            "unexpected full-day error: {full_err:?}"
        );

        let untouched = engine
            .articles()
            .get_scheduled_keyword(&card.id)
            .await
            .unwrap();
        assert_eq!(untouched.utc_scheduled_date, "2027-02-14");
        assert_eq!(untouched.quality_answers_json, answered.quality_answers_json);
    }
}
