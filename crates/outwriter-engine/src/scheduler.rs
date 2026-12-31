use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use chrono::{DateTime, NaiveDate, SecondsFormat, Timelike, Utc};
use serde::{Deserialize, Serialize};
use tokio::sync::{Mutex, broadcast, mpsc, watch};
use tokio::task::JoinHandle;
use url::Url;

use crate::db::products::ProductRepo;
use crate::gsc::improvements::row_to_improvement_task;
use crate::keywords::chat::row_to_scheduled_keyword;
use crate::models::{ArticleStatus, Product, now_utc_iso};
use crate::publishers::{PublishMode, PublisherService};
use crate::sqlx;
use crate::{EngineError, OutWriterEngine};

pub const DEFAULT_SCHEDULER_INTERVAL: Duration = Duration::from_secs(60);

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TickSummary {
    pub ticked_at: String,
    pub scheduler_enabled: bool,
    pub keywords_claimed: usize,
    pub articles_generated: usize,
    pub articles_published: usize,
    pub skipped_already_live: usize,
    pub keywords_failed: usize,
    pub improvements_processed: usize,
    pub improvements_failed: usize,
    pub generated_article_ids: Vec<String>,
    pub published_article_ids: Vec<String>,
    pub already_live_keyword_ids: Vec<String>,
    pub processed_improvement_ids: Vec<String>,
    #[serde(default)]
    pub blocked_article_ids: Vec<String>,
    pub errors: Vec<String>,
}

impl TickSummary {
    pub fn total_processed(&self) -> usize {
        self.articles_generated + self.skipped_already_live + self.improvements_processed
    }
}

fn derive_candidate_slug(raw: &str) -> String {
    let mut tokens = Vec::new();
    let mut current = String::new();
    for ch in raw.chars() {
        if ch.is_ascii_alphanumeric() {
            current.push(ch.to_ascii_lowercase());
        } else if !current.is_empty() {
            tokens.push(std::mem::take(&mut current));
        }
    }
    if !current.is_empty() {
        tokens.push(current);
    }

    let mut slug = String::new();
    for tok in tokens {
        let candidate_len = if slug.is_empty() {
            tok.len()
        } else {
            slug.len() + 1 + tok.len()
        };
        if candidate_len > 75 {
            if slug.is_empty() {
                slug = tok.chars().take(75).collect();
            }
            break;
        }
        if !slug.is_empty() {
            slug.push('-');
        }
        slug.push_str(&tok);
    }
    slug
}

fn is_loopback_url(raw_url: &str) -> bool {
    Url::parse(raw_url).ok().is_some_and(|u| {
        u.host_str().is_some_and(|h| {
            h.eq_ignore_ascii_case("localhost") || h == "127.0.0.1" || h == "::1" || h == "[::1]"
        })
    })
}

fn is_scheduled_keyword_due(
    utc_scheduled_date: &str,
    publish_hour_utc: i64,
    now: DateTime<Utc>,
) -> bool {
    let today = now.date_naive();
    let effective_hour = publish_hour_utc.clamp(0, 23);
    let now_hour = i64::from(now.hour());

    match NaiveDate::parse_from_str(utc_scheduled_date.trim(), "%Y-%m-%d") {
        Ok(sched_date) => {
            sched_date < today || (sched_date == today && now_hour >= effective_hour)
        }
        Err(_) => false,
    }
}

fn is_improvement_task_due(
    scheduled_for: &str,
    publish_hour_utc: i64,
    now: DateTime<Utc>,
) -> bool {
    let trimmed = scheduled_for.trim();
    if trimmed.is_empty() {
        return false;
    }
    if let Ok(dt) = DateTime::parse_from_rfc3339(trimmed) {
        return dt.with_timezone(&Utc) <= now;
    }
    if let Ok(date) = NaiveDate::parse_from_str(trimmed, "%Y-%m-%d") {
        let today = now.date_naive();
        let effective_hour = publish_hour_utc.clamp(0, 23);
        let now_hour = i64::from(now.hour());
        return date < today || (date == today && now_hour >= effective_hour);
    }
    false
}

#[derive(Clone)]
pub struct SchedulerService {
    engine: OutWriterEngine,
    events_tx: broadcast::Sender<TickSummary>,
    tick_lock: Arc<Mutex<()>>,
    http_client_override: Option<reqwest::Client>,
    preflight_timeout: Option<Duration>,
    custom_tick_tx: Option<mpsc::UnboundedSender<TickSummary>>,
}

impl SchedulerService {
    pub fn new(
        engine: OutWriterEngine,
        events_tx: broadcast::Sender<TickSummary>,
        tick_lock: Arc<Mutex<()>>,
    ) -> Self {
        Self {
            engine,
            events_tx,
            tick_lock,
            http_client_override: None,
            preflight_timeout: None,
            custom_tick_tx: None,
        }
    }

    pub fn with_http_client(mut self, client: reqwest::Client) -> Self {
        self.http_client_override = Some(client);
        self
    }

    pub fn with_preflight_timeout(mut self, timeout: Duration) -> Self {
        self.preflight_timeout = Some(timeout);
        self
    }

    pub fn with_tick_sender(mut self, tx: mpsc::UnboundedSender<TickSummary>) -> Self {
        self.custom_tick_tx = Some(tx);
        self
    }

    pub fn subscribe(&self) -> broadcast::Receiver<TickSummary> {
        self.events_tx.subscribe()
    }

    fn emit_tick(&self, summary: &TickSummary) {
        let _ = self.events_tx.send(summary.clone());
        if let Some(ref tx) = self.custom_tick_tx {
            let _ = tx.send(summary.clone());
        }
    }

    fn publishers_for_product(&self, product: &Product) -> PublisherService {
        let mut svc = self.engine.publishers();
        if let Some(ref client) = self.http_client_override {
            svc = svc.with_http_client(client.clone());
        } else if is_loopback_url(&product.website_url) {
            let loopback_client = reqwest::Client::builder()
                .connect_timeout(Duration::from_secs(10))
                .timeout(Duration::from_secs(30))
                .no_proxy()
                .build()
                .unwrap_or_else(|_| reqwest::Client::new());
            svc = svc.with_http_client(loopback_client);
        }
        if let Some(timeout) = self.preflight_timeout {
            svc = svc.with_preflight_timeout(timeout);
        }
        svc
    }

    pub async fn recover_interrupted_jobs(&self) -> Result<usize, EngineError> {
        let _guard = self.tick_lock.lock().await;
        let now = now_utc_iso();
        let mut tx = self.engine.pool.begin().await?;

        let kw_res = sqlx::query(
            "UPDATE scheduled_keywords
             SET status = 'scheduled', error_message = NULL, updated_at = ?
             WHERE status = 'generating'",
        )
        .bind(&now)
        .execute(&mut *tx)
        .await?;

        sqlx::query(
            "UPDATE job_runs
             SET state = 'failed', finished_at = ?, error_text = 'interrupted by process restart'
             WHERE state = 'running'",
        )
        .bind(&now)
        .execute(&mut *tx)
        .await?;

        tx.commit().await?;
        Ok(usize::try_from(kw_res.rows_affected()).unwrap_or(0))
    }

    pub async fn tick(&self, now: DateTime<Utc>) -> Result<TickSummary, EngineError> {
        let _guard = self.tick_lock.lock().await;
        let ticked_at = now.to_rfc3339_opts(SecondsFormat::Millis, true);

        let product_repo = ProductRepo::new(self.engine.pool.clone());
        let settings = product_repo.get_machine_settings().await?;
        if !settings.scheduler_enabled {
            let summary = TickSummary {
                ticked_at,
                scheduler_enabled: false,
                ..Default::default()
            };
            self.emit_tick(&summary);
            return Ok(summary);
        }

        let mut summary = TickSummary {
            ticked_at,
            scheduler_enabled: true,
            ..Default::default()
        };

        let all_products = product_repo.list().await?;
        let products_by_id: HashMap<String, Product> =
            all_products.into_iter().map(|p| (p.id.clone(), p)).collect();

        let today_str = now.date_naive().format("%Y-%m-%d").to_string();
        let candidate_rows = sqlx::query(
            "SELECT * FROM scheduled_keywords
             WHERE status = 'scheduled' AND utc_scheduled_date <= ?
             ORDER BY utc_scheduled_date ASC, slot_index ASC, created_at ASC, id ASC",
        )
        .bind(&today_str)
        .fetch_all(&self.engine.pool)
        .await?;

        for row in &candidate_rows {
            let scheduled = row_to_scheduled_keyword(row)?;
            let Some(product) = products_by_id.get(&scheduled.product_id) else {
                continue;
            };

            if !is_scheduled_keyword_due(&scheduled.utc_scheduled_date, product.publish_hour_utc, now)
            {
                continue;
            }

            // Atomically claim the scheduled row before doing any generation or network preflight
            let claim_ts = now_utc_iso();
            let claim_res = sqlx::query(
                "UPDATE scheduled_keywords
                 SET status = 'generating', error_message = NULL, updated_at = ?
                 WHERE id = ? AND status = 'scheduled'",
            )
            .bind(&claim_ts)
            .bind(&scheduled.id)
            .execute(&self.engine.pool)
            .await?;

            if claim_res.rows_affected() == 0 {
                continue;
            }
            summary.keywords_claimed += 1;

            let publishers = self.publishers_for_product(product);

            // 1. Pre-generation live-slug check when `auto_publish_enabled` is active and a default integration exists
            if product.auto_publish_enabled
                && publishers.get_default_integration(&product.id).await?.is_some()
            {
                let candidate_slug = match scheduled.article_id.as_deref() {
                    Some(aid) => self
                        .engine
                        .articles()
                        .get_article(aid)
                        .await
                        .map(|a| a.slug)
                        .unwrap_or_else(|_| derive_candidate_slug(&scheduled.keyword)),
                    None => derive_candidate_slug(&scheduled.keyword),
                };

                if !candidate_slug.is_empty() {
                    match publishers
                        .check_article_slug_live(&product.id, &candidate_slug)
                        .await
                    {
                        Ok(true) => {
                            let ts = now_utc_iso();
                            sqlx::query(
                                "UPDATE scheduled_keywords
                                 SET status = 'already_live', error_message = NULL, updated_at = ?
                                 WHERE id = ?",
                            )
                            .bind(&ts)
                            .bind(&scheduled.id)
                            .execute(&self.engine.pool)
                            .await?;
                            summary.skipped_already_live += 1;
                            summary.already_live_keyword_ids.push(scheduled.id.clone());
                            continue;
                        }
                        Ok(false) => {}
                        Err(err) => {
                            let ts = now_utc_iso();
                            let msg = format!(
                                "live-slug preflight failed before generation for '{}': {err}",
                                scheduled.keyword
                            );
                            sqlx::query(
                                "UPDATE scheduled_keywords
                                 SET status = 'scheduled', error_message = ?, updated_at = ?
                                 WHERE id = ?",
                            )
                            .bind(&msg)
                            .bind(&ts)
                            .bind(&scheduled.id)
                            .execute(&self.engine.pool)
                            .await?;
                            summary.errors.push(msg);
                            continue;
                        }
                    }
                }
            }

            // 2. Execute 5-stage article generation pipeline
            let article = match self
                .engine
                .articles()
                .generate_for_scheduled(&scheduled.id, None)
                .await
            {
                Ok(art) => {
                    summary.articles_generated += 1;
                    summary.generated_article_ids.push(art.id.clone());
                    if art.status == ArticleStatus::HumanReview
                        && !crate::articles::pipeline::parse_stored_fact_audit_fail_closed(
                            &art.fact_audit_json,
                        )
                        .passed
                    {
                        summary.blocked_article_ids.push(art.id.clone());
                    }
                    art
                }
                Err(err) => {
                    let ts = now_utc_iso();
                    let err_text = err.to_string();
                    let _ = sqlx::query(
                        "UPDATE scheduled_keywords
                         SET status = 'failed', error_message = ?, updated_at = ?
                         WHERE id = ? AND status = 'generating'",
                    )
                    .bind(&err_text)
                    .bind(&ts)
                    .bind(&scheduled.id)
                    .execute(&self.engine.pool)
                    .await;
                    summary.keywords_failed += 1;
                    summary.errors.push(format!(
                        "article generation failed for '{}': {err}",
                        scheduled.keyword
                    ));
                    continue;
                }
            };

            // 3. Post-generation live-slug preflight & `auto_publish` (only when `Ready`, not held for human review, and default integration exists)
            if product.auto_publish_enabled
                && !scheduled.hold_for_human_review
                && article.status == ArticleStatus::Ready
                && let Some(default_integration) =
                    publishers.get_default_integration(&product.id).await?
            {
                match publishers
                    .check_article_slug_live(&product.id, &article.slug)
                    .await
                {
                    Ok(true) => {
                        let ts = now_utc_iso();
                        sqlx::query(
                            "UPDATE scheduled_keywords
                             SET status = 'already_live', error_message = NULL, updated_at = ?
                             WHERE id = ?",
                        )
                        .bind(&ts)
                        .bind(&scheduled.id)
                        .execute(&self.engine.pool)
                        .await?;
                        summary.skipped_already_live += 1;
                        summary.already_live_keyword_ids.push(scheduled.id.clone());
                    }
                    Ok(false) => match publishers
                        .publish_article(
                            &article.id,
                            Some(&default_integration.id),
                            PublishMode::Create,
                        )
                        .await
                    {
                        Ok(_receipt) => {
                            summary.articles_published += 1;
                            summary.published_article_ids.push(article.id.clone());
                        }
                        Err(err) => {
                            let ts = now_utc_iso();
                            let msg = format!(
                                "auto-publish failed for article '{}': {err}",
                                article.id
                            );
                            sqlx::query(
                                "UPDATE scheduled_keywords
                                 SET error_message = ?, updated_at = ?
                                 WHERE id = ?",
                            )
                            .bind(&msg)
                            .bind(&ts)
                            .bind(&scheduled.id)
                            .execute(&self.engine.pool)
                            .await?;
                            summary.errors.push(msg);
                        }
                    },
                    Err(err) => {
                        let ts = now_utc_iso();
                        let msg = format!(
                            "live-slug preflight failed before auto-publish for '{}': {err}",
                            article.slug
                        );
                        sqlx::query(
                            "UPDATE articles
                             SET status = ?, publish_error = ?, updated_at = ?
                             WHERE id = ?",
                        )
                        .bind(ArticleStatus::PublishFailed.as_str())
                        .bind(&msg)
                        .bind(&ts)
                        .bind(&article.id)
                        .execute(&self.engine.pool)
                        .await?;
                        sqlx::query(
                            "UPDATE scheduled_keywords
                             SET error_message = ?, updated_at = ?
                             WHERE id = ?",
                        )
                        .bind(&msg)
                        .bind(&ts)
                        .bind(&scheduled.id)
                        .execute(&self.engine.pool)
                        .await?;
                        summary.errors.push(msg);
                    }
                }
            }
        }

        // 4. Process due scheduled GSC `improvement_tasks` -> `awaiting_review` (never auto-pushing unreviewed rewrites)
        let imp_rows = sqlx::query(
            "SELECT * FROM improvement_tasks
             WHERE status = 'scheduled' AND scheduled_for IS NOT NULL
             ORDER BY scheduled_for ASC, created_at ASC, id ASC",
        )
        .fetch_all(&self.engine.pool)
        .await?;

        let mut improvements_svc = self.engine.improvements();
        if let Some(ref client) = self.http_client_override {
            improvements_svc = improvements_svc.with_http_client(client.clone());
        }

        for row in &imp_rows {
            let task = row_to_improvement_task(row)?;
            let Some(sched_for) = task.scheduled_for.as_deref() else {
                continue;
            };
            let publish_hour = products_by_id
                .get(&task.product_id)
                .map(|p| p.publish_hour_utc)
                .unwrap_or(7);

            if !is_improvement_task_due(sched_for, publish_hour, now) {
                continue;
            }

            match improvements_svc.execute_rewrite(&task.id).await {
                Ok(updated) => {
                    summary.improvements_processed += 1;
                    summary.processed_improvement_ids.push(updated.id);
                }
                Err(err) => {
                    let ts = now_utc_iso();
                    sqlx::query(
                        "UPDATE improvement_tasks
                         SET status = 'candidate', scheduled_for = NULL, updated_at = ?
                         WHERE id = ?",
                    )
                    .bind(&ts)
                    .bind(&task.id)
                    .execute(&self.engine.pool)
                    .await?;
                    summary.improvements_failed += 1;
                    summary.errors.push(format!(
                        "scheduled improvement rewrite failed for '{}': {err}",
                        task.id
                    ));
                }
            }
        }

        self.emit_tick(&summary);
        Ok(summary)
    }

    pub fn spawn_background_loop(
        &self,
        interval: Duration,
        mut shutdown_rx: watch::Receiver<bool>,
    ) -> JoinHandle<()> {
        let svc = self.clone();
        let effective_interval = if interval.is_zero() {
            DEFAULT_SCHEDULER_INTERVAL
        } else {
            interval
        };

        tokio::spawn(async move {
            if *shutdown_rx.borrow() {
                return;
            }

            let _ = svc.recover_interrupted_jobs().await;

            let mut ticker = tokio::time::interval(effective_interval);
            ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);

            loop {
                tokio::select! {
                    biased;
                    changed = shutdown_rx.changed() => {
                        if changed.is_err() || *shutdown_rx.borrow() {
                            break;
                        }
                    }
                    _ = ticker.tick() => {
                        if *shutdown_rx.borrow() {
                            break;
                        }
                        let _ = svc.tick(Utc::now()).await;
                    }
                }
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::Duration;

    use async_trait::async_trait;
    use chrono::TimeZone;
    use serde_json::json;
    use tokio::sync::{mpsc, watch};
    use wiremock::matchers::{header, method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    use super::*;
    use crate::db::init_pool;
    use crate::keywords::chat::ScheduleKeywordInput;
    use crate::keywords::links::ManualLinkTargetInput;
    use crate::models::{
        ArticleStatus, FactCategory, ImprovementStatus, Integration, IntegrationKind, JobRunState,
        OpportunityType, Product, ScheduledKeywordStatus, new_uuid_v7, now_utc_iso,
    };
    use crate::providers::assets::LocalAssetStore;
    use crate::providers::cli::{
        CliKind, CliRequest, CliResponse, CliRunner, CliStreamEvent, StageRole,
    };
    use crate::secrets::Vault;

    struct SchedulerMockCli {
        draft_calls: AtomicUsize,
        custom_slug_override: Option<String>,
    }

    impl SchedulerMockCli {
        fn new() -> Self {
            Self {
                draft_calls: AtomicUsize::new(0),
                custom_slug_override: None,
            }
        }

        fn with_slug(slug: &str) -> Self {
            Self {
                draft_calls: AtomicUsize::new(0),
                custom_slug_override: Some(slug.to_string()),
            }
        }
    }

    fn build_seo_strong_body(keyword: &str) -> String {
        let filler = "Engineering teams measure contact verification latency, schema determinism, webhook retry idempotency, rate limit headers, batch throughput, and field level provenance across production B2B pipelines.";
        let make_para = |n: usize| -> String {
            let mut words = Vec::new();
            while words.len() < n {
                words.extend(filler.split_whitespace());
            }
            words[..n].join(" ")
        };

        format!(
            "## How {keyword} Works in Production\n\n\
             Teams building automated GTM systems rely on {keyword} to enrich company and contact records with deterministic latency. \
             See [AcmeAPI Webhooks](https://acmeapi.example/docs/webhooks), [AcmeAPI Pricing](https://acmeapi.example/pricing), and [AcmeAPI Batch API](https://acmeapi.example/docs/batch) for implementation guides. \
             External protocol specs are documented at [RFC 9110](https://www.rfc-editor.org/rfc/rfc9110) and [MDN HTTP Caching](https://developer.mozilla.org/en-US/docs/Web/HTTP/Caching). {}\n\n\
             ## Core Architecture and Field Coverage\n\n{}\n\n\
             ### Verification Signals and Provenance\n\n{}\n\n\
             ## Latency Benchmarks and Credit Economics\n\n\
             | Endpoint | Credits | Uptime SLA |\n\
             |---|---|---|\n\
             | Contact Enrichment | 1 | 99.95% |\n\n{}\n\n\
             ## Webhook Idempotency and Retry Patterns\n\n{}\n\n\
             ## Production Deployment Checklist\n\n{}",
            make_para(220),
            make_para(260),
            make_para(120),
            make_para(260),
            make_para(280),
            make_para(280),
        )
    }

    #[async_trait]
    impl CliRunner for SchedulerMockCli {
        async fn run(&self, req: CliRequest) -> Result<CliResponse, EngineError> {
            match req.role {
                StageRole::SerpResearch => Ok(CliResponse {
                    provider: CliKind::Gemini,
                    text: "SERP intent brief: technical B2B buyers want latency tables, credit costs, and webhook examples.".to_string(),
                    duration_ms: 10,
                }),
                StageRole::SvgDesigner => Ok(CliResponse {
                    provider: CliKind::Claude,
                    text: r##"<svg viewBox="0 0 400 400"><rect x="40" y="40" width="320" height="320" rx="24" fill="#4a3fd6" fill-opacity="0.2"/></svg>"##.to_string(),
                    duration_ms: 5,
                }),
                StageRole::FactAuditor => Ok(CliResponse {
                    provider: CliKind::Codex,
                    text: r#"{"passed":true,"violations":[]}"#.to_string(),
                    duration_ms: 8,
                }),
                StageRole::ArticleDraft => {
                    self.draft_calls.fetch_add(1, Ordering::SeqCst);
                    if req.prompt.contains("RewriteBrief") {
                        return Ok(CliResponse {
                            provider: CliKind::Claude,
                            text: json!({
                                "target_keyword": "sales ops enrichment",
                                "secondary_queries": ["b2b enrichment sla"],
                                "diagnosis": "Needs updated SLA comparison table.",
                                "recommended_title": "Sales Ops Enrichment: Architecture and Latency Guide",
                                "recommended_meta_description": "Compare sales ops enrichment architecture, webhook retries, and 99.95% SLA benchmarks for modern B2B data pipelines.",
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
                                "title": "Sales Ops Enrichment: Architecture and Latency Guide",
                                "meta_description": "Compare sales ops enrichment architecture, webhook retries, and 99.95% SLA benchmarks for modern B2B data pipelines.",
                                "content_markdown": "## Sales Ops Enrichment Architecture\n\nAcmeAPI provides a 99.95% uptime SLA across all enrichment endpoints."
                            })
                            .to_string(),
                            duration_ms: 15,
                        });
                    }
                    if req.prompt.contains("Stage 2 (Grounded Outline") {
                        return Ok(CliResponse {
                            provider: CliKind::Claude,
                            text: "## Outline\n1. How it works\n2. Architecture\n3. Benchmarks\n4. Webhooks\n5. Checklist".to_string(),
                            duration_ms: 10,
                        });
                    }

                    let kw = req
                        .prompt
                        .lines()
                        .find_map(|line| {
                            line.split("exact primary keyword \"")
                                .nth(1)
                                .and_then(|rest| rest.split('"').next())
                        })
                        .unwrap_or("contact enrichment api");

                    let slug = self
                        .custom_slug_override
                        .clone()
                        .unwrap_or_else(|| kw.replace(' ', "-").to_lowercase());
                    let title = format!("{kw}: Production Architecture Guide");
                    let meta = format!(
                        "Practical engineering guide to {kw} covering latency benchmarks, webhook retries, and schema validation for B2B stacks."
                    );
                    let payload = json!({
                        "title": title,
                        "slug": slug,
                        "meta_description": meta,
                        "tags": ["api", "enrichment"],
                        "image_alt": format!("{kw} architecture cover diagram"),
                        "body_markdown": build_seo_strong_body(kw),
                        "youtube_video_id": null,
                        "infographic_spec": null
                    });
                    Ok(CliResponse {
                        provider: CliKind::Claude,
                        text: payload.to_string(),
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

    async fn seed_product_links_and_facts(engine: &OutWriterEngine, product_id: &str) {
        engine
            .knowledge()
            .upsert_manual_fact(
                product_id,
                None,
                FactCategory::CredentialsProof,
                "AcmeAPI guarantees a 99.95% uptime SLA.",
                true,
            )
            .await
            .unwrap();

        for (url, title) in [
            ("https://acmeapi.example/docs/webhooks", "AcmeAPI Webhooks"),
            ("https://acmeapi.example/pricing", "AcmeAPI Pricing"),
            ("https://acmeapi.example/docs/batch", "AcmeAPI Batch API"),
        ] {
            engine
                .link_targets()
                .upsert_manual(ManualLinkTargetInput {
                    id: None,
                    product_id: product_id.to_string(),
                    url: url.to_string(),
                    title: Some(title.to_string()),
                    anchor_texts: vec![title.to_string()],
                    is_prioritized: true,
                })
                .await
                .unwrap();
        }
    }

    #[tokio::test]
    async fn wake_from_sleep_catches_up_due_keyword_once_and_recovers_stuck_generating_row() {
        let dir = tempfile::tempdir().unwrap();
        let pool = init_pool(&dir.path().join("scheduler.db")).await.unwrap();
        let vault = Vault::new_file(dir.path().join("secrets.vault"), b"sched-test-key");
        let mock_cli = Arc::new(SchedulerMockCli::new());
        let assets = Arc::new(LocalAssetStore::new(
            dir.path().join("assets"),
            "https://assets.acmeapi.example/blog",
        ));

        let engine = OutWriterEngine::new(pool.clone(), vault)
            .with_cli_runner(mock_cli.clone())
            .with_asset_store(assets);

        let mut product = Product::new_default("AcmeAPI", "https://acmeapi.example");
        product.publish_hour_utc = 7;
        product.infographics_enabled = false;
        engine.products().create(&product).await.unwrap();
        seed_product_links_and_facts(&engine, &product.id).await;

        let batch = engine
            .keyword_chat()
            .schedule_keywords(
                &product.id,
                &[
                    ScheduleKeywordInput::new("contact enrichment api", "2026-12-28"),
                    ScheduleKeywordInput::new("waterfall email verification", "2026-12-28"),
                    ScheduleKeywordInput::new("future revops automation", "2026-12-29"),
                ],
            )
            .await
            .unwrap();
        assert_eq!(batch.scheduled.len(), 3);
        let stuck_id = batch.scheduled[0].id.clone();
        let due_id = batch.scheduled[1].id.clone();
        let future_id = batch.scheduled[2].id.clone();

        let orphan_job_id = new_uuid_v7();
        sqlx::query("UPDATE scheduled_keywords SET status = 'generating' WHERE id = ?")
            .bind(&stuck_id)
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query(
            "INSERT INTO job_runs (
                id, job_type, product_id, target_id, state, stage, started_at
            ) VALUES (?, 'article_generation', ?, ?, 'running', 'stage_3_draft_and_slop_edit', ?)",
        )
        .bind(&orphan_job_id)
        .bind(&product.id)
        .bind(&stuck_id)
        .bind(now_utc_iso())
        .execute(&pool)
        .await
        .unwrap();

        let wake_time = Utc.with_ymd_and_hms(2026, 12, 28, 14, 30, 0).unwrap();

        // 1. With `scheduler_enabled = false`, `tick()` runs 0 jobs
        let disabled_summary = engine.scheduler().tick(wake_time).await.unwrap();
        assert!(!disabled_summary.scheduler_enabled);
        assert_eq!(disabled_summary.keywords_claimed, 0);
        assert_eq!(disabled_summary.articles_generated, 0);
        assert_eq!(mock_cli.draft_calls.load(Ordering::SeqCst), 0);

        // 2. Enable scheduler, recover crashed row, and verify catch-up on wake
        engine.products().set_scheduler_enabled(true).await.unwrap();

        let recovered = engine.scheduler().recover_interrupted_jobs().await.unwrap();
        assert_eq!(recovered, 1);

        let orphan_job = engine.articles().get_job_run(&orphan_job_id).await.unwrap();
        assert_eq!(orphan_job.state, JobRunState::Failed);
        assert_eq!(
            orphan_job.error_text.as_deref(),
            Some("interrupted by process restart")
        );

        let recovered_kw = engine
            .articles()
            .get_scheduled_keyword(&stuck_id)
            .await
            .unwrap();
        assert_eq!(recovered_kw.status, ScheduledKeywordStatus::Scheduled);

        // Before 07:00 UTC on 2026-12-28 (06:15 UTC), today's slots are not due yet
        let early_time = Utc.with_ymd_and_hms(2026, 12, 28, 6, 15, 0).unwrap();
        let early_summary = engine.scheduler().tick(early_time).await.unwrap();
        assert!(early_summary.scheduler_enabled);
        assert_eq!(early_summary.articles_generated, 0);

        // At 14:30 UTC, both today slots process once
        let first_tick = engine.scheduler().tick(wake_time).await.unwrap();
        assert!(first_tick.scheduler_enabled);
        assert_eq!(first_tick.keywords_claimed, 2);
        assert_eq!(first_tick.articles_generated, 2);
        assert_eq!(first_tick.keywords_failed, 0);

        let slot0 = engine
            .articles()
            .get_scheduled_keyword(&stuck_id)
            .await
            .unwrap();
        let slot1 = engine
            .articles()
            .get_scheduled_keyword(&due_id)
            .await
            .unwrap();
        let slot_future = engine
            .articles()
            .get_scheduled_keyword(&future_id)
            .await
            .unwrap();
        assert_eq!(slot0.status, ScheduledKeywordStatus::Completed);
        assert!(slot0.article_id.is_some());
        assert_eq!(slot1.status, ScheduledKeywordStatus::Completed);
        assert!(slot1.article_id.is_some());
        assert_eq!(slot_future.status, ScheduledKeywordStatus::Scheduled);

        // Second tick at 14:31 UTC processes 0 jobs
        let next_minute = Utc.with_ymd_and_hms(2026, 12, 28, 14, 31, 0).unwrap();
        let second_tick = engine.scheduler().tick(next_minute).await.unwrap();
        assert_eq!(second_tick.keywords_claimed, 0);
        assert_eq!(second_tick.articles_generated, 0);
        assert_eq!(second_tick.total_processed(), 0);
    }

    #[tokio::test]
    async fn tick_checks_live_slug_before_and_after_generation_marking_already_live_without_double_posting()
    {
        let dir = tempfile::tempdir().unwrap();
        let pool = init_pool(&dir.path().join("live-preflight.db"))
            .await
            .unwrap();
        let vault = Vault::new_file(dir.path().join("secrets.vault"), b"preflight-key");
        let server = MockServer::start().await;

        Mock::given(method("HEAD"))
            .and(path("/blog/already-live-post"))
            .respond_with(ResponseTemplate::new(200))
            .mount(&server)
            .await;

        Mock::given(method("HEAD"))
            .and(path("/blog/brand-new-enrichment-guide"))
            .respond_with(ResponseTemplate::new(404))
            .mount(&server)
            .await;

        Mock::given(method("POST"))
            .and(path("/api/outrank"))
            .and(header("authorization", "Bearer outr_sched_tok"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({"published": true})))
            .expect(1)
            .mount(&server)
            .await;

        let mock_cli = Arc::new(SchedulerMockCli::new());
        let assets = Arc::new(LocalAssetStore::new(
            dir.path().join("assets"),
            "https://assets.acmeapi.example/blog",
        ));
        let engine = OutWriterEngine::new(pool.clone(), vault)
            .with_cli_runner(mock_cli)
            .with_asset_store(assets);

        let mut product = Product::new_default("AcmeAPI", &server.uri());
        product.auto_publish_enabled = true;
        product.publish_hour_utc = 7;
        product.infographics_enabled = false;
        engine.products().create(&product).await.unwrap();
        seed_product_links_and_facts(&engine, &product.id).await;

        let integration = Integration {
            id: new_uuid_v7(),
            product_id: product.id.clone(),
            name: "Outrank Webhook".to_string(),
            kind: IntegrationKind::OutrankWebhook,
            config_json: json!({
                "endpoint_url": format!("{}/api/outrank", server.uri())
            })
            .to_string(),
            secret_ref: Some("sched_webhook_secret".to_string()),
            handles_updates: true,
            is_default: true,
            created_at: now_utc_iso(),
            updated_at: now_utc_iso(),
        };
        engine
            .publishers()
            .upsert_integration(&integration, Some("outr_sched_tok"))
            .await
            .unwrap();

        let batch = engine
            .keyword_chat()
            .schedule_keywords(
                &product.id,
                &[
                    ScheduleKeywordInput::new("already live post", "2026-12-27"),
                    ScheduleKeywordInput::new("brand new enrichment guide", "2026-12-28"),
                ],
            )
            .await
            .unwrap();
        let live_kw_id = batch.scheduled[0].id.clone();
        let fresh_kw_id = batch.scheduled[1].id.clone();

        engine.products().set_scheduler_enabled(true).await.unwrap();

        let now = Utc.with_ymd_and_hms(2026, 12, 28, 9, 0, 0).unwrap();
        let summary = engine.scheduler().tick(now).await.unwrap();

        assert_eq!(summary.skipped_already_live, 1);
        assert_eq!(summary.articles_generated, 1);
        assert_eq!(summary.articles_published, 1);

        let live_kw = engine
            .articles()
            .get_scheduled_keyword(&live_kw_id)
            .await
            .unwrap();
        assert_eq!(live_kw.status, ScheduledKeywordStatus::AlreadyLive);

        let fresh_kw = engine
            .articles()
            .get_scheduled_keyword(&fresh_kw_id)
            .await
            .unwrap();
        assert_eq!(fresh_kw.status, ScheduledKeywordStatus::Completed);
        let published_article = engine
            .articles()
            .get_article(fresh_kw.article_id.as_deref().unwrap())
            .await
            .unwrap();
        assert_eq!(published_article.status, ArticleStatus::Published);

        Mock::given(method("HEAD"))
            .and(path("/blog/custom-final-live-slug"))
            .respond_with(ResponseTemplate::new(200))
            .mount(&server)
            .await;

        let engine_custom_slug = engine
            .clone()
            .with_cli_runner(Arc::new(SchedulerMockCli::with_slug("custom-final-live-slug")));

        let batch2 = engine_custom_slug
            .keyword_chat()
            .schedule_keywords(
                &product.id,
                &[ScheduleKeywordInput::new("raw keyword not live", "2026-12-28")],
            )
            .await
            .unwrap();
        let post_gen_live_id = batch2.scheduled[0].id.clone();

        let summary2 = engine_custom_slug.scheduler().tick(now).await.unwrap();
        assert_eq!(summary2.articles_generated, 1);
        assert_eq!(summary2.skipped_already_live, 1);
        assert_eq!(summary2.articles_published, 0);

        let post_gen_kw = engine_custom_slug
            .articles()
            .get_scheduled_keyword(&post_gen_live_id)
            .await
            .unwrap();
        assert_eq!(post_gen_kw.status, ScheduledKeywordStatus::AlreadyLive);
    }

    #[tokio::test]
    async fn tick_processes_due_scheduled_improvements_to_awaiting_review_and_background_loop_shuts_down()
    {
        let dir = tempfile::tempdir().unwrap();
        let pool = init_pool(&dir.path().join("imp-sched.db")).await.unwrap();
        let vault = Vault::new_file(dir.path().join("secrets.vault"), b"imp-sched-key");
        let mock_cli = Arc::new(SchedulerMockCli::new());
        let engine = OutWriterEngine::new(pool.clone(), vault).with_cli_runner(mock_cli);

        let product = Product::new_default("AcmeAPI", "https://acmeapi.example");
        engine.products().create(&product).await.unwrap();
        seed_product_links_and_facts(&engine, &product.id).await;
        engine.products().set_scheduler_enabled(true).await.unwrap();

        let due_task_id = new_uuid_v7();
        let future_task_id = new_uuid_v7();
        let ts = now_utc_iso();
        for (tid, slug, sched_for) in [
            (&due_task_id, "due-sales-ops", "2026-12-28T07:00:00Z"),
            (&future_task_id, "future-sales-ops", "2026-12-30T07:00:00Z"),
        ] {
            sqlx::query(
                "INSERT INTO improvement_tasks (
                    id, product_id, article_id, page_url, slug, opportunity_type,
                    projected_clicks, baseline_markdown, status, scheduled_for, created_at, updated_at
                ) VALUES (?, ?, NULL, ?, ?, ?, 45, '## Legacy Section\n\nBaseline content.', 'scheduled', ?, ?, ?)",
            )
            .bind(tid)
            .bind(&product.id)
            .bind(format!("https://acmeapi.example/blog/{slug}"))
            .bind(slug)
            .bind(OpportunityType::StrikingDistance.as_str())
            .bind(sched_for)
            .bind(&ts)
            .bind(&ts)
            .execute(&pool)
            .await
            .unwrap();
        }

        let now = Utc.with_ymd_and_hms(2026, 12, 28, 10, 0, 0).unwrap();
        let summary = engine.scheduler().tick(now).await.unwrap();
        assert_eq!(summary.improvements_processed, 1);

        let due_after = engine.improvements().get_task(&due_task_id).await.unwrap();
        assert_eq!(due_after.status, ImprovementStatus::AwaitingReview);
        assert!(due_after.rewritten_markdown.is_some());

        let future_after = engine
            .improvements()
            .get_task(&future_task_id)
            .await
            .unwrap();
        assert_eq!(future_after.status, ImprovementStatus::Scheduled);

        let mut rx = engine.scheduler().subscribe();
        let (shutdown_tx, shutdown_rx) = watch::channel(false);
        let handle = engine
            .scheduler()
            .spawn_background_loop(Duration::from_millis(25), shutdown_rx);

        let emitted = tokio::time::timeout(Duration::from_secs(2), rx.recv())
            .await
            .expect("background loop should emit a TickSummary")
            .expect("broadcast receive should succeed");
        assert!(emitted.scheduler_enabled);

        shutdown_tx.send(true).unwrap();
        tokio::time::timeout(Duration::from_secs(2), handle)
            .await
            .expect("background loop should exit promptly on shutdown")
            .expect("join handle should succeed");
    }

    #[tokio::test]
    async fn pre_generation_preflight_skips_without_default_integration_and_reverts_to_scheduled_on_transient_network_error()
    {
        let dir = tempfile::tempdir().unwrap();
        let pool = init_pool(&dir.path().join("wake-transient.db"))
            .await
            .unwrap();
        let vault = Vault::new_file(dir.path().join("secrets.vault"), b"wake-transient-key");
        let server = MockServer::start().await;

        let mock_cli = Arc::new(SchedulerMockCli::new());
        let assets = Arc::new(LocalAssetStore::new(
            dir.path().join("assets"),
            "https://assets.acmeapi.example/blog",
        ));
        let engine = OutWriterEngine::new(pool.clone(), vault)
            .with_cli_runner(mock_cli.clone())
            .with_asset_store(assets);

        // Part A: `auto_publish_enabled = true` with NO default integration configured yet ->
        // must NOT perform external pre-generation HTTP preflight (even if /blog/... would 503).
        let mut product = Product::new_default("AcmeAPI", &server.uri());
        product.auto_publish_enabled = true;
        product.publish_hour_utc = 7;
        product.infographics_enabled = false;
        engine.products().create(&product).await.unwrap();
        seed_product_links_and_facts(&engine, &product.id).await;
        engine.products().set_scheduler_enabled(true).await.unwrap();

        Mock::given(method("HEAD"))
            .and(path("/blog/local-only-no-integration"))
            .respond_with(ResponseTemplate::new(503))
            .expect(0)
            .mount(&server)
            .await;

        let batch_a = engine
            .keyword_chat()
            .schedule_keywords(
                &product.id,
                &[ScheduleKeywordInput::new(
                    "local only no integration",
                    "2026-12-28",
                )],
            )
            .await
            .unwrap();
        let no_int_kw_id = batch_a.scheduled[0].id.clone();

        let t1 = Utc.with_ymd_and_hms(2026, 12, 28, 9, 0, 0).unwrap();
        let sum_a = engine.scheduler().tick(t1).await.unwrap();
        assert_eq!(sum_a.articles_generated, 1);
        assert_eq!(sum_a.keywords_failed, 0);
        let kw_a = engine
            .articles()
            .get_scheduled_keyword(&no_int_kw_id)
            .await
            .unwrap();
        assert_eq!(kw_a.status, ScheduledKeywordStatus::Completed);

        // Part B: Configure a default webhook integration; first tick after wake hits transient 503 on preflight ->
        // slot must revert to `Scheduled` (NOT permanently `Failed`) with `error_message` populated,
        // and succeed cleanly on the next 60s tick once connectivity recovers!
        let integration = Integration {
            id: new_uuid_v7(),
            product_id: product.id.clone(),
            name: "Outrank Webhook".to_string(),
            kind: IntegrationKind::OutrankWebhook,
            config_json: json!({
                "endpoint_url": format!("{}/api/outrank", server.uri())
            })
            .to_string(),
            secret_ref: Some("wake_webhook_secret".to_string()),
            handles_updates: true,
            is_default: true,
            created_at: now_utc_iso(),
            updated_at: now_utc_iso(),
        };
        engine
            .publishers()
            .upsert_integration(&integration, Some("outr_wake_tok"))
            .await
            .unwrap();

        Mock::given(method("HEAD"))
            .and(path("/blog/wake-wifi-reconnecting"))
            .respond_with(ResponseTemplate::new(503))
            .up_to_n_times(1)
            .mount(&server)
            .await;

        let batch_b = engine
            .keyword_chat()
            .schedule_keywords(
                &product.id,
                &[ScheduleKeywordInput::new(
                    "wake wifi reconnecting",
                    "2026-12-28",
                )],
            )
            .await
            .unwrap();
        let transient_kw_id = batch_b.scheduled[0].id.clone();

        let sum_transient = engine.scheduler().tick(t1).await.unwrap();
        assert_eq!(
            sum_transient.keywords_failed, 0,
            "transient preflight error must not count as permanent keyword failure"
        );
        assert_eq!(sum_transient.articles_generated, 0);
        assert_eq!(sum_transient.errors.len(), 1);

        let kw_after_transient = engine
            .articles()
            .get_scheduled_keyword(&transient_kw_id)
            .await
            .unwrap();
        assert_eq!(
            kw_after_transient.status,
            ScheduledKeywordStatus::Scheduled,
            "slot must revert to Scheduled so the next 60s tick retries"
        );
        assert!(
            kw_after_transient
                .error_message
                .as_deref()
                .unwrap_or_default()
                .contains("503")
        );

        // Next tick 60s later: Wi-Fi/origin is back (404 not live yet, 200 on webhook POST) -> generates & publishes!
        Mock::given(method("HEAD"))
            .and(path("/blog/wake-wifi-reconnecting"))
            .respond_with(ResponseTemplate::new(404))
            .mount(&server)
            .await;
        Mock::given(method("POST"))
            .and(path("/api/outrank"))
            .and(header("authorization", "Bearer outr_wake_tok"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({"published": true})))
            .expect(1)
            .mount(&server)
            .await;

        let t2 = Utc.with_ymd_and_hms(2026, 12, 28, 9, 1, 0).unwrap();
        let sum_recovered = engine.scheduler().tick(t2).await.unwrap();
        assert_eq!(sum_recovered.articles_generated, 1);
        assert_eq!(sum_recovered.articles_published, 1);

        let kw_done = engine
            .articles()
            .get_scheduled_keyword(&transient_kw_id)
            .await
            .unwrap();
        assert_eq!(kw_done.status, ScheduledKeywordStatus::Completed);
        assert!(kw_done.error_message.is_none());
    }

    #[tokio::test]
    async fn failing_scheduled_improvement_task_demotes_to_candidate_and_does_not_spin_on_next_tick()
    {
        struct FailingRewriteCli {
            calls: AtomicUsize,
        }

        #[async_trait]
        impl CliRunner for FailingRewriteCli {
            async fn run(&self, _req: CliRequest) -> Result<CliResponse, EngineError> {
                self.calls.fetch_add(1, Ordering::SeqCst);
                Err(EngineError::External(
                    "simulated CLI failure during scheduled improvement brief".to_string(),
                ))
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
        let pool = init_pool(&dir.path().join("imp-fail-loop.db"))
            .await
            .unwrap();
        let vault = Vault::new_file(dir.path().join("secrets.vault"), b"imp-fail-key");
        let failing_cli = Arc::new(FailingRewriteCli {
            calls: AtomicUsize::new(0),
        });
        let engine = OutWriterEngine::new(pool.clone(), vault).with_cli_runner(failing_cli.clone());

        let product = Product::new_default("AcmeAPI", "https://acmeapi.example");
        engine.products().create(&product).await.unwrap();
        engine.products().set_scheduler_enabled(true).await.unwrap();

        let task_id = new_uuid_v7();
        let ts = now_utc_iso();
        sqlx::query(
            "INSERT INTO improvement_tasks (
                id, product_id, article_id, page_url, slug, opportunity_type,
                projected_clicks, baseline_markdown, status, scheduled_for, created_at, updated_at
            ) VALUES (?, ?, NULL, 'https://acmeapi.example/blog/broken-task', 'broken-task', ?, 30, '## Baseline\n\nText.', 'scheduled', '2026-12-28T07:00:00Z', ?, ?)",
        )
        .bind(&task_id)
        .bind(&product.id)
        .bind(OpportunityType::StrikingDistance.as_str())
        .bind(&ts)
        .bind(&ts)
        .execute(&pool)
        .await
        .unwrap();

        let t1 = Utc.with_ymd_and_hms(2026, 12, 28, 10, 0, 0).unwrap();
        let first_tick = engine.scheduler().tick(t1).await.unwrap();
        assert_eq!(first_tick.improvements_failed, 1);
        assert_eq!(failing_cli.calls.load(Ordering::SeqCst), 1);

        let task_after = engine.improvements().get_task(&task_id).await.unwrap();
        assert_eq!(
            task_after.status,
            ImprovementStatus::Candidate,
            "failed scheduled improvement task must demote to Candidate to prevent 60s retry spin"
        );
        assert!(task_after.scheduled_for.is_none());

        // Subsequent 60s tick must NOT re-run the failed improvement task
        let t2 = Utc.with_ymd_and_hms(2026, 12, 28, 10, 1, 0).unwrap();
        let second_tick = engine.scheduler().tick(t2).await.unwrap();
        assert_eq!(second_tick.improvements_failed, 0);
        assert_eq!(second_tick.improvements_processed, 0);
        assert_eq!(failing_cli.calls.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn pre_stage_1_failure_marks_claimed_scheduled_keyword_failed_instead_of_leaving_it_generating()
    {
        let dir = tempfile::tempdir().unwrap();
        let pool = init_pool(&dir.path().join("pre-stage-fail.db"))
            .await
            .unwrap();
        let vault = Vault::new_file(dir.path().join("secrets.vault"), b"pre-stage-key");
        let engine = OutWriterEngine::new(pool.clone(), vault)
            .with_cli_runner(Arc::new(SchedulerMockCli::new()));

        let mut product = Product::new_default("AcmeAPI", "https://acmeapi.example");
        product.publish_hour_utc = 7;
        engine.products().create(&product).await.unwrap();
        engine.products().set_scheduler_enabled(true).await.unwrap();

        let batch = engine
            .keyword_chat()
            .schedule_keywords(
                &product.id,
                &[ScheduleKeywordInput::new(
                    "contact enrichment api",
                    "2026-12-28",
                )],
            )
            .await
            .unwrap();
        let sched_id = batch.scheduled[0].id.clone();

        // Simulate a pre-Stage-1 failure inside `generate_for_scheduled` right when `job_runs` INSERT runs
        // (before `execute_five_stages` and its Stage 1..5 cleanup wrapper ever start).
        sqlx::query(
            "CREATE TRIGGER abort_job_runs_insert
             BEFORE INSERT ON job_runs
             BEGIN
                 SELECT RAISE(ABORT, 'simulated pre-stage-1 job_runs insert failure');
             END;",
        )
        .execute(&pool)
        .await
        .unwrap();

        let tick_time = Utc.with_ymd_and_hms(2026, 12, 28, 9, 0, 0).unwrap();
        let summary = engine.scheduler().tick(tick_time).await.unwrap();
        assert_eq!(summary.keywords_claimed, 1);
        assert_eq!(summary.keywords_failed, 1);
        assert_eq!(summary.articles_generated, 0);

        let after = engine
            .articles()
            .get_scheduled_keyword(&sched_id)
            .await
            .unwrap();
        assert_eq!(
            after.status,
            ScheduledKeywordStatus::Failed,
            "claimed scheduled_keywords row must transition to 'failed', never remain stuck in 'generating'"
        );
        assert!(
            after
                .error_message
                .as_deref()
                .unwrap_or_default()
                .contains("simulated pre-stage-1 job_runs insert failure")
        );
    }

    #[tokio::test]
    async fn held_keyword_generates_into_human_review_and_skips_auto_publish_while_blocking_records_blocked_id() {
        let server = wiremock::MockServer::start().await;
        wiremock::Mock::given(wiremock::matchers::any())
            .respond_with(wiremock::ResponseTemplate::new(404))
            .mount(&server)
            .await;

        let dir = tempfile::tempdir().unwrap();
        let pool = init_pool(&dir.path().join("hold_sched.db")).await.unwrap();
        let vault = Vault::new_file(dir.path().join("secrets.vault"), b"test-master-key");
        let base_engine =
            OutWriterEngine::new(pool.clone(), vault).with_cli_runner(Arc::new(SchedulerMockCli::new()));
        let mut product = Product::new_default("AcmeAPI", &server.uri());
        product.auto_publish_enabled = true;
        product.infographics_enabled = false;
        let product = base_engine.products().create(&product).await.unwrap();
        seed_product_links_and_facts(&base_engine, &product.id).await;

        let out_dir = dir.path().join("md_out");
        let integration = Integration {
            id: new_uuid_v7(),
            product_id: product.id.clone(),
            name: "Local MD".into(),
            kind: IntegrationKind::LocalMarkdown,
            config_json: serde_json::json!({
                "output_dir": out_dir.to_string_lossy(),
                "frontmatter_format": "yaml",
                "copy_assets": false
            })
            .to_string(),
            secret_ref: None,
            handles_updates: true,
            is_default: true,
            created_at: now_utc_iso(),
            updated_at: now_utc_iso(),
        };
        base_engine
            .publishers()
            .upsert_integration(&integration, None)
            .await
            .unwrap();

        base_engine
            .products()
            .update_machine_settings(&crate::models::MachineSettings {
                singleton_id: 1,
                scheduler_enabled: true,
                max_concurrent_clis: 2,
                cli_paths_json: "{}".into(),
                model_config_json: "{}".into(),
                vault_mode: crate::models::VaultMode::EncryptedFile,
            })
            .await
            .unwrap();

        let batch = base_engine
            .keyword_chat()
            .schedule_keywords(
                &product.id,
                &[ScheduleKeywordInput::new("held enrichment guide", "2026-12-28")],
            )
            .await
            .unwrap();
        let sched = base_engine
            .keyword_chat()
            .set_scheduled_keyword_human_review_hold(&batch.scheduled[0].id, true)
            .await
            .unwrap();
        assert!(sched.hold_for_human_review);

        let tick_time = Utc.with_ymd_and_hms(2026, 12, 28, 9, 0, 0).unwrap();
        let summary = base_engine.scheduler().tick(tick_time).await.unwrap();
        assert_eq!(summary.articles_generated, 1);
        assert_eq!(summary.articles_published, 0, "held keyword must NOT auto-publish");

        let art = base_engine
            .articles()
            .get_article(&summary.generated_article_ids[0])
            .await
            .unwrap();
        assert_eq!(art.status, ArticleStatus::HumanReview);

        // Now test blocked_article_ids when FactAuditor fails
        struct BlockedFactCli {
            inner: SchedulerMockCli,
        }
        #[async_trait::async_trait]
        impl crate::providers::cli::CliRunner for BlockedFactCli {
            async fn run(
                &self,
                req: crate::providers::cli::CliRequest,
            ) -> Result<crate::providers::cli::CliResponse, EngineError> {
                if req.role == crate::providers::cli::StageRole::FactAuditor {
                    return Ok(crate::providers::cli::CliResponse {
                        provider: crate::providers::cli::CliKind::Claude,
                        text: r#"{"passed":false,"violations":[{"quote":"unverified","violated_fact_id":null,"explanation":"bad","fix":"fix"}]}"#.into(),
                        duration_ms: 5,
                    });
                }
                self.inner.run(req).await
            }
            async fn stream(
                &self,
                req: crate::providers::cli::CliRequest,
                _tx: tokio::sync::mpsc::Sender<crate::providers::cli::CliStreamEvent>,
            ) -> Result<crate::providers::cli::CliResponse, EngineError> {
                self.run(req).await
            }
        }
        let blocked_engine = base_engine.with_cli_runner(Arc::new(BlockedFactCli {
            inner: SchedulerMockCli::new(),
        }));
        let batch2 = blocked_engine
            .keyword_chat()
            .schedule_keywords(
                &product.id,
                &[ScheduleKeywordInput::new("blocked enrichment guide", "2026-12-29")],
            )
            .await
            .unwrap();
        let tick2 = Utc.with_ymd_and_hms(2026, 12, 29, 9, 0, 0).unwrap();
        let summary2 = blocked_engine.scheduler().tick(tick2).await.unwrap();
        assert_eq!(summary2.articles_generated, 1);
        assert_eq!(summary2.articles_published, 0);
        assert_eq!(summary2.blocked_article_ids.len(), 1);
        assert_eq!(summary2.blocked_article_ids[0], summary2.generated_article_ids[0]);
        let sched2 = blocked_engine
            .articles()
            .get_scheduled_keyword(&batch2.scheduled[0].id)
            .await
            .unwrap();
        assert_eq!(sched2.status, ScheduledKeywordStatus::Completed);
    }
}
