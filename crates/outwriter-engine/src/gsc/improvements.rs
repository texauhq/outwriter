use std::collections::{HashMap, HashSet};
use std::str::FromStr;
use std::sync::{Arc, LazyLock};
use std::time::Duration;

use regex::Regex;
use serde::{Deserialize, Serialize};
use crate::sqlx::sqlite::SqliteRow;
use crate::sqlx::{self, Row, SqlitePool};
use url::Url;

use crate::EngineError;
use crate::articles::html::compile_article_html;
use crate::articles::pipeline::{
    FactAuditReport, parse_fact_audit_json, row_to_article,
};
use crate::articles::scorer::{ScoreInput, score_article};
use crate::articles::slop::{build_slop_edit_prompt, lint_slop};
use crate::db::products::ProductRepo;
use crate::gsc::client::{GscQueryMetric, row_to_gsc_page_metric};
use crate::knowledge::crawler::{
    extract_article_markdown, extract_social_cover_image_url, normalize_markdown,
};
use crate::knowledge::facts::KnowledgeService;
use crate::models::{
    Article, ArticleStatus, GscPageMetric, ImprovementOpportunityType, ImprovementTask,
    ImprovementTaskStatus, KnowledgeFact, Product, TargetLength, new_uuid_v7, now_utc_iso,
};
use crate::providers::cli::{CliRequest, CliRunner, StageRole};
use crate::publishers::{PublishMode, PublishReceipt, PublisherService};
use crate::secrets::Vault;

pub type OpportunityType = ImprovementOpportunityType;
pub type ImprovementStatus = ImprovementTaskStatus;

const MAX_LIVE_HTML_BYTES: usize = 5 * 1024 * 1024;
const BRIEF_STAGE_TIMEOUT_SECS: u64 = 180;
const REWRITE_STAGE_TIMEOUT_SECS: u64 = 300;

static EXISTING_YT_EMBED_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"https://www\.youtube(?:-nocookie)?\.com/embed/([A-Za-z0-9_-]{6,20})"#)
        .expect("valid youtube embed regex")
});

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CandidateDetection {
    pub page_url: String,
    pub slug: String,
    pub opportunity_type: OpportunityType,
    pub projected_clicks: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RewriteBrief {
    pub target_keyword: String,
    #[serde(default)]
    pub secondary_queries: Vec<String>,
    pub diagnosis: String,
    pub recommended_title: String,
    pub recommended_meta_description: String,
    #[serde(default)]
    pub sections_to_add_or_expand: Vec<String>,
    #[serde(default)]
    pub sections_to_tighten_or_remove: Vec<String>,
    #[serde(default)]
    pub fact_grounding_notes: Vec<String>,
    #[serde(default)]
    pub cta_and_internal_link_plan: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct RewriteDraftOutput {
    #[serde(default)]
    title: String,
    #[serde(default, alias = "meta")]
    meta_description: String,
    #[serde(default, alias = "body_markdown", alias = "markdown")]
    content_markdown: String,
}

pub(crate) fn row_to_improvement_task(row: &SqliteRow) -> Result<ImprovementTask, EngineError> {
    let opp_raw: String = row.try_get("opportunity_type")?;
    let status_raw: String = row.try_get("status")?;
    Ok(ImprovementTask {
        id: row.try_get("id")?,
        product_id: row.try_get("product_id")?,
        article_id: row.try_get("article_id")?,
        page_url: row.try_get("page_url")?,
        slug: row.try_get("slug")?,
        opportunity_type: ImprovementOpportunityType::from_str(&opp_raw)?,
        projected_clicks: row.try_get("projected_clicks")?,
        baseline_markdown: row.try_get("baseline_markdown")?,
        rewrite_brief_json: row.try_get("rewrite_brief_json")?,
        rewritten_markdown: row.try_get("rewritten_markdown")?,
        rewritten_title: row.try_get("rewritten_title")?,
        rewritten_meta: row.try_get("rewritten_meta")?,
        status: ImprovementTaskStatus::from_str(&status_raw)?,
        scheduled_for: row.try_get("scheduled_for")?,
        is_manual: row
            .try_get::<i64, _>("is_manual")
            .map(|v| v != 0)
            .unwrap_or(false),
        created_at: row.try_get("created_at")?,
        updated_at: row.try_get("updated_at")?,
    })
}

fn normalize_blog_prefix(raw: &str) -> Option<String> {
    let trimmed = raw.trim().trim_matches('/');
    if trimmed.is_empty() {
        return None;
    }
    Some(format!("/{trimmed}/"))
}

pub fn extract_blog_slug_for_prefixes(page_url: &str, blog_prefixes: &[String]) -> Option<String> {
    let parsed = Url::parse(page_url.trim()).ok()?;
    if !matches!(parsed.scheme(), "http" | "https") || parsed.host_str().is_none() {
        return None;
    }

    let raw_path = parsed.path();
    let lower_path = raw_path.to_ascii_lowercase();

    for raw_prefix in blog_prefixes {
        let Some(norm_prefix) = normalize_blog_prefix(raw_prefix) else {
            continue;
        };
        let lower_prefix = norm_prefix.to_ascii_lowercase();
        if !lower_path.starts_with(&lower_prefix) {
            continue;
        }

        let remainder = raw_path[norm_prefix.len()..].trim_matches('/');
        if remainder.is_empty() {
            return None;
        }

        let segments: Vec<&str> = remainder.split('/').filter(|s| !s.is_empty()).collect();
        if segments.is_empty() {
            return None;
        }

        let first_lower = segments[0].to_ascii_lowercase();
        if matches!(
            first_lower.as_str(),
            "tag" | "tags" | "category" | "categories" | "author" | "authors" | "feed"
        ) {
            return None;
        }
        if first_lower == "page"
            && segments
                .get(1)
                .is_some_and(|s| s.chars().all(|c| c.is_ascii_digit()))
        {
            return None;
        }

        let mut last = segments[segments.len() - 1].trim();
        for ext in [".html", ".htm", ".md"] {
            if last.len() > ext.len() && last.to_ascii_lowercase().ends_with(ext) {
                last = &last[..last.len() - ext.len()];
                break;
            }
        }

        let clean_slug = last.trim_matches('/');
        if !clean_slug.is_empty() {
            return Some(clean_slug.to_string());
        }
    }

    None
}

fn classify_metric_opportunity(metric: &GscPageMetric) -> Option<(OpportunityType, i64)> {
    let impressions = metric.impressions;
    let clicks = metric.clicks.max(0);
    let pos = metric.avg_position;
    if impressions <= 0 || pos <= 0.0 {
        return None;
    }

    let effective_ctr = if metric.ctr > 0.0 {
        metric.ctr
    } else {
        clicks as f64 / impressions as f64
    };

    let (opp_type, target_ctr) = if pos <= 10.0 && impressions >= 200 && effective_ctr < 0.015 {
        let benchmark = if pos <= 3.0 {
            0.08
        } else if pos <= 6.0 {
            0.05
        } else {
            0.035
        };
        (OpportunityType::LowCtr, benchmark)
    } else if (4.5..=25.0).contains(&pos) && impressions >= 100 {
        let benchmark = if pos <= 10.0 {
            0.06
        } else if pos <= 15.0 {
            0.045
        } else {
            0.03
        };
        (OpportunityType::StrikingDistance, benchmark)
    } else if pos > 25.0 && impressions >= 100 {
        (OpportunityType::ContentDecay, 0.025)
    } else {
        return None;
    };

    let target_clicks = ((impressions as f64) * target_ctr).round() as i64;
    let projected_clicks = (target_clicks - clicks).max(1);
    Some((opp_type, projected_clicks))
}

pub fn detect_improvement_candidates(
    metrics: &[GscPageMetric],
    blog_prefixes: &[String],
) -> Vec<CandidateDetection> {
    let effective_prefixes: Vec<String> = if blog_prefixes.is_empty() {
        vec!["/blog/".to_string()]
    } else {
        blog_prefixes.to_vec()
    };

    let mut by_slug: HashMap<String, (i64, CandidateDetection)> = HashMap::new();

    for metric in metrics {
        let Some(slug) = extract_blog_slug_for_prefixes(&metric.page_url, &effective_prefixes)
        else {
            continue;
        };
        let Some((opportunity_type, projected_clicks)) = classify_metric_opportunity(metric) else {
            continue;
        };

        let candidate = CandidateDetection {
            page_url: metric.page_url.trim().to_string(),
            slug: slug.clone(),
            opportunity_type,
            projected_clicks,
        };

        match by_slug.get(&slug) {
            Some((prev_impr, prev_cand))
                if *prev_impr > metric.impressions
                    || (*prev_impr == metric.impressions
                        && prev_cand.projected_clicks >= candidate.projected_clicks) => {}
            _ => {
                by_slug.insert(slug, (metric.impressions, candidate));
            }
        }
    }

    let mut out: Vec<CandidateDetection> = by_slug.into_values().map(|(_, c)| c).collect();
    out.sort_by(|a, b| {
        b.projected_clicks
            .cmp(&a.projected_clicks)
            .then_with(|| a.slug.cmp(&b.slug))
    });
    out
}

fn extract_json_slices(raw: &str) -> Vec<&str> {
    let trimmed = raw.trim();
    let mut slices = vec![trimmed];

    let mut rest = trimmed;
    while let Some(fence_start) = rest.find("```") {
        let after_ticks = &rest[fence_start + 3..];
        let body_start = after_ticks.find('\n').map(|i| i + 1).unwrap_or(0);
        let after_header = &after_ticks[body_start..];
        if let Some(fence_end) = after_header.find("```") {
            let block = after_header[..fence_end].trim();
            if !block.is_empty() {
                slices.push(block);
            }
            rest = &after_header[fence_end + 3..];
        } else {
            break;
        }
    }

    if let (Some(first_brace), Some(last_brace)) = (trimmed.find('{'), trimmed.rfind('}'))
        && first_brace < last_brace
    {
        slices.push(&trimmed[first_brace..=last_brace]);
    }

    slices
}

fn parse_rewrite_brief_json(raw: &str) -> Result<RewriteBrief, EngineError> {
    for slice in extract_json_slices(raw) {
        if let Ok(brief) = serde_json::from_str::<RewriteBrief>(slice)
            && !brief.target_keyword.trim().is_empty()
            && !brief.recommended_title.trim().is_empty()
        {
            return Ok(brief);
        }
    }
    Err(EngineError::Validation(
        "failed to parse RewriteBrief JSON from CLI output".to_string(),
    ))
}

fn parse_rewrite_draft_output(
    raw: &str,
    fallback_title: &str,
    fallback_meta: &str,
) -> Result<RewriteDraftOutput, EngineError> {
    for slice in extract_json_slices(raw) {
        if let Ok(mut parsed) = serde_json::from_str::<RewriteDraftOutput>(slice)
            && !parsed.content_markdown.trim().is_empty()
        {
            if parsed.title.trim().is_empty() {
                parsed.title = fallback_title.trim().to_string();
            } else {
                parsed.title = parsed.title.trim().to_string();
            }
            if parsed.meta_description.trim().is_empty() {
                parsed.meta_description = fallback_meta.trim().to_string();
            } else {
                parsed.meta_description = parsed.meta_description.trim().to_string();
            }
            parsed.content_markdown = normalize_markdown(&parsed.content_markdown);
            return Ok(parsed);
        }
    }

    // Fallback when `SlopEditor` returns pure edited Markdown directly instead of a JSON wrapper
    let trimmed = raw.trim();
    if trimmed.starts_with("## ") || trimmed.contains("\n## ") {
        return Ok(RewriteDraftOutput {
            title: fallback_title.trim().to_string(),
            meta_description: fallback_meta.trim().to_string(),
            content_markdown: normalize_markdown(trimmed),
        });
    }

    Err(EngineError::Validation(
        "failed to parse rewritten article JSON/Markdown from CLI output".to_string(),
    ))
}

fn is_loopback_url(raw_url: &str) -> bool {
    Url::parse(raw_url).ok().is_some_and(|u| {
        u.host_str().is_some_and(|h| {
            h.eq_ignore_ascii_case("localhost") || h == "127.0.0.1" || h == "::1" || h == "[::1]"
        })
    })
}

fn count_markdown_words(markdown: &str) -> i64 {
    i64::try_from(
        markdown
            .split_whitespace()
            .filter(|t| t.chars().any(char::is_alphanumeric))
            .count(),
    )
    .unwrap_or(0)
}

#[derive(Clone)]
pub struct ImprovementService {
    pool: SqlitePool,
    vault: Arc<Vault>,
    cli_runner: Arc<dyn CliRunner>,
    http_client: reqwest::Client,
    loopback_client: reqwest::Client,
    http_client_overridden: bool,
    fetch_timeout: Duration,
}

impl ImprovementService {
    pub fn new(pool: SqlitePool, vault: Arc<Vault>, cli_runner: Arc<dyn CliRunner>) -> Self {
        let http_client = reqwest::Client::builder()
            .user_agent("OutWriter/0.1")
            .connect_timeout(Duration::from_secs(10))
            .timeout(Duration::from_secs(20))
            .build()
            .unwrap_or_else(|_| reqwest::Client::new());
        let loopback_client = reqwest::Client::builder()
            .user_agent("OutWriter/0.1")
            .connect_timeout(Duration::from_secs(10))
            .timeout(Duration::from_secs(20))
            .no_proxy()
            .build()
            .unwrap_or_else(|_| reqwest::Client::new());
        Self {
            pool,
            vault,
            cli_runner,
            http_client,
            loopback_client,
            http_client_overridden: false,
            fetch_timeout: Duration::from_secs(20),
        }
    }

    pub fn with_http_client(mut self, client: reqwest::Client) -> Self {
        self.http_client = client;
        self.http_client_overridden = true;
        self
    }

    pub fn with_fetch_timeout(mut self, timeout: Duration) -> Self {
        self.fetch_timeout = timeout;
        self
    }

    fn client_for(&self, url: &str) -> &reqwest::Client {
        if !self.http_client_overridden && is_loopback_url(url) {
            &self.loopback_client
        } else {
            &self.http_client
        }
    }

    pub async fn discover_candidates(
        &self,
        product_id: &str,
    ) -> Result<Vec<ImprovementTask>, EngineError> {
        let product = ProductRepo::new(self.pool.clone()).get(product_id).await?;
        let metric_rows = sqlx::query("SELECT * FROM gsc_page_metrics WHERE product_id = ?")
            .bind(&product.id)
            .fetch_all(&self.pool)
            .await?;
        let metrics: Vec<GscPageMetric> = metric_rows
            .iter()
            .map(row_to_gsc_page_metric)
            .collect::<Result<Vec<_>, _>>()?;

        let mut prefixes = product.blog_path_prefixes();
        for p in crate::scalable::active_hub_path_prefixes(&product) {
            if !prefixes.iter().any(|existing| existing == &p) {
                prefixes.push(p);
            }
        }
        let candidates = detect_improvement_candidates(&metrics, &prefixes);
        let active_slugs: HashSet<String> = candidates.iter().map(|c| c.slug.clone()).collect();
        let now = now_utc_iso();

        for cand in candidates {
            let local_article_id: Option<String> = sqlx::query_scalar(
                "SELECT id FROM articles
                 WHERE product_id = ? AND slug = ?
                 ORDER BY updated_at DESC
                 LIMIT 1",
            )
            .bind(&product.id)
            .bind(&cand.slug)
            .fetch_optional(&self.pool)
            .await?;

            let existing_row = sqlx::query(
                "SELECT * FROM improvement_tasks
                 WHERE product_id = ? AND slug = ?
                 ORDER BY updated_at DESC
                 LIMIT 1",
            )
            .bind(&product.id)
            .bind(&cand.slug)
            .fetch_optional(&self.pool)
            .await?;

            if let Some(ref row) = existing_row {
                let existing = row_to_improvement_task(row)?;
                match existing.status {
                    ImprovementTaskStatus::AwaitingReview
                    | ImprovementTaskStatus::ApprovedPushed => {
                        continue;
                    }
                    ImprovementTaskStatus::Scheduled => {
                        sqlx::query(
                            "UPDATE improvement_tasks
                             SET article_id = COALESCE(?, article_id),
                                 page_url = ?,
                                 projected_clicks = ?,
                                 updated_at = ?
                             WHERE id = ?",
                        )
                        .bind(&local_article_id)
                        .bind(&cand.page_url)
                        .bind(cand.projected_clicks)
                        .bind(&now)
                        .bind(&existing.id)
                        .execute(&self.pool)
                        .await?;
                    }
                    ImprovementTaskStatus::Candidate => {
                        sqlx::query(
                            "UPDATE improvement_tasks
                             SET article_id = COALESCE(?, article_id),
                                 page_url = ?,
                                 opportunity_type = ?,
                                 projected_clicks = ?,
                                 updated_at = ?
                             WHERE id = ?",
                        )
                        .bind(&local_article_id)
                        .bind(&cand.page_url)
                        .bind(cand.opportunity_type.as_str())
                        .bind(cand.projected_clicks)
                        .bind(&now)
                        .bind(&existing.id)
                        .execute(&self.pool)
                        .await?;
                    }
                }
            } else {
                sqlx::query(
                    "INSERT INTO improvement_tasks (
                        id, product_id, article_id, page_url, slug,
                        opportunity_type, projected_clicks, baseline_markdown,
                        rewrite_brief_json, rewritten_markdown, rewritten_title,
                        rewritten_meta, status, scheduled_for, created_at, updated_at
                    ) VALUES (?, ?, ?, ?, ?, ?, ?, NULL, NULL, NULL, NULL, NULL, ?, NULL, ?, ?)",
                )
                .bind(new_uuid_v7())
                .bind(&product.id)
                .bind(&local_article_id)
                .bind(&cand.page_url)
                .bind(&cand.slug)
                .bind(cand.opportunity_type.as_str())
                .bind(cand.projected_clicks)
                .bind(ImprovementTaskStatus::Candidate.as_str())
                .bind(&now)
                .bind(&now)
                .execute(&self.pool)
                .await?;
            }
        }

        let untouched_candidates: Vec<(String, String)> = sqlx::query_as(
            "SELECT id, slug FROM improvement_tasks
             WHERE product_id = ?
               AND status = ?
               AND is_manual = 0
               AND scheduled_for IS NULL
               AND baseline_markdown IS NULL
               AND rewrite_brief_json IS NULL
               AND rewritten_markdown IS NULL
               AND rewritten_title IS NULL
               AND rewritten_meta IS NULL",
        )
        .bind(&product.id)
        .bind(ImprovementTaskStatus::Candidate.as_str())
        .fetch_all(&self.pool)
        .await?;

        for (stale_id, stale_slug) in untouched_candidates {
            if !active_slugs.contains(&stale_slug) {
                sqlx::query("DELETE FROM improvement_tasks WHERE id = ?")
                    .bind(&stale_id)
                    .execute(&self.pool)
                    .await?;
            }
        }

        self.list_tasks(&product.id).await
    }

    pub async fn create_manual_improvement_task(
        &self,
        product_id: &str,
        page_url: &str,
    ) -> Result<ImprovementTask, EngineError> {
        let product = ProductRepo::new(self.pool.clone()).get(product_id).await?;
        let trimmed_url = page_url.trim();
        if trimmed_url.is_empty() {
            return Err(EngineError::Validation(
                "page_url cannot be empty".to_string(),
            ));
        }
        let slug = Url::parse(trimmed_url)
            .ok()
            .and_then(|u| {
                u.path_segments()
                    .and_then(|mut segs| segs.rfind(|s| !s.is_empty()).map(ToOwned::to_owned))
            })
            .unwrap_or_else(|| {
                trimmed_url
                    .trim_matches('/')
                    .rsplit('/')
                    .next()
                    .unwrap_or("page")
                    .to_string()
            });

        if let Some(existing_row) = sqlx::query(
            "SELECT * FROM improvement_tasks
             WHERE product_id = ? AND page_url = ? AND status != 'approved_pushed'
             ORDER BY updated_at DESC LIMIT 1",
        )
        .bind(&product.id)
        .bind(trimmed_url)
        .fetch_optional(&self.pool)
        .await?
        {
            return row_to_improvement_task(&existing_row);
        }

        let local_article_id: Option<String> = sqlx::query_scalar(
            "SELECT id FROM articles WHERE product_id = ? AND slug = ? ORDER BY updated_at DESC LIMIT 1",
        )
        .bind(&product.id)
        .bind(&slug)
        .fetch_optional(&self.pool)
        .await?;

        let id = new_uuid_v7();
        let now = now_utc_iso();
        sqlx::query(
            "INSERT INTO improvement_tasks (
                id, product_id, article_id, page_url, slug,
                opportunity_type, projected_clicks, baseline_markdown,
                rewrite_brief_json, rewritten_markdown, rewritten_title,
                rewritten_meta, status, scheduled_for, is_manual, created_at, updated_at
            ) VALUES (?, ?, ?, ?, ?, 'content_decay', 0, NULL, NULL, NULL, NULL, NULL, 'candidate', NULL, 1, ?, ?)",
        )
        .bind(&id)
        .bind(&product.id)
        .bind(&local_article_id)
        .bind(trimmed_url)
        .bind(&slug)
        .bind(&now)
        .bind(&now)
        .execute(&self.pool)
        .await?;

        self.get_task(&id).await
    }

    pub async fn list_tasks(
        &self,
        product_id: &str,
    ) -> Result<Vec<ImprovementTask>, EngineError> {
        let rows = sqlx::query(
            "SELECT * FROM improvement_tasks
             WHERE product_id = ?
             ORDER BY projected_clicks DESC, created_at ASC, id ASC",
        )
        .bind(product_id.trim())
        .fetch_all(&self.pool)
        .await?;

        rows.iter().map(row_to_improvement_task).collect()
    }

    pub async fn get_task(&self, task_id: &str) -> Result<ImprovementTask, EngineError> {
        let row = sqlx::query("SELECT * FROM improvement_tasks WHERE id = ?")
            .bind(task_id.trim())
            .fetch_optional(&self.pool)
            .await?
            .ok_or_else(|| {
                EngineError::NotFound(format!("improvement task not found: {task_id}"))
            })?;

        row_to_improvement_task(&row)
    }

    pub async fn schedule_task(
        &self,
        task_id: &str,
        scheduled_for: Option<&str>,
    ) -> Result<ImprovementTask, EngineError> {
        let task = self.get_task(task_id).await?;
        if task.status == ImprovementTaskStatus::ApprovedPushed {
            return Err(EngineError::Conflict(format!(
                "cannot reschedule already pushed improvement task {}",
                task.id
            )));
        }

        let clean_date = scheduled_for
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned);
        let next_status = if clean_date.is_some() {
            if task.status == ImprovementTaskStatus::AwaitingReview {
                ImprovementTaskStatus::AwaitingReview
            } else {
                ImprovementTaskStatus::Scheduled
            }
        } else if task.status == ImprovementTaskStatus::Scheduled {
            ImprovementTaskStatus::Candidate
        } else {
            task.status
        };

        let now = now_utc_iso();
        sqlx::query(
            "UPDATE improvement_tasks
             SET scheduled_for = ?, status = ?, updated_at = ?
             WHERE id = ?",
        )
        .bind(&clean_date)
        .bind(next_status.as_str())
        .bind(&now)
        .bind(&task.id)
        .execute(&self.pool)
        .await?;

        self.get_task(&task.id).await
    }

    pub async fn backfill_baseline_markdown(
        &self,
        task_id: &str,
    ) -> Result<ImprovementTask, EngineError> {
        let task = self.get_task(task_id).await?;
        if task
            .baseline_markdown
            .as_deref()
            .is_some_and(|md| !md.trim().is_empty())
        {
            return Ok(task);
        }

        let mut resolved_md: Option<String> = None;
        if let Some(ref article_id) = task.article_id {
            let local_md: Option<String> =
                sqlx::query_scalar("SELECT content_markdown FROM articles WHERE id = ?")
                    .bind(article_id)
                    .fetch_optional(&self.pool)
                    .await?;
            if let Some(md) = local_md
                && !md.trim().is_empty()
            {
                resolved_md = Some(normalize_markdown(&md));
            }
        }

        let (markdown, extracted_image_url) = match resolved_md {
            Some(md) => (md, None),
            None => self.fetch_live_article_markdown(&task.page_url).await?,
        };

        let now = now_utc_iso();
        sqlx::query(
            "UPDATE improvement_tasks
             SET baseline_markdown = ?,
                 baseline_image_url = COALESCE(?, baseline_image_url),
                 updated_at = ?
             WHERE id = ?",
        )
        .bind(&markdown)
        .bind(&extracted_image_url)
        .bind(&now)
        .bind(&task.id)
        .execute(&self.pool)
        .await?;

        self.get_task(&task.id).await
    }

    async fn fetch_live_article_markdown(
        &self,
        page_url: &str,
    ) -> Result<(String, Option<String>), EngineError> {
        let parsed = Url::parse(page_url.trim()).map_err(|e| {
            EngineError::Validation(format!("invalid improvement page_url {page_url:?}: {e}"))
        })?;
        if !matches!(parsed.scheme(), "http" | "https") || parsed.host_str().is_none() {
            return Err(EngineError::Validation(format!(
                "improvement page_url must use http:// or https://: {page_url}"
            )));
        }

        let resp = self
            .client_for(page_url)
            .get(parsed.as_str())
            .timeout(self.fetch_timeout)
            .send()
            .await
            .map_err(|e| {
                EngineError::External(format!("failed fetching live post {page_url}: {e}"))
            })?;

        let status = resp.status();
        if !status.is_success() {
            return Err(EngineError::External(format!(
                "live post fetch for {page_url} returned HTTP {status}"
            )));
        }

        let final_url = resp.url().to_string();
        let bytes = resp.bytes().await.map_err(|e| {
            EngineError::External(format!("failed reading live post body for {page_url}: {e}"))
        })?;
        if bytes.len() > MAX_LIVE_HTML_BYTES {
            return Err(EngineError::Validation(format!(
                "live post HTML for {page_url} exceeds {MAX_LIVE_HTML_BYTES} byte safety cap"
            )));
        }

        let html = String::from_utf8_lossy(&bytes);
        let extracted = extract_article_markdown(&html, &final_url);
        if extracted.markdown.trim().is_empty() {
            return Err(EngineError::Validation(format!(
                "live post at {page_url} contained no extractable article Markdown"
            )));
        }
        let social_cover = extract_social_cover_image_url(&html, &final_url);

        Ok((extracted.markdown, social_cover))
    }

    pub async fn update_baseline_markdown(
        &self,
        task_id: &str,
        markdown: &str,
    ) -> Result<ImprovementTask, EngineError> {
        let task = self.get_task(task_id).await?;
        let normalized = normalize_markdown(markdown);
        if normalized.is_empty() {
            return Err(EngineError::Validation(
                "baseline_markdown must not be empty".to_string(),
            ));
        }

        let now = now_utc_iso();
        sqlx::query(
            "UPDATE improvement_tasks
             SET baseline_markdown = ?, updated_at = ?
             WHERE id = ?",
        )
        .bind(&normalized)
        .bind(&now)
        .bind(&task.id)
        .execute(&self.pool)
        .await?;

        self.get_task(&task.id).await
    }

    pub async fn update_rewrite_brief(
        &self,
        task_id: &str,
        brief: &RewriteBrief,
    ) -> Result<ImprovementTask, EngineError> {
        let task = self.get_task(task_id).await?;
        if brief.target_keyword.trim().is_empty() || brief.recommended_title.trim().is_empty() {
            return Err(EngineError::Validation(
                "RewriteBrief requires non-empty target_keyword and recommended_title".to_string(),
            ));
        }

        let brief_json = serde_json::to_string(brief)?;
        let now = now_utc_iso();
        sqlx::query(
            "UPDATE improvement_tasks
             SET rewrite_brief_json = ?, updated_at = ?
             WHERE id = ?",
        )
        .bind(&brief_json)
        .bind(&now)
        .bind(&task.id)
        .execute(&self.pool)
        .await?;

        self.get_task(&task.id).await
    }

    pub async fn generate_brief(&self, task_id: &str) -> Result<RewriteBrief, EngineError> {
        let mut task = self.get_task(task_id).await?;
        if task
            .baseline_markdown
            .as_deref()
            .is_none_or(|md| md.trim().is_empty())
        {
            task = self.backfill_baseline_markdown(&task.id).await?;
        }
        let baseline_md = task.baseline_markdown.as_deref().unwrap_or("");

        let product = ProductRepo::new(self.pool.clone())
            .get(&task.product_id)
            .await?;

        let metric = sqlx::query(
            "SELECT * FROM gsc_page_metrics WHERE product_id = ? AND page_url = ?",
        )
        .bind(&task.product_id)
        .bind(&task.page_url)
        .fetch_optional(&self.pool)
        .await?
        .as_ref()
        .map(row_to_gsc_page_metric)
        .transpose()?;

        let top_queries: Vec<GscQueryMetric> = metric
            .as_ref()
            .and_then(|m| serde_json::from_str(&m.top_queries_json).ok())
            .unwrap_or_default();

        let topic_query = if let Some(first_q) = top_queries.first() {
            format!("{} {}", first_q.query, task.slug.replace('-', " "))
        } else {
            task.slug.replace('-', " ")
        };

        let facts = KnowledgeService::new(self.pool.clone(), self.cli_runner.clone())
            .retrieve_for_topic(&task.product_id, &topic_query)
            .await?;

        let prompt = build_rewrite_brief_prompt(
            &product,
            &task,
            metric.as_ref(),
            &top_queries,
            &facts,
            baseline_md,
        );

        let resp = self
            .cli_runner
            .run(CliRequest {
                role: StageRole::ArticleDraft,
                prompt,
                allow_web_search: false,
                timeout: Duration::from_secs(BRIEF_STAGE_TIMEOUT_SECS),
            })
            .await?;

        let brief = parse_rewrite_brief_json(&resp.text)?;
        let brief_json = serde_json::to_string(&brief)?;
        let now = now_utc_iso();

        sqlx::query(
            "UPDATE improvement_tasks
             SET rewrite_brief_json = ?, updated_at = ?
             WHERE id = ?",
        )
        .bind(&brief_json)
        .bind(&now)
        .bind(&task.id)
        .execute(&self.pool)
        .await?;

        Ok(brief)
    }

    pub async fn execute_rewrite(&self, task_id: &str) -> Result<ImprovementTask, EngineError> {
        let mut task = self.get_task(task_id).await?;
        if task
            .baseline_markdown
            .as_deref()
            .is_none_or(|md| md.trim().is_empty())
        {
            task = self.backfill_baseline_markdown(&task.id).await?;
        }

        let brief: RewriteBrief = match task.rewrite_brief_json.as_deref() {
            Some(raw) if !raw.trim().is_empty() => serde_json::from_str(raw)?,
            _ => {
                let generated = self.generate_brief(&task.id).await?;
                task = self.get_task(&task.id).await?;
                generated
            }
        };

        let baseline_md = task.baseline_markdown.as_deref().unwrap_or("");
        let product = ProductRepo::new(self.pool.clone())
            .get(&task.product_id)
            .await?;
        let facts = KnowledgeService::new(self.pool.clone(), self.cli_runner.clone())
            .retrieve_for_topic(&task.product_id, &brief.target_keyword)
            .await?;

        let prompt = build_execute_rewrite_prompt(&product, &task, &brief, &facts, baseline_md);
        let resp = self
            .cli_runner
            .run(CliRequest {
                role: StageRole::ArticleDraft,
                prompt,
                allow_web_search: false,
                timeout: Duration::from_secs(REWRITE_STAGE_TIMEOUT_SECS),
            })
            .await?;

        let mut draft = parse_rewrite_draft_output(
            &resp.text,
            &brief.recommended_title,
            &brief.recommended_meta_description,
        )?;

        let initial_slop = lint_slop(&draft.title, &draft.meta_description, &draft.content_markdown);
        if !initial_slop.passed {
            let violations_summary = initial_slop
                .violations
                .iter()
                .map(|v| format!("- [{}] {}", v.location.as_str(), v.message))
                .collect::<Vec<_>>()
                .join("\n");
            let json_envelope_to_edit = serde_json::json!({
                "title": draft.title,
                "meta_description": draft.meta_description,
                "content_markdown": draft.content_markdown,
            })
            .to_string();
            let base_slop_prompt =
                build_slop_edit_prompt(&json_envelope_to_edit, &product.tone_and_style);
            let repair_prompt = format!(
                "{base_slop_prompt}\n\n\
                 ## Detected Violations to Fix\n\
                 {violations_summary}\n\n\
                 Return ONLY valid JSON with keys `title`, `meta_description`, and `content_markdown`."
            );

            let repair_resp = self
                .cli_runner
                .run(CliRequest {
                    role: StageRole::SlopEditor,
                    prompt: repair_prompt,
                    allow_web_search: false,
                    timeout: Duration::from_secs(BRIEF_STAGE_TIMEOUT_SECS),
                })
                .await?;

            draft = parse_rewrite_draft_output(
                &repair_resp.text,
                &draft.title.replace('\u{2014}', "-"),
                &draft.meta_description.replace('\u{2014}', "-"),
            )?;

            let post_repair_slop =
                lint_slop(&draft.title, &draft.meta_description, &draft.content_markdown);
            if !post_repair_slop.passed {
                return Err(EngineError::Validation(format!(
                    "rewritten article still failed no-ai-slop linter after SlopEditor pass: {:?}",
                    post_repair_slop.violations
                )));
            }
        }

        let now = now_utc_iso();
        sqlx::query(
            "UPDATE improvement_tasks
             SET rewritten_title = ?,
                 rewritten_meta = ?,
                 rewritten_markdown = ?,
                 status = ?,
                 updated_at = ?
             WHERE id = ?",
        )
        .bind(&draft.title)
        .bind(&draft.meta_description)
        .bind(&draft.content_markdown)
        .bind(ImprovementTaskStatus::AwaitingReview.as_str())
        .bind(&now)
        .bind(&task.id)
        .execute(&self.pool)
        .await?;

        self.get_task(&task.id).await
    }

    pub async fn approve_and_push_update(
        &self,
        task_id: &str,
        integration_id: Option<&str>,
    ) -> Result<PublishReceipt, EngineError> {
        let task = self.get_task(task_id).await?;
        let rewritten_md = task
            .rewritten_markdown
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| {
                EngineError::Validation(format!(
                    "improvement task '{}' has no rewritten_markdown to push",
                    task.id
                ))
            })?;
        let rewritten_title = task
            .rewritten_title
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| {
                EngineError::Validation(format!(
                    "improvement task '{}' has no rewritten_title to push",
                    task.id
                ))
            })?;
        let rewritten_meta = task
            .rewritten_meta
            .as_deref()
            .map(str::trim)
            .unwrap_or("");

        let slop_report = lint_slop(rewritten_title, rewritten_meta, rewritten_md);
        if !slop_report.passed {
            return Err(EngineError::Validation(format!(
                "cannot approve rewrite with active no-ai-slop violations: {:?}",
                slop_report.violations
            )));
        }

        let product_repo = ProductRepo::new(self.pool.clone());
        let product = product_repo.get(&task.product_id).await?;
        let competitors = product_repo.list_competitors(&task.product_id).await?;

        let mut portfolio_site_urls = Vec::new();
        if !product.website_url.trim().is_empty() {
            portfolio_site_urls.push(product.website_url.clone());
        }
        if let Ok(all_products) = product_repo.list().await {
            for p in all_products {
                if p.id != product.id && !p.website_url.trim().is_empty() {
                    portfolio_site_urls.push(p.website_url);
                }
            }
        }

        let target_keyword = task
            .rewrite_brief_json
            .as_deref()
            .and_then(|raw| serde_json::from_str::<RewriteBrief>(raw).ok())
            .map(|b| b.target_keyword)
            .filter(|k| !k.trim().is_empty())
            .unwrap_or_else(|| task.slug.replace('-', " "));

        // Run Business Knowledge FactAuditor gate when enabled facts exist for this product
        let enabled_facts = KnowledgeService::new(self.pool.clone(), self.cli_runner.clone())
            .retrieve_for_topic(&task.product_id, &target_keyword)
            .await?;
        let fact_audit = if enabled_facts.is_empty() {
            FactAuditReport {
                passed: true,
                violations: Vec::new(),
            }
        } else {
            let audit_prompt = build_rewrite_fact_audit_prompt(
                &product,
                rewritten_title,
                rewritten_meta,
                rewritten_md,
                &enabled_facts,
            );
            let audit_resp = self
                .cli_runner
                .run(CliRequest {
                    role: StageRole::FactAuditor,
                    prompt: audit_prompt,
                    allow_web_search: false,
                    timeout: Duration::from_secs(BRIEF_STAGE_TIMEOUT_SECS),
                })
                .await?;
            parse_fact_audit_json(&audit_resp.text)?
        };
        if !fact_audit.passed || !fact_audit.violations.is_empty() {
            return Err(EngineError::Validation(format!(
                "cannot approve rewrite with Business Knowledge fact-audit violations: {:?}",
                fact_audit.violations
            )));
        }
        let fact_audit_json = serde_json::to_string(&fact_audit)?;

        let mut publisher_service = PublisherService::new(self.pool.clone(), self.vault.clone());
        if self.http_client_overridden {
            publisher_service = publisher_service.with_http_client(self.http_client.clone());
        }
        let integration = match integration_id.map(str::trim).filter(|s| !s.is_empty()) {
            Some(id) => {
                let found = publisher_service.get_integration(id).await?;
                if found.product_id != task.product_id {
                    return Err(EngineError::Validation(format!(
                        "integration '{}' belongs to product '{}', cannot push update for product '{}'",
                        found.id, found.product_id, task.product_id
                    )));
                }
                found
            }
            None => publisher_service
                .get_default_integration(&task.product_id)
                .await?
                .ok_or_else(|| {
                    EngineError::NotFound(format!(
                        "no default integration configured for product {}",
                        task.product_id
                    ))
                })?,
        };

        let now = now_utc_iso();
        let slop_json = serde_json::to_string(&slop_report)?;

        if let Some(ref article_id) = task.article_id {
            let existing_row = sqlx::query("SELECT * FROM articles WHERE id = ?")
                .bind(article_id)
                .fetch_optional(&self.pool)
                .await?
                .ok_or_else(|| {
                    EngineError::NotFound(format!("linked article not found: {article_id}"))
                })?;
            let existing_article = row_to_article(&existing_row)?;

            let preserved_yt = EXISTING_YT_EMBED_RE
                .captures(&existing_article.content_html)
                .and_then(|c| c.get(1))
                .map(|m| m.as_str().to_string());
            let compiled_html = compile_article_html(rewritten_md, preserved_yt.as_deref());

            let target_len = match existing_article.scheduled_keyword_id.as_deref() {
                Some(sid) => sqlx::query_scalar::<_, String>(
                    "SELECT target_length FROM scheduled_keywords WHERE id = ?",
                )
                .bind(sid)
                .fetch_optional(&self.pool)
                .await?
                .and_then(|s| TargetLength::from_str(&s).ok())
                .unwrap_or(TargetLength::Auto),
                None => TargetLength::Auto,
            };

            let site_domains: Vec<&str> = portfolio_site_urls.iter().map(String::as_str).collect();
            let comp_domains: Vec<&str> = competitors.iter().map(|c| c.domain.as_str()).collect();
            let has_cover = existing_article
                .image_url
                .as_deref()
                .is_some_and(|s| !s.trim().is_empty())
                || existing_article
                    .image_local_path
                    .as_deref()
                    .is_some_and(|s| !s.trim().is_empty());
            let kw_for_score = if existing_article.keyword.trim().is_empty() {
                target_keyword.as_str()
            } else {
                existing_article.keyword.as_str()
            };
            let seo_report = score_article(&ScoreInput {
                keyword: kw_for_score,
                title: rewritten_title,
                slug: &existing_article.slug,
                meta_description: rewritten_meta,
                body_markdown: rewritten_md,
                cover_image_alt: has_cover.then_some(existing_article.image_alt.as_str()),
                has_cover_image: has_cover,
                site_domains: &site_domains,
                competitor_domains: &comp_domains,
                target_internal_links: usize::try_from(product.internal_links_count.max(0))
                    .unwrap_or(3),
                target_word_count_floor: ScoreInput::word_floor_for(target_len),
            });

            let seo_json = serde_json::to_string(&seo_report)?;
            let word_count = i64::try_from(seo_report.word_count).unwrap_or(0);

            let staged_article = Article {
                title: rewritten_title.to_string(),
                meta_description: rewritten_meta.to_string(),
                content_markdown: rewritten_md.to_string(),
                content_html: compiled_html.clone(),
                seo_score: i64::from(seo_report.score),
                seo_breakdown_json: seo_json.clone(),
                fact_audit_json: fact_audit_json.clone(),
                slop_lint_json: slop_json.clone(),
                word_count,
                updated_at: now.clone(),
                ..existing_article.clone()
            };

            // Dispatch remote update FIRST so an HTTP 5xx/4xx failure leaves local `articles`,
            // `article_revisions`, and `improvement_tasks` completely untouched on retry.
            let receipt = publisher_service
                .publish_with_integration(&staged_article, &integration, PublishMode::Update)
                .await?;

            let done_now = now_utc_iso();
            let mut tx = self.pool.begin().await?;

            sqlx::query(
                "UPDATE articles
                 SET title = ?,
                     meta_description = ?,
                     content_markdown = ?,
                     content_html = ?,
                     seo_score = ?,
                     seo_breakdown_json = ?,
                     fact_audit_json = ?,
                     slop_lint_json = ?,
                     word_count = ?,
                     status = ?,
                     published_at = COALESCE(published_at, ?),
                     publish_error = NULL,
                     updated_at = ?
                 WHERE id = ?",
            )
            .bind(rewritten_title)
            .bind(rewritten_meta)
            .bind(rewritten_md)
            .bind(&compiled_html)
            .bind(i64::from(seo_report.score))
            .bind(&seo_json)
            .bind(&fact_audit_json)
            .bind(&slop_json)
            .bind(word_count)
            .bind(ArticleStatus::Published.as_str())
            .bind(&receipt.delivered_at)
            .bind(&done_now)
            .bind(&existing_article.id)
            .execute(&mut *tx)
            .await?;

            let next_rev: i64 = sqlx::query_scalar(
                "SELECT COALESCE(MAX(revision_number), 0) + 1 FROM article_revisions WHERE article_id = ?",
            )
            .bind(&existing_article.id)
            .fetch_one(&mut *tx)
            .await?;

            sqlx::query(
                "INSERT INTO article_revisions (
                    id, article_id, product_id, revision_number, reason,
                    title, meta_description, content_markdown, seo_score,
                    fact_audit_json, slop_lint_json, created_at
                ) VALUES (?, ?, ?, ?, 'gsc_improvement_rewrite', ?, ?, ?, ?, ?, ?, ?)",
            )
            .bind(new_uuid_v7())
            .bind(&existing_article.id)
            .bind(&existing_article.product_id)
            .bind(next_rev)
            .bind(rewritten_title)
            .bind(rewritten_meta)
            .bind(rewritten_md)
            .bind(i64::from(seo_report.score))
            .bind(&fact_audit_json)
            .bind(&slop_json)
            .bind(&done_now)
            .execute(&mut *tx)
            .await?;

            sqlx::query(
                "UPDATE improvement_tasks
                 SET status = ?, updated_at = ?
                 WHERE id = ?",
            )
            .bind(ImprovementTaskStatus::ApprovedPushed.as_str())
            .bind(&done_now)
            .bind(&task.id)
            .execute(&mut *tx)
            .await?;

            tx.commit().await?;
            Ok(receipt)
        } else {
            let baseline_image_url: Option<String> = sqlx::query_scalar::<_, Option<String>>(
                "SELECT baseline_image_url FROM improvement_tasks WHERE id = ?",
            )
            .bind(&task.id)
            .fetch_optional(&self.pool)
            .await?
            .flatten()
            .filter(|u: &String| !u.trim().is_empty());

            let compiled_html = compile_article_html(rewritten_md, None);
            let transient_article = Article {
                id: task.id.clone(),
                product_id: task.product_id.clone(),
                scheduled_keyword_id: None,
                keyword: target_keyword,
                title: rewritten_title.to_string(),
                slug: task.slug.clone(),
                meta_description: rewritten_meta.to_string(),
                content_markdown: rewritten_md.to_string(),
                content_html: compiled_html,
                image_url: baseline_image_url,
                image_local_path: None,
                image_alt: format!("{rewritten_title} cover image"),
                tags_json: "[]".to_string(),
                seo_score: 0,
                seo_breakdown_json: "{}".to_string(),
                fact_audit_json,
                slop_lint_json: slop_json,
                word_count: count_markdown_words(rewritten_md),
                status: ArticleStatus::Published,
                published_at: Some(now.clone()),
                publish_error: None,
                force_published: false,
                force_published_at: None,
                content_collection: Default::default(),
                target_path_prefix: None,
                created_at: task.created_at.clone(),
                updated_at: now.clone(),
            };

            let receipt = publisher_service
                .publish_with_integration(&transient_article, &integration, PublishMode::Update)
                .await?;

            let done_now = now_utc_iso();
            sqlx::query(
                "UPDATE improvement_tasks
                 SET status = ?, updated_at = ?
                 WHERE id = ?",
            )
            .bind(ImprovementTaskStatus::ApprovedPushed.as_str())
            .bind(&done_now)
            .bind(&task.id)
            .execute(&self.pool)
            .await?;

            Ok(receipt)
        }
    }
}

fn build_rewrite_fact_audit_prompt(
    product: &Product,
    title: &str,
    meta_description: &str,
    body_markdown: &str,
    facts: &[KnowledgeFact],
) -> String {
    format!(
        "You are executing Stage 4 (`fact_auditor`) for `{product_name}`.\n\
         Audit the rewritten article below against the enabled Business Knowledge facts.\n\
         Flag ANY claim about `{product_name}` that contradicts an enabled fact OR fabricates unverified product pricing, credit rates, limits, SLAs, certifications, or capabilities.\n\n\
         ## Enabled Business Knowledge Facts\n\
         {facts_block}\n\n\
         ## Rewritten Article Under Audit\n\
         Title: {title}\n\
         Meta Description: {meta_description}\n\
         Body:\n\
         {body_markdown}\n\n\
         Return ONLY a JSON object with this exact shape:\n\
         {{\n\
           \"passed\": true,\n\
           \"violations\": [\n\
             {{\n\
               \"quote\": \"exact offending quote from draft\",\n\
               \"violated_fact_id\": \"optional fact id or null\",\n\
               \"explanation\": \"why this contradicts or fabricates beyond enabled facts\",\n\
               \"fix\": \"exact factual replacement\"\n\
             }}\n\
           ]\n\
         }}",
        product_name = product.name,
        facts_block = format_facts_block(facts),
    )
}

fn format_facts_block(facts: &[KnowledgeFact]) -> String {
    if facts.is_empty() {
        return "No verified Business Knowledge facts registered yet.".to_string();
    }
    facts
        .iter()
        .map(|f| format!("- [{}] {}", f.category.as_str(), f.claim_text))
        .collect::<Vec<_>>()
        .join("\n")
}

fn build_rewrite_brief_prompt(
    product: &Product,
    task: &ImprovementTask,
    metric: Option<&GscPageMetric>,
    top_queries: &[GscQueryMetric],
    facts: &[KnowledgeFact],
    baseline_md: &str,
) -> String {
    let metrics_summary = match metric {
        Some(m) => format!(
            "28d Clicks: {}, Impressions: {}, CTR: {:.2}%, Avg Position: {:.1}",
            m.clicks,
            m.impressions,
            m.ctr * 100.0,
            m.avg_position
        ),
        None => format!("Opportunity Type: {}", task.opportunity_type.as_str()),
    };

    let queries_block = if top_queries.is_empty() {
        format!("- {} (inferred from slug)", task.slug.replace('-', " "))
    } else {
        top_queries
            .iter()
            .take(12)
            .map(|q| {
                format!(
                    "- \"{}\" (impressions: {}, clicks: {}, pos: {:.1})",
                    q.query, q.impressions, q.clicks, q.avg_position
                )
            })
            .collect::<Vec<_>>()
            .join("\n")
    };

    format!(
        "You are building a structured SEO `RewriteBrief` for {} ({}).\n\n\
         ## Target Page & GSC Signal\n\
         - URL: {}\n\
         - Slug: {}\n\
         - Opportunity Type: {}\n\
         - Projected Click Gain: +{} clicks/28d\n\
         - GSC Performance: {}\n\n\
         ## Top GSC Search Queries\n\
         {}\n\n\
         ## Verified Business Knowledge Facts (Ground every claim strictly in these facts)\n\
         {}\n\n\
         ## Current Baseline Markdown\n\
         <baseline_markdown>\n\
         {}\n\
         </baseline_markdown>\n\n\
         Return ONLY valid JSON matching this schema:\n\
         {{\n\
           \"target_keyword\": \"primary GSC query\",\n\
           \"secondary_queries\": [\"related query 1\", \"related query 2\"],\n\
           \"diagnosis\": \"concrete ranking/CTR gap diagnosis\",\n\
           \"recommended_title\": \"30-65 char SEO title containing target_keyword, zero em-dashes\",\n\
           \"recommended_meta_description\": \"120-160 char meta description, zero em-dashes\",\n\
           \"sections_to_add_or_expand\": [\"specific H2/table/section additions\"],\n\
           \"sections_to_tighten_or_remove\": [\"outdated or thin sections to cut\"],\n\
           \"fact_grounding_notes\": [\"verified facts to weave in verbatim\"],\n\
           \"cta_and_internal_link_plan\": \"internal links and CTA placement\"\n\
         }}",
        product.name,
        product.website_url,
        task.page_url,
        task.slug,
        task.opportunity_type.as_str(),
        task.projected_clicks,
        metrics_summary,
        queries_block,
        format_facts_block(facts),
        baseline_md
    )
}

fn build_execute_rewrite_prompt(
    product: &Product,
    task: &ImprovementTask,
    brief: &RewriteBrief,
    facts: &[KnowledgeFact],
    baseline_md: &str,
) -> String {
    let brief_json = serde_json::to_string_pretty(brief).unwrap_or_default();
    format!(
        "You are rewriting an existing blog post for {} ({}) to capture `{}` opportunity.\n\n\
         ## Hard Rules\n\
         1. Keep slug `{}` unchanged.\n\
         2. Never contradict the Verified Business Knowledge Facts below.\n\
         3. Start body headings at `##` (H2), include concrete GFM tables where helpful, and preserve valid existing HTTPS links/images.\n\
         4. Obey `no-ai-slop` rules: zero banned filler words (`delve`, `leverage`, `utilize`, `robust`, `streamline`, etc.), zero emojis in headings, 0 em-dashes in `title` and `meta_description`, and at most 2 em-dashes in `content_markdown`.\n\
         5. Tone & style: {}. {}\n\n\
         ## Approved Rewrite Brief\n\
         {}\n\n\
         ## Verified Business Knowledge Facts\n\
         {}\n\n\
         ## Baseline Markdown\n\
         <baseline_markdown>\n\
         {}\n\
         </baseline_markdown>\n\n\
         Return ONLY valid JSON with keys:\n\
         {{\n\
           \"title\": \"final SEO title\",\n\
           \"meta_description\": \"final 120-160 char meta description\",\n\
           \"content_markdown\": \"## First H2\\n\\nFull rewritten GFM Markdown body...\"\n\
         }}",
        product.name,
        product.website_url,
        task.opportunity_type.as_str(),
        task.slug,
        product.tone_and_style,
        product.global_article_instructions,
        brief_json,
        format_facts_block(facts),
        baseline_md
    )
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use async_trait::async_trait;
    use serde_json::{Value, json};
    use tokio::sync::mpsc;
    use wiremock::matchers::{header, method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    use super::*;
    use crate::OutWriterEngine;
    use crate::db::init_pool;
    use crate::models::{
        Article, ArticleStatus, FactCategory, GscPageMetric, Integration, IntegrationKind, Product,
        new_uuid_v7, now_utc_iso,
    };
    use crate::providers::cli::{
        CliKind, CliRequest, CliResponse, CliRunner, CliStreamEvent, StageRole,
    };
    use crate::publishers::PublishMode;

    fn page_metric(url: &str, clicks: i64, impressions: i64, avg_position: f64) -> GscPageMetric {
        let ctr = if impressions > 0 {
            clicks as f64 / impressions as f64
        } else {
            0.0
        };
        GscPageMetric {
            product_id: "prod-1".to_string(),
            page_url: url.to_string(),
            clicks,
            impressions,
            ctr,
            avg_position,
            top_queries_json: "[]".to_string(),
            synced_at: "2026-12-28T12:00:00Z".to_string(),
        }
    }

    #[test]
    fn improvement_discovery_filters_non_blog_routes_and_ranks_striking_distance_pages() {
        let prefixes = vec!["/blog/".to_string()];
        let metrics = vec![
            page_metric("https://acmeapi.example/pricing", 12, 4000, 9.2),
            page_metric("https://acmeapi.example/blog/sales-ops-tools", 2, 3000, 11.4),
        ];
        let cands = detect_improvement_candidates(&metrics, &prefixes);
        assert_eq!(cands.len(), 1);
        assert_eq!(cands[0].slug, "sales-ops-tools");
        assert_eq!(cands[0].opportunity_type, OpportunityType::StrikingDistance);
    }

    #[test]
    fn improvement_discovery_classifies_low_ctr_striking_distance_and_content_decay_and_skips_healthy_winners()
    {
        let prefixes = vec!["/blog/".to_string(), "/guides".to_string()];
        let metrics = vec![
            // Healthy #1 winner (high CTR) -> ignored
            page_metric(
                "https://acmeapi.example/blog/company-enrichment-api",
                420,
                2000,
                1.8,
            ),
            // Blog index root, tag archive & pagination -> ignored
            page_metric("https://acmeapi.example/blog/", 5, 1200, 8.0),
            page_metric("https://acmeapi.example/blog/page/2", 1, 500, 9.0),
            page_metric("https://acmeapi.example/blog/tag/revops", 1, 500, 9.0),
            // LowCtr: pos <= 10.0, CTR < 1.5%, impressions >= 200
            page_metric("https://acmeapi.example/blog/waterfall-enrichment", 8, 2000, 5.2),
            // StrikingDistance on secondary `/guides` prefix: pos 4.5..=25.0, impr >= 100
            page_metric("https://acmeapi.example/guides/webhook-retries/", 25, 1200, 8.4),
            // ContentDecay: pos > 25.0 with >= 100 impressions
            page_metric("https://acmeapi.example/blog/legacy-crm-sync", 1, 400, 31.5),
        ];

        let cands = detect_improvement_candidates(&metrics, &prefixes);
        assert_eq!(cands.len(), 3);

        let by_slug = |s: &str| cands.iter().find(|c| c.slug == s).unwrap();
        assert_eq!(
            by_slug("waterfall-enrichment").opportunity_type,
            OpportunityType::LowCtr
        );
        assert_eq!(
            by_slug("webhook-retries").opportunity_type,
            OpportunityType::StrikingDistance
        );
        assert_eq!(
            by_slug("legacy-crm-sync").opportunity_type,
            OpportunityType::ContentDecay
        );
        assert!(cands[0].projected_clicks >= cands[1].projected_clicks);
        assert!(cands[1].projected_clicks >= cands[2].projected_clicks);
    }

    struct MockImprovementCli {
        draft_calls: AtomicUsize,
        slop_calls: AtomicUsize,
    }

    #[async_trait]
    impl CliRunner for MockImprovementCli {
        async fn run(&self, req: CliRequest) -> Result<CliResponse, EngineError> {
            match req.role {
                StageRole::ArticleDraft => {
                    let call_idx = self.draft_calls.fetch_add(1, Ordering::SeqCst);
                    if call_idx.is_multiple_of(2) {
                        assert!(
                            req.prompt.contains("99.95% uptime SLA"),
                            "brief prompt must embed enabled Business Knowledge facts"
                        );
                        Ok(CliResponse {
                            provider: CliKind::Claude,
                            text: json!({
                                "target_keyword": "sales ops tools",
                                "secondary_queries": ["revops enrichment", "b2b sales ops stack"],
                                "diagnosis": "Ranking at position 11.4 with 3,000 impressions; lacks pricing comparison table and webhook latency numbers.",
                                "recommended_title": "Sales Ops Tools: 7 Data & Enrichment Platforms Compared",
                                "recommended_meta_description": "Compare 7 B2B sales ops tools across contact hit rates, credit pricing, and webhook latency for modern RevOps teams.",
                                "sections_to_add_or_expand": ["Add GFM comparison table with credit costs"],
                                "sections_to_tighten_or_remove": ["Trim generic intro paragraph"],
                                "fact_grounding_notes": ["Cite AcmeAPI 99.95% uptime SLA"],
                                "cta_and_internal_link_plan": "Link to /docs/webhooks in the integration section."
                            })
                            .to_string(),
                            duration_ms: 40,
                        })
                    } else {
                        Ok(CliResponse {
                            provider: CliKind::Claude,
                            text: json!({
                                "title": "Sales Ops Tools: 7 Data & Enrichment Platforms Compared",
                                "meta_description": "Compare 7 B2B sales ops tools across contact hit rates, credit pricing, and webhook latency for modern RevOps teams.",
                                "content_markdown": "## How Sales Ops Tools Handle Enrichment\n\nTeams often leverage AcmeAPI with its 99.95% uptime SLA to enrich leads in real time.\n\n| Platform | Uptime SLA |\n|---|---|\n| AcmeAPI | 99.95% |"
                            })
                            .to_string(),
                            duration_ms: 55,
                        })
                    }
                }
                StageRole::SlopEditor => {
                    self.slop_calls.fetch_add(1, Ordering::SeqCst);
                    Ok(CliResponse {
                        provider: CliKind::Claude,
                        text: json!({
                            "title": "Sales Ops Tools: 7 Data & Enrichment Platforms Compared",
                            "meta_description": "Compare 7 B2B sales ops tools across contact hit rates, credit pricing, and webhook latency for modern RevOps teams.",
                            "content_markdown": "## How Sales Ops Tools Handle Enrichment\n\nTeams connect AcmeAPI with its 99.95% uptime SLA to enrich leads in real time.\n\n| Platform | Uptime SLA |\n|---|---|\n| AcmeAPI | 99.95% |"
                        })
                        .to_string(),
                        duration_ms: 30,
                    })
                }
                StageRole::FactAuditor => Ok(CliResponse {
                    provider: CliKind::Codex,
                    text: r#"{"passed":true,"violations":[]}"#.to_string(),
                    duration_ms: 12,
                }),
                other => Err(EngineError::External(format!("unexpected role: {other}"))),
            }
        }

        async fn stream(
            &self,
            req: CliRequest,
            _tx: mpsc::Sender<CliStreamEvent>,
        ) -> Result<CliResponse, EngineError> {
            self.run(req).await
        }
    }

    #[tokio::test]
    async fn pre_existing_post_and_local_article_improvements_backfill_rewrite_and_push_update_article()
    {
        let dir = tempfile::tempdir().unwrap();
        let pool = init_pool(&dir.path().join("improvements.db")).await.unwrap();
        let vault = Vault::new_file(dir.path().join("secrets.vault"), b"imp-master-key");
        let mock_cli = Arc::new(MockImprovementCli {
            draft_calls: AtomicUsize::new(0),
            slop_calls: AtomicUsize::new(0),
        });

        let server = MockServer::start().await;

        let live_html = r#"<!doctype html>
        <html>
          <head>
            <title>Old Sales Ops Post</title>
            <meta property="og:image" content="https://assets.acmeapi.example/blog/sales-ops-og.webp">
          </head>
          <body>
            <nav><a href="/">Home</a><a href="/pricing">Pricing</a></nav>
            <article>
              <h2>Legacy Sales Ops Overview</h2>
              <p>Outdated 2024 overview of B2B sales ops tools.</p>
            </article>
            <footer>Copyright 2024</footer>
          </body>
        </html>"#;

        Mock::given(method("GET"))
            .and(path("/blog/sales-ops-tools"))
            .respond_with(
                ResponseTemplate::new(200)
                    .insert_header("content-type", "text/html; charset=utf-8")
                    .set_body_string(live_html),
            )
            .mount(&server)
            .await;

        Mock::given(method("POST"))
            .and(path("/api/outrank"))
            .and(header("authorization", "Bearer outr_live_secret"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({"updated": true})))
            .expect(2)
            .mount(&server)
            .await;

        let engine = OutWriterEngine::new(pool.clone(), vault).with_cli_runner(mock_cli.clone());

        let mut product = Product::new_default("AcmeAPI", &server.uri());
        product.blog_path_prefixes_json = r#"["/blog/"]"#.to_string();
        engine.products().create(&product).await.unwrap();

        engine
            .knowledge()
            .upsert_manual_fact(
                &product.id,
                None,
                FactCategory::CredentialsProof,
                "AcmeAPI guarantees a 99.95% uptime SLA on all enrichment endpoints.",
                true,
            )
            .await
            .unwrap();

        let integration = Integration {
            id: new_uuid_v7(),
            product_id: product.id.clone(),
            name: "AcmeAPI Website Webhook".to_string(),
            kind: IntegrationKind::OutrankWebhook,
            config_json: json!({
                "endpoint_url": format!("{}/api/outrank", server.uri())
            })
            .to_string(),
            secret_ref: Some("acmeapi_webhook_tok".to_string()),
            handles_updates: true,
            is_default: true,
            created_at: now_utc_iso(),
            updated_at: now_utc_iso(),
        };
        engine
            .publishers()
            .upsert_integration(&integration, Some("outr_live_secret"))
            .await
            .unwrap();

        // Insert 1 local `articles` row (`local-enrichment-guide`) to test linked article updates too
        let local_article = Article {
            id: new_uuid_v7(),
            product_id: product.id.clone(),
            scheduled_keyword_id: None,
            keyword: "contact enrichment guide".to_string(),
            title: "Original Local Enrichment Guide".to_string(),
            slug: "local-enrichment-guide".to_string(),
            meta_description: "Original local meta description.".to_string(),
            content_markdown: "## Original Local Section\n\nInitial local draft content.".to_string(),
            content_html: "<h2>Original Local Section</h2><p>Initial local draft content.</p>"
                .to_string(),
            image_url: Some("https://assets.acmeapi.example/blog/local-cover.webp".to_string()),
            image_local_path: None,
            image_alt: "Local enrichment guide cover diagram".to_string(),
            tags_json: r#"["enrichment","api"]"#.to_string(),
            seo_score: 76,
            seo_breakdown_json: "{}".to_string(),
            fact_audit_json: r#"{"passed":true,"violations":[]}"#.to_string(),
            slop_lint_json: r#"{"passed":true,"violations":[]}"#.to_string(),
            word_count: 140,
            status: ArticleStatus::Published,
            published_at: Some("2026-11-01T08:00:00Z".to_string()),
            publish_error: None,
            force_published: false,
            force_published_at: None,
            content_collection: Default::default(),
            target_path_prefix: None,
            created_at: "2026-11-01T07:55:00Z".to_string(),
            updated_at: "2026-11-01T08:00:00Z".to_string(),
        };
        sqlx::query(
            "INSERT INTO articles (
                id, product_id, scheduled_keyword_id, keyword, title, slug, meta_description,
                content_markdown, content_html, image_url, image_local_path, image_alt,
                tags_json, seo_score, seo_breakdown_json, fact_audit_json, slop_lint_json,
                word_count, status, published_at, publish_error, created_at, updated_at
            ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(&local_article.id)
        .bind(&local_article.product_id)
        .bind(&local_article.scheduled_keyword_id)
        .bind(&local_article.keyword)
        .bind(&local_article.title)
        .bind(&local_article.slug)
        .bind(&local_article.meta_description)
        .bind(&local_article.content_markdown)
        .bind(&local_article.content_html)
        .bind(&local_article.image_url)
        .bind(&local_article.image_local_path)
        .bind(&local_article.image_alt)
        .bind(&local_article.tags_json)
        .bind(local_article.seo_score)
        .bind(&local_article.seo_breakdown_json)
        .bind(&local_article.fact_audit_json)
        .bind(&local_article.slop_lint_json)
        .bind(local_article.word_count)
        .bind(local_article.status.as_str())
        .bind(&local_article.published_at)
        .bind(&local_article.publish_error)
        .bind(&local_article.created_at)
        .bind(&local_article.updated_at)
        .execute(&pool)
        .await
        .unwrap();

        // Seed GSC page metrics: 1 non-blog route + 1 pre-existing blog post + 1 local blog post
        let pre_existing_url = format!("{}/blog/sales-ops-tools", server.uri());
        let local_blog_url = format!("{}/blog/local-enrichment-guide", server.uri());
        let pricing_url = format!("{}/pricing", server.uri());
        let top_queries = json!([
            {"query": "sales ops tools", "clicks": 2, "impressions": 3000, "ctr": 0.00066, "avg_position": 11.4}
        ])
        .to_string();

        for (url, clicks, impr, pos, tq) in [
            (&pricing_url, 15_i64, 4000_i64, 8.1_f64, "[]"),
            (&pre_existing_url, 2_i64, 3000_i64, 11.4_f64, top_queries.as_str()),
            (&local_blog_url, 4_i64, 1000_i64, 7.2_f64, "[]"),
        ] {
            sqlx::query(
                "INSERT INTO gsc_page_metrics (product_id, page_url, clicks, impressions, ctr, avg_position, top_queries_json, synced_at)
                 VALUES (?, ?, ?, ?, ?, ?, ?, ?)",
            )
            .bind(&product.id)
            .bind(url)
            .bind(clicks)
            .bind(impr)
            .bind(clicks as f64 / impr as f64)
            .bind(pos)
            .bind(tq)
            .bind(now_utc_iso())
            .execute(&pool)
            .await
            .unwrap();
        }

        // 1. Discover candidates -> 2 blog candidates (`/pricing` excluded)
        let tasks = engine
            .improvements()
            .discover_candidates(&product.id)
            .await
            .unwrap();
        assert_eq!(tasks.len(), 2);

        let pre_task = tasks.iter().find(|t| t.slug == "sales-ops-tools").unwrap();
        assert_eq!(pre_task.article_id, None);
        assert_eq!(pre_task.opportunity_type, OpportunityType::StrikingDistance);

        let linked_task = tasks
            .iter()
            .find(|t| t.slug == "local-enrichment-guide")
            .unwrap();
        assert_eq!(linked_task.article_id.as_deref(), Some(local_article.id.as_str()));
        assert_eq!(linked_task.opportunity_type, OpportunityType::LowCtr);

        // 2. Schedule & backfill pre-existing post from live HTML (<article> extracted, <nav>/<footer> stripped)
        let scheduled = engine
            .improvements()
            .schedule_task(&pre_task.id, Some("2026-12-30"))
            .await
            .unwrap();
        assert_eq!(scheduled.status, ImprovementStatus::Scheduled);

        let backfilled = engine
            .improvements()
            .backfill_baseline_markdown(&pre_task.id)
            .await
            .unwrap();
        let base_md = backfilled.baseline_markdown.as_deref().unwrap();
        assert!(base_md.contains("## Legacy Sales Ops Overview"));
        assert!(base_md.contains("Outdated 2024 overview"));
        assert!(!base_md.contains("Copyright 2024"));

        // 3. Edit baseline_markdown before brief generation (Builder Call #2)
        let edited_md = format!("{base_md}\n\nNote: keep B2B RevOps focus.");
        let after_edit = engine
            .improvements()
            .update_baseline_markdown(&pre_task.id, &edited_md)
            .await
            .unwrap();
        assert!(
            after_edit
                .baseline_markdown
                .as_deref()
                .unwrap()
                .contains("keep B2B RevOps focus")
        );

        // 4. Generate structured RewriteBrief
        let brief = engine
            .improvements()
            .generate_brief(&pre_task.id)
            .await
            .unwrap();
        assert_eq!(brief.target_keyword, "sales ops tools");
        assert!(brief.recommended_title.contains("Sales Ops Tools"));

        // 5. Execute rewrite (verifies SlopEditor repair pass runs when banned word "leverage" appears)
        let rewritten = engine
            .improvements()
            .execute_rewrite(&pre_task.id)
            .await
            .unwrap();
        assert_eq!(rewritten.status, ImprovementStatus::AwaitingReview);
        assert_eq!(mock_cli.slop_calls.load(Ordering::SeqCst), 1);
        assert!(
            !rewritten
                .rewritten_markdown
                .as_deref()
                .unwrap()
                .to_lowercase()
                .contains("leverage")
        );

        // Re-running discover_candidates MUST NOT clobber a task in AwaitingReview!
        let rediscovered = engine
            .improvements()
            .discover_candidates(&product.id)
            .await
            .unwrap();
        let still_review = rediscovered
            .iter()
            .find(|t| t.id == pre_task.id)
            .unwrap();
        assert_eq!(still_review.status, ImprovementStatus::AwaitingReview);
        assert!(still_review.rewritten_markdown.is_some());

        // 6. Approve and push pre-existing post update -> sends verbatim `update_article` payload keyed by `slug`
        let receipt = engine
            .improvements()
            .approve_and_push_update(&pre_task.id, None)
            .await
            .unwrap();
        assert_eq!(receipt.mode, PublishMode::Update);
        assert_eq!(receipt.status_code, Some(200));

        let final_task = engine.improvements().get_task(&pre_task.id).await.unwrap();
        assert_eq!(final_task.status, ImprovementStatus::ApprovedPushed);

        // 7. Also run linked local article (`article_id == Some`) rewrite & push -> updates `articles` + inserts revision + preserves cover `image_url`!
        let linked_backfilled = engine
            .improvements()
            .backfill_baseline_markdown(&linked_task.id)
            .await
            .unwrap();
        assert!(
            linked_backfilled
                .baseline_markdown
                .as_deref()
                .unwrap()
                .contains("Original Local Section")
        );
        engine
            .improvements()
            .execute_rewrite(&linked_task.id)
            .await
            .unwrap();
        engine
            .improvements()
            .approve_and_push_update(&linked_task.id, Some(&integration.id))
            .await
            .unwrap();

        let updated_local_row = sqlx::query("SELECT * FROM articles WHERE id = ?")
            .bind(&local_article.id)
            .fetch_one(&pool)
            .await
            .unwrap();
        let updated_local = row_to_article(&updated_local_row).unwrap();
        assert_eq!(
            updated_local.title,
            "Sales Ops Tools: 7 Data & Enrichment Platforms Compared"
        );
        assert!(updated_local.content_html.contains("<table>"));
        let rev_count: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM article_revisions WHERE article_id = ?",
        )
        .bind(&local_article.id)
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(rev_count, 1);

        // Verify both webhook deliveries used verbatim `update_article` envelope
        let received = server.received_requests().await.unwrap();
        let webhook_reqs: Vec<_> = received
            .iter()
            .filter(|r| r.url.path() == "/api/outrank")
            .collect();
        assert_eq!(webhook_reqs.len(), 2);

        let payload_pre: Value = serde_json::from_slice(&webhook_reqs[0].body).unwrap();
        assert_eq!(payload_pre["event_type"], "update_article");
        assert_eq!(payload_pre["data"]["article"]["slug"], "sales-ops-tools");
        assert_eq!(
            payload_pre["data"]["article"]["image_url"],
            "https://assets.acmeapi.example/blog/sales-ops-og.webp",
            "pre-existing post og:image must be preserved in update_article payload"
        );
        assert!(
            payload_pre["data"]["article"]["content_html"]
                .as_str()
                .unwrap()
                .contains("<table>")
        );

        let payload_linked: Value = serde_json::from_slice(&webhook_reqs[1].body).unwrap();
        assert_eq!(payload_linked["event_type"], "update_article");
        assert_eq!(
            payload_linked["data"]["article"]["slug"],
            "local-enrichment-guide"
        );
        assert_eq!(
            payload_linked["data"]["article"]["image_url"],
            "https://assets.acmeapi.example/blog/local-cover.webp"
        );
    }

    #[tokio::test]
    async fn discover_candidates_prunes_stale_untouched_candidates_and_preserves_edited_or_reviewed_tasks()
    {
        let dir = tempfile::tempdir().unwrap();
        let pool = init_pool(&dir.path().join("prune.db")).await.unwrap();
        let vault = Vault::new_file(dir.path().join("secrets.vault"), b"prune-key");
        let engine = OutWriterEngine::new(pool.clone(), vault);

        let mut product = Product::new_default("AcmeAPI", "https://acmeapi.example");
        product.blog_path_prefixes_json = r#"["/blog/", "/guides/"]"#.to_string();
        engine.products().create(&product).await.unwrap();

        let seed_metric = |url: &str, clicks: i64, impr: i64, pos: f64| {
            let pool = pool.clone();
            let pid = product.id.clone();
            let u = url.to_string();
            async move {
                sqlx::query(
                    "INSERT INTO gsc_page_metrics (
                        product_id, page_url, clicks, impressions, ctr,
                        avg_position, top_queries_json, synced_at
                    ) VALUES (?, ?, ?, ?, ?, ?, '[]', ?)
                    ON CONFLICT(product_id, page_url) DO UPDATE SET
                        clicks = excluded.clicks,
                        impressions = excluded.impressions,
                        ctr = excluded.ctr,
                        avg_position = excluded.avg_position,
                        synced_at = excluded.synced_at",
                )
                .bind(&pid)
                .bind(&u)
                .bind(clicks)
                .bind(impr)
                .bind(clicks as f64 / impr as f64)
                .bind(pos)
                .bind(now_utc_iso())
                .execute(&pool)
                .await
                .unwrap();
            }
        };

        // Initial GSC snapshot: 6 striking-distance candidates across `/blog/` and `/guides/`
        for url in [
            "https://acmeapi.example/blog/climbed-to-top",
            "https://acmeapi.example/guides/dropped-prefix",
            "https://acmeapi.example/blog/edited-baseline",
            "https://acmeapi.example/blog/in-review",
            "https://acmeapi.example/blog/already-pushed",
            "https://acmeapi.example/blog/still-striking",
        ] {
            seed_metric(url, 8, 1500, 12.0).await;
        }

        let initial = engine
            .improvements()
            .discover_candidates(&product.id)
            .await
            .unwrap();
        assert_eq!(initial.len(), 6);

        let by_slug = |items: &[ImprovementTask], s: &str| {
            items.iter().find(|t| t.slug == s).unwrap().clone()
        };

        // 1) User edits baseline_markdown on `edited-baseline` (status remains `candidate`, but touched)
        engine
            .improvements()
            .update_baseline_markdown(
                &by_slug(&initial, "edited-baseline").id,
                "## Edited Baseline\n\nUser-curated notes.",
            )
            .await
            .unwrap();

        // 2) `in-review` advances to `awaiting_review`
        sqlx::query(
            "UPDATE improvement_tasks
             SET status = 'awaiting_review',
                 rewritten_title = 'Reviewed Title',
                 rewritten_markdown = '## Reviewed',
                 updated_at = ?
             WHERE id = ?",
        )
        .bind(now_utc_iso())
        .bind(&by_slug(&initial, "in-review").id)
        .execute(&pool)
        .await
        .unwrap();

        // 3) `already-pushed` advances to `approved_pushed`
        sqlx::query(
            "UPDATE improvement_tasks
             SET status = 'approved_pushed',
                 rewritten_title = 'Pushed Title',
                 rewritten_markdown = '## Pushed',
                 updated_at = ?
             WHERE id = ?",
        )
        .bind(now_utc_iso())
        .bind(&by_slug(&initial, "already-pushed").id)
        .execute(&pool)
        .await
        .unwrap();

        // Subsequent GSC sync: `climbed-to-top`, `edited-baseline`, `in-review`, `already-pushed`
        // all climb to healthy top-2 positions (20% CTR), AND user tightens prefixes to `["/blog/"]`
        for url in [
            "https://acmeapi.example/blog/climbed-to-top",
            "https://acmeapi.example/blog/edited-baseline",
            "https://acmeapi.example/blog/in-review",
            "https://acmeapi.example/blog/already-pushed",
        ] {
            seed_metric(url, 400, 2000, 1.5).await;
        }
        product.blog_path_prefixes_json = r#"["/blog/"]"#.to_string();
        product.updated_at = now_utc_iso();
        engine.products().update(&product).await.unwrap();

        let refreshed = engine
            .improvements()
            .discover_candidates(&product.id)
            .await
            .unwrap();
        let remaining_slugs: Vec<&str> = refreshed.iter().map(|t| t.slug.as_str()).collect();

        assert!(
            !remaining_slugs.contains(&"climbed-to-top"),
            "untouched candidate that climbed out of opportunity range must be pruned: {remaining_slugs:?}"
        );
        assert!(
            !remaining_slugs.contains(&"dropped-prefix"),
            "untouched candidate under removed blog_path_prefix must be pruned: {remaining_slugs:?}"
        );
        assert!(remaining_slugs.contains(&"still-striking"));
        assert!(remaining_slugs.contains(&"edited-baseline"));
        assert!(remaining_slugs.contains(&"in-review"));
        assert!(remaining_slugs.contains(&"already-pushed"));
        assert_eq!(refreshed.len(), 4);
    }

    #[tokio::test]
    async fn approve_and_push_update_avoids_dirty_db_or_duplicate_revisions_on_webhook_500_enforces_fact_audit_and_scores_portfolio_domains()
    {
        use std::sync::atomic::AtomicBool;
        use std::time::Duration;

        struct GateImprovementCli {
            reject_facts: AtomicBool,
        }

        #[async_trait]
        impl CliRunner for GateImprovementCli {
            async fn run(&self, req: CliRequest) -> Result<CliResponse, EngineError> {
                match req.role {
                    StageRole::FactAuditor => {
                        if self.reject_facts.load(Ordering::SeqCst) {
                            Ok(CliResponse {
                                provider: CliKind::Codex,
                                text: json!({
                                    "passed": false,
                                    "violations": [{
                                        "quote": "99.999% SLA",
                                        "violated_fact_id": null,
                                        "explanation": "Contradicts 99.95% SLA fact",
                                        "fix": "Use 99.95% SLA"
                                    }]
                                })
                                .to_string(),
                                duration_ms: 5,
                            })
                        } else {
                            Ok(CliResponse {
                                provider: CliKind::Codex,
                                text: r#"{"passed":true,"violations":[]}"#.to_string(),
                                duration_ms: 5,
                            })
                        }
                    }
                    other => Err(EngineError::External(format!("unexpected role {other}"))),
                }
            }

            async fn stream(
                &self,
                req: CliRequest,
                _tx: mpsc::Sender<CliStreamEvent>,
            ) -> Result<CliResponse, EngineError> {
                self.run(req).await
            }
        }

        let dir = tempfile::tempdir().unwrap();
        let pool = init_pool(&dir.path().join("imp-atomic.db")).await.unwrap();
        let vault = Vault::new_file(dir.path().join("secrets.vault"), b"imp-atomic-key");
        let cli = Arc::new(GateImprovementCli {
            reject_facts: AtomicBool::new(true),
        });
        let engine = OutWriterEngine::new(pool.clone(), vault).with_cli_runner(cli.clone());

        // Primary product AcmeAPI + sister portfolio product Northstar
        let mut acmeapi = Product::new_default("AcmeAPI", "https://acmeapi.example");
        acmeapi.internal_links_count = 2;
        engine.products().create(&acmeapi).await.unwrap();
        let northstar = Product::new_default("Northstar", "https://northstar.example");
        engine.products().create(&northstar).await.unwrap();

        engine
            .knowledge()
            .upsert_manual_fact(
                &acmeapi.id,
                None,
                FactCategory::CredentialsProof,
                "AcmeAPI guarantees a 99.95% uptime SLA.",
                true,
            )
            .await
            .unwrap();

        let server = MockServer::start().await;
        let integration = Integration {
            id: new_uuid_v7(),
            product_id: acmeapi.id.clone(),
            name: "AcmeAPI Webhook".to_string(),
            kind: IntegrationKind::OutrankWebhook,
            config_json: json!({
                "endpoint_url": format!("{}/api/outrank", server.uri())
            })
            .to_string(),
            secret_ref: Some("imp_atomic_tok".to_string()),
            handles_updates: true,
            is_default: true,
            created_at: now_utc_iso(),
            updated_at: now_utc_iso(),
        };
        engine
            .publishers()
            .upsert_integration(&integration, Some("tok_123"))
            .await
            .unwrap();

        let orig_published_at = "2026-09-15T10:00:00.000Z";
        let article = Article {
            id: new_uuid_v7(),
            product_id: acmeapi.id.clone(),
            scheduled_keyword_id: None,
            keyword: "contact enrichment api".to_string(),
            title: "Original Enrichment Post".to_string(),
            slug: "contact-enrichment-api".to_string(),
            meta_description: "Original meta description.".to_string(),
            content_markdown: "## Original\n\nOriginal content.".to_string(),
            content_html: "<h2>Original</h2><p>Original content.</p>".to_string(),
            image_url: Some("https://assets.acmeapi.example/blog/cover.webp".to_string()),
            image_local_path: None,
            image_alt: "Contact enrichment API cover".to_string(),
            tags_json: "[]".to_string(),
            seo_score: 60,
            seo_breakdown_json: "{}".to_string(),
            fact_audit_json: r#"{"passed":true,"violations":[]}"#.to_string(),
            slop_lint_json: r#"{"passed":true,"violations":[]}"#.to_string(),
            word_count: 100,
            status: ArticleStatus::Published,
            published_at: Some(orig_published_at.to_string()),
            publish_error: None,
            force_published: false,
            force_published_at: None,
            content_collection: Default::default(),
            target_path_prefix: None,
            created_at: orig_published_at.to_string(),
            updated_at: orig_published_at.to_string(),
        };
        sqlx::query(
            "INSERT INTO articles (
                id, product_id, scheduled_keyword_id, keyword, title, slug, meta_description,
                content_markdown, content_html, image_url, image_local_path, image_alt,
                tags_json, seo_score, seo_breakdown_json, fact_audit_json, slop_lint_json,
                word_count, status, published_at, publish_error, created_at, updated_at
            ) VALUES (?, ?, NULL, ?, ?, ?, ?, ?, ?, ?, NULL, ?, '[]', ?, '{}', ?, ?, ?, 'published', ?, NULL, ?, ?)",
        )
        .bind(&article.id)
        .bind(&article.product_id)
        .bind(&article.keyword)
        .bind(&article.title)
        .bind(&article.slug)
        .bind(&article.meta_description)
        .bind(&article.content_markdown)
        .bind(&article.content_html)
        .bind(&article.image_url)
        .bind(&article.image_alt)
        .bind(article.seo_score)
        .bind(&article.fact_audit_json)
        .bind(&article.slop_lint_json)
        .bind(article.word_count)
        .bind(orig_published_at)
        .bind(orig_published_at)
        .bind(orig_published_at)
        .execute(&pool)
        .await
        .unwrap();

        let task_id = new_uuid_v7();
        let rewritten_md = "## Contact Enrichment API Architecture\n\n\
            Connect [AcmeAPI Pricing](https://acmeapi.example/pricing) with sister workflow tool [Northstar](https://northstar.example/workflows) under a 99.95% uptime SLA.";
        sqlx::query(
            "INSERT INTO improvement_tasks (
                id, product_id, article_id, page_url, slug, opportunity_type, projected_clicks,
                baseline_markdown, rewritten_title, rewritten_meta, rewritten_markdown,
                status, created_at, updated_at
            ) VALUES (?, ?, ?, 'https://acmeapi.example/blog/contact-enrichment-api', 'contact-enrichment-api',
                'low_ctr', 50, '## Original', 'Contact Enrichment API: Latency and SLA Guide',
                'Compare contact enrichment api latency, webhook retries, and 99.95% SLA benchmarks across modern B2B GTM stacks.',
                ?, 'awaiting_review', ?, ?)",
        )
        .bind(&task_id)
        .bind(&acmeapi.id)
        .bind(&article.id)
        .bind(rewritten_md)
        .bind(now_utc_iso())
        .bind(now_utc_iso())
        .execute(&pool)
        .await
        .unwrap();

        // 1. FactAuditor failure rejects BEFORE touching webhook or DB
        let fact_err = engine
            .improvements()
            .approve_and_push_update(&task_id, Some(&integration.id))
            .await
            .unwrap_err();
        assert!(matches!(fact_err, EngineError::Validation(_)));
        assert_eq!(server.received_requests().await.unwrap().len(), 0);

        // 2. Allow FactAuditor to pass, but return HTTP 400 from webhook -> local `articles` & `article_revisions` stay unmutated!
        cli.reject_facts.store(false, Ordering::SeqCst);
        Mock::given(method("POST"))
            .and(path("/api/outrank"))
            .respond_with(ResponseTemplate::new(400).set_body_string("receiver temporary reject"))
            .up_to_n_times(1)
            .mount(&server)
            .await;

        let push_err = engine
            .improvements()
            .with_fetch_timeout(Duration::from_secs(2))
            .approve_and_push_update(&task_id, Some(&integration.id))
            .await
            .unwrap_err();
        assert!(push_err.to_string().contains("400"));

        let untouched_art = engine.articles().get_article(&article.id).await.unwrap();
        assert_eq!(untouched_art.title, "Original Enrichment Post");
        let rev_count_after_fail: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM article_revisions WHERE article_id = ?",
        )
        .bind(&article.id)
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(
            rev_count_after_fail, 0,
            "failed webhook push must not leave orphan article_revisions rows"
        );
        assert_eq!(
            engine.improvements().get_task(&task_id).await.unwrap().status,
            ImprovementStatus::AwaitingReview
        );

        // 3. Receiver recovers (HTTP 200) -> retry succeeds cleanly with 1 revision, preserved published_at, and 10/10 portfolio internalLinks!
        Mock::given(method("POST"))
            .and(path("/api/outrank"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({"ok": true})))
            .expect(1)
            .mount(&server)
            .await;

        engine
            .improvements()
            .approve_and_push_update(&task_id, Some(&integration.id))
            .await
            .unwrap();

        let final_art = engine.articles().get_article(&article.id).await.unwrap();
        assert_eq!(
            final_art.title,
            "Contact Enrichment API: Latency and SLA Guide"
        );
        assert_eq!(
            final_art.published_at.as_deref(),
            Some(orig_published_at),
            "approve_and_push_update must preserve original published_at"
        );
        let breakdown: Value = serde_json::from_str(&final_art.seo_breakdown_json).unwrap();
        let internal_pts = breakdown["checks"]
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["key"] == "internalLinks")
            .unwrap()["earned_points"]
            .as_u64()
            .unwrap();
        assert_eq!(
            internal_pts, 10,
            "sister portfolio domain northstar.example must count toward internalLinks score"
        );

        let rev_count_final: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM article_revisions WHERE article_id = ?",
        )
        .bind(&article.id)
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(rev_count_final, 1);
    }
}
