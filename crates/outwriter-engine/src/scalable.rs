use std::collections::HashMap;
use std::str::FromStr;

use chrono::{DateTime, Duration as ChronoDuration, Utc};
use serde::{Deserialize, Serialize};
use url::Url;

use crate::EngineError;
use crate::articles::pipeline::row_to_article;
use crate::db::products::ProductRepo;
use crate::gsc::improvements::row_to_improvement_task;
use crate::keywords::chat::{KeywordChatService, ScheduleKeywordInput, row_to_scheduled_keyword};
use crate::keywords::playbooks::PlaybookId;
use crate::keywords::serp::KeywordMetricsProvider;
use crate::models::{
    ArticleStatus, ContentCollection, ImprovementTaskStatus, KeywordGenerationSource, Product,
    ScheduledKeyword, ScheduledKeywordStatus, new_uuid_v7, now_utc_iso,
};
use crate::providers::cli::CliRunner;
use crate::sqlx::{self, Row, SqlitePool};
use std::sync::Arc;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HubArchetype {
    pub id: ContentCollection,
    pub label: String,
    pub description: String,
    pub default_path_prefix: String,
    pub url_match_prefixes: Vec<String>,
    pub playbook_id: Option<PlaybookId>,
    pub research_prompt: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScalableHubConfig {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub dismissed: bool,
    #[serde(default)]
    pub target_path_prefix: Option<String>,
    #[serde(default)]
    pub integration_id: Option<String>,
    #[serde(default)]
    pub cms_collection_override: Option<String>,
    #[serde(default)]
    pub schema_status: Option<String>,
    #[serde(default)]
    pub schema_verified_at: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HubPresenceStatus {
    Active,
    Recommended,
    Dismissed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScalableHubSummary {
    pub hub_id: ContentCollection,
    pub label: String,
    pub description: String,
    pub default_path_prefix: String,
    pub effective_path_prefix: String,
    pub playbook_id: Option<PlaybookId>,
    pub research_prompt: String,
    pub status: HubPresenceStatus,
    pub recommended_reason: Option<String>,
    pub live_count: usize,
    pub backlog_count: usize,
    pub planned_count: usize,
    pub in_review_count: usize,
    pub human_review_count: usize,
    pub needs_update_count: usize,
    pub config: ScalableHubConfig,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ScalablePageStage {
    Backlog,
    Planned,
    InReview,
    HumanReview,
    Live,
    NeedsUpdate,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ScalablePageItem {
    pub id: String,
    pub source_kind: String, // "stored_keyword" | "scheduled_keyword" | "article" | "crawled_url"
    pub hub_id: ContentCollection,
    pub title: String,
    pub keyword: Option<String>,
    pub url_or_path: String,
    pub stage: ScalablePageStage,
    pub status_label: String,
    pub scheduled_date: Option<String>,
    pub article_id: Option<String>,
    pub scheduled_keyword_id: Option<String>,
    pub improvement_task_id: Option<String>,
    pub gsc_clicks: Option<i64>,
    pub gsc_impressions: Option<i64>,
    pub gsc_avg_position: Option<f64>,
    pub needs_update_reason: Option<String>,
    pub updated_at: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ScalablePagesOverview {
    pub product_id: String,
    pub hubs: Vec<ScalableHubSummary>,
    pub items: Vec<ScalablePageItem>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct QuickAddScalablePagesRequest {
    pub product_id: String,
    pub hub_id: ContentCollection,
    pub terms: Vec<String>,
    #[serde(default)]
    pub target_path_prefix: Option<String>,
    #[serde(default)]
    pub schedule_on_calendar: bool,
    #[serde(default)]
    pub start_date_utc: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QuickAddScalablePagesResult {
    pub added_to_backlog: usize,
    pub scheduled: Vec<ScheduledKeyword>,
}

pub fn all_hub_archetypes() -> Vec<HubArchetype> {
    vec![
        HubArchetype {
            id: ContentCollection::Glossary,
            label: "Glossary / What Is".into(),
            description: "Definitional terms and core domain concepts that capture top-of-funnel search and feed internal links.".into(),
            default_path_prefix: "/glossary".into(),
            url_match_prefixes: vec!["/glossary".into(), "/wiki".into(), "/terms".into(), "/dictionary".into()],
            playbook_id: Some(PlaybookId::Glossary),
            research_prompt: crate::keywords::playbooks::get_playbook(PlaybookId::Glossary).prompt_template.into(),
        },
        HubArchetype {
            id: ContentCollection::Alternatives,
            label: "Alternatives".into(),
            description: "Capture high-intent switchers searching for alternatives to leading competitors.".into(),
            default_path_prefix: "/alternatives".into(),
            url_match_prefixes: vec!["/alternatives".into(), "/alternative".into()],
            playbook_id: Some(PlaybookId::Alternatives),
            research_prompt: crate::keywords::playbooks::get_playbook(PlaybookId::Alternatives).prompt_template.into(),
        },
        HubArchetype {
            id: ContentCollection::Comparison,
            label: "Comparisons (Vs)".into(),
            description: "Head-to-head brand vs competitor and competitor vs competitor buyer matchups.".into(),
            default_path_prefix: "/comparison".into(),
            url_match_prefixes: vec!["/comparison".into(), "/compare".into(), "/vs".into()],
            playbook_id: Some(PlaybookId::VsComparison),
            research_prompt: crate::keywords::playbooks::get_playbook(PlaybookId::VsComparison).prompt_template.into(),
        },
        HubArchetype {
            id: ContentCollection::Templates,
            label: "Templates & Library".into(),
            description: "Ready-to-use workflow templates, checklists, and downloadable playbooks for high-intent users.".into(),
            default_path_prefix: "/templates".into(),
            url_match_prefixes: vec!["/templates".into(), "/template".into(), "/library".into(), "/examples".into()],
            playbook_id: None,
            research_prompt: "Plan a cluster of template and library landing pages for my business. Identify the repeatable workflows, spreadsheets, API recipes, or checklists my audience searches for ('[workflow] template', '[tool] workflow template', '[use case] examples') with live search volume and difficulty, and propose the strongest template pages to schedule.".into(),
        },
        HubArchetype {
            id: ContentCollection::UseCases,
            label: "Use Cases & Solutions".into(),
            description: "Pages matching your product offering to specific buyer personas, industries, and jobs-to-be-done.".into(),
            default_path_prefix: "/use-cases".into(),
            url_match_prefixes: vec!["/use-cases".into(), "/solutions".into(), "/for/".into(), "/industries".into()],
            playbook_id: Some(PlaybookId::UseCase),
            research_prompt: crate::keywords::playbooks::get_playbook(PlaybookId::UseCase).prompt_template.into(),
        },
        HubArchetype {
            id: ContentCollection::Integrations,
            label: "Integrations".into(),
            description: "Workflow pages connecting your product with adjacent tools in your customer's stack.".into(),
            default_path_prefix: "/integrations".into(),
            url_match_prefixes: vec!["/integrations".into(), "/integration".into(), "/connectors".into()],
            playbook_id: Some(PlaybookId::Integrations),
            research_prompt: crate::keywords::playbooks::get_playbook(PlaybookId::Integrations).prompt_template.into(),
        },
        HubArchetype {
            id: ContentCollection::Playbooks,
            label: "SEO Playbooks & Guides".into(),
            description: "In-depth programmatic playbooks, roundups, and actionable guides.".into(),
            default_path_prefix: "/playbooks".into(),
            url_match_prefixes: vec!["/playbooks".into(), "/playbook".into(), "/guides".into()],
            playbook_id: Some(PlaybookId::BestOf),
            research_prompt: crate::keywords::playbooks::get_playbook(PlaybookId::BestOf).prompt_template.into(),
        },
        HubArchetype {
            id: ContentCollection::Pricing,
            label: "Cost & Pricing".into(),
            description: "Bottom-of-funnel cost breakdowns, calculators, and pricing comparisons.".into(),
            default_path_prefix: "/pricing".into(),
            url_match_prefixes: vec!["/pricing".into(), "/cost".into(), "/roi-calculator".into()],
            playbook_id: Some(PlaybookId::CostPricing),
            research_prompt: crate::keywords::playbooks::get_playbook(PlaybookId::CostPricing).prompt_template.into(),
        },
    ]
}

pub fn parse_hubs_config_map(raw: &str) -> HashMap<String, ScalableHubConfig> {
    if raw.trim().is_empty() || raw.trim() == "{}" {
        return HashMap::new();
    }
    serde_json::from_str::<HashMap<String, ScalableHubConfig>>(raw).unwrap_or_default()
}

pub fn active_hub_path_prefixes(product: &Product) -> Vec<String> {
    let cfg_map = parse_hubs_config_map(&product.scalable_hubs_config_json);
    let mut out = Vec::new();
    for arch in all_hub_archetypes() {
        if let Some(cfg) = cfg_map.get(arch.id.as_str())
            && cfg.enabled
        {
            if let Some(ref p) = cfg.target_path_prefix
                && !p.trim().is_empty()
            {
                out.push(p.trim().to_string());
            } else {
                out.push(arch.default_path_prefix);
            }
        }
    }
    out
}

pub fn classify_url_to_hub(
    url_or_path: &str,
    cfg_map: &HashMap<String, ScalableHubConfig>,
    archetypes: &[HubArchetype],
) -> Option<ContentCollection> {
    let path = if let Ok(parsed) = Url::parse(url_or_path.trim()) {
        parsed.path().to_ascii_lowercase()
    } else {
        url_or_path.trim().to_ascii_lowercase()
    };
    if path.is_empty() || path == "/" {
        return None;
    }

    for arch in archetypes {
        if let Some(cfg) = cfg_map.get(arch.id.as_str())
            && let Some(ref custom_prefix) = cfg.target_path_prefix
        {
            let norm = format!("/{}", custom_prefix.trim().trim_matches('/').to_ascii_lowercase());
            if norm.len() > 1 && (path == norm || path.starts_with(&format!("{norm}/"))) {
                return Some(arch.id);
            }
        }
    }

    for arch in archetypes {
        for prefix in &arch.url_match_prefixes {
            let norm = format!("/{}", prefix.trim().trim_matches('/').to_ascii_lowercase());
            if norm.len() > 1 && (path == norm || path.starts_with(&format!("{norm}/"))) {
                return Some(arch.id);
            }
        }
    }
    None
}

fn infer_collection_from_context(
    collection: ContentCollection,
    generation_source: KeywordGenerationSource,
    generation_context: &str,
) -> Option<ContentCollection> {
    if collection != ContentCollection::Blog {
        return Some(collection);
    }
    if generation_source == KeywordGenerationSource::Playbook {
        let ctx = generation_context.trim().to_ascii_lowercase();
        return match ctx.as_str() {
            "glossary" => Some(ContentCollection::Glossary),
            "alternatives" => Some(ContentCollection::Alternatives),
            "vs_comparison" => Some(ContentCollection::Comparison),
            "use_case" => Some(ContentCollection::UseCases),
            "integrations" => Some(ContentCollection::Integrations),
            "cost_pricing" => Some(ContentCollection::Pricing),
            "best_of" => Some(ContentCollection::Playbooks),
            _ => None,
        };
    }
    None
}

fn normalize_url_key(raw: &str) -> String {
    if let Ok(u) = Url::parse(raw.trim()) {
        u.path().trim_end_matches('/').to_ascii_lowercase()
    } else {
        raw.trim().trim_end_matches('/').to_ascii_lowercase()
    }
}

fn is_older_than_days(iso_ts: &str, days: i64) -> bool {
    let Ok(dt) = DateTime::parse_from_rfc3339(iso_ts.trim()) else {
        return false;
    };
    let cutoff = Utc::now() - ChronoDuration::days(days);
    dt.with_timezone(&Utc) < cutoff
}

#[derive(Clone)]
pub struct ScalablePagesService {
    pool: SqlitePool,
    cli_runner: Arc<dyn CliRunner>,
    keyword_metrics: Arc<dyn KeywordMetricsProvider>,
}

impl ScalablePagesService {
    pub fn new(
        pool: SqlitePool,
        cli_runner: Arc<dyn CliRunner>,
        keyword_metrics: Arc<dyn KeywordMetricsProvider>,
    ) -> Self {
        Self {
            pool,
            cli_runner,
            keyword_metrics,
        }
    }

    pub async fn get_overview(
        &self,
        product_id: &str,
    ) -> Result<ScalablePagesOverview, EngineError> {
        let product = ProductRepo::new(self.pool.clone()).get(product_id).await?;
        let cfg_map = parse_hubs_config_map(&product.scalable_hubs_config_json);
        let archetypes = all_hub_archetypes();

        let gsc_rows = sqlx::query(
            "SELECT page_url, clicks, impressions, avg_position FROM gsc_page_metrics WHERE product_id = ?",
        )
        .bind(&product.id)
        .fetch_all(&self.pool)
        .await?;
        let mut gsc_by_path: HashMap<String, (i64, i64, f64)> = HashMap::new();
        for row in gsc_rows {
            let page_url: String = row.try_get("page_url")?;
            let clicks: i64 = row.try_get("clicks")?;
            let impressions: i64 = row.try_get("impressions")?;
            let avg_position: f64 = row.try_get("avg_position")?;
            gsc_by_path.insert(normalize_url_key(&page_url), (clicks, impressions, avg_position));
        }

        let imp_rows = sqlx::query("SELECT * FROM improvement_tasks WHERE product_id = ?")
            .bind(&product.id)
            .fetch_all(&self.pool)
            .await?;
        let mut open_imp_by_path = HashMap::new();
        let mut open_imp_by_article_id = HashMap::new();
        for row in &imp_rows {
            let task = row_to_improvement_task(row)?;
            if task.status != ImprovementTaskStatus::ApprovedPushed {
                open_imp_by_path.insert(normalize_url_key(&task.page_url), task.clone());
                if let Some(ref aid) = task.article_id {
                    open_imp_by_article_id.insert(aid.clone(), task);
                }
            }
        }

        let mut items: Vec<ScalablePageItem> = Vec::new();
        let mut seen_paths = std::collections::HashSet::new();

        // 1. OutWriter Articles
        let art_rows = sqlx::query(
            "SELECT * FROM articles WHERE product_id = ? ORDER BY updated_at DESC",
        )
        .bind(&product.id)
        .fetch_all(&self.pool)
        .await?;
        for row in &art_rows {
            let art = row_to_article(row)?;
            let hub = if art.content_collection != ContentCollection::Blog {
                Some(art.content_collection)
            } else if let Some(ref prefix) = art.target_path_prefix {
                classify_url_to_hub(prefix, &cfg_map, &archetypes)
            } else {
                None
            };
            let Some(hub_id) = hub else {
                continue;
            };

            let prefix = art
                .target_path_prefix
                .clone()
                .unwrap_or_else(|| {
                    archetypes
                        .iter()
                        .find(|a| a.id == hub_id)
                        .map(|a| a.default_path_prefix.clone())
                        .unwrap_or_else(|| format!("/{}", hub_id.as_str()))
                });
            let full_path = format!("{}/{}", prefix.trim_end_matches('/'), art.slug);
            let norm_key = normalize_url_key(&full_path);
            seen_paths.insert(norm_key.clone());

            let gsc_hit = gsc_by_path.get(&norm_key).copied();
            let imp = open_imp_by_article_id
                .get(&art.id)
                .or_else(|| open_imp_by_path.get(&norm_key));
            let stale = art.status == ArticleStatus::Published && is_older_than_days(&art.updated_at, 180);
            let decay_gsc = gsc_hit.is_some_and(|(_, impr, pos)| impr >= 50 && (4.0..=20.0).contains(&pos));

            let (stage, status_label, needs_reason) = match art.status {
                ArticleStatus::HumanReview | ArticleStatus::PublishFailed => (
                    ScalablePageStage::HumanReview,
                    if art.status == ArticleStatus::PublishFailed {
                        "Publish Failed".to_string()
                    } else {
                        "Human Review".to_string()
                    },
                    None,
                ),
                ArticleStatus::Draft | ArticleStatus::Ready => (
                    ScalablePageStage::InReview,
                    if art.status == ArticleStatus::Ready {
                        "Ready".to_string()
                    } else {
                        "Draft".to_string()
                    },
                    None,
                ),
                ArticleStatus::Published => {
                    if let Some(t) = imp {
                        (
                            ScalablePageStage::NeedsUpdate,
                            "Needs Update".to_string(),
                            Some(format!("Open refresh task ({})", t.opportunity_type.as_str())),
                        )
                    } else if stale {
                        (
                            ScalablePageStage::NeedsUpdate,
                            "Needs Update".to_string(),
                            Some("Published > 180 days ago".to_string()),
                        )
                    } else if decay_gsc {
                        (
                            ScalablePageStage::NeedsUpdate,
                            "Needs Update".to_string(),
                            Some("GSC striking-distance opportunity (pos 4-20)".to_string()),
                        )
                    } else {
                        (ScalablePageStage::Live, "Live".to_string(), None)
                    }
                }
            };

            items.push(ScalablePageItem {
                id: art.id.clone(),
                source_kind: "article".into(),
                hub_id,
                title: art.title,
                keyword: Some(art.keyword),
                url_or_path: full_path,
                stage,
                status_label,
                scheduled_date: None,
                article_id: Some(art.id),
                scheduled_keyword_id: art.scheduled_keyword_id,
                improvement_task_id: imp.map(|t| t.id.clone()),
                gsc_clicks: gsc_hit.map(|g| g.0),
                gsc_impressions: gsc_hit.map(|g| g.1),
                gsc_avg_position: gsc_hit.map(|g| g.2),
                needs_update_reason: needs_reason,
                updated_at: art.updated_at,
            });
        }

        // 2. Scheduled Keywords without an article yet
        let sched_rows = sqlx::query(
            "SELECT * FROM scheduled_keywords WHERE product_id = ? AND article_id IS NULL ORDER BY utc_scheduled_date ASC",
        )
        .bind(&product.id)
        .fetch_all(&self.pool)
        .await?;
        for row in &sched_rows {
            let sk = row_to_scheduled_keyword(row)?;
            let Some(hub_id) = infer_collection_from_context(
                sk.content_collection,
                sk.generation_source,
                &sk.generation_context,
            ) else {
                continue;
            };
            let stage = if sk.hold_for_human_review || sk.status == ScheduledKeywordStatus::Failed {
                ScalablePageStage::HumanReview
            } else if sk.status == ScheduledKeywordStatus::Generating {
                ScalablePageStage::InReview
            } else {
                ScalablePageStage::Planned
            };
            let prefix = sk.target_path_prefix.clone().unwrap_or_else(|| {
                archetypes
                    .iter()
                    .find(|a| a.id == hub_id)
                    .map(|a| a.default_path_prefix.clone())
                    .unwrap_or_else(|| format!("/{}", hub_id.as_str()))
            });
            items.push(ScalablePageItem {
                id: sk.id.clone(),
                source_kind: "scheduled_keyword".into(),
                hub_id,
                title: sk.keyword.clone(),
                keyword: Some(sk.keyword),
                url_or_path: prefix,
                stage,
                status_label: if sk.hold_for_human_review {
                    "Human Review Hold".into()
                } else {
                    sk.status.as_str().into()
                },
                scheduled_date: Some(sk.utc_scheduled_date),
                article_id: None,
                scheduled_keyword_id: Some(sk.id),
                improvement_task_id: None,
                gsc_clicks: None,
                gsc_impressions: None,
                gsc_avg_position: None,
                needs_update_reason: None,
                updated_at: sk.updated_at,
            });
        }

        // 3. Stored Backlog Keywords
        let kw_rows = sqlx::query(
            "SELECT * FROM keywords_storage WHERE product_id = ? ORDER BY opportunity_score DESC",
        )
        .bind(&product.id)
        .fetch_all(&self.pool)
        .await?;
        for row in kw_rows {
            let id: String = row.try_get("id")?;
            let keyword: String = row.try_get("keyword")?;
            let src_raw: String = row.try_get("generation_source")?;
            let ctx: String = row.try_get("generation_context")?;
            let col_raw: String = row
                .try_get("content_collection")
                .unwrap_or_else(|_| "blog".into());
            let target_prefix: Option<String> = row.try_get("target_path_prefix").unwrap_or(None);
            let updated_at: String = row.try_get("updated_at")?;

            let col = ContentCollection::from_str(&col_raw).unwrap_or(ContentCollection::Blog);
            let src = KeywordGenerationSource::from_str(&src_raw)
                .unwrap_or(KeywordGenerationSource::Chat);
            let Some(hub_id) = infer_collection_from_context(col, src, &ctx) else {
                continue;
            };
            let prefix = target_prefix.unwrap_or_else(|| {
                archetypes
                    .iter()
                    .find(|a| a.id == hub_id)
                    .map(|a| a.default_path_prefix.clone())
                    .unwrap_or_else(|| format!("/{}", hub_id.as_str()))
            });
            items.push(ScalablePageItem {
                id,
                source_kind: "stored_keyword".into(),
                hub_id,
                title: keyword.clone(),
                keyword: Some(keyword),
                url_or_path: prefix,
                stage: ScalablePageStage::Backlog,
                status_label: "Backlog Idea".into(),
                scheduled_date: None,
                article_id: None,
                scheduled_keyword_id: None,
                improvement_task_id: None,
                gsc_clicks: None,
                gsc_impressions: None,
                gsc_avg_position: None,
                needs_update_reason: None,
                updated_at,
            });
        }

        // 4. Crawled Live Site Pages (`link_targets`)
        let link_rows = sqlx::query(
            "SELECT id, url, title, updated_at FROM link_targets WHERE product_id = ? ORDER BY url ASC",
        )
        .bind(&product.id)
        .fetch_all(&self.pool)
        .await?;
        for row in link_rows {
            let id: String = row.try_get("id")?;
            let url: String = row.try_get("url")?;
            let title: String = row.try_get("title")?;
            let updated_at: String = row.try_get("updated_at")?;

            let Some(hub_id) = classify_url_to_hub(&url, &cfg_map, &archetypes) else {
                continue;
            };
            let norm_key = normalize_url_key(&url);
            if seen_paths.contains(&norm_key) {
                continue;
            }
            seen_paths.insert(norm_key.clone());

            let gsc_hit = gsc_by_path.get(&norm_key).copied();
            let imp = open_imp_by_path.get(&norm_key);
            let decay_gsc = gsc_hit.is_some_and(|(_, impr, pos)| impr >= 50 && (4.0..=20.0).contains(&pos));

            let (stage, status_label, needs_reason) = if let Some(t) = imp {
                (
                    ScalablePageStage::NeedsUpdate,
                    "Needs Update".to_string(),
                    Some(format!("Open refresh task ({})", t.opportunity_type.as_str())),
                )
            } else if decay_gsc {
                (
                    ScalablePageStage::NeedsUpdate,
                    "Needs Update".to_string(),
                    Some("GSC striking-distance opportunity (pos 4-20)".to_string()),
                )
            } else {
                (ScalablePageStage::Live, "Live".to_string(), None)
            };

            items.push(ScalablePageItem {
                id,
                source_kind: "crawled_url".into(),
                hub_id,
                title: if title.trim().is_empty() {
                    url.clone()
                } else {
                    title
                },
                keyword: None,
                url_or_path: url,
                stage,
                status_label,
                scheduled_date: None,
                article_id: None,
                scheduled_keyword_id: None,
                improvement_task_id: imp.map(|t| t.id.clone()),
                gsc_clicks: gsc_hit.map(|g| g.0),
                gsc_impressions: gsc_hit.map(|g| g.1),
                gsc_avg_position: gsc_hit.map(|g| g.2),
                needs_update_reason: needs_reason,
                updated_at,
            });
        }

        // Build per-hub summaries & recommendations
        let mut hubs = Vec::with_capacity(archetypes.len());
        for arch in archetypes {
            let cfg = cfg_map.get(arch.id.as_str()).cloned().unwrap_or_default();
            let hub_items: Vec<&ScalablePageItem> =
                items.iter().filter(|i| i.hub_id == arch.id).collect();

            let live_count = hub_items
                .iter()
                .filter(|i| matches!(i.stage, ScalablePageStage::Live | ScalablePageStage::NeedsUpdate))
                .count();
            let backlog_count = hub_items
                .iter()
                .filter(|i| i.stage == ScalablePageStage::Backlog)
                .count();
            let planned_count = hub_items
                .iter()
                .filter(|i| i.stage == ScalablePageStage::Planned)
                .count();
            let in_review_count = hub_items
                .iter()
                .filter(|i| i.stage == ScalablePageStage::InReview)
                .count();
            let human_review_count = hub_items
                .iter()
                .filter(|i| i.stage == ScalablePageStage::HumanReview)
                .count();
            let needs_update_count = hub_items
                .iter()
                .filter(|i| i.stage == ScalablePageStage::NeedsUpdate)
                .count();

            let total_items = hub_items.len();
            let status = if cfg.dismissed && total_items == 0 && !cfg.enabled {
                HubPresenceStatus::Dismissed
            } else if total_items > 0 || cfg.enabled {
                HubPresenceStatus::Active
            } else {
                HubPresenceStatus::Recommended
            };

            let recommended_reason = (status == HubPresenceStatus::Recommended).then(|| {
                format!(
                    "{} has no {} pages detected yet — launching {} captures high-intent search demand and strengthens internal linking.",
                    product.name, arch.label, arch.default_path_prefix
                )
            });

            let effective_path_prefix = cfg
                .target_path_prefix
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToOwned::to_owned)
                .unwrap_or_else(|| arch.default_path_prefix.clone());

            hubs.push(ScalableHubSummary {
                hub_id: arch.id,
                label: arch.label,
                description: arch.description,
                default_path_prefix: arch.default_path_prefix,
                effective_path_prefix,
                playbook_id: arch.playbook_id,
                research_prompt: arch.research_prompt,
                status,
                recommended_reason,
                live_count,
                backlog_count,
                planned_count,
                in_review_count,
                human_review_count,
                needs_update_count,
                config: cfg,
            });
        }

        Ok(ScalablePagesOverview {
            product_id: product.id,
            hubs,
            items,
        })
    }

    pub async fn update_hub_config(
        &self,
        product_id: &str,
        hub_id: ContentCollection,
        config: ScalableHubConfig,
    ) -> Result<Product, EngineError> {
        if hub_id == ContentCollection::Blog {
            return Err(EngineError::Validation(
                "hub_id cannot be 'blog' for scalable hub configuration".to_string(),
            ));
        }
        let repo = ProductRepo::new(self.pool.clone());
        let mut product = repo.get(product_id).await?;
        let mut map = parse_hubs_config_map(&product.scalable_hubs_config_json);
        map.insert(hub_id.as_str().to_string(), config);
        product.scalable_hubs_config_json = serde_json::to_string(&map)?;
        product.updated_at = now_utc_iso();
        repo.update(&product).await
    }

    pub async fn quick_add_pages(
        &self,
        req: &QuickAddScalablePagesRequest,
    ) -> Result<QuickAddScalablePagesResult, EngineError> {
        if req.hub_id == ContentCollection::Blog {
            return Err(EngineError::Validation(
                "quick_add_pages requires a scalable hub collection".to_string(),
            ));
        }
        let clean_terms: Vec<String> = req
            .terms
            .iter()
            .map(|t| t.trim().to_string())
            .filter(|t| !t.is_empty())
            .collect();
        if clean_terms.is_empty() {
            return Err(EngineError::Validation(
                "provide at least one page term or keyword".to_string(),
            ));
        }

        let product = ProductRepo::new(self.pool.clone()).get(&req.product_id).await?;
        let arch = all_hub_archetypes()
            .into_iter()
            .find(|a| a.id == req.hub_id)
            .ok_or_else(|| EngineError::Validation(format!("unknown hub: {}", req.hub_id)))?;
        let target_prefix = req
            .target_path_prefix
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned)
            .unwrap_or(arch.default_path_prefix);

        if req.schedule_on_calendar {
            let start_date = req
                .start_date_utc
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToOwned::to_owned)
                .unwrap_or_else(|| Utc::now().date_naive().format("%Y-%m-%d").to_string());

            let inputs: Vec<ScheduleKeywordInput> = clean_terms
                .into_iter()
                .map(|term| {
                    let mut input = ScheduleKeywordInput::new(term, &start_date);
                    input.generation_source = KeywordGenerationSource::Playbook;
                    input.generation_context = req.hub_id.as_str().to_string();
                    input.content_collection = req.hub_id;
                    input.target_path_prefix = Some(target_prefix.clone());
                    input.roll_overflow_to_next_day = true;
                    input
                })
                .collect();

            let chat_svc = KeywordChatService::new(
                self.pool.clone(),
                self.cli_runner.clone(),
                self.keyword_metrics.clone(),
            );
            let batch = chat_svc.schedule_keywords(&product.id, &inputs).await?;
            return Ok(QuickAddScalablePagesResult {
                added_to_backlog: 0,
                scheduled: batch.scheduled,
            });
        }

        let now = now_utc_iso();
        let mut added = 0_usize;
        for term in clean_terms {
            let id = new_uuid_v7();
            sqlx::query(
                "INSERT INTO keywords_storage (
                    id, product_id, keyword, search_volume, demand_tier, difficulty,
                    opportunity_score, volume_source, article_type, article_subtype,
                    target_length, quality_questions_json, generation_source,
                    generation_context, content_collection, target_path_prefix,
                    created_at, updated_at
                 ) VALUES (?, ?, ?, NULL, 'medium', 35, 72, 'autocomplete_serp', 'guide', 'reference', 'auto', '[]', 'playbook', ?, ?, ?, ?, ?)",
            )
            .bind(&id)
            .bind(&product.id)
            .bind(&term)
            .bind(req.hub_id.as_str())
            .bind(req.hub_id.as_str())
            .bind(&target_prefix)
            .bind(&now)
            .bind(&now)
            .execute(&self.pool)
            .await?;
            added += 1;
        }

        Ok(QuickAddScalablePagesResult {
            added_to_backlog: added,
            scheduled: Vec::new(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::init_pool;
    use crate::keywords::serp::SerpAndGscMetricsProvider;
    use crate::models::LinkTarget;
    use crate::providers::cli::LocalSubprocessRunner;

    #[tokio::test]
    async fn scalable_overview_classifies_live_pages_flags_decay_and_recommends_missing_hubs() {
        let dir = tempfile::tempdir().unwrap();
        let pool = init_pool(&dir.path().join("scalable.db")).await.unwrap();
        let repo = ProductRepo::new(pool.clone());
        let product = repo
            .create(&Product::new_default("TexAu", "https://www.texau.com"))
            .await
            .unwrap();

        let now = now_utc_iso();
        // Seed crawled comparison page with striking-distance GSC metrics
        let link = LinkTarget {
            id: new_uuid_v7(),
            product_id: product.id.clone(),
            url: "https://www.texau.com/comparison/texau-vs-clay".into(),
            title: "TexAu vs Clay".into(),
            anchor_texts_json: "[]".into(),
            is_prioritized: false,
            is_manual: false,
            source_domain: "www.texau.com".into(),
            last_seen_at: Some(now.clone()),
            created_at: now.clone(),
            updated_at: now.clone(),
        };
        sqlx::query(
            "INSERT INTO link_targets (id, product_id, url, title, anchor_texts_json, is_prioritized, is_manual, source_domain, last_seen_at, created_at, updated_at)
             VALUES (?, ?, ?, ?, ?, 0, 0, ?, ?, ?, ?)",
        )
        .bind(&link.id)
        .bind(&link.product_id)
        .bind(&link.url)
        .bind(&link.title)
        .bind(&link.anchor_texts_json)
        .bind(&link.source_domain)
        .bind(&link.last_seen_at)
        .bind(&link.created_at)
        .bind(&link.updated_at)
        .execute(&pool)
        .await
        .unwrap();

        sqlx::query(
            "INSERT INTO gsc_page_metrics (product_id, page_url, clicks, impressions, ctr, avg_position, top_queries_json, synced_at)
             VALUES (?, ?, 12, 420, 0.028, 8.4, '[]', ?)",
        )
        .bind(&product.id)
        .bind(&link.url)
        .bind(&now)
        .execute(&pool)
        .await
        .unwrap();

        let svc = ScalablePagesService::new(
            pool.clone(),
            Arc::new(LocalSubprocessRunner::default()),
            Arc::new(SerpAndGscMetricsProvider::new(pool.clone())),
        );

        let overview = svc.get_overview(&product.id).await.unwrap();
        assert_eq!(overview.hubs.len(), 8);

        let comp_hub = overview
            .hubs
            .iter()
            .find(|h| h.hub_id == ContentCollection::Comparison)
            .unwrap();
        assert_eq!(comp_hub.status, HubPresenceStatus::Active);
        assert_eq!(comp_hub.live_count, 1);
        assert_eq!(comp_hub.needs_update_count, 1);

        let glossary_hub = overview
            .hubs
            .iter()
            .find(|h| h.hub_id == ContentCollection::Glossary)
            .unwrap();
        assert_eq!(glossary_hub.status, HubPresenceStatus::Recommended);
        assert!(glossary_hub.recommended_reason.is_some());

        // Quick-add 2 glossary terms to backlog
        let added = svc
            .quick_add_pages(&QuickAddScalablePagesRequest {
                product_id: product.id.clone(),
                hub_id: ContentCollection::Glossary,
                terms: vec!["what is waterfall enrichment".into(), "what is b2b intent data".into()],
                target_path_prefix: Some("/glossary".into()),
                schedule_on_calendar: false,
                start_date_utc: None,
            })
            .await
            .unwrap();
        assert_eq!(added.added_to_backlog, 2);

        let overview_after = svc.get_overview(&product.id).await.unwrap();
        let glossary_after = overview_after
            .hubs
            .iter()
            .find(|h| h.hub_id == ContentCollection::Glossary)
            .unwrap();
        assert_eq!(glossary_after.status, HubPresenceStatus::Active);
        assert_eq!(glossary_after.backlog_count, 2);
    }
}
