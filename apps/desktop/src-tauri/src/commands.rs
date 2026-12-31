use std::path::PathBuf;
use std::str::FromStr;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use base64::Engine as _;
use chrono::Utc;
use outwriter_engine::OutWriterEngine;
use outwriter_engine::articles::pipeline::{PipelineProgress, SaveArticleEditsInput};
use outwriter_engine::articles::scorer::{ScoreInput, SeoScoreReport, score_article};
use outwriter_engine::articles::slop::{SlopLintReport, lint_slop};
use outwriter_engine::citations::CitationSummaryMatrix;
use outwriter_engine::db::sync::{export_workspace, import_workspace};
use outwriter_engine::gsc::improvements::RewriteBrief;
use outwriter_engine::keywords::chat::{
    ChatStreamEvent, ChatTurnResult, ScheduleBatchResult, ScheduleKeywordInput,
    SendChatMessageInput,
};
use outwriter_engine::keywords::links::{ManualLinkTargetInput, SitemapSyncSummary};
use outwriter_engine::keywords::playbooks::{
    PlaybookDef, PlaybookId, all_playbooks, render_playbook_prompt,
};
use outwriter_engine::knowledge::facts::{IngestSourceInput, IngestSummary, RereadSummary};
use outwriter_engine::models::{
    AiCitationQuestion, AiCitationRun, Article, ArticleRevision, ArticleStatus, Competitor,
    ContentCollection, FactCategory, GscConnection, GscPageMetric, ImagePresetKind,
    ImprovementTask, Integration, KeywordChatConversation, KeywordChatMessage, KeywordRecord,
    KnowledgeFact, KnowledgeSource, LinkTarget, MachineSettings, MergeStats, Product,
    ScheduledKeyword, TargetAudience, TargetLength, WorkspaceBundle, new_uuid_v7, now_utc_iso,
};
use outwriter_engine::providers::assets::{
    AssetStore, S3AssetStoreConfig, S3CompatibleAssetStore, S3Credentials,
};
use outwriter_engine::providers::cli::{LocalSubprocessRunner, ProviderHealth};
use outwriter_engine::providers::images::CoverImageRequest;
use outwriter_engine::publishers::{CmsSchemaCheckReport, PublishMode, PublishReceipt};
use outwriter_engine::scalable::{
    QuickAddScalablePagesRequest, QuickAddScalablePagesResult, ScalableHubConfig,
    ScalablePagesOverview,
};
use outwriter_engine::scheduler::TickSummary;
use outwriter_engine::visuals::{
    BrandDesignTokens, CoverStyle, DesignSystemSyncResult, load_product_brand_logo,
    sync_product_design_md, validate_svg_logo_bytes,
};
use serde::{Deserialize, Serialize};
use outwriter_engine::sqlx::{self, Row};
use tauri::{AppHandle, Emitter, State};
use tokio::sync::mpsc;

use crate::AppState;
use crate::path_install::InstallCliOutcome;

pub const EVENT_KEYWORD_CHAT: &str = "keyword-chat:event";
pub const EVENT_PIPELINE_PROGRESS: &str = "pipeline:progress";
pub const EVENT_SCHEDULER_TICK: &str = "scheduler:tick";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeywordChatEventPayload {
    pub product_id: String,
    pub conversation_id: String,
    pub event: ChatStreamEvent,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlaybookDto {
    pub id: String,
    pub title: String,
    pub description: String,
    pub personalize_with_competitors: bool,
    pub rendered_prompt: String,
}

impl PlaybookDto {
    pub fn from_definition(def: &PlaybookDef, rendered_prompt: String) -> Self {
        Self {
            id: def.id.as_str().to_string(),
            title: def.title.to_string(),
            description: def.description.to_string(),
            personalize_with_competitors: def.personalize_with_competitors,
            rendered_prompt,
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct LiveScoreRequest {
    #[serde(default, alias = "articleId")]
    pub article_id: Option<String>,
    #[serde(default, alias = "productId")]
    pub product_id: Option<String>,
    #[serde(default)]
    pub keyword: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub slug: String,
    #[serde(default, alias = "metaDescription")]
    pub meta_description: String,
    #[serde(default, alias = "contentMarkdown")]
    pub content_markdown: String,
    #[serde(default, alias = "imageAlt")]
    pub image_alt: Option<String>,
    #[serde(default, alias = "hasCoverImage")]
    pub has_cover_image: Option<bool>,
    #[serde(default, alias = "siteDomains")]
    pub site_domains: Vec<String>,
    #[serde(default, alias = "competitorDomains")]
    pub competitor_domains: Vec<String>,
    #[serde(default, alias = "targetInternalLinks")]
    pub target_internal_links: Option<usize>,
    #[serde(default, alias = "targetWordCountFloor")]
    pub target_word_count_floor: Option<usize>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UpsertFactInput {
    pub id: Option<String>,
    #[serde(alias = "productId")]
    pub product_id: String,
    pub category: String,
    #[serde(alias = "claimText")]
    pub claim_text: String,
    #[serde(default = "default_true")]
    pub enabled: bool,
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SendKeywordChatRequest {
    #[serde(alias = "productId")]
    pub product_id: String,
    #[serde(default, alias = "conversationId")]
    pub conversation_id: Option<String>,
    #[serde(default, alias = "playbookId")]
    pub playbook_id: Option<String>,
    #[serde(default, alias = "userMessage")]
    pub user_message: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UpsertIntegrationRequest {
    pub integration: Integration,
    #[serde(default, alias = "secretValue")]
    pub secret_value: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UpsertGscConnectionRequest {
    pub connection: GscConnection,
    #[serde(default, alias = "credentialsJson")]
    pub credentials_json: Option<String>,
}

#[derive(Clone)]
pub struct DesktopController {
    engine: OutWriterEngine,
    data_dir: PathBuf,
    scheduler_enabled: Arc<AtomicBool>,
}

impl DesktopController {
    pub fn new(engine: OutWriterEngine, data_dir: PathBuf, initial_scheduler_enabled: bool) -> Self {
        Self {
            engine,
            data_dir,
            scheduler_enabled: Arc::new(AtomicBool::new(initial_scheduler_enabled)),
        }
    }

    pub fn engine(&self) -> &OutWriterEngine {
        &self.engine
    }

    pub fn data_dir(&self) -> &PathBuf {
        &self.data_dir
    }

    pub fn is_scheduler_enabled(&self) -> bool {
        self.scheduler_enabled.load(Ordering::SeqCst)
    }

    pub fn set_scheduler_enabled_cached(&self, enabled: bool) {
        self.scheduler_enabled.store(enabled, Ordering::SeqCst);
    }

    pub async fn list_products(&self) -> Result<Vec<Product>, String> {
        self.engine
            .products()
            .list()
            .await
            .map_err(|e| e.to_string())
    }

    pub async fn upsert_product(&self, mut product: Product) -> Result<Product, String> {
        let now = now_utc_iso();
        if product.id.trim().is_empty() {
            product.id = new_uuid_v7();
        }
        if product.created_at.trim().is_empty() {
            product.created_at = now.clone();
        }
        product.updated_at = now;
        self.engine
            .products()
            .upsert(&product)
            .await
            .map_err(|e| e.to_string())
    }

    pub async fn delete_product(&self, product_id: &str) -> Result<(), String> {
        self.engine
            .products()
            .delete(product_id)
            .await
            .map_err(|e| e.to_string())
    }

    pub async fn export_product_bundle(
        &self,
        product_id: &str,
        output_path: Option<&str>,
    ) -> Result<WorkspaceBundle, String> {
        let bundle = export_workspace(&self.engine.pool, product_id)
            .await
            .map_err(|e| e.to_string())?;

        if let Some(raw_path) = output_path.map(str::trim).filter(|s| !s.is_empty()) {
            let path = PathBuf::from(raw_path);
            if let Some(parent) = path.parent()
                && !parent.as_os_str().is_empty()
            {
                tokio::fs::create_dir_all(parent)
                    .await
                    .map_err(|e| e.to_string())?;
            }
            let serialized = serde_json::to_string_pretty(&bundle).map_err(|e| e.to_string())?;
            tokio::fs::write(&path, serialized)
                .await
                .map_err(|e| e.to_string())?;
        }

        Ok(bundle)
    }

    pub async fn import_product_bundle(
        &self,
        bundle: Option<WorkspaceBundle>,
        file_path: Option<&str>,
    ) -> Result<MergeStats, String> {
        let resolved = match bundle {
            Some(b) => b,
            None => {
                let path = file_path
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| {
                        "import_product_bundle requires either `bundle` or `file_path`".to_string()
                    })?;
                let raw = tokio::fs::read_to_string(path)
                    .await
                    .map_err(|e| format!("failed reading workspace bundle `{path}`: {e}"))?;
                serde_json::from_str::<WorkspaceBundle>(&raw)
                    .map_err(|e| format!("invalid workspace bundle JSON: {e}"))?
            }
        };

        import_workspace(&self.engine.pool, &resolved)
            .await
            .map_err(|e| e.to_string())
    }

    pub async fn get_provider_health(
        &self,
        probe_readiness: bool,
        timeout_ms: Option<u64>,
    ) -> Result<Vec<ProviderHealth>, String> {
        let settings = self
            .engine
            .products()
            .get_machine_settings()
            .await
            .map_err(|e| e.to_string())?;
        let runner =
            LocalSubprocessRunner::from_machine_settings(&settings).map_err(|e| e.to_string())?;
        let effective_timeout = Duration::from_millis(timeout_ms.unwrap_or(5000).max(100));
        Ok(runner
            .doctor()
            .with_probe_timeout(effective_timeout)
            .with_readiness_probe(probe_readiness)
            .diagnose()
            .await)
    }

    pub async fn discover_local_models(&self, base_url: &str) -> Result<Vec<String>, String> {
        outwriter_engine::providers::discover_local_models(base_url)
            .await
            .map_err(|e| e.to_string())
    }

    pub async fn get_machine_settings(&self) -> Result<MachineSettings, String> {
        let settings = self
            .engine
            .products()
            .get_machine_settings()
            .await
            .map_err(|e| e.to_string())?;
        self.scheduler_enabled
            .store(settings.scheduler_enabled, Ordering::SeqCst);
        Ok(settings)
    }

    pub async fn update_machine_settings(
        &self,
        settings: MachineSettings,
    ) -> Result<MachineSettings, String> {
        // Validate CLI paths & concurrency before persisting so invalid overrides are rejected cleanly
        let _preflight_runner =
            LocalSubprocessRunner::from_machine_settings(&settings).map_err(|e| e.to_string())?;
        let saved = self
            .engine
            .products()
            .update_machine_settings(&settings)
            .await
            .map_err(|e| e.to_string())?;
        let reloaded_runner =
            LocalSubprocessRunner::from_machine_settings(&saved).map_err(|e| e.to_string())?;
        let reloaded_vault =
            crate::build_desktop_vault(&saved, &self.data_dir).map_err(|e| e.to_string())?;
        if self.engine.is_cli_runner_overridden() {
            self.engine.reload_vault(reloaded_vault);
        } else {
            self.engine
                .reload_runtime(Arc::new(reloaded_runner), reloaded_vault);
        }
        self.scheduler_enabled
            .store(saved.scheduler_enabled, Ordering::SeqCst);
        Ok(saved)
    }

    pub async fn toggle_background_scheduler(&self) -> Result<MachineSettings, String> {
        let current = self
            .engine
            .products()
            .get_machine_settings()
            .await
            .map_err(|e| e.to_string())?;
        let saved = self
            .engine
            .products()
            .set_scheduler_enabled(!current.scheduler_enabled)
            .await
            .map_err(|e| e.to_string())?;
        self.scheduler_enabled
            .store(saved.scheduler_enabled, Ordering::SeqCst);
        Ok(saved)
    }

    pub async fn list_competitors(&self, product_id: &str) -> Result<Vec<Competitor>, String> {
        self.engine
            .products()
            .list_competitors(product_id)
            .await
            .map_err(|e| e.to_string())
    }

    pub async fn upsert_competitor(&self, mut competitor: Competitor) -> Result<Competitor, String> {
        let now = now_utc_iso();
        if competitor.id.trim().is_empty() {
            competitor.id = new_uuid_v7();
        }
        if competitor.created_at.trim().is_empty() {
            competitor.created_at = now.clone();
        }
        competitor.updated_at = now;
        self.engine
            .products()
            .upsert_competitor(&competitor)
            .await
            .map_err(|e| e.to_string())
    }

    pub async fn delete_competitor(&self, competitor_id: &str) -> Result<(), String> {
        self.engine
            .products()
            .delete_competitor(competitor_id)
            .await
            .map_err(|e| e.to_string())
    }

    pub async fn list_target_audiences(
        &self,
        product_id: &str,
    ) -> Result<Vec<TargetAudience>, String> {
        self.engine
            .products()
            .list_target_audiences(product_id)
            .await
            .map_err(|e| e.to_string())
    }

    pub async fn upsert_target_audience(
        &self,
        mut audience: TargetAudience,
    ) -> Result<TargetAudience, String> {
        let now = now_utc_iso();
        if audience.id.trim().is_empty() {
            audience.id = new_uuid_v7();
        }
        if audience.created_at.trim().is_empty() {
            audience.created_at = now.clone();
        }
        audience.updated_at = now;
        self.engine
            .products()
            .upsert_target_audience(&audience)
            .await
            .map_err(|e| e.to_string())
    }

    pub async fn delete_target_audience(&self, audience_id: &str) -> Result<(), String> {
        self.engine
            .products()
            .delete_target_audience(audience_id)
            .await
            .map_err(|e| e.to_string())
    }

    pub async fn list_knowledge_sources(
        &self,
        product_id: &str,
    ) -> Result<Vec<KnowledgeSource>, String> {
        self.engine
            .knowledge()
            .list_sources(product_id)
            .await
            .map_err(|e| e.to_string())
    }

    pub async fn delete_knowledge_source(&self, source_id: &str) -> Result<(), String> {
        self.engine
            .knowledge()
            .delete_source(source_id)
            .await
            .map_err(|e| e.to_string())
    }

    pub async fn list_facts(
        &self,
        product_id: &str,
        category: Option<&str>,
        enabled_only: bool,
        search_query: Option<&str>,
    ) -> Result<Vec<KnowledgeFact>, String> {
        let parsed_cat = category
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(FactCategory::from_str)
            .transpose()
            .map_err(|e| e.to_string())?;

        if let Some(q) = search_query.map(str::trim).filter(|s| !s.is_empty()) {
            let mut results = self
                .engine
                .knowledge()
                .search_facts(product_id, q, enabled_only)
                .await
                .map_err(|e| e.to_string())?;
            if let Some(cat) = parsed_cat {
                results.retain(|f| f.category == cat);
            }
            Ok(results)
        } else {
            self.engine
                .knowledge()
                .list_facts(product_id, parsed_cat, enabled_only)
                .await
                .map_err(|e| e.to_string())
        }
    }

    pub async fn upsert_fact(&self, input: UpsertFactInput) -> Result<KnowledgeFact, String> {
        let category = FactCategory::from_str(input.category.trim()).map_err(|e| e.to_string())?;
        self.engine
            .knowledge()
            .upsert_manual_fact(
                &input.product_id,
                input.id.as_deref(),
                category,
                &input.claim_text,
                input.enabled,
            )
            .await
            .map_err(|e| e.to_string())
    }

    pub async fn delete_fact(&self, fact_id: &str) -> Result<(), String> {
        self.engine
            .knowledge()
            .delete_fact(fact_id)
            .await
            .map_err(|e| e.to_string())
    }

    pub async fn ingest_knowledge_source(
        &self,
        input: IngestSourceInput,
    ) -> Result<IngestSummary, String> {
        self.engine
            .knowledge()
            .ingest_source(input)
            .await
            .map_err(|e| e.to_string())
    }

    pub async fn reread_website(
        &self,
        product_id: &str,
        force: bool,
    ) -> Result<RereadSummary, String> {
        self.engine
            .knowledge()
            .reread_website(product_id, force)
            .await
            .map_err(|e| e.to_string())
    }

    pub async fn toggle_fact(
        &self,
        fact_id: &str,
        enabled: bool,
    ) -> Result<KnowledgeFact, String> {
        self.engine
            .knowledge()
            .toggle_fact(fact_id, enabled)
            .await
            .map_err(|e| e.to_string())
    }

    pub async fn list_calendar(
        &self,
        product_id: &str,
        start_date: Option<&str>,
        end_date: Option<&str>,
    ) -> Result<Vec<ScheduledKeyword>, String> {
        self.engine
            .keyword_chat()
            .list_scheduled_keywords(product_id, start_date, end_date)
            .await
            .map_err(|e| e.to_string())
    }

    pub async fn list_stored_keywords(
        &self,
        product_id: &str,
    ) -> Result<Vec<KeywordRecord>, String> {
        self.engine
            .keyword_chat()
            .list_stored_keywords(product_id)
            .await
            .map_err(|e| e.to_string())
    }

    pub async fn schedule_keywords(
        &self,
        product_id: &str,
        items: &[ScheduleKeywordInput],
    ) -> Result<ScheduleBatchResult, String> {
        self.engine
            .keyword_chat()
            .schedule_keywords(product_id, items)
            .await
            .map_err(|e| e.to_string())
    }

    pub async fn move_scheduled_keyword(
        &self,
        scheduled_keyword_id: &str,
        utc_scheduled_date: &str,
    ) -> Result<ScheduledKeyword, String> {
        self.engine
            .keyword_chat()
            .move_scheduled_keyword(scheduled_keyword_id, utc_scheduled_date)
            .await
            .map_err(|e| e.to_string())
    }

    pub async fn unschedule_keyword(
        &self,
        scheduled_keyword_id: &str,
    ) -> Result<KeywordRecord, String> {
        self.engine
            .keyword_chat()
            .unschedule_keyword(scheduled_keyword_id)
            .await
            .map_err(|e| e.to_string())
    }

    pub async fn update_scheduled_keyword_answers(
        &self,
        scheduled_keyword_id: &str,
        quality_answers_json: &str,
    ) -> Result<ScheduledKeyword, String> {
        self.engine
            .keyword_chat()
            .update_quality_answers(scheduled_keyword_id, quality_answers_json)
            .await
            .map_err(|e| e.to_string())
    }

    pub async fn list_playbooks(
        &self,
        product_id: Option<&str>,
    ) -> Result<Vec<PlaybookDto>, String> {
        let competitor_names: Vec<String> = match product_id.map(str::trim).filter(|s| !s.is_empty())
        {
            Some(pid) => self
                .engine
                .products()
                .list_competitors(pid)
                .await
                .map_err(|e| e.to_string())?
                .into_iter()
                .map(|c| c.name)
                .collect(),
            None => Vec::new(),
        };

        Ok(all_playbooks()
            .iter()
            .map(|def| {
                let rendered = render_playbook_prompt(def.id, &competitor_names);
                PlaybookDto::from_definition(def, rendered)
            })
            .collect())
    }

    pub async fn list_chat_conversations(
        &self,
        product_id: &str,
    ) -> Result<Vec<KeywordChatConversation>, String> {
        self.engine
            .keyword_chat()
            .list_conversations(product_id)
            .await
            .map_err(|e| e.to_string())
    }

    pub async fn get_chat_messages(
        &self,
        conversation_id: &str,
    ) -> Result<Vec<KeywordChatMessage>, String> {
        self.engine
            .keyword_chat()
            .list_messages(conversation_id)
            .await
            .map_err(|e| e.to_string())
    }

    pub async fn send_keyword_chat<F>(
        &self,
        req: SendKeywordChatRequest,
        on_event: F,
    ) -> Result<ChatTurnResult, String>
    where
        F: Fn(KeywordChatEventPayload) + Send + Sync + 'static,
    {
        let playbook_id = req
            .playbook_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(PlaybookId::from_str)
            .transpose()
            .map_err(|e| e.to_string())?;

        let (resolved_conversation_id, effective_user_message) = match req
            .conversation_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            Some(existing_cid) => (existing_cid.to_string(), req.user_message),
            None => {
                if req.user_message.trim().is_empty() && playbook_id.is_none() {
                    return Err("user_message cannot be empty without a playbook_id".to_string());
                }
                // Pre-create conversation row so every streamed Token/ToolStart event carries the authoritative conversation_id
                let _product = self
                    .engine
                    .products()
                    .get(&req.product_id)
                    .await
                    .map_err(|e| e.to_string())?;
                let competitors = self
                    .engine
                    .products()
                    .list_competitors(&req.product_id)
                    .await
                    .map_err(|e| e.to_string())?;
                let competitor_names: Vec<String> =
                    competitors.into_iter().map(|c| c.name).collect();

                let cid = new_uuid_v7();
                let now = now_utc_iso();
                let title: String = if let Some(pb) = playbook_id {
                    format!("pSEO Playbook: {}", pb.as_str())
                } else {
                    req.user_message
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
                .bind(&req.product_id)
                .bind(&title)
                .bind(playbook_id.map(|p| p.as_str().to_string()))
                .bind(&now)
                .bind(&now)
                .execute(&self.engine.pool)
                .await
                .map_err(|e| e.to_string())?;

                let user_msg = if !req.user_message.trim().is_empty()
                    && let Some(pb) = playbook_id
                {
                    format!(
                        "{}\n\nAdditional user instructions: {}",
                        render_playbook_prompt(pb, &competitor_names),
                        req.user_message.trim()
                    )
                } else {
                    req.user_message
                };

                (cid, user_msg)
            }
        };

        let (tx, mut rx) = mpsc::channel::<ChatStreamEvent>(128);
        let product_id_for_ev = req.product_id.clone();
        let conv_id_for_ev = resolved_conversation_id.clone();

        let forward_task = tokio::spawn(async move {
            while let Some(event) = rx.recv().await {
                let cid = match &event {
                    ChatStreamEvent::Done(turn) => turn.conversation_id.clone(),
                    _ => conv_id_for_ev.clone(),
                };
                on_event(KeywordChatEventPayload {
                    product_id: product_id_for_ev.clone(),
                    conversation_id: cid,
                    event,
                });
            }
        });

        let result = self
            .engine
            .keyword_chat()
            .send_message(
                SendChatMessageInput {
                    product_id: req.product_id,
                    conversation_id: Some(resolved_conversation_id),
                    playbook_id,
                    user_message: effective_user_message,
                },
                Some(tx),
            )
            .await
            .map_err(|e| e.to_string());

        let _ = forward_task.await;
        result
    }

    pub async fn sync_link_targets(
        &self,
        product_id: &str,
        include_portfolio: bool,
        sitemap_url_override: Option<&str>,
    ) -> Result<SitemapSyncSummary, String> {
        let svc = self.engine.link_targets();
        let res = if let Some(url) = sitemap_url_override.map(str::trim).filter(|s| !s.is_empty()) {
            svc.sync_sitemap_url(product_id, url).await
        } else if include_portfolio {
            svc.sync_portfolio_sitemaps(product_id).await
        } else {
            svc.sync_sitemap(product_id).await
        };
        res.map_err(|e| e.to_string())
    }

    pub async fn list_link_targets(&self, product_id: &str) -> Result<Vec<LinkTarget>, String> {
        self.engine
            .link_targets()
            .list_targets(product_id)
            .await
            .map_err(|e| e.to_string())
    }

    pub async fn upsert_link_target(
        &self,
        input: ManualLinkTargetInput,
    ) -> Result<LinkTarget, String> {
        self.engine
            .link_targets()
            .upsert_manual(input)
            .await
            .map_err(|e| e.to_string())
    }

    pub async fn toggle_link_target_priority(
        &self,
        target_id: &str,
        is_prioritized: bool,
    ) -> Result<LinkTarget, String> {
        self.engine
            .link_targets()
            .set_prioritized(target_id, is_prioritized)
            .await
            .map_err(|e| e.to_string())
    }

    pub async fn delete_link_target(&self, target_id: &str) -> Result<(), String> {
        let res = sqlx::query("DELETE FROM link_targets WHERE id = ?")
            .bind(target_id.trim())
            .execute(&self.engine.pool)
            .await
            .map_err(|e| e.to_string())?;
        if res.rows_affected() == 0 {
            return Err(format!("link target not found: {target_id}"));
        }
        Ok(())
    }

    pub async fn generate_article_now<F>(
        &self,
        scheduled_keyword_id: &str,
        on_progress: F,
    ) -> Result<Article, String>
    where
        F: Fn(PipelineProgress) + Send + Sync + 'static,
    {
        let (tx, mut rx) = mpsc::channel::<PipelineProgress>(32);
        let forward_task = tokio::spawn(async move {
            while let Some(prog) = rx.recv().await {
                on_progress(prog);
            }
        });

        let result = self
            .engine
            .articles()
            .generate_for_scheduled(scheduled_keyword_id, Some(tx))
            .await
            .map_err(|e| e.to_string());

        let _ = forward_task.await;
        result
    }

    pub async fn list_articles(&self, product_id: &str) -> Result<Vec<Article>, String> {
        self.engine
            .articles()
            .list_articles(product_id)
            .await
            .map_err(|e| e.to_string())
    }

    pub async fn get_article(&self, article_id: &str) -> Result<Article, String> {
        self.engine
            .articles()
            .get_article(article_id)
            .await
            .map_err(|e| e.to_string())
    }

    pub async fn list_article_revisions(
        &self,
        article_id: &str,
    ) -> Result<Vec<ArticleRevision>, String> {
        self.engine
            .articles()
            .list_revisions(article_id)
            .await
            .map_err(|e| e.to_string())
    }

    pub async fn save_article_edits(
        &self,
        article_id: &str,
        input: SaveArticleEditsInput,
    ) -> Result<Article, String> {
        self.engine
            .articles()
            .save_article_edits(article_id, input)
            .await
            .map_err(|e| e.to_string())
    }

    pub async fn score_article_live(
        &self,
        req: LiveScoreRequest,
    ) -> Result<SeoScoreReport, String> {
        let loaded_article = match req.article_id.as_deref().map(str::trim).filter(|s| !s.is_empty())
        {
            Some(aid) => self.engine.articles().get_article(aid).await.ok(),
            None => None,
        };

        let resolved_product_id = req
            .product_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string)
            .or_else(|| loaded_article.as_ref().map(|a| a.product_id.clone()));

        let mut site_urls = req.site_domains.clone();
        let mut comp_urls = req.competitor_domains.clone();
        let mut default_internal_links = 3_usize;

        if let Some(ref pid) = resolved_product_id
            && let Ok(product) = self.engine.products().get(pid).await
        {
            default_internal_links =
                usize::try_from(product.internal_links_count.max(0)).unwrap_or(3);
            if !product.website_url.trim().is_empty() {
                site_urls.push(product.website_url.clone());
            }
            if let Ok(all_products) = self.engine.products().list().await {
                for p in all_products {
                    if p.id != product.id && !p.website_url.trim().is_empty() {
                        site_urls.push(p.website_url);
                    }
                }
            }
            if let Ok(competitors) = self.engine.products().list_competitors(&product.id).await {
                comp_urls.extend(competitors.into_iter().map(|c| c.domain));
            }
        }

        let target_len = match loaded_article
            .as_ref()
            .and_then(|a| a.scheduled_keyword_id.as_deref())
        {
            Some(sid) => self
                .engine
                .articles()
                .get_scheduled_keyword(sid)
                .await
                .map(|sk| sk.target_length)
                .unwrap_or(TargetLength::Auto),
            None => TargetLength::Auto,
        };

        let effective_keyword = if !req.keyword.trim().is_empty() {
            req.keyword.as_str()
        } else {
            loaded_article
                .as_ref()
                .map(|a| a.keyword.as_str())
                .unwrap_or("")
        };
        let effective_title = if !req.title.trim().is_empty() {
            req.title.as_str()
        } else {
            loaded_article
                .as_ref()
                .map(|a| a.title.as_str())
                .unwrap_or("")
        };
        let effective_slug = if !req.slug.trim().is_empty() {
            req.slug.as_str()
        } else {
            loaded_article
                .as_ref()
                .map(|a| a.slug.as_str())
                .unwrap_or("")
        };
        let effective_meta = if !req.meta_description.trim().is_empty() {
            req.meta_description.as_str()
        } else {
            loaded_article
                .as_ref()
                .map(|a| a.meta_description.as_str())
                .unwrap_or("")
        };
        let effective_body = if !req.content_markdown.trim().is_empty() {
            req.content_markdown.as_str()
        } else {
            loaded_article
                .as_ref()
                .map(|a| a.content_markdown.as_str())
                .unwrap_or("")
        };
        let effective_alt = req
            .image_alt
            .as_deref()
            .or_else(|| loaded_article.as_ref().map(|a| a.image_alt.as_str()));
        let has_cover = req.has_cover_image.unwrap_or_else(|| {
            loaded_article
                .as_ref()
                .is_some_and(|a| a.image_url.is_some() || a.image_local_path.is_some())
                || effective_alt.is_some_and(|alt| !alt.trim().is_empty())
        });

        let site_refs: Vec<&str> = site_urls.iter().map(String::as_str).collect();
        let comp_refs: Vec<&str> = comp_urls.iter().map(String::as_str).collect();

        Ok(score_article(&ScoreInput {
            keyword: effective_keyword,
            title: effective_title,
            slug: effective_slug,
            meta_description: effective_meta,
            body_markdown: effective_body,
            cover_image_alt: effective_alt,
            has_cover_image: has_cover,
            site_domains: &site_refs,
            competitor_domains: &comp_refs,
            target_internal_links: req.target_internal_links.unwrap_or(default_internal_links),
            target_word_count_floor: req
                .target_word_count_floor
                .unwrap_or_else(|| ScoreInput::word_floor_for(target_len)),
        }))
    }

    pub fn lint_slop_live(
        &self,
        title: &str,
        meta_description: &str,
        content_markdown: &str,
    ) -> Result<SlopLintReport, String> {
        Ok(lint_slop(title, meta_description, content_markdown))
    }

    pub async fn regenerate_cover(
        &self,
        article_id: &str,
        style: Option<&str>,
    ) -> Result<Article, String> {
        let article = self
            .engine
            .articles()
            .get_article(article_id)
            .await
            .map_err(|e| e.to_string())?;
        let product = self
            .engine
            .products()
            .get(&article.product_id)
            .await
            .map_err(|e| e.to_string())?;

        let product_default_style = CoverStyle::from_str(&product.featured_image_style)
            .unwrap_or(CoverStyle::Signature);
        let explicit_style = match style.map(str::trim).filter(|s| !s.is_empty()) {
            Some(explicit) => Some(CoverStyle::from_str(explicit).map_err(|e| e.to_string())?),
            None => None,
        };
        let cover_style = explicit_style.unwrap_or(product_default_style);
        let use_custom_preset = explicit_style.is_none_or(|s| s == product_default_style);

        let (style_prompt, artwork_svg_override) = if use_custom_preset
            && let Some(preset_id) = product
                .custom_featured_preset_id
                .as_deref()
                .filter(|s| !s.trim().is_empty())
        {
            let row = sqlx::query(
                "SELECT style_prompt, svg_layout_template
                 FROM image_presets
                 WHERE id = ? AND product_id = ? AND preset_kind = ?",
            )
            .bind(preset_id)
            .bind(&product.id)
            .bind(ImagePresetKind::Cover.as_str())
            .fetch_optional(&self.engine.pool)
            .await
            .map_err(|e| e.to_string())?;

            if let Some(r) = row {
                let prompt: String = r.try_get("style_prompt").map_err(|e| e.to_string())?;
                let tpl: String = r.try_get("svg_layout_template").map_err(|e| e.to_string())?;
                (
                    (!prompt.trim().is_empty()).then(|| prompt.trim().to_string()),
                    (!tpl.trim().is_empty()).then(|| tpl.trim().to_string()),
                )
            } else {
                (None, None)
            }
        } else {
            (None, None)
        };

        let product_design_tokens = BrandDesignTokens::from_product(&product);
        let product_design_md =
            (!product.design_md.trim().is_empty()).then(|| product.design_md.clone());
        let is_dark_cover = matches!(cover_style, CoverStyle::Signature | CoverStyle::Blueprint);
        let brand_logo =
            load_product_brand_logo(&self.data_dir.join("assets"), &product, is_dark_cover);

        let visual = self
            .engine
            .image_provider
            .generate_cover(&CoverImageRequest {
                title: article.title.clone(),
                keyword: article.keyword.clone(),
                style: cover_style,
                brand_name: product.name.clone(),
                brand_color: product.brand_color.clone(),
                style_prompt,
                artwork_svg_override,
                design_md: product_design_md,
                design_tokens: product_design_tokens,
                logo: brand_logo,
            })
            .await
            .map_err(|e| e.to_string())?;

        let store: Arc<dyn AssetStore> = {
            let cfg_raw = product.asset_store_config_json.trim();
            if !cfg_raw.is_empty()
                && cfg_raw != "{}"
                && let Ok(s3_cfg) = serde_json::from_str::<S3AssetStoreConfig>(cfg_raw)
                && !s3_cfg.endpoint_url.trim().is_empty()
                && !s3_cfg.bucket.trim().is_empty()
                && !s3_cfg.public_base_url.trim().is_empty()
            {
                let s3_store = S3CompatibleAssetStore::from_vault(s3_cfg, &self.engine.vault)
                    .map_err(|e| e.to_string())?;
                Arc::new(s3_store)
            } else {
                self.engine.asset_store.clone()
            }
        };

        let cover_key = format!("{}-{}-cover.webp", article.slug, cover_style.as_str());
        let stored_cover = store
            .put_visual_webp(&cover_key, &visual)
            .await
            .map_err(|e| e.to_string())?;

        self.engine
            .articles()
            .save_article_edits(
                article_id,
                SaveArticleEditsInput {
                    image_url: Some(stored_cover.public_url),
                    image_local_path: stored_cover
                        .local_path
                        .map(|p| p.to_string_lossy().into_owned()),
                    reason: format!("regenerate_cover:{}", cover_style.as_str()),
                    ..Default::default()
                },
            )
            .await
            .map_err(|e| e.to_string())
    }

    pub async fn publish_article(
        &self,
        article_id: &str,
        integration_id: Option<&str>,
        mode: Option<&str>,
        force: Option<bool>,
    ) -> Result<PublishReceipt, String> {
        let parsed_mode = PublishMode::from_str(mode.unwrap_or("create").trim())
            .map_err(|e| e.to_string())?;
        self.engine
            .publishers()
            .publish_article_with_options(
                article_id,
                integration_id,
                parsed_mode,
                force.unwrap_or(false),
            )
            .await
            .map_err(|e| e.to_string())
    }

    pub async fn reaudit_article_facts(&self, article_id: &str) -> Result<Article, String> {
        self.engine
            .articles()
            .reaudit_article_facts(article_id)
            .await
            .map_err(|e| e.to_string())
    }

    pub async fn transition_article_status(
        &self,
        article_id: &str,
        status: &str,
    ) -> Result<Article, String> {
        let parsed = ArticleStatus::from_str(status.trim()).map_err(|e| e.to_string())?;
        self.engine
            .articles()
            .transition_article_status(article_id, parsed)
            .await
            .map_err(|e| e.to_string())
    }

    pub async fn set_keyword_human_review_hold(
        &self,
        scheduled_id: &str,
        hold: bool,
    ) -> Result<ScheduledKeyword, String> {
        self.engine
            .keyword_chat()
            .set_scheduled_keyword_human_review_hold(scheduled_id, hold)
            .await
            .map_err(|e| e.to_string())
    }

    pub async fn upload_product_logo(
        &self,
        product_id: &str,
        variant: &str,
        filename: &str,
        data_base64: &str,
    ) -> Result<Product, String> {
        let norm_variant = match variant.trim().to_ascii_lowercase().as_str() {
            "light" => "light",
            "dark" => "dark",
            other => return Err(format!("invalid logo variant: {other}")),
        };
        let ext = PathBuf::from(filename.trim())
            .extension()
            .and_then(|e| e.to_str())
            .map(|s| s.to_ascii_lowercase())
            .ok_or_else(|| "logo filename must include an extension (.svg, .png, .webp)".to_string())?;
        if !matches!(ext.as_str(), "svg" | "png" | "webp") {
            return Err(format!("unsupported logo format `.{ext}` (allowed: .svg, .png, .webp)"));
        }

        let clean_b64 = data_base64
            .trim()
            .split_once(";base64,")
            .map(|(_, data)| data)
            .unwrap_or(data_base64.trim());
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(clean_b64)
            .map_err(|e| format!("invalid base64 logo payload: {e}"))?;
        if bytes.is_empty() {
            return Err("logo file cannot be empty".to_string());
        }
        if bytes.len() > 2 * 1024 * 1024 {
            return Err("logo file exceeds 2 MB limit".to_string());
        }

        if ext == "svg" {
            validate_svg_logo_bytes(&bytes).map_err(|e| e.to_string())?;
        }

        let mut product = self
            .engine
            .products()
            .get(product_id)
            .await
            .map_err(|e| e.to_string())?;

        let logos_dir = self.data_dir.join("assets").join("logos");
        tokio::fs::create_dir_all(&logos_dir)
            .await
            .map_err(|e| format!("failed creating logos directory: {e}"))?;
        let dest_name = format!("{}-{}.{}", product.id, norm_variant, ext);
        let dest_path = logos_dir.join(&dest_name);
        tokio::fs::write(&dest_path, &bytes)
            .await
            .map_err(|e| format!("failed saving logo file: {e}"))?;

        let rel_ref = format!("./assets/logos/{dest_name}");
        if norm_variant == "light" {
            product.logo_light_path = Some(rel_ref);
        } else {
            product.logo_dark_path = Some(rel_ref);
        }
        product.updated_at = now_utc_iso();
        self.engine
            .products()
            .update(&product)
            .await
            .map_err(|e| e.to_string())
    }

    pub async fn delete_product_logo(
        &self,
        product_id: &str,
        variant: &str,
    ) -> Result<Product, String> {
        let norm_variant = match variant.trim().to_ascii_lowercase().as_str() {
            "light" => "light",
            "dark" => "dark",
            other => return Err(format!("invalid logo variant: {other}")),
        };
        let mut product = self
            .engine
            .products()
            .get(product_id)
            .await
            .map_err(|e| e.to_string())?;
        let existing_ref = if norm_variant == "light" {
            product.logo_light_path.take()
        } else {
            product.logo_dark_path.take()
        };
        if let Some(rel) = existing_ref
            && let Some(file_name) = PathBuf::from(&rel).file_name().and_then(|n| n.to_str())
        {
            let _ = tokio::fs::remove_file(self.data_dir.join("assets").join("logos").join(file_name)).await;
        }
        product.updated_at = now_utc_iso();
        self.engine
            .products()
            .update(&product)
            .await
            .map_err(|e| e.to_string())
    }

    pub async fn get_scalable_pages_overview(
        &self,
        product_id: &str,
    ) -> Result<ScalablePagesOverview, String> {
        self.engine
            .scalable()
            .get_overview(product_id)
            .await
            .map_err(|e| e.to_string())
    }

    pub async fn update_scalable_hub_config(
        &self,
        product_id: &str,
        hub_id: &str,
        config: ScalableHubConfig,
    ) -> Result<Product, String> {
        let parsed = ContentCollection::from_str(hub_id).map_err(|e| e.to_string())?;
        self.engine
            .scalable()
            .update_hub_config(product_id, parsed, config)
            .await
            .map_err(|e| e.to_string())
    }

    pub async fn quick_add_scalable_pages(
        &self,
        req: QuickAddScalablePagesRequest,
    ) -> Result<QuickAddScalablePagesResult, String> {
        self.engine
            .scalable()
            .quick_add_pages(&req)
            .await
            .map_err(|e| e.to_string())
    }

    pub async fn verify_cms_schema(
        &self,
        product_id: &str,
        hub_id: &str,
        integration_id: Option<&str>,
        cms_collection_override: Option<&str>,
    ) -> Result<CmsSchemaCheckReport, String> {
        let parsed = ContentCollection::from_str(hub_id).map_err(|e| e.to_string())?;
        self.engine
            .publishers()
            .verify_hub_schema(product_id, parsed, integration_id, cms_collection_override)
            .await
            .map_err(|e| e.to_string())
    }

    pub async fn create_manual_improvement_task(
        &self,
        product_id: &str,
        page_url: &str,
    ) -> Result<ImprovementTask, String> {
        self.engine
            .improvements()
            .create_manual_improvement_task(product_id, page_url)
            .await
            .map_err(|e| e.to_string())
    }

    pub async fn read_local_asset_data_url(
        &self,
        asset_ref: &str,
    ) -> Result<Option<String>, String> {
        let trimmed = asset_ref.trim();
        if trimmed.is_empty()
            || trimmed.starts_with("https://")
            || trimmed.starts_with("http://")
            || trimmed.starts_with("data:image/")
        {
            return Ok(None);
        }

        let assets_dir = self.data_dir.join("assets");
        let canonical_assets_dir = match tokio::fs::canonicalize(&assets_dir).await {
            Ok(dir) => dir,
            Err(_) => return Ok(None),
        };

        let candidate_raw = PathBuf::from(trimmed);
        let file_name = match candidate_raw.file_name().and_then(|n| n.to_str()) {
            Some(name) if !name.is_empty() && name != "." && name != ".." => name,
            _ => return Err("invalid local asset reference".to_string()),
        };

        // Reject explicit parent-dir traversal attempts
        if candidate_raw
            .components()
            .any(|c| matches!(c, std::path::Component::ParentDir))
        {
            return Err("path traversal is not permitted for local asset previews".to_string());
        }

        let resolved_candidate = if candidate_raw.is_absolute() {
            candidate_raw.clone()
        } else if trimmed.contains("logos/") || trimmed.contains("logos\\") {
            assets_dir.join("logos").join(file_name)
        } else {
            assets_dir.join(file_name)
        };

        let canonical_file = match tokio::fs::canonicalize(&resolved_candidate).await {
            Ok(path) => path,
            Err(_) => return Ok(None),
        };

        if !canonical_file.starts_with(&canonical_assets_dir) {
            return Err("local asset path must reside inside workspace assets directory".to_string());
        }

        let mime = match canonical_file
            .extension()
            .and_then(|e| e.to_str())
            .map(|s| s.to_ascii_lowercase())
            .as_deref()
        {
            Some("webp") => "image/webp",
            Some("png") => "image/png",
            Some("jpg" | "jpeg") => "image/jpeg",
            Some("svg") => "image/svg+xml",
            _ => return Err("unsupported local asset image extension".to_string()),
        };

        let bytes = tokio::fs::read(&canonical_file)
            .await
            .map_err(|e| format!("failed reading local asset: {e}"))?;
        let encoded = base64::engine::general_purpose::STANDARD.encode(&bytes);
        Ok(Some(format!("data:{mime};base64,{encoded}")))
    }

    pub async fn sync_product_design_system(
        &self,
        product_id: &str,
        use_cli: bool,
    ) -> Result<DesignSystemSyncResult, String> {
        let mut product = self
            .engine
            .products()
            .get(product_id)
            .await
            .map_err(|e| e.to_string())?;

        let cli_opt = use_cli.then_some(&self.engine.cli_runner);
        let (design_md, tokens) = sync_product_design_md(&product, cli_opt)
            .await
            .map_err(|e| e.to_string())?;

        let tokens_json = serde_json::to_string(&tokens).map_err(|e| e.to_string())?;
        product.design_md = design_md.clone();
        product.design_tokens_json = tokens_json;
        if product.brand_color.trim().is_empty() || product.brand_color.trim() == "#4a3fd6" {
            product.brand_color = tokens.primary_accent.clone();
        }
        product.updated_at = now_utc_iso();

        let saved_product = self
            .engine
            .products()
            .upsert(&product)
            .await
            .map_err(|e| e.to_string())?;

        // Persist standalone DESIGN.md under <data_dir>/designs/<slug>/DESIGN.md for direct agent & operator editing
        let safe_slug: String = saved_product
            .name
            .to_ascii_lowercase()
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
            .collect::<String>()
            .trim_matches('-')
            .to_string();
        let dir_slug = if safe_slug.is_empty() {
            saved_product.id.clone()
        } else {
            safe_slug
        };
        let design_dir = self.data_dir.join("designs").join(dir_slug);
        let saved_file_path = if tokio::fs::create_dir_all(&design_dir).await.is_ok() {
            let file_path = design_dir.join("DESIGN.md");
            if tokio::fs::write(&file_path, &design_md).await.is_ok() {
                Some(file_path.to_string_lossy().into_owned())
            } else {
                None
            }
        } else {
            None
        };

        Ok(DesignSystemSyncResult {
            product: saved_product,
            tokens,
            design_md,
            saved_file_path,
        })
    }

    pub async fn get_gsc_connection(
        &self,
        product_id: &str,
    ) -> Result<Option<GscConnection>, String> {
        self.engine
            .gsc()
            .get_connection(product_id)
            .await
            .map_err(|e| e.to_string())
    }

    pub async fn upsert_gsc_connection(
        &self,
        req: UpsertGscConnectionRequest,
    ) -> Result<GscConnection, String> {
        self.engine
            .gsc()
            .upsert_connection(&req.connection, req.credentials_json.as_deref())
            .await
            .map_err(|e| e.to_string())
    }

    pub async fn delete_gsc_connection(&self, product_id: &str) -> Result<(), String> {
        self.engine
            .gsc()
            .delete_connection(product_id)
            .await
            .map_err(|e| e.to_string())
    }

    pub async fn list_gsc_metrics(&self, product_id: &str) -> Result<Vec<GscPageMetric>, String> {
        self.engine
            .gsc()
            .list_page_metrics(product_id)
            .await
            .map_err(|e| e.to_string())
    }

    pub async fn sync_gsc(&self, product_id: &str) -> Result<Vec<GscPageMetric>, String> {
        self.engine
            .gsc()
            .sync_28d_metrics(product_id)
            .await
            .map_err(|e| e.to_string())
    }

    pub async fn discover_improvements(
        &self,
        product_id: &str,
    ) -> Result<Vec<ImprovementTask>, String> {
        self.engine
            .improvements()
            .discover_candidates(product_id)
            .await
            .map_err(|e| e.to_string())
    }

    pub async fn list_improvements(
        &self,
        product_id: &str,
    ) -> Result<Vec<ImprovementTask>, String> {
        self.engine
            .improvements()
            .list_tasks(product_id)
            .await
            .map_err(|e| e.to_string())
    }

    pub async fn backfill_improvement_baseline(
        &self,
        task_id: &str,
    ) -> Result<ImprovementTask, String> {
        self.engine
            .improvements()
            .backfill_baseline_markdown(task_id)
            .await
            .map_err(|e| e.to_string())
    }

    pub async fn update_improvement_baseline(
        &self,
        task_id: &str,
        markdown: &str,
    ) -> Result<ImprovementTask, String> {
        self.engine
            .improvements()
            .update_baseline_markdown(task_id, markdown)
            .await
            .map_err(|e| e.to_string())
    }

    pub async fn update_improvement_brief(
        &self,
        task_id: &str,
        brief: RewriteBrief,
    ) -> Result<ImprovementTask, String> {
        self.engine
            .improvements()
            .update_rewrite_brief(task_id, &brief)
            .await
            .map_err(|e| e.to_string())
    }

    pub async fn schedule_improvement(
        &self,
        task_id: &str,
        scheduled_for: Option<&str>,
    ) -> Result<ImprovementTask, String> {
        self.engine
            .improvements()
            .schedule_task(task_id, scheduled_for)
            .await
            .map_err(|e| e.to_string())
    }

    pub async fn generate_improvement_brief(&self, task_id: &str) -> Result<RewriteBrief, String> {
        self.engine
            .improvements()
            .generate_brief(task_id)
            .await
            .map_err(|e| e.to_string())
    }

    pub async fn execute_improvement(&self, task_id: &str) -> Result<ImprovementTask, String> {
        self.engine
            .improvements()
            .execute_rewrite(task_id)
            .await
            .map_err(|e| e.to_string())
    }

    pub async fn approve_improvement(
        &self,
        task_id: &str,
        integration_id: Option<&str>,
    ) -> Result<PublishReceipt, String> {
        self.engine
            .improvements()
            .approve_and_push_update(task_id, integration_id)
            .await
            .map_err(|e| e.to_string())
    }

    pub async fn prepare_citation_questions(
        &self,
        product_id: &str,
    ) -> Result<Vec<AiCitationQuestion>, String> {
        self.engine
            .citations()
            .prepare_questions(product_id)
            .await
            .map_err(|e| e.to_string())
    }

    pub async fn add_citation_question(
        &self,
        product_id: &str,
        question: &str,
        persona: Option<&str>,
    ) -> Result<AiCitationQuestion, String> {
        self.engine
            .citations()
            .add_question(product_id, question, persona)
            .await
            .map_err(|e| e.to_string())
    }

    pub async fn toggle_citation_question(
        &self,
        question_id: &str,
        enabled: bool,
    ) -> Result<AiCitationQuestion, String> {
        self.engine
            .citations()
            .toggle_question(question_id, enabled)
            .await
            .map_err(|e| e.to_string())
    }

    pub async fn delete_citation_question(&self, question_id: &str) -> Result<(), String> {
        self.engine
            .citations()
            .delete_question(question_id)
            .await
            .map_err(|e| e.to_string())
    }

    pub async fn list_citations(&self, product_id: &str) -> Result<CitationSummaryMatrix, String> {
        self.engine
            .citations()
            .summary_matrix(product_id)
            .await
            .map_err(|e| e.to_string())
    }

    pub async fn run_citations_now(
        &self,
        product_id: &str,
        question_id: Option<&str>,
    ) -> Result<Vec<AiCitationRun>, String> {
        let res = match question_id.map(str::trim).filter(|s| !s.is_empty()) {
            Some(qid) => self.engine.citations().run_question_across_engines(qid).await,
            None => self.engine.citations().run_all_three_engines(product_id).await,
        };
        res.map_err(|e| e.to_string())
    }

    pub async fn list_integrations(&self, product_id: &str) -> Result<Vec<Integration>, String> {
        self.engine
            .publishers()
            .list_integrations(product_id)
            .await
            .map_err(|e| e.to_string())
    }

    pub async fn upsert_integration(
        &self,
        mut req: UpsertIntegrationRequest,
    ) -> Result<Integration, String> {
        let now = now_utc_iso();
        if req.integration.id.trim().is_empty() {
            req.integration.id = new_uuid_v7();
        }
        if req.integration.created_at.trim().is_empty() {
            req.integration.created_at = now.clone();
        }
        req.integration.updated_at = now;
        self.engine
            .publishers()
            .upsert_integration(&req.integration, req.secret_value.as_deref())
            .await
            .map_err(|e| e.to_string())
    }

    pub async fn delete_integration(&self, integration_id: &str) -> Result<(), String> {
        self.engine
            .publishers()
            .delete_integration(integration_id)
            .await
            .map_err(|e| e.to_string())
    }

    pub async fn test_integration_webhook(
        &self,
        integration_id: &str,
    ) -> Result<PublishReceipt, String> {
        self.engine
            .publishers()
            .test_webhook_delivery(integration_id)
            .await
            .map_err(|e| e.to_string())
    }

    pub fn install_cli_to_path(&self) -> Result<InstallCliOutcome, String> {
        crate::path_install::install_cli_to_user_path()
    }

    pub fn save_s3_credentials(
        &self,
        product_id: &str,
        access_key_id: &str,
        secret_access_key: &str,
    ) -> Result<String, String> {
        let clean_pid = product_id.trim();
        let clean_ak = access_key_id.trim();
        let clean_sk = secret_access_key.trim();
        if clean_pid.is_empty() {
            return Err("product_id must not be empty".to_string());
        }
        if clean_ak.is_empty() || clean_sk.is_empty() {
            return Err(
                "S3 Access Key ID and Secret Access Key must both be non-empty".to_string(),
            );
        }
        let secret_ref = format!("s3_{clean_pid}");
        let payload = serde_json::to_string(&S3Credentials {
            access_key_id: clean_ak.to_string(),
            secret_access_key: clean_sk.to_string(),
        })
        .map_err(|e| e.to_string())?;
        self.engine
            .vault
            .set_secret(&secret_ref, &payload)
            .map_err(|e| e.to_string())?;
        Ok(secret_ref)
    }

    pub async fn run_scheduler_tick_now(&self) -> Result<TickSummary, String> {
        self.engine
            .scheduler()
            .tick(Utc::now())
            .await
            .map_err(|e| e.to_string())
    }
}

// =========================================================================
// Tauri IPC `#[tauri::command]` Thin Wrappers
// =========================================================================

#[tauri::command]
pub async fn list_products(state: State<'_, AppState>) -> Result<Vec<Product>, String> {
    state.controller().list_products().await
}

#[tauri::command]
pub async fn upsert_product(
    state: State<'_, AppState>,
    product: Product,
) -> Result<Product, String> {
    state.controller().upsert_product(product).await
}

#[tauri::command]
pub async fn delete_product(
    state: State<'_, AppState>,
    product_id: String,
) -> Result<(), String> {
    state.controller().delete_product(&product_id).await
}

#[tauri::command]
pub async fn export_product_bundle(
    state: State<'_, AppState>,
    product_id: String,
    output_path: Option<String>,
) -> Result<WorkspaceBundle, String> {
    state
        .controller()
        .export_product_bundle(&product_id, output_path.as_deref())
        .await
}

#[tauri::command]
pub async fn import_product_bundle(
    state: State<'_, AppState>,
    bundle: Option<WorkspaceBundle>,
    file_path: Option<String>,
) -> Result<MergeStats, String> {
    state
        .controller()
        .import_product_bundle(bundle, file_path.as_deref())
        .await
}

#[tauri::command]
pub async fn get_provider_health(
    state: State<'_, AppState>,
    probe_readiness: Option<bool>,
    timeout_ms: Option<u64>,
) -> Result<Vec<ProviderHealth>, String> {
    state
        .controller()
        .get_provider_health(probe_readiness.unwrap_or(false), timeout_ms)
        .await
}

#[tauri::command]
pub async fn get_machine_settings(state: State<'_, AppState>) -> Result<MachineSettings, String> {
    state.controller().get_machine_settings().await
}

#[tauri::command]
pub async fn update_machine_settings(
    state: State<'_, AppState>,
    settings: MachineSettings,
) -> Result<MachineSettings, String> {
    state.controller().update_machine_settings(settings).await
}

#[tauri::command]
pub async fn discover_local_models(
    state: State<'_, AppState>,
    base_url: String,
) -> Result<Vec<String>, String> {
    state.controller().discover_local_models(&base_url).await
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AppUpdateInfo {
    pub available: bool,
    pub current_version: String,
    pub version: Option<String>,
    pub body: Option<String>,
    pub pub_date: Option<String>,
}

#[tauri::command]
pub async fn check_for_app_update(app: AppHandle) -> Result<AppUpdateInfo, String> {
    use tauri_plugin_updater::UpdaterExt;

    let current_version = app.package_info().version.to_string();
    let updater = app.updater().map_err(|e| e.to_string())?;
    match updater.check().await.map_err(|e| e.to_string())? {
        Some(update) => Ok(AppUpdateInfo {
            available: true,
            current_version,
            version: Some(update.version),
            body: update.body,
            pub_date: update.date.map(|d| d.to_string()),
        }),
        None => Ok(AppUpdateInfo {
            available: false,
            current_version,
            version: None,
            body: None,
            pub_date: None,
        }),
    }
}

#[tauri::command]
pub async fn install_app_update(app: AppHandle) -> Result<bool, String> {
    use tauri_plugin_updater::UpdaterExt;

    let updater = app.updater().map_err(|e| e.to_string())?;
    if let Some(update) = updater.check().await.map_err(|e| e.to_string())? {
        update
            .download_and_install(|_, _| {}, || {})
            .await
            .map_err(|e| e.to_string())?;
        app.restart();
    }
    Ok(false)
}

#[tauri::command]
pub async fn list_competitors(
    state: State<'_, AppState>,
    product_id: String,
) -> Result<Vec<Competitor>, String> {
    state.controller().list_competitors(&product_id).await
}

#[tauri::command]
pub async fn upsert_competitor(
    state: State<'_, AppState>,
    competitor: Competitor,
) -> Result<Competitor, String> {
    state.controller().upsert_competitor(competitor).await
}

#[tauri::command]
pub async fn delete_competitor(
    state: State<'_, AppState>,
    competitor_id: String,
) -> Result<(), String> {
    state.controller().delete_competitor(&competitor_id).await
}

#[tauri::command]
pub async fn list_target_audiences(
    state: State<'_, AppState>,
    product_id: String,
) -> Result<Vec<TargetAudience>, String> {
    state.controller().list_target_audiences(&product_id).await
}

#[tauri::command]
pub async fn upsert_target_audience(
    state: State<'_, AppState>,
    audience: TargetAudience,
) -> Result<TargetAudience, String> {
    state.controller().upsert_target_audience(audience).await
}

#[tauri::command]
pub async fn delete_target_audience(
    state: State<'_, AppState>,
    audience_id: String,
) -> Result<(), String> {
    state
        .controller()
        .delete_target_audience(&audience_id)
        .await
}

#[tauri::command]
pub async fn list_knowledge_sources(
    state: State<'_, AppState>,
    product_id: String,
) -> Result<Vec<KnowledgeSource>, String> {
    state.controller().list_knowledge_sources(&product_id).await
}

#[tauri::command]
pub async fn delete_knowledge_source(
    state: State<'_, AppState>,
    source_id: String,
) -> Result<(), String> {
    state.controller().delete_knowledge_source(&source_id).await
}

#[tauri::command]
pub async fn list_facts(
    state: State<'_, AppState>,
    product_id: String,
    category: Option<String>,
    enabled_only: Option<bool>,
    search_query: Option<String>,
) -> Result<Vec<KnowledgeFact>, String> {
    state
        .controller()
        .list_facts(
            &product_id,
            category.as_deref(),
            enabled_only.unwrap_or(false),
            search_query.as_deref(),
        )
        .await
}

#[tauri::command]
pub async fn upsert_fact(
    state: State<'_, AppState>,
    input: UpsertFactInput,
) -> Result<KnowledgeFact, String> {
    state.controller().upsert_fact(input).await
}

#[tauri::command]
pub async fn delete_fact(state: State<'_, AppState>, fact_id: String) -> Result<(), String> {
    state.controller().delete_fact(&fact_id).await
}

#[tauri::command]
pub async fn ingest_knowledge_source(
    state: State<'_, AppState>,
    input: IngestSourceInput,
) -> Result<IngestSummary, String> {
    state.controller().ingest_knowledge_source(input).await
}

#[tauri::command]
pub async fn reread_website(
    state: State<'_, AppState>,
    product_id: String,
    force: Option<bool>,
) -> Result<RereadSummary, String> {
    state
        .controller()
        .reread_website(&product_id, force.unwrap_or(false))
        .await
}

#[tauri::command]
pub async fn toggle_fact(
    state: State<'_, AppState>,
    fact_id: String,
    enabled: bool,
) -> Result<KnowledgeFact, String> {
    state.controller().toggle_fact(&fact_id, enabled).await
}

#[tauri::command]
pub async fn list_calendar(
    state: State<'_, AppState>,
    product_id: String,
    start_date: Option<String>,
    end_date: Option<String>,
) -> Result<Vec<ScheduledKeyword>, String> {
    state
        .controller()
        .list_calendar(&product_id, start_date.as_deref(), end_date.as_deref())
        .await
}

#[tauri::command]
pub async fn list_stored_keywords(
    state: State<'_, AppState>,
    product_id: String,
) -> Result<Vec<KeywordRecord>, String> {
    state.controller().list_stored_keywords(&product_id).await
}

#[tauri::command]
pub async fn schedule_keywords(
    state: State<'_, AppState>,
    product_id: String,
    items: Vec<ScheduleKeywordInput>,
) -> Result<ScheduleBatchResult, String> {
    state
        .controller()
        .schedule_keywords(&product_id, &items)
        .await
}

#[tauri::command]
pub async fn move_scheduled_keyword(
    state: State<'_, AppState>,
    scheduled_keyword_id: String,
    utc_scheduled_date: String,
) -> Result<ScheduledKeyword, String> {
    state
        .controller()
        .move_scheduled_keyword(&scheduled_keyword_id, &utc_scheduled_date)
        .await
}

#[tauri::command]
pub async fn unschedule_keyword(
    state: State<'_, AppState>,
    scheduled_keyword_id: String,
) -> Result<KeywordRecord, String> {
    state
        .controller()
        .unschedule_keyword(&scheduled_keyword_id)
        .await
}

#[tauri::command]
pub async fn update_scheduled_keyword_answers(
    state: State<'_, AppState>,
    scheduled_keyword_id: String,
    quality_answers_json: String,
) -> Result<ScheduledKeyword, String> {
    state
        .controller()
        .update_scheduled_keyword_answers(&scheduled_keyword_id, &quality_answers_json)
        .await
}

#[tauri::command]
pub async fn list_playbooks(
    state: State<'_, AppState>,
    product_id: Option<String>,
) -> Result<Vec<PlaybookDto>, String> {
    state.controller().list_playbooks(product_id.as_deref()).await
}

#[tauri::command]
pub async fn list_chat_conversations(
    state: State<'_, AppState>,
    product_id: String,
) -> Result<Vec<KeywordChatConversation>, String> {
    state
        .controller()
        .list_chat_conversations(&product_id)
        .await
}

#[tauri::command]
pub async fn get_chat_messages(
    state: State<'_, AppState>,
    conversation_id: String,
) -> Result<Vec<KeywordChatMessage>, String> {
    state
        .controller()
        .get_chat_messages(&conversation_id)
        .await
}

#[tauri::command]
pub async fn send_keyword_chat(
    app: AppHandle,
    state: State<'_, AppState>,
    request: SendKeywordChatRequest,
) -> Result<ChatTurnResult, String> {
    let app_handle = app.clone();
    state
        .controller()
        .send_keyword_chat(request, move |payload| {
            let _ = app_handle.emit(EVENT_KEYWORD_CHAT, &payload);
        })
        .await
}

#[tauri::command]
pub async fn sync_link_targets(
    state: State<'_, AppState>,
    product_id: String,
    include_portfolio: Option<bool>,
    sitemap_url_override: Option<String>,
) -> Result<SitemapSyncSummary, String> {
    state
        .controller()
        .sync_link_targets(
            &product_id,
            include_portfolio.unwrap_or(false),
            sitemap_url_override.as_deref(),
        )
        .await
}

#[tauri::command]
pub async fn list_link_targets(
    state: State<'_, AppState>,
    product_id: String,
) -> Result<Vec<LinkTarget>, String> {
    state.controller().list_link_targets(&product_id).await
}

#[tauri::command]
pub async fn upsert_link_target(
    state: State<'_, AppState>,
    input: ManualLinkTargetInput,
) -> Result<LinkTarget, String> {
    state.controller().upsert_link_target(input).await
}

#[tauri::command]
pub async fn toggle_link_target_priority(
    state: State<'_, AppState>,
    target_id: String,
    is_prioritized: bool,
) -> Result<LinkTarget, String> {
    state
        .controller()
        .toggle_link_target_priority(&target_id, is_prioritized)
        .await
}

#[tauri::command]
pub async fn delete_link_target(
    state: State<'_, AppState>,
    target_id: String,
) -> Result<(), String> {
    state.controller().delete_link_target(&target_id).await
}

#[tauri::command]
pub async fn generate_article_now(
    app: AppHandle,
    state: State<'_, AppState>,
    scheduled_keyword_id: String,
) -> Result<Article, String> {
    let app_handle = app.clone();
    state
        .controller()
        .generate_article_now(&scheduled_keyword_id, move |progress| {
            let _ = app_handle.emit(EVENT_PIPELINE_PROGRESS, &progress);
        })
        .await
}

#[tauri::command]
pub async fn list_articles(
    state: State<'_, AppState>,
    product_id: String,
) -> Result<Vec<Article>, String> {
    state.controller().list_articles(&product_id).await
}

#[tauri::command]
pub async fn get_article(
    state: State<'_, AppState>,
    article_id: String,
) -> Result<Article, String> {
    state.controller().get_article(&article_id).await
}

#[tauri::command]
pub async fn list_article_revisions(
    state: State<'_, AppState>,
    article_id: String,
) -> Result<Vec<ArticleRevision>, String> {
    state
        .controller()
        .list_article_revisions(&article_id)
        .await
}

#[tauri::command]
pub async fn save_article_edits(
    state: State<'_, AppState>,
    article_id: String,
    input: SaveArticleEditsInput,
) -> Result<Article, String> {
    state
        .controller()
        .save_article_edits(&article_id, input)
        .await
}

#[tauri::command]
pub async fn score_article_live(
    state: State<'_, AppState>,
    request: LiveScoreRequest,
) -> Result<SeoScoreReport, String> {
    state.controller().score_article_live(request).await
}

#[tauri::command]
pub async fn lint_slop_live(
    state: State<'_, AppState>,
    title: String,
    meta_description: String,
    content_markdown: String,
) -> Result<SlopLintReport, String> {
    state
        .controller()
        .lint_slop_live(&title, &meta_description, &content_markdown)
}

#[tauri::command]
pub async fn regenerate_cover(
    state: State<'_, AppState>,
    article_id: String,
    style: Option<String>,
) -> Result<Article, String> {
    state
        .controller()
        .regenerate_cover(&article_id, style.as_deref())
        .await
}

#[tauri::command]
pub async fn publish_article(
    state: State<'_, AppState>,
    article_id: String,
    integration_id: Option<String>,
    mode: Option<String>,
    force: Option<bool>,
) -> Result<PublishReceipt, String> {
    state
        .controller()
        .publish_article(&article_id, integration_id.as_deref(), mode.as_deref(), force)
        .await
}

#[tauri::command]
pub async fn reaudit_article_facts(
    state: State<'_, AppState>,
    article_id: String,
) -> Result<Article, String> {
    state.controller().reaudit_article_facts(&article_id).await
}

#[tauri::command]
pub async fn transition_article_status(
    state: State<'_, AppState>,
    article_id: String,
    status: String,
) -> Result<Article, String> {
    state
        .controller()
        .transition_article_status(&article_id, &status)
        .await
}

#[tauri::command]
pub async fn upload_product_logo(
    state: State<'_, AppState>,
    product_id: String,
    variant: String,
    filename: String,
    data_base64: String,
) -> Result<Product, String> {
    state
        .controller()
        .upload_product_logo(&product_id, &variant, &filename, &data_base64)
        .await
}

#[tauri::command]
pub async fn delete_product_logo(
    state: State<'_, AppState>,
    product_id: String,
    variant: String,
) -> Result<Product, String> {
    state
        .controller()
        .delete_product_logo(&product_id, &variant)
        .await
}

#[tauri::command]
pub async fn set_keyword_human_review_hold(
    state: State<'_, AppState>,
    scheduled_id: String,
    hold: bool,
) -> Result<ScheduledKeyword, String> {
    state
        .controller()
        .set_keyword_human_review_hold(&scheduled_id, hold)
        .await
}

#[tauri::command]
pub async fn get_scalable_pages_overview(
    state: State<'_, AppState>,
    product_id: String,
) -> Result<ScalablePagesOverview, String> {
    state
        .controller()
        .get_scalable_pages_overview(&product_id)
        .await
}

#[tauri::command]
pub async fn update_scalable_hub_config(
    state: State<'_, AppState>,
    product_id: String,
    hub_id: String,
    config: ScalableHubConfig,
) -> Result<Product, String> {
    state
        .controller()
        .update_scalable_hub_config(&product_id, &hub_id, config)
        .await
}

#[tauri::command]
pub async fn quick_add_scalable_pages(
    state: State<'_, AppState>,
    req: QuickAddScalablePagesRequest,
) -> Result<QuickAddScalablePagesResult, String> {
    state.controller().quick_add_scalable_pages(req).await
}

#[tauri::command]
pub async fn verify_cms_schema(
    state: State<'_, AppState>,
    product_id: String,
    hub_id: String,
    integration_id: Option<String>,
    cms_collection_override: Option<String>,
) -> Result<CmsSchemaCheckReport, String> {
    state
        .controller()
        .verify_cms_schema(
            &product_id,
            &hub_id,
            integration_id.as_deref(),
            cms_collection_override.as_deref(),
        )
        .await
}

#[tauri::command]
pub async fn create_manual_improvement_task(
    state: State<'_, AppState>,
    product_id: String,
    page_url: String,
) -> Result<ImprovementTask, String> {
    state
        .controller()
        .create_manual_improvement_task(&product_id, &page_url)
        .await
}

#[tauri::command]
pub async fn get_gsc_connection(
    state: State<'_, AppState>,
    product_id: String,
) -> Result<Option<GscConnection>, String> {
    state.controller().get_gsc_connection(&product_id).await
}

#[tauri::command]
pub async fn upsert_gsc_connection(
    state: State<'_, AppState>,
    request: UpsertGscConnectionRequest,
) -> Result<GscConnection, String> {
    state.controller().upsert_gsc_connection(request).await
}

#[tauri::command]
pub async fn delete_gsc_connection(
    state: State<'_, AppState>,
    product_id: String,
) -> Result<(), String> {
    state.controller().delete_gsc_connection(&product_id).await
}

#[tauri::command]
pub async fn list_gsc_metrics(
    state: State<'_, AppState>,
    product_id: String,
) -> Result<Vec<GscPageMetric>, String> {
    state.controller().list_gsc_metrics(&product_id).await
}

#[tauri::command]
pub async fn sync_gsc(
    state: State<'_, AppState>,
    product_id: String,
) -> Result<Vec<GscPageMetric>, String> {
    state.controller().sync_gsc(&product_id).await
}

#[tauri::command]
pub async fn discover_improvements(
    state: State<'_, AppState>,
    product_id: String,
) -> Result<Vec<ImprovementTask>, String> {
    state.controller().discover_improvements(&product_id).await
}

#[tauri::command]
pub async fn list_improvements(
    state: State<'_, AppState>,
    product_id: String,
) -> Result<Vec<ImprovementTask>, String> {
    state.controller().list_improvements(&product_id).await
}

#[tauri::command]
pub async fn backfill_improvement_baseline(
    state: State<'_, AppState>,
    task_id: String,
) -> Result<ImprovementTask, String> {
    state
        .controller()
        .backfill_improvement_baseline(&task_id)
        .await
}

#[tauri::command]
pub async fn update_improvement_baseline(
    state: State<'_, AppState>,
    task_id: String,
    markdown: String,
) -> Result<ImprovementTask, String> {
    state
        .controller()
        .update_improvement_baseline(&task_id, &markdown)
        .await
}

#[tauri::command]
pub async fn update_improvement_brief(
    state: State<'_, AppState>,
    task_id: String,
    brief: RewriteBrief,
) -> Result<ImprovementTask, String> {
    state
        .controller()
        .update_improvement_brief(&task_id, brief)
        .await
}

#[tauri::command]
pub async fn schedule_improvement(
    state: State<'_, AppState>,
    task_id: String,
    scheduled_for: Option<String>,
) -> Result<ImprovementTask, String> {
    state
        .controller()
        .schedule_improvement(&task_id, scheduled_for.as_deref())
        .await
}

#[tauri::command]
pub async fn generate_improvement_brief(
    state: State<'_, AppState>,
    task_id: String,
) -> Result<RewriteBrief, String> {
    state
        .controller()
        .generate_improvement_brief(&task_id)
        .await
}

#[tauri::command]
pub async fn execute_improvement(
    state: State<'_, AppState>,
    task_id: String,
) -> Result<ImprovementTask, String> {
    state.controller().execute_improvement(&task_id).await
}

#[tauri::command]
pub async fn approve_improvement(
    state: State<'_, AppState>,
    task_id: String,
    integration_id: Option<String>,
) -> Result<PublishReceipt, String> {
    state
        .controller()
        .approve_improvement(&task_id, integration_id.as_deref())
        .await
}

#[tauri::command]
pub async fn prepare_citation_questions(
    state: State<'_, AppState>,
    product_id: String,
) -> Result<Vec<AiCitationQuestion>, String> {
    state
        .controller()
        .prepare_citation_questions(&product_id)
        .await
}

#[tauri::command]
pub async fn add_citation_question(
    state: State<'_, AppState>,
    product_id: String,
    question: String,
    persona: Option<String>,
) -> Result<AiCitationQuestion, String> {
    state
        .controller()
        .add_citation_question(&product_id, &question, persona.as_deref())
        .await
}

#[tauri::command]
pub async fn toggle_citation_question(
    state: State<'_, AppState>,
    question_id: String,
    enabled: bool,
) -> Result<AiCitationQuestion, String> {
    state
        .controller()
        .toggle_citation_question(&question_id, enabled)
        .await
}

#[tauri::command]
pub async fn delete_citation_question(
    state: State<'_, AppState>,
    question_id: String,
) -> Result<(), String> {
    state
        .controller()
        .delete_citation_question(&question_id)
        .await
}

#[tauri::command]
pub async fn list_citations(
    state: State<'_, AppState>,
    product_id: String,
) -> Result<CitationSummaryMatrix, String> {
    state.controller().list_citations(&product_id).await
}

#[tauri::command]
pub async fn run_citations_now(
    state: State<'_, AppState>,
    product_id: String,
    question_id: Option<String>,
) -> Result<Vec<AiCitationRun>, String> {
    state
        .controller()
        .run_citations_now(&product_id, question_id.as_deref())
        .await
}

#[tauri::command]
pub async fn list_integrations(
    state: State<'_, AppState>,
    product_id: String,
) -> Result<Vec<Integration>, String> {
    state.controller().list_integrations(&product_id).await
}

#[tauri::command]
pub async fn upsert_integration(
    state: State<'_, AppState>,
    request: UpsertIntegrationRequest,
) -> Result<Integration, String> {
    state.controller().upsert_integration(request).await
}

#[tauri::command]
pub async fn delete_integration(
    state: State<'_, AppState>,
    integration_id: String,
) -> Result<(), String> {
    state.controller().delete_integration(&integration_id).await
}

#[tauri::command]
pub async fn test_integration_webhook(
    state: State<'_, AppState>,
    integration_id: String,
) -> Result<PublishReceipt, String> {
    state
        .controller()
        .test_integration_webhook(&integration_id)
        .await
}

#[tauri::command]
pub async fn install_cli_to_path(
    state: State<'_, AppState>,
) -> Result<InstallCliOutcome, String> {
    state.controller().install_cli_to_path()
}

#[tauri::command]
pub async fn save_s3_credentials(
    state: State<'_, AppState>,
    product_id: String,
    access_key_id: String,
    secret_access_key: String,
) -> Result<String, String> {
    state
        .controller()
        .save_s3_credentials(&product_id, &access_key_id, &secret_access_key)
}

#[tauri::command]
pub async fn run_scheduler_tick_now(
    state: State<'_, AppState>,
) -> Result<TickSummary, String> {
    state.controller().run_scheduler_tick_now().await
}

#[tauri::command]
pub async fn read_local_asset_data_url(
    state: State<'_, AppState>,
    asset_ref: String,
) -> Result<Option<String>, String> {
    state.controller().read_local_asset_data_url(&asset_ref).await
}

#[tauri::command]
pub async fn sync_product_design_system(
    state: State<'_, AppState>,
    product_id: String,
    use_cli: Option<bool>,
) -> Result<DesignSystemSyncResult, String> {
    state
        .controller()
        .sync_product_design_system(&product_id, use_cli.unwrap_or(true))
        .await
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use async_trait::async_trait;
    use outwriter_engine::EngineError;
    use outwriter_engine::db::init_pool;
    use outwriter_engine::models::{
        Competitor, FactCategory, IntegrationKind, KnowledgeSourceType, TargetAudience,
        new_uuid_v7, now_utc_iso,
    };
    use outwriter_engine::providers::assets::LocalAssetStore;
    use outwriter_engine::providers::cli::{
        CliKind, CliRequest, CliResponse, CliRunner, CliStreamEvent, StageRole,
    };
    use outwriter_engine::secrets::Vault;
    use serde_json::json;
    use tokio::sync::mpsc;

    use super::*;

    struct DesktopTestCli;

    fn strong_draft_markdown(keyword: &str) -> String {
        let sentence = "Engineering teams measure contact enrichment latency, webhook retry idempotency, schema determinism, and batch throughput across production B2B pipelines.";
        let make_block = |target_words: usize| -> String {
            let mut words = Vec::new();
            while words.len() < target_words {
                words.extend(sentence.split_whitespace());
            }
            words[..target_words].join(" ")
        };

        format!(
            "## How {keyword} Works in Production\n\n\
             Teams building automated GTM systems rely on {keyword} to enrich company and contact records with deterministic latency. \
             See [AcmeAPI Webhooks](https://acmeapi.example/docs/webhooks), [AcmeAPI Pricing](https://acmeapi.example/pricing), and [AcmeAPI Batch API](https://acmeapi.example/docs/batch). \
             Standards references include [RFC 9110](https://www.rfc-editor.org/rfc/rfc9110) and [JSON Schema](https://json-schema.org/specification). {}\n\n\
             ## Endpoint Architecture and Field Provenance\n\n{}\n\n\
             ### Verification Signals\n\n{}\n\n\
             ## Latency Benchmarks and Credit Economics\n\n\
             | Endpoint | Credits | SLA |\n\
             |---|---|---|\n\
             | Contact Enrichment | 1 | 99.95% |\n\n{}\n\n\
             ## Webhook Idempotency Patterns\n\n{}\n\n\
             ## Production Rollout Checklist\n\n{}",
            make_block(230),
            make_block(260),
            make_block(130),
            make_block(260),
            make_block(280),
            make_block(280),
        )
    }

    #[async_trait]
    impl CliRunner for DesktopTestCli {
        async fn run(&self, req: CliRequest) -> Result<CliResponse, EngineError> {
            match req.role {
                StageRole::FactExtraction => Ok(CliResponse {
                    provider: CliKind::Codex,
                    text: json!([
                        {
                            "category": "offer_prices",
                            "claim_text": "Contact enrichment costs 1 credit per lookup."
                        },
                        {
                            "category": "credentials_proof",
                            "claim_text": "AcmeAPI maintains a 99.95% uptime SLA."
                        }
                    ])
                    .to_string(),
                    duration_ms: 10,
                }),
                StageRole::KeywordChat => {
                    if req.prompt.contains("buyer evaluation questions") {
                        return Ok(CliResponse {
                            provider: CliKind::Claude,
                            text: json!([
                                {
                                    "question": "What are the best B2B contact enrichment APIs for GTM engineering?",
                                    "persona": "GTM Engineers"
                                }
                            ])
                            .to_string(),
                            duration_ms: 10,
                        });
                    }
                    Ok(CliResponse {
                        provider: CliKind::Claude,
                        text: "Here are high-opportunity alternatives keywords:\n\n```outwriter-tool\n{\"tool\":\"discover_keywords\",\"keywords\":[{\"keyword\":\"apollo alternatives\",\"article_type\":\"list\",\"article_subtype\":\"roundup\",\"target_length\":\"long\",\"quality_questions\":[\"Which pricing tiers changed?\"]}]}\n```".to_string(),
                        duration_ms: 15,
                    })
                }
                StageRole::SerpResearch => Ok(CliResponse {
                    provider: CliKind::Gemini,
                    text: "Top tools include AcmeAPI (https://acmeapi.example) and Apollo, as reviewed on https://g2.com/categories/data-enrichment.".to_string(),
                    duration_ms: 12,
                }),
                StageRole::SvgDesigner => Ok(CliResponse {
                    provider: CliKind::Claude,
                    text: r##"<svg viewBox="0 0 400 400"><rect x="40" y="40" width="320" height="320" rx="24" fill="#4a3fd6" fill-opacity="0.25"/></svg>"##.to_string(),
                    duration_ms: 5,
                }),
                StageRole::FactAuditor => Ok(CliResponse {
                    provider: CliKind::Codex,
                    text: r#"{"passed":true,"violations":[]}"#.to_string(),
                    duration_ms: 8,
                }),
                StageRole::ArticleDraft => {
                    if req.prompt.contains("RewriteBrief") {
                        return Ok(CliResponse {
                            provider: CliKind::Claude,
                            text: json!({
                                "target_keyword": "contact enrichment api",
                                "secondary_queries": ["b2b enrichment sla"],
                                "diagnosis": "Needs updated SLA comparison table.",
                                "recommended_title": "Contact Enrichment API: Latency and SLA Benchmarks",
                                "recommended_meta_description": "Compare contact enrichment api latency, webhook retries, and 99.95% SLA benchmarks across modern B2B data pipelines.",
                                "sections_to_add_or_expand": ["Add SLA table"],
                                "sections_to_tighten_or_remove": [],
                                "fact_grounding_notes": ["99.95% uptime SLA"],
                                "cta_and_internal_link_plan": "Link to /docs/webhooks"
                            })
                            .to_string(),
                            duration_ms: 12,
                        });
                    }
                    if req.prompt.contains("rewriting an existing blog post") {
                        return Ok(CliResponse {
                            provider: CliKind::Claude,
                            text: json!({
                                "title": "Contact Enrichment API: Latency and SLA Benchmarks",
                                "meta_description": "Compare contact enrichment api latency, webhook retries, and 99.95% SLA benchmarks across modern B2B data pipelines.",
                                "content_markdown": strong_draft_markdown("contact enrichment api")
                            })
                            .to_string(),
                            duration_ms: 15,
                        });
                    }
                    if req.prompt.contains("Stage 2 (Grounded Outline") {
                        return Ok(CliResponse {
                            provider: CliKind::Claude,
                            text: "## Outline\n1. Architecture\n2. Economics\n3. Webhooks".to_string(),
                            duration_ms: 10,
                        });
                    }
                    let kw = "contact enrichment api";
                    Ok(CliResponse {
                        provider: CliKind::Claude,
                        text: json!({
                            "title": "Contact Enrichment API: Architecture, Credits, and Webhooks",
                            "slug": "contact-enrichment-api",
                            "meta_description": "Practical engineering guide to contact enrichment api endpoints, credit rates, webhook retries, and schema benchmarks for B2B stacks.",
                            "tags": ["api", "enrichment"],
                            "image_alt": "Contact enrichment API architecture diagram",
                            "body_markdown": strong_draft_markdown(kw),
                            "youtube_video_id": null,
                            "infographic_spec": null
                        })
                        .to_string(),
                        duration_ms: 20,
                    })
                }
                StageRole::SlopEditor => {
                    let start = req.prompt.find('{').unwrap_or(0);
                    let end = req.prompt.rfind('}').map(|i| i + 1).unwrap_or(req.prompt.len());
                    Ok(CliResponse {
                        provider: CliKind::Claude,
                        text: req.prompt[start..end].to_string(),
                        duration_ms: 10,
                    })
                }
            }
        }

        async fn stream(
            &self,
            req: CliRequest,
            tx: mpsc::Sender<CliStreamEvent>,
        ) -> Result<CliResponse, EngineError> {
            let resp = self.run(req).await?;
            let _ = tx
                .send(CliStreamEvent::Token(
                    "Here are high-opportunity ".to_string(),
                ))
                .await;
            let _ = tx.send(CliStreamEvent::Done(resp.clone())).await;
            Ok(resp)
        }
    }

    #[test]
    fn ipc_event_and_dto_payloads_roundtrip_json_cleanly() {
        let ev = KeywordChatEventPayload {
            product_id: "prod-1".to_string(),
            conversation_id: "conv-1".to_string(),
            event: ChatStreamEvent::Token("hello".to_string()),
        };
        let encoded = serde_json::to_value(&ev).unwrap();
        assert_eq!(encoded["conversation_id"], "conv-1");
        assert_eq!(encoded["event"]["type"], "token");
        assert_eq!(encoded["event"]["data"], "hello");
        let decoded: KeywordChatEventPayload = serde_json::from_value(encoded).unwrap();
        assert_eq!(decoded, ev);

        // Verify camelCase alias support on LiveScoreRequest
        let score_req: LiveScoreRequest = serde_json::from_value(json!({
            "articleId": "art-1",
            "productId": "prod-1",
            "keyword": "contact enrichment api",
            "title": "Contact Enrichment API Guide",
            "slug": "contact-enrichment-api",
            "metaDescription": "Meta description",
            "contentMarkdown": "## Heading",
            "hasCoverImage": true
        }))
        .unwrap();
        assert_eq!(score_req.article_id.as_deref(), Some("art-1"));
        assert_eq!(score_req.has_cover_image, Some(true));
    }

    #[tokio::test]
    async fn desktop_controller_executes_ipc_workflows_and_streams_events() {
        let dir = tempfile::tempdir().unwrap();
        let pool = init_pool(&dir.path().join("outwriter.db")).await.unwrap();
        let vault = Vault::new_file(dir.path().join("secrets.vault"), b"desktop-test-key-32b");
        let assets = Arc::new(LocalAssetStore::new(
            dir.path().join("assets"),
            "https://assets.acmeapi.example/blog",
        ));
        let engine = OutWriterEngine::new(pool, vault)
            .with_cli_runner(Arc::new(DesktopTestCli))
            .with_asset_store(assets);
        let controller = DesktopController::new(engine, dir.path().to_path_buf(), false);

        // 1. Product CRUD + Workspace bundle export/import + MachineSettings atomic scheduler sync
        let prod = Product::new_default("AcmeAPI", "https://acmeapi.example");
        let saved_prod = controller.upsert_product(prod).await.unwrap();
        assert_eq!(controller.list_products().await.unwrap().len(), 1);

        assert!(!controller.is_scheduler_enabled());
        let toggled_settings = controller.toggle_background_scheduler().await.unwrap();
        assert!(toggled_settings.scheduler_enabled);
        assert!(controller.is_scheduler_enabled());

        // 2. Competitors, Audiences, Playbooks
        let comp = Competitor {
            id: new_uuid_v7(),
            product_id: saved_prod.id.clone(),
            name: "Apollo".to_string(),
            domain: "apollo.io".to_string(),
            created_at: now_utc_iso(),
            updated_at: now_utc_iso(),
        };
        controller.upsert_competitor(comp).await.unwrap();
        let aud = TargetAudience {
            id: new_uuid_v7(),
            product_id: saved_prod.id.clone(),
            persona_name: "GTM Engineers".to_string(),
            description: "Engineers building B2B data pipelines".to_string(),
            created_at: now_utc_iso(),
            updated_at: now_utc_iso(),
        };
        controller.upsert_target_audience(aud).await.unwrap();

        let playbooks = controller
            .list_playbooks(Some(&saved_prod.id))
            .await
            .unwrap();
        assert_eq!(playbooks.len(), 7);
        assert!(
            playbooks
                .iter()
                .any(|p| p.id == "alternatives" && p.rendered_prompt.contains("Apollo"))
        );

        // 3. Knowledge ingestion & facts toggle / search / manual upsert
        let ingest = controller
            .ingest_knowledge_source(IngestSourceInput {
                id: None,
                product_id: saved_prod.id.clone(),
                source_type: KnowledgeSourceType::PastedText,
                title: Some("Pricing Spec".to_string()),
                url_or_path: None,
                raw_text: Some(
                    "Contact enrichment costs 1 credit per lookup. AcmeAPI maintains a 99.95% uptime SLA."
                        .to_string(),
                ),
                force: false,
            })
            .await
            .unwrap();
        assert_eq!(ingest.facts_added, 2);

        let facts = controller
            .list_facts(
                &saved_prod.id,
                Some(FactCategory::OfferPrices.as_str()),
                true,
                None,
            )
            .await
            .unwrap();
        assert_eq!(facts.len(), 1);
        let toggled_fact = controller.toggle_fact(&facts[0].id, false).await.unwrap();
        assert!(!toggled_fact.enabled);
        controller.toggle_fact(&facts[0].id, true).await.unwrap();

        let fts_facts = controller
            .list_facts(&saved_prod.id, None, true, Some("uptime"))
            .await
            .unwrap();
        assert_eq!(fts_facts.len(), 1);

        // 4. Streaming Keyword Chat (with non-empty conversation_id on every streamed event)
        let chat_events: Arc<Mutex<Vec<KeywordChatEventPayload>>> =
            Arc::new(Mutex::new(Vec::new()));
        let chat_events_clone = chat_events.clone();
        let turn = controller
            .send_keyword_chat(
                SendKeywordChatRequest {
                    product_id: saved_prod.id.clone(),
                    conversation_id: None,
                    playbook_id: Some("alternatives".to_string()),
                    user_message: String::new(),
                },
                move |ev| {
                    chat_events_clone.lock().unwrap().push(ev);
                },
            )
            .await
            .unwrap();
        assert_eq!(turn.discovered_keywords.len(), 1);
        {
            let recorded = chat_events.lock().unwrap();
            assert!(
                recorded.len() >= 3,
                "expected Token, ToolStart/Keywords, and Done events, got {}",
                recorded.len()
            );
            assert!(
                recorded
                    .iter()
                    .all(|e| e.conversation_id == turn.conversation_id)
            );
        }
        assert_eq!(
            controller
                .list_chat_conversations(&saved_prod.id)
                .await
                .unwrap()
                .len(),
            1
        );
        assert!(
            controller
                .get_chat_messages(&turn.conversation_id)
                .await
                .unwrap()
                .len()
                >= 2
        );

        // 5. Schedule keywords, calendar, link targets, article generation with PipelineProgress events
        for (url, title) in [
            ("https://acmeapi.example/docs/webhooks", "AcmeAPI Webhooks"),
            ("https://acmeapi.example/pricing", "AcmeAPI Pricing"),
            ("https://acmeapi.example/docs/batch", "AcmeAPI Batch API"),
        ] {
            controller
                .upsert_link_target(ManualLinkTargetInput {
                    id: None,
                    product_id: saved_prod.id.clone(),
                    url: url.to_string(),
                    title: Some(title.to_string()),
                    anchor_texts: vec![title.to_string()],
                    is_prioritized: true,
                })
                .await
                .unwrap();
        }
        assert_eq!(
            controller
                .list_link_targets(&saved_prod.id)
                .await
                .unwrap()
                .len(),
            3
        );

        let batch = controller
            .schedule_keywords(
                &saved_prod.id,
                &[ScheduleKeywordInput::new(
                    "contact enrichment api",
                    "2026-12-30",
                )],
            )
            .await
            .unwrap();
        let sched_id = batch.scheduled[0].id.clone();

        let progress_events: Arc<Mutex<Vec<PipelineProgress>>> = Arc::new(Mutex::new(Vec::new()));
        let progress_clone = progress_events.clone();
        let article = controller
            .generate_article_now(&sched_id, move |p| {
                progress_clone.lock().unwrap().push(p);
            })
            .await
            .unwrap();
        assert!(article.seo_score >= 80);
        {
            let stages = progress_events.lock().unwrap();
            assert!(stages.iter().any(|p| p.stage_number == 1));
            assert!(stages.iter().any(|p| p.stage == "completed"));
        }

        // 6. Live score, slop lint, regenerate cover, save edits, local markdown publish
        let live_score = controller
            .score_article_live(LiveScoreRequest {
                article_id: Some(article.id.clone()),
                product_id: Some(saved_prod.id.clone()),
                keyword: article.keyword.clone(),
                title: article.title.clone(),
                slug: article.slug.clone(),
                meta_description: article.meta_description.clone(),
                content_markdown: article.content_markdown.clone(),
                image_alt: Some(article.image_alt.clone()),
                has_cover_image: Some(true),
                ..Default::default()
            })
            .await
            .unwrap();
        assert_eq!(i64::from(live_score.score), article.seo_score);

        let slop_check = controller
            .lint_slop_live(&article.title, &article.meta_description, &article.content_markdown)
            .unwrap();
        assert!(slop_check.passed);

        let regen = controller
            .regenerate_cover(&article.id, Some("blueprint"))
            .await
            .unwrap();
        assert!(regen.image_url.as_deref().unwrap().contains("blueprint"));

        let export_dir = dir.path().join("published-md");
        let now = now_utc_iso();
        let integration = controller
            .upsert_integration(UpsertIntegrationRequest {
                integration: Integration {
                    id: new_uuid_v7(),
                    product_id: saved_prod.id.clone(),
                    name: "Local Docs".to_string(),
                    kind: IntegrationKind::LocalMarkdown,
                    config_json: json!({ "output_dir": export_dir }).to_string(),
                    secret_ref: None,
                    handles_updates: true,
                    is_default: true,
                    created_at: now.clone(),
                    updated_at: now,
                },
                secret_value: None,
            })
            .await
            .unwrap();
        let non_webhook_err = controller
            .test_integration_webhook(&integration.id)
            .await
            .unwrap_err();
        assert!(non_webhook_err.contains("outrank_webhook"));
        let publish_receipt = controller
            .publish_article(&regen.id, Some(&integration.id), Some("create"), None)
            .await
            .unwrap();
        assert!(!publish_receipt.local_paths.is_empty());

        // 7. Scheduler tick subscription + manual tick trigger
        let mut tick_rx = controller.engine().scheduler().subscribe();
        let tick_summary = controller.run_scheduler_tick_now().await.unwrap();
        let broadcast_tick = tick_rx.recv().await.unwrap();
        assert_eq!(broadcast_tick.ticked_at, tick_summary.ticked_at);
        assert!(broadcast_tick.scheduler_enabled);

        // 8. Citations & workspace export/import
        controller
            .add_citation_question(
                &saved_prod.id,
                "What is the best B2B contact enrichment API?",
                Some("GTM Engineers"),
            )
            .await
            .unwrap();
        let runs = controller
            .run_citations_now(&saved_prod.id, None)
            .await
            .unwrap();
        assert_eq!(runs.len(), 3);
        let matrix = controller.list_citations(&saved_prod.id).await.unwrap();
        assert_eq!(matrix.total_questions, 1);

        let bundle_path = dir.path().join("acmeapi.outwriter.json");
        let bundle = controller
            .export_product_bundle(&saved_prod.id, bundle_path.to_str())
            .await
            .unwrap();
        assert!(bundle_path.exists());
        let merge = controller
            .import_product_bundle(None, bundle_path.to_str())
            .await
            .unwrap();
        assert_eq!(bundle.product.id, saved_prod.id);
        assert!(merge.skipped_older > 0 || merge.updated > 0 || merge.inserted == 0);

        // 9. S3 credentials vault roundtrip via save_s3_credentials
        assert!(
            controller
                .save_s3_credentials(&saved_prod.id, "", "secret")
                .is_err()
        );
        let s3_ref = controller
            .save_s3_credentials(&saved_prod.id, "AKIA_TEST_KEY", "SECRET_TEST_KEY")
            .unwrap();
        assert_eq!(s3_ref, format!("s3_{}", saved_prod.id));
        let loaded_s3 = S3CompatibleAssetStore::from_vault(
            S3AssetStoreConfig {
                endpoint_url: "https://abc123.r2.cloudflarestorage.com".to_string(),
                bucket: "acmeapi-blog-assets".to_string(),
                region: "auto".to_string(),
                public_base_url: "https://assets.acmeapi.example/blog".to_string(),
                key_prefix: Some("covers".to_string()),
                secret_ref: Some(s3_ref),
            },
            &controller.engine().vault,
        )
        .unwrap();
        assert_eq!(loaded_s3.config().bucket, "acmeapi-blog-assets");
    }

    #[tokio::test]
    async fn desktop_controller_covers_improvements_link_sync_reread_and_crud_companions() {
        use wiremock::matchers::{header, method, path};
        use wiremock::{Mock, MockServer, ResponseTemplate};

        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/"))
            .respond_with(
                ResponseTemplate::new(200)
                    .insert_header("content-type", "text/html")
                    .set_body_string(
                        "<html><head><title>AcmeAPI</title></head><body><main><h2>Pricing</h2><p>Contact enrichment costs 1 credit per lookup.</p></main></body></html>",
                    ),
            )
            .mount(&server)
            .await;

        let sitemap_xml = format!(
            r#"<?xml version="1.0" encoding="UTF-8"?>
            <urlset xmlns="http://www.sitemaps.org/schemas/sitemap/0.9">
              <url><loc>{base}/docs/webhooks</loc></url>
              <url><loc>{base}/pricing</loc></url>
            </urlset>"#,
            base = server.uri()
        );
        Mock::given(method("GET"))
            .and(path("/sitemap.xml"))
            .respond_with(ResponseTemplate::new(200).set_body_string(sitemap_xml))
            .mount(&server)
            .await;

        Mock::given(method("GET"))
            .and(path("/blog/legacy-enrichment-guide"))
            .respond_with(
                ResponseTemplate::new(200)
                    .insert_header("content-type", "text/html")
                    .set_body_string(
                        "<html><body><article><h2>Legacy Enrichment Guide</h2><p>Existing production post content.</p></article></body></html>",
                    ),
            )
            .mount(&server)
            .await;

        Mock::given(method("POST"))
            .and(path("/api/outrank"))
            .and(header("authorization", "Bearer secret-webhook-token"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "ok": true })))
            .mount(&server)
            .await;

        let dir = tempfile::tempdir().unwrap();
        let pool = init_pool(&dir.path().join("outwriter.db")).await.unwrap();
        let vault = Vault::new_file(dir.path().join("secrets.vault"), b"desktop-test-key-32b");
        let engine = OutWriterEngine::new(pool.clone(), vault).with_cli_runner(Arc::new(DesktopTestCli));
        let controller = DesktopController::new(engine, dir.path().to_path_buf(), false);

        // Machine settings & Provider Doctor
        let mut settings = controller.get_machine_settings().await.unwrap();
        settings.max_concurrent_clis = 3;
        settings.scheduler_enabled = true;
        let updated_settings = controller.update_machine_settings(settings).await.unwrap();
        assert_eq!(updated_settings.max_concurrent_clis, 3);
        assert!(controller.is_scheduler_enabled());

        let health = controller
            .get_provider_health(false, Some(400))
            .await
            .unwrap();
        assert_eq!(health.len(), 3);

        // Product + website reread + sitemap sync
        let prod = Product::new_default("AcmeAPI", &server.uri());
        let prod = controller.upsert_product(prod).await.unwrap();

        let reread = controller.reread_website(&prod.id, false).await.unwrap();
        assert!(reread.pages_ingested >= 1);
        assert!(reread.facts_added >= 1);

        let sources = controller.list_knowledge_sources(&prod.id).await.unwrap();
        assert!(!sources.is_empty());

        let manual_fact = controller
            .upsert_fact(UpsertFactInput {
                id: None,
                product_id: prod.id.clone(),
                category: "how_we_work".to_string(),
                claim_text: "All webhook deliveries include HMAC signatures.".to_string(),
                enabled: true,
            })
            .await
            .unwrap();
        controller.delete_fact(&manual_fact.id).await.unwrap();

        let sync_summary = controller
            .sync_link_targets(&prod.id, false, None)
            .await
            .unwrap();
        assert_eq!(sync_summary.targets_inserted, 2);
        let targets = controller.list_link_targets(&prod.id).await.unwrap();
        let prioritized = controller
            .toggle_link_target_priority(&targets[0].id, true)
            .await
            .unwrap();
        assert!(prioritized.is_prioritized);
        controller
            .delete_link_target(&targets[1].id)
            .await
            .unwrap();

        // Schedule -> update quality answers -> unschedule back to stored backlog
        let scheduled = controller
            .schedule_keywords(
                &prod.id,
                &[ScheduleKeywordInput::new("b2b webhook retries", "2026-12-31")],
            )
            .await
            .unwrap();
        let sid = scheduled.scheduled[0].id.clone();
        assert_eq!(
            controller
                .list_calendar(&prod.id, Some("2026-12-01"), Some("2026-12-31"))
                .await
                .unwrap()
                .len(),
            1
        );
        let updated_sched = controller
            .update_scheduled_keyword_answers(&sid, r#"{"q1":"Use exponential backoff"}"#)
            .await
            .unwrap();
        assert!(updated_sched.quality_answers_json.contains("backoff"));
        let restored = controller.unschedule_keyword(&sid).await.unwrap();
        assert_eq!(restored.keyword, "b2b webhook retries");
        assert_eq!(
            controller.list_stored_keywords(&prod.id).await.unwrap().len(),
            1
        );

        // GSC Improvement discovery -> backfill -> brief -> execute -> approve_improvement via Outrank webhook
        let legacy_url = format!("{}/blog/legacy-enrichment-guide", server.uri());
        sqlx::query(
            "INSERT INTO gsc_page_metrics (
                product_id, page_url, clicks, impressions, ctr, avg_position, top_queries_json, synced_at
             ) VALUES (?, ?, 12, 800, 0.015, 7.4, '[{\"query\":\"contact enrichment api\",\"clicks\":10,\"impressions\":600,\"ctr\":0.016,\"avg_position\":7.2}]', ?)",
        )
        .bind(&prod.id)
        .bind(&legacy_url)
        .bind(now_utc_iso())
        .execute(&pool)
        .await
        .unwrap();

        assert_eq!(controller.list_gsc_metrics(&prod.id).await.unwrap().len(), 1);
        let discovered = controller.discover_improvements(&prod.id).await.unwrap();
        assert_eq!(discovered.len(), 1);
        let task_id = discovered[0].id.clone();
        assert_eq!(controller.list_improvements(&prod.id).await.unwrap().len(), 1);

        let backfilled = controller
            .backfill_improvement_baseline(&task_id)
            .await
            .unwrap();
        assert!(
            backfilled
                .baseline_markdown
                .as_deref()
                .unwrap()
                .contains("Legacy Enrichment Guide")
        );

        let edited_base = controller
            .update_improvement_baseline(
                &task_id,
                "## Legacy Enrichment Guide\n\nUpdated baseline notes.",
            )
            .await
            .unwrap();
        assert!(
            edited_base
                .baseline_markdown
                .unwrap()
                .contains("Updated baseline")
        );

        let mut brief = controller
            .generate_improvement_brief(&task_id)
            .await
            .unwrap();
        brief.cta_and_internal_link_plan = "Link to /pricing and /docs/webhooks".to_string();
        controller
            .update_improvement_brief(&task_id, brief)
            .await
            .unwrap();
        controller
            .schedule_improvement(&task_id, Some("2026-12-31"))
            .await
            .unwrap();
        let rewritten = controller.execute_improvement(&task_id).await.unwrap();
        assert!(rewritten.rewritten_markdown.is_some());

        let webhook_endpoint = format!("{}/api/outrank", server.uri());
        let now = now_utc_iso();
        let webhook_int = controller
            .upsert_integration(UpsertIntegrationRequest {
                integration: Integration {
                    id: new_uuid_v7(),
                    product_id: prod.id.clone(),
                    name: "Outrank Webhook".to_string(),
                    kind: IntegrationKind::OutrankWebhook,
                    config_json: json!({ "endpoint_url": webhook_endpoint }).to_string(),
                    secret_ref: None,
                    handles_updates: true,
                    is_default: true,
                    created_at: now.clone(),
                    updated_at: now,
                },
                secret_value: Some("secret-webhook-token".to_string()),
            })
            .await
            .unwrap();
        assert_eq!(controller.list_integrations(&prod.id).await.unwrap().len(), 1);

        let approve_receipt = controller
            .approve_improvement(&task_id, Some(&webhook_int.id))
            .await
            .unwrap();
        assert_eq!(approve_receipt.status_code, Some(200));

        // Citation question preparation, toggle, delete + entity cleanup
        let prepared_qs = controller
            .prepare_citation_questions(&prod.id)
            .await
            .unwrap();
        assert_eq!(prepared_qs.len(), 1);
        let toggled_q = controller
            .toggle_citation_question(&prepared_qs[0].id, false)
            .await
            .unwrap();
        assert!(!toggled_q.enabled);
        controller
            .delete_citation_question(&prepared_qs[0].id)
            .await
            .unwrap();

        controller
            .delete_knowledge_source(&sources[0].id)
            .await
            .unwrap();
        controller
            .delete_integration(&webhook_int.id)
            .await
            .unwrap();
        controller.delete_product(&prod.id).await.unwrap();
        assert!(controller.list_products().await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn update_machine_settings_live_reloads_engine_cli_runner_and_vault_and_regenerate_cover_honors_style_switch()
    {
        use outwriter_engine::models::VaultMode;
        use outwriter_engine::providers::images::ImageProvider;
        use outwriter_engine::visuals::{CoverSpec, RenderedVisual, render_cover_png_and_webp};

        struct CapturingCoverProvider {
            requests: Arc<Mutex<Vec<CoverImageRequest>>>,
        }

        #[async_trait]
        impl ImageProvider for CapturingCoverProvider {
            fn provider_id(&self) -> &'static str {
                "capturing_cover_test"
            }

            async fn generate_cover(
                &self,
                req: &CoverImageRequest,
            ) -> Result<RenderedVisual, EngineError> {
                self.requests.lock().unwrap().push(req.clone());
                render_cover_png_and_webp(&CoverSpec {
                    style: req.style,
                    title: req.title.clone(),
                    brand_color: req.brand_color.clone(),
                    brand_name: req.brand_name.clone(),
                    artwork_svg: req.artwork_svg_override.clone(),
                    logo: req.logo.clone(),
                })
            }
        }

        let dir = tempfile::tempdir().unwrap();
        let controller = crate::open_desktop_controller(Some(dir.path()))
            .await
            .unwrap();

        // 1. Live-reload verification on `update_machine_settings`:
        // Initial vault mode is `EncryptedFile`; store a secret in `secrets.vault`.
        assert_eq!(controller.engine().vault.mode(), VaultMode::EncryptedFile);
        controller
            .engine()
            .vault
            .set_secret("live_reload_check", "secret_from_file_vault")
            .unwrap();

        // Create a custom fake `claude` CLI script on disk and point `cli_paths_json` at it via `update_machine_settings`
        #[cfg(unix)]
        let fake_claude_path = {
            use std::os::unix::fs::PermissionsExt;
            let script_path = dir.path().join("fake-claude-live-reload");
            std::fs::write(
                &script_path,
                "#!/bin/sh\necho '{\"type\":\"result\",\"subtype\":\"success\",\"is_error\":false,\"result\":\"LIVE_RELOADED_CLI_OK\"}'\n",
            )
            .unwrap();
            std::fs::set_permissions(&script_path, std::fs::Permissions::from_mode(0o755)).unwrap();
            script_path
        };

        let mut settings = controller.get_machine_settings().await.unwrap();
        settings.max_concurrent_clis = 4;
        settings.vault_mode = VaultMode::Keyring;
        #[cfg(unix)]
        {
            settings.cli_paths_json = json!({
                "claude": fake_claude_path.to_string_lossy(),
                "codex": "/nonexistent/codex",
                "gemini": "/nonexistent/gemini"
            })
            .to_string();
        }
        let saved_settings = controller.update_machine_settings(settings).await.unwrap();
        assert_eq!(saved_settings.vault_mode, VaultMode::Keyring);
        assert_eq!(
            controller.engine().vault.mode(),
            VaultMode::Keyring,
            "update_machine_settings must live-reload engine.vault immediately"
        );
        // Existing secret remains readable via KeyringWithFallback -> secrets.vault
        assert_eq!(
            controller
                .engine()
                .vault
                .get_secret("live_reload_check")
                .unwrap()
                .as_deref(),
            Some("secret_from_file_vault")
        );

        #[cfg(unix)]
        {
            let cli_resp = controller
                .engine()
                .cli_runner
                .run(CliRequest {
                    role: StageRole::ArticleDraft,
                    prompt: "ping".to_string(),
                    allow_web_search: false,
                    timeout: Duration::from_secs(5),
                })
                .await
                .unwrap();
            assert_eq!(
                cli_resp.text, "LIVE_RELOADED_CLI_OK",
                "update_machine_settings must live-reload engine.cli_runner immediately"
            );
        }

        // Verify cached scheduler flag sync helper for background CLI tick updates
        controller.set_scheduler_enabled_cached(true);
        assert!(controller.is_scheduler_enabled());
        controller.set_scheduler_enabled_cached(false);
        assert!(!controller.is_scheduler_enabled());

        // 2. Verify `move_scheduled_keyword` and `regenerate_cover` preset override vs explicit style selection
        let captured_reqs = Arc::new(Mutex::new(Vec::new()));
        let pool = controller.engine().pool.clone();
        let test_vault = Vault::new_file(dir.path().join("secrets.vault"), b"cover-style-key");
        let assets = Arc::new(LocalAssetStore::new(
            dir.path().join("assets"),
            "https://assets.acmeapi.example/blog",
        ));
        let engine_with_capture = OutWriterEngine::new(pool.clone(), test_vault)
            .with_cli_runner(Arc::new(DesktopTestCli))
            .with_image_provider(Arc::new(CapturingCoverProvider {
                requests: captured_reqs.clone(),
            }))
            .with_asset_store(assets);
        let ctrl2 = DesktopController::new(engine_with_capture, dir.path().to_path_buf(), false);

        let preset_id = new_uuid_v7();
        let mut prod = Product::new_default("AcmeAPI", "https://acmeapi.example");
        prod.featured_image_style = "signature".to_string();
        prod.custom_featured_preset_id = Some(preset_id.clone());
        let prod = ctrl2.upsert_product(prod).await.unwrap();

        let custom_svg = r##"<svg viewBox="0 0 400 400"><circle cx="200" cy="200" r="140" fill="#4a3fd6"/></svg>"##;
        sqlx::query(
            "INSERT INTO image_presets (
                id, product_id, preset_kind, name, style_prompt, svg_layout_template, created_at, updated_at
             ) VALUES (?, ?, 'cover', 'Custom Signature Preset', 'bespoke prompt', ?, ?, ?)",
        )
        .bind(&preset_id)
        .bind(&prod.id)
        .bind(custom_svg)
        .bind(now_utc_iso())
        .bind(now_utc_iso())
        .execute(&pool)
        .await
        .unwrap();

        // Schedule -> answer Q&A -> move_scheduled_keyword preserves id and answers
        let batch = ctrl2
            .schedule_keywords(
                &prod.id,
                &[ScheduleKeywordInput::new("contact enrichment api", "2027-01-10")],
            )
            .await
            .unwrap();
        let orig_sched = &batch.scheduled[0];
        ctrl2
            .update_scheduled_keyword_answers(&orig_sched.id, r#"{"q":"99.95% SLA"}"#)
            .await
            .unwrap();
        let moved = ctrl2
            .move_scheduled_keyword(&orig_sched.id, "2027-01-12")
            .await
            .unwrap();
        assert_eq!(moved.id, orig_sched.id);
        assert_eq!(moved.utc_scheduled_date, "2027-01-12");
        assert!(moved.quality_answers_json.contains("99.95% SLA"));

        // Insert an article and regenerate cover with default style (uses custom preset) vs explicit `blueprint` (clears preset override!)
        let art_id = new_uuid_v7();
        let now_ts = now_utc_iso();
        sqlx::query(
            "INSERT INTO articles (
                id, product_id, scheduled_keyword_id, keyword, title, slug, meta_description,
                content_markdown, content_html, fact_audit_json, slop_lint_json, status, created_at, updated_at
             ) VALUES (?, ?, ?, 'contact enrichment api', 'Contact Enrichment API Guide', 'contact-enrichment-api',
                'Meta description.', '## Heading\n\nClean content.', '<h2>Heading</h2>',
                '{\"passed\":true,\"violations\":[]}', '{\"passed\":true,\"violations\":[]}', 'ready', ?, ?)",
        )
        .bind(&art_id)
        .bind(&prod.id)
        .bind(&moved.id)
        .bind(&now_ts)
        .bind(&now_ts)
        .execute(&pool)
        .await
        .unwrap();

        ctrl2.regenerate_cover(&art_id, None).await.unwrap();
        ctrl2
            .regenerate_cover(&art_id, Some("blueprint"))
            .await
            .unwrap();

        {
            let captured = captured_reqs.lock().unwrap();
            assert_eq!(captured.len(), 2);
            assert_eq!(captured[0].style, CoverStyle::Signature);
            assert_eq!(
                captured[0].artwork_svg_override.as_deref(),
                Some(custom_svg),
                "default product style should use custom_featured_preset_id artwork_svg_override"
            );
            assert_eq!(captured[1].style, CoverStyle::Blueprint);
            assert!(
                captured[1].artwork_svg_override.is_none(),
                "explicitly picking a different CoverStyle must not force custom_featured_preset_id SVG override"
            );
        }

        // 3. Verify `read_local_asset_data_url` serves rendered WebP covers inside `<data_dir>/assets` and blocks traversal
        let refreshed_art = ctrl2.get_article(&art_id).await.unwrap();
        let local_cover_path = refreshed_art
            .image_local_path
            .as_deref()
            .expect("regenerated cover must persist image_local_path");
        let data_url = ctrl2
            .read_local_asset_data_url(local_cover_path)
            .await
            .unwrap()
            .expect("expected base64 WebP data URL");
        assert!(data_url.starts_with("data:image/webp;base64,"));

        let rel_data_url = ctrl2
            .read_local_asset_data_url("./assets/contact-enrichment-api-blueprint-cover.webp")
            .await
            .unwrap()
            .expect("expected relative ./assets/... reference to resolve");
        assert_eq!(rel_data_url, data_url);

        assert!(
            ctrl2
                .read_local_asset_data_url("../vault.key")
                .await
                .is_err(),
            "parent-dir traversal must be rejected"
        );
        let outside_key = dir.path().join("vault.key");
        assert!(
            ctrl2
                .read_local_asset_data_url(&outside_key.to_string_lossy())
                .await
                .is_err(),
            "absolute file outside <data_dir>/assets must be rejected"
        );
    }

    #[test]
    fn app_update_info_roundtrips_serde_json() {
        let info = AppUpdateInfo {
            available: true,
            current_version: "0.1.0".to_string(),
            version: Some("0.1.1".to_string()),
            body: Some("Bug fixes and auto-updater.".to_string()),
            pub_date: Some("2026-12-29T18:00:00Z".to_string()),
        };
        let json = serde_json::to_string(&info).unwrap();
        let decoded: AppUpdateInfo = serde_json::from_str(&json).unwrap();
        assert_eq!(decoded, info);
    }
}
