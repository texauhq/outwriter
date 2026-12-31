pub mod markdown;
pub mod payload;
pub mod sanity;
pub mod schema_check;
pub mod webhook;
pub mod wordpress;

use std::fmt;
use std::str::FromStr;
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use crate::sqlx::sqlite::SqliteRow;
use crate::sqlx::{self, Row, SqlitePool};

use crate::EngineError;
use crate::articles::pipeline::{parse_stored_fact_audit_fail_closed, row_to_article};
use crate::articles::slop::{lint_slop, parse_stored_slop_lint_fail_closed};
use crate::db::products::ProductRepo;
use crate::models::{
    Article, ArticleStatus, Integration, IntegrationKind, new_uuid_v7, now_utc_iso,
};
use crate::secrets::Vault;

pub use markdown::{LocalMarkdownConfig, LocalMarkdownPublisher};
pub use payload::{PayloadConfig, PayloadPublisher};
pub use sanity::{SanityConfig, SanityPublisher};
pub use schema_check::{
    CmsSchemaCheckReport, SchemaCheckStatus, SchemaFieldCheck, verify_cms_schema,
};
pub use webhook::{
    OutrankArticleDto, OutrankWebhookConfig, OutrankWebhookPublisher, retry_backoff_schedule,
    validate_article_public_assets,
};
pub use wordpress::{WordPressConfig, WordPressRestPublisher};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PublishMode {
    Create,
    Update,
}

impl PublishMode {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Create => "create",
            Self::Update => "update",
        }
    }
}

impl fmt::Display for PublishMode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for PublishMode {
    type Err = EngineError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "create" => Ok(Self::Create),
            "update" => Ok(Self::Update),
            other => Err(EngineError::Validation(format!(
                "invalid publish mode: {other}"
            ))),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PublishReceipt {
    pub integration_id: String,
    pub integration_kind: IntegrationKind,
    pub mode: PublishMode,
    pub delivered_at: String,
    pub remote_id: Option<String>,
    pub remote_url: Option<String>,
    pub status_code: Option<u16>,
    pub local_paths: Vec<String>,
    pub message: String,
}

#[async_trait]
pub trait Publisher: Send + Sync {
    async fn publish(
        &self,
        article: &Article,
        integration: &Integration,
        mode: PublishMode,
    ) -> Result<PublishReceipt, EngineError>;
}

fn is_soft_index_redirect(final_path: &str, base_path: &str, prefix_index_path: &str) -> bool {
    let norm_final = final_path.trim_end_matches('/');
    norm_final.is_empty() || norm_final == base_path || norm_final == prefix_index_path
}

pub const DEFAULT_PREFLIGHT_TIMEOUT: Duration = Duration::from_secs(15);
const DEFAULT_CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
const DEFAULT_PUBLISHER_REQUEST_TIMEOUT: Duration = Duration::from_secs(30);

fn build_bounded_http_client(timeout: Duration) -> reqwest::Client {
    reqwest::Client::builder()
        .connect_timeout(DEFAULT_CONNECT_TIMEOUT.min(timeout))
        .timeout(timeout)
        .build()
        .unwrap_or_else(|_| reqwest::Client::new())
}

pub(crate) fn validate_authenticated_endpoint_url(
    raw_url: &str,
    label: &str,
) -> Result<url::Url, EngineError> {
    let parsed = url::Url::parse(raw_url.trim())
        .map_err(|e| EngineError::Validation(format!("invalid {label} {raw_url:?}: {e}")))?;
    let host = parsed.host().ok_or_else(|| {
        EngineError::Validation(format!("{label} must include a valid host: {raw_url}"))
    })?;

    match parsed.scheme() {
        "https" => Ok(parsed),
        "http" => {
            let is_loopback = match host {
                url::Host::Domain(d) => d.trim_end_matches('.').eq_ignore_ascii_case("localhost"),
                url::Host::Ipv4(ip4) => ip4.is_loopback(),
                url::Host::Ipv6(ip6) => ip6.is_loopback(),
            };
            if is_loopback {
                Ok(parsed)
            } else {
                Err(EngineError::Validation(format!(
                    "{label} must use https:// (plaintext http:// is only allowed for loopback localhost, 127.0.0.0/8, or [::1]): {raw_url}"
                )))
            }
        }
        other => Err(EngineError::Validation(format!(
            "{label} must use https:// (got {other}://): {raw_url}"
        ))),
    }
}

pub async fn check_slug_already_live(
    client: &reqwest::Client,
    website_url: &str,
    blog_prefixes: &[String],
    slug: &str,
) -> Result<bool, EngineError> {
    check_slug_already_live_with_timeout(
        client,
        website_url,
        blog_prefixes,
        slug,
        DEFAULT_PREFLIGHT_TIMEOUT,
    )
    .await
}

pub async fn check_slug_already_live_with_timeout(
    client: &reqwest::Client,
    website_url: &str,
    blog_prefixes: &[String],
    slug: &str,
    request_timeout: Duration,
) -> Result<bool, EngineError> {
    let clean_slug = slug.trim().trim_matches('/');
    if clean_slug.is_empty() {
        return Err(EngineError::Validation(
            "check_slug_already_live requires a non-empty slug".to_string(),
        ));
    }

    let base_url = url::Url::parse(website_url.trim()).map_err(|e| {
        EngineError::Validation(format!(
            "invalid website_url {website_url:?} in live-slug preflight: {e}"
        ))
    })?;
    if !matches!(base_url.scheme(), "http" | "https") || base_url.host().is_none() {
        return Err(EngineError::Validation(format!(
            "website_url must use http:// or https://: {website_url}"
        )));
    }

    if blog_prefixes.is_empty() {
        return Ok(false);
    }

    let base_str = website_url.trim().trim_end_matches('/');
    let base_path = base_url.path().trim_end_matches('/');

    for raw_prefix in blog_prefixes {
        let trimmed_prefix = raw_prefix.trim().trim_matches('/');
        let (candidate_url, prefix_index_path) = if trimmed_prefix.is_empty() {
            (format!("{base_str}/{clean_slug}"), base_path.to_string())
        } else if base_path.is_empty() {
            (
                format!("{base_str}/{trimmed_prefix}/{clean_slug}"),
                format!("/{trimmed_prefix}"),
            )
        } else {
            (
                format!("{base_str}/{trimmed_prefix}/{clean_slug}"),
                format!("{base_path}/{trimmed_prefix}"),
            )
        };

        let mut resp = client
            .head(&candidate_url)
            .timeout(request_timeout)
            .send()
            .await
            .map_err(|e| {
                EngineError::External(format!(
                    "live-slug HEAD preflight failed for {candidate_url}: {e}"
                ))
            })?;

        if matches!(resp.status().as_u16(), 405 | 501) {
            resp = client
                .get(&candidate_url)
                .timeout(request_timeout)
                .send()
                .await
                .map_err(|e| {
                    EngineError::External(format!(
                        "live-slug GET fallback failed for {candidate_url}: {e}"
                    ))
                })?;
        }

        let status = resp.status();
        if status.is_success() {
            let final_path = resp.url().path();
            if is_soft_index_redirect(final_path, base_path, &prefix_index_path) {
                continue;
            }
            return Ok(true);
        }

        if status.is_redirection() {
            if let Some(loc_hdr) = resp.headers().get(reqwest::header::LOCATION)
                && let Ok(loc_str) = loc_hdr.to_str()
                && let Ok(resolved) = resp.url().join(loc_str)
            {
                if is_soft_index_redirect(resolved.path(), base_path, &prefix_index_path) {
                    continue;
                }
                let follow = client
                    .get(resolved)
                    .timeout(request_timeout)
                    .send()
                    .await
                    .map_err(|e| {
                        EngineError::External(format!(
                            "live-slug redirect follow failed for {candidate_url}: {e}"
                        ))
                    })?;
                if follow.status().is_success()
                    && !is_soft_index_redirect(follow.url().path(), base_path, &prefix_index_path)
                {
                    return Ok(true);
                }
            }
            continue;
        }

        if status.is_server_error() {
            return Err(EngineError::External(format!(
                "live-slug preflight received HTTP {status} for {candidate_url}"
            )));
        }
    }

    Ok(false)
}

pub(crate) fn row_to_integration(row: &SqliteRow) -> Result<Integration, EngineError> {
    let kind: String = row.try_get("kind")?;
    Ok(Integration {
        id: row.try_get("id")?,
        product_id: row.try_get("product_id")?,
        name: row.try_get("name")?,
        kind: IntegrationKind::from_str(&kind)?,
        config_json: row.try_get("config_json")?,
        secret_ref: row.try_get("secret_ref")?,
        handles_updates: row.try_get::<i64, _>("handles_updates")? != 0,
        is_default: row.try_get::<i64, _>("is_default")? != 0,
        created_at: row.try_get("created_at")?,
        updated_at: row.try_get("updated_at")?,
    })
}

pub type IntegrationService = PublisherService;

#[derive(Clone)]
pub struct PublisherService {
    pool: SqlitePool,
    vault: Arc<Vault>,
    http_client: reqwest::Client,
    retry_base_delay: Duration,
    request_timeout: Duration,
    preflight_timeout: Duration,
    preflight_timeout_explicit: bool,
}

impl PublisherService {
    pub fn new(pool: SqlitePool, vault: Arc<Vault>) -> Self {
        Self {
            pool,
            vault,
            http_client: build_bounded_http_client(DEFAULT_PUBLISHER_REQUEST_TIMEOUT),
            retry_base_delay: Duration::from_secs(1),
            request_timeout: DEFAULT_PUBLISHER_REQUEST_TIMEOUT,
            preflight_timeout: DEFAULT_PREFLIGHT_TIMEOUT,
            preflight_timeout_explicit: false,
        }
    }

    pub fn with_http_client(mut self, client: reqwest::Client) -> Self {
        self.http_client = client;
        self
    }

    pub fn with_retry_base_delay(mut self, base_delay: Duration) -> Self {
        self.retry_base_delay = base_delay;
        self
    }

    pub fn with_request_timeout(mut self, timeout: Duration) -> Self {
        self.request_timeout = timeout;
        if !self.preflight_timeout_explicit {
            self.preflight_timeout = timeout;
        }
        self
    }

    pub fn with_preflight_timeout(mut self, timeout: Duration) -> Self {
        self.preflight_timeout = timeout;
        self.preflight_timeout_explicit = true;
        self
    }

    pub fn request_timeout(&self) -> Duration {
        self.request_timeout
    }

    pub fn preflight_timeout(&self) -> Duration {
        self.preflight_timeout
    }

    pub fn pool(&self) -> &SqlitePool {
        &self.pool
    }

    pub async fn upsert_integration(
        &self,
        integration: &Integration,
        secret_value: Option<&str>,
    ) -> Result<Integration, EngineError> {
        if integration.id.trim().is_empty() {
            return Err(EngineError::Validation(
                "integration.id must not be empty".to_string(),
            ));
        }
        if integration.product_id.trim().is_empty() {
            return Err(EngineError::Validation(
                "integration.product_id must not be empty".to_string(),
            ));
        }
        if integration.name.trim().is_empty() {
            return Err(EngineError::Validation(
                "integration.name must not be empty".to_string(),
            ));
        }

        let parsed_cfg: Value = serde_json::from_str(&integration.config_json).map_err(|e| {
            EngineError::Validation(format!("integration.config_json must be valid JSON: {e}"))
        })?;
        if !parsed_cfg.is_object() {
            return Err(EngineError::Validation(
                "integration.config_json must be a JSON object".to_string(),
            ));
        }

        let effective_secret_ref = match secret_value.map(str::trim).filter(|s| !s.is_empty()) {
            Some(secret) => {
                let key = integration
                    .secret_ref
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(ToOwned::to_owned)
                    .unwrap_or_else(|| format!("integration_{}", integration.id.trim()));
                self.vault.set_secret(&key, secret)?;
                Some(key)
            }
            None => integration
                .secret_ref
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToOwned::to_owned),
        };

        let now = now_utc_iso();
        let created_at = if integration.created_at.trim().is_empty() {
            now.clone()
        } else {
            integration.created_at.clone()
        };

        let mut tx = self.pool.begin().await?;
        if integration.is_default {
            sqlx::query(
                "UPDATE integrations
                 SET is_default = 0, updated_at = ?
                 WHERE product_id = ? AND id != ? AND is_default != 0",
            )
            .bind(&now)
            .bind(&integration.product_id)
            .bind(&integration.id)
            .execute(&mut *tx)
            .await?;
        }

        sqlx::query(
            "INSERT INTO integrations (
                id, product_id, name, kind, config_json, secret_ref,
                handles_updates, is_default, created_at, updated_at
            ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
            ON CONFLICT(id) DO UPDATE SET
                product_id = excluded.product_id,
                name = excluded.name,
                kind = excluded.kind,
                config_json = excluded.config_json,
                secret_ref = COALESCE(excluded.secret_ref, integrations.secret_ref),
                handles_updates = excluded.handles_updates,
                is_default = excluded.is_default,
                updated_at = excluded.updated_at",
        )
        .bind(integration.id.trim())
        .bind(integration.product_id.trim())
        .bind(integration.name.trim())
        .bind(integration.kind.as_str())
        .bind(&integration.config_json)
        .bind(&effective_secret_ref)
        .bind(i64::from(integration.handles_updates))
        .bind(i64::from(integration.is_default))
        .bind(&created_at)
        .bind(&now)
        .execute(&mut *tx)
        .await?;

        tx.commit().await?;
        self.get_integration(integration.id.trim()).await
    }

    pub async fn get_integration(&self, integration_id: &str) -> Result<Integration, EngineError> {
        let row = sqlx::query("SELECT * FROM integrations WHERE id = ?")
            .bind(integration_id.trim())
            .fetch_optional(&self.pool)
            .await?
            .ok_or_else(|| {
                EngineError::NotFound(format!("integration not found: {integration_id}"))
            })?;
        row_to_integration(&row)
    }

    pub async fn list_integrations(
        &self,
        product_id: &str,
    ) -> Result<Vec<Integration>, EngineError> {
        let rows = sqlx::query(
            "SELECT * FROM integrations
             WHERE product_id = ?
             ORDER BY is_default DESC, created_at ASC, id ASC",
        )
        .bind(product_id.trim())
        .fetch_all(&self.pool)
        .await?;
        rows.iter().map(row_to_integration).collect()
    }

    pub async fn get_default_integration(
        &self,
        product_id: &str,
    ) -> Result<Option<Integration>, EngineError> {
        let row = sqlx::query(
            "SELECT * FROM integrations
             WHERE product_id = ? AND is_default = 1
             ORDER BY updated_at DESC, id ASC
             LIMIT 1",
        )
        .bind(product_id.trim())
        .fetch_optional(&self.pool)
        .await?;
        row.as_ref().map(row_to_integration).transpose()
    }

    pub async fn delete_integration(&self, integration_id: &str) -> Result<(), EngineError> {
        let existing = sqlx::query("SELECT * FROM integrations WHERE id = ?")
            .bind(integration_id.trim())
            .fetch_optional(&self.pool)
            .await?;

        let Some(row) = existing else {
            return Err(EngineError::NotFound(format!(
                "integration not found: {integration_id}"
            )));
        };
        let integration = row_to_integration(&row)?;

        sqlx::query("DELETE FROM integrations WHERE id = ?")
            .bind(&integration.id)
            .execute(&self.pool)
            .await?;

        if let Some(ref secret_ref) = integration.secret_ref
            && !secret_ref.trim().is_empty()
        {
            let _ = self.vault.delete_secret(secret_ref);
        }

        Ok(())
    }

    pub fn publisher_for(&self, kind: IntegrationKind) -> Box<dyn Publisher> {
        match kind {
            IntegrationKind::OutrankWebhook => Box::new(
                OutrankWebhookPublisher::new(self.vault.clone())
                    .with_client(self.http_client.clone())
                    .with_retry_base_delay(self.retry_base_delay)
                    .with_request_timeout(self.request_timeout),
            ),
            IntegrationKind::LocalMarkdown => Box::new(LocalMarkdownPublisher::new()),
            IntegrationKind::Wordpress => Box::new(
                WordPressRestPublisher::new(self.vault.clone())
                    .with_client(self.http_client.clone())
                    .with_request_timeout(self.request_timeout),
            ),
            IntegrationKind::Sanity => Box::new(
                SanityPublisher::new(self.vault.clone())
                    .with_client(self.http_client.clone())
                    .with_request_timeout(self.request_timeout),
            ),
            IntegrationKind::Payload => Box::new(
                PayloadPublisher::new(self.vault.clone())
                    .with_client(self.http_client.clone())
                    .with_request_timeout(self.request_timeout),
            ),
        }
    }

    pub async fn publish_with_integration(
        &self,
        article: &Article,
        integration: &Integration,
        mode: PublishMode,
    ) -> Result<PublishReceipt, EngineError> {
        let publisher = self.publisher_for(integration.kind);
        publisher.publish(article, integration, mode).await
    }

    pub async fn publish_article(
        &self,
        article_id: &str,
        integration_id: Option<&str>,
        mode: PublishMode,
    ) -> Result<PublishReceipt, EngineError> {
        self.publish_article_with_options(article_id, integration_id, mode, false)
            .await
    }

    pub async fn publish_article_with_options(
        &self,
        article_id: &str,
        integration_id: Option<&str>,
        mode: PublishMode,
        force: bool,
    ) -> Result<PublishReceipt, EngineError> {
        let row = sqlx::query("SELECT * FROM articles WHERE id = ?")
            .bind(article_id.trim())
            .fetch_optional(&self.pool)
            .await?
            .ok_or_else(|| EngineError::NotFound(format!("article not found: {article_id}")))?;
        let article = row_to_article(&row)?;

        let fact_audit = parse_stored_fact_audit_fail_closed(&article.fact_audit_json);
        let stored_slop = parse_stored_slop_lint_fail_closed(&article.slop_lint_json);
        let live_slop = lint_slop(
            &article.title,
            &article.meta_description,
            &article.content_markdown,
        );
        let is_force_override = force && (!fact_audit.passed || !stored_slop.passed || !live_slop.passed);

        if !force {
            if !fact_audit.passed {
                return Err(EngineError::Validation(
                    "cannot publish article: Business Knowledge fact audit failed or is malformed (resolve violations or pass --force)".to_string(),
                ));
            }
            if !stored_slop.passed {
                return Err(EngineError::Validation(
                    "cannot publish article: no-ai-slop linter report failed or is malformed (resolve violations or pass --force)".to_string(),
                ));
            }
            if !live_slop.passed {
                return Err(EngineError::Validation(
                    "cannot publish article: active no-ai-slop violations detected in content (resolve violations or pass --force)".to_string(),
                ));
            }
        }

        let product_repo = ProductRepo::new(self.pool.clone());
        let product = product_repo.get(&article.product_id).await?;
        let hub_cfg = if article.content_collection != crate::models::ContentCollection::Blog {
            crate::scalable::parse_hubs_config_map(&product.scalable_hubs_config_json)
                .get(article.content_collection.as_str())
                .cloned()
        } else {
            None
        };

        let explicit_or_hub_int_id = integration_id
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned)
            .or_else(|| {
                hub_cfg
                    .as_ref()
                    .and_then(|c| c.integration_id.as_deref())
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(ToOwned::to_owned)
            });

        let base_integration = match explicit_or_hub_int_id {
            Some(ref id) => {
                let found = self.get_integration(id).await?;
                if found.product_id != article.product_id {
                    return Err(EngineError::Validation(format!(
                        "integration '{}' belongs to product '{}', cannot publish article for product '{}'",
                        found.id, found.product_id, article.product_id
                    )));
                }
                found
            }
            None => self
                .get_default_integration(&article.product_id)
                .await?
                .ok_or_else(|| {
                    EngineError::NotFound(format!(
                        "no default integration configured for product {}",
                        article.product_id
                    ))
                })?,
        };

        let collection_override = hub_cfg
            .as_ref()
            .and_then(|c| c.cms_collection_override.as_deref())
            .map(str::trim)
            .filter(|s| !s.is_empty());

        let integration = apply_collection_override(
            &base_integration,
            article.content_collection,
            collection_override,
        )?;

        // Pre-publish CMS schema verification for scalable landing page hubs on remote CMSes
        if !force
            && article.content_collection != crate::models::ContentCollection::Blog
            && matches!(
                integration.kind,
                IntegrationKind::Sanity | IntegrationKind::Payload | IntegrationKind::Wordpress
            )
        {
            let schema_report = verify_cms_schema(
                &self.http_client,
                &self.vault,
                Some(&base_integration),
                article.content_collection,
                collection_override,
            )
            .await?;
            if matches!(
                schema_report.status,
                SchemaCheckStatus::MissingSchema | SchemaCheckStatus::AuthError
            ) {
                let now = now_utc_iso();
                let msg = format!(
                    "CMS schema check failed for `{}` ({}): {}",
                    schema_report.target_collection,
                    article.content_collection.as_str(),
                    schema_report.summary
                );
                sqlx::query(
                    "UPDATE articles SET publish_error = ?, updated_at = ? WHERE id = ?",
                )
                .bind(&msg)
                .bind(&now)
                .bind(&article.id)
                .execute(&self.pool)
                .await?;
                return Err(EngineError::Validation(msg));
            }
        }

        match self
            .publish_with_integration(&article, &integration, mode)
            .await
        {
            Ok(receipt) => {
                let now = now_utc_iso();
                if mode == PublishMode::Update {
                    sqlx::query(
                        "UPDATE articles
                         SET status = ?, published_at = COALESCE(published_at, ?), publish_error = NULL,
                             force_published = CASE WHEN ? != 0 THEN 1 ELSE force_published END,
                             force_published_at = CASE WHEN ? != 0 THEN ? ELSE force_published_at END,
                             updated_at = ?
                         WHERE id = ?",
                    )
                    .bind(ArticleStatus::Published.as_str())
                    .bind(&receipt.delivered_at)
                    .bind(i64::from(is_force_override))
                    .bind(i64::from(is_force_override))
                    .bind(&now)
                    .bind(&now)
                    .bind(&article.id)
                    .execute(&self.pool)
                    .await?;
                } else {
                    sqlx::query(
                        "UPDATE articles
                         SET status = ?, published_at = ?, publish_error = NULL,
                             force_published = CASE WHEN ? != 0 THEN 1 ELSE force_published END,
                             force_published_at = CASE WHEN ? != 0 THEN ? ELSE force_published_at END,
                             updated_at = ?
                         WHERE id = ?",
                    )
                    .bind(ArticleStatus::Published.as_str())
                    .bind(&receipt.delivered_at)
                    .bind(i64::from(is_force_override))
                    .bind(i64::from(is_force_override))
                    .bind(&now)
                    .bind(&now)
                    .bind(&article.id)
                    .execute(&self.pool)
                    .await?;
                }
                if is_force_override {
                    let (max_rev,): (i64,) = sqlx::query_as(
                        "SELECT COALESCE(MAX(revision_number), 0) FROM article_revisions WHERE article_id = ?",
                    )
                    .bind(&article.id)
                    .fetch_one(&self.pool)
                    .await?;
                    sqlx::query(
                        "INSERT INTO article_revisions (
                            id, article_id, product_id, revision_number, reason,
                            title, meta_description, content_markdown, seo_score,
                            fact_audit_json, slop_lint_json, created_at
                         ) VALUES (?, ?, ?, ?, 'force_published', ?, ?, ?, ?, ?, ?, ?)",
                    )
                    .bind(new_uuid_v7())
                    .bind(&article.id)
                    .bind(&article.product_id)
                    .bind(max_rev + 1)
                    .bind(&article.title)
                    .bind(&article.meta_description)
                    .bind(&article.content_markdown)
                    .bind(article.seo_score)
                    .bind(&article.fact_audit_json)
                    .bind(&article.slop_lint_json)
                    .bind(&now)
                    .execute(&self.pool)
                    .await?;
                }
                Ok(receipt)
            }
            Err(err) => {
                let now = now_utc_iso();
                let err_msg = err.to_string();
                sqlx::query(
                    "UPDATE articles
                     SET status = ?, publish_error = ?, updated_at = ?
                     WHERE id = ?",
                )
                .bind(ArticleStatus::PublishFailed.as_str())
                .bind(&err_msg)
                .bind(&now)
                .bind(&article.id)
                .execute(&self.pool)
                .await?;
                Err(err)
            }
        }
    }

    pub async fn send_test_delivery(
        &self,
        integration: &Integration,
    ) -> Result<PublishReceipt, EngineError> {
        let now = now_utc_iso();
        let synthetic_article = Article {
            id: new_uuid_v7(),
            product_id: integration.product_id.clone(),
            scheduled_keyword_id: None,
            keyword: "outwriter test delivery".to_string(),
            title: "OutWriter Integration Test Delivery".to_string(),
            slug: "outwriter-test-delivery".to_string(),
            meta_description:
                "Synthetic test article verifying OutWriter CMS publishing connectivity and credentials."
                    .to_string(),
            content_markdown:
                "## OutWriter Test Delivery\n\nThis test delivery confirms your CMS integration is reachable."
                    .to_string(),
            content_html:
                "<h2>OutWriter Test Delivery</h2><p>This test delivery confirms your CMS integration is reachable.</p>"
                    .to_string(),
            image_url: Some("https://assets.example.com/outwriter/test-delivery-cover.webp".to_string()),
            image_local_path: None,
            image_alt: "OutWriter test delivery cover image".to_string(),
            tags_json: r#"["outwriter","test"]"#.to_string(),
            seo_score: 100,
            seo_breakdown_json: "{}".to_string(),
            fact_audit_json: r#"{"passed":true,"violations":[]}"#.to_string(),
            slop_lint_json: r#"{"passed":true,"violations":[]}"#.to_string(),
            word_count: 18,
            status: ArticleStatus::Ready,
            published_at: None,
            publish_error: None,
            force_published: false,
            force_published_at: None,
            content_collection: Default::default(),
            target_path_prefix: None,
            created_at: now.clone(),
            updated_at: now,
        };

        self.publish_with_integration(&synthetic_article, integration, PublishMode::Create)
            .await
    }

    pub async fn test_webhook_delivery(
        &self,
        integration_id: &str,
    ) -> Result<PublishReceipt, EngineError> {
        let integration = self.get_integration(integration_id).await?;
        if integration.kind != IntegrationKind::OutrankWebhook {
            return Err(EngineError::Validation(
                "test webhook delivery is only supported for outrank_webhook integrations"
                    .to_string(),
            ));
        }
        self.send_test_delivery(&integration).await
    }

    pub async fn check_article_slug_live(
        &self,
        product_id: &str,
        slug: &str,
    ) -> Result<bool, EngineError> {
        self.check_article_slug_live_with_prefixes(product_id, slug, &[])
            .await
    }

    pub async fn check_article_slug_live_with_prefixes(
        &self,
        product_id: &str,
        slug: &str,
        extra_prefixes: &[String],
    ) -> Result<bool, EngineError> {
        let product = ProductRepo::new(self.pool.clone()).get(product_id).await?;
        let mut prefixes = product.blog_path_prefixes();
        for p in extra_prefixes {
            let trimmed = p.trim();
            if !trimmed.is_empty() && !prefixes.iter().any(|existing| existing == trimmed) {
                prefixes.push(trimmed.to_string());
            }
        }
        check_slug_already_live_with_timeout(
            &self.http_client,
            &product.website_url,
            &prefixes,
            slug,
            self.preflight_timeout,
        )
        .await
    }

    pub async fn verify_hub_schema(
        &self,
        product_id: &str,
        hub_id: crate::models::ContentCollection,
        integration_id: Option<&str>,
        cms_collection_override: Option<&str>,
    ) -> Result<CmsSchemaCheckReport, EngineError> {
        let product_repo = ProductRepo::new(self.pool.clone());
        let mut product = product_repo.get(product_id).await?;
        let mut hubs_map = crate::scalable::parse_hubs_config_map(&product.scalable_hubs_config_json);
        let hub_cfg = hubs_map.get(hub_id.as_str()).cloned().unwrap_or_default();

        let resolved_int_id = integration_id
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned)
            .or_else(|| {
                hub_cfg
                    .integration_id
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(ToOwned::to_owned)
            });

        let integration = match resolved_int_id {
            Some(ref id) => Some(self.get_integration(id).await?),
            None => self.get_default_integration(&product.id).await?,
        };

        let resolved_override = cms_collection_override
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .or_else(|| {
                hub_cfg
                    .cms_collection_override
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
            });

        let report = verify_cms_schema(
            &self.http_client,
            &self.vault,
            integration.as_ref(),
            hub_id,
            resolved_override,
        )
        .await?;

        if integration.is_some() && hub_id != crate::models::ContentCollection::Blog {
            let mut updated_cfg = hub_cfg;
            updated_cfg.schema_status = Some(match report.status {
                SchemaCheckStatus::Verified => "verified".to_string(),
                SchemaCheckStatus::Warning => "warning".to_string(),
                SchemaCheckStatus::MissingSchema => "missing_schema".to_string(),
                SchemaCheckStatus::AuthError => "auth_error".to_string(),
                SchemaCheckStatus::Unconfigured => "unconfigured".to_string(),
            });
            updated_cfg.schema_verified_at = Some(report.checked_at.clone());
            hubs_map.insert(hub_id.as_str().to_string(), updated_cfg);
            product.scalable_hubs_config_json = serde_json::to_string(&hubs_map)?;
            product.updated_at = now_utc_iso();
            let _ = product_repo.update(&product).await;
        }

        Ok(report)
    }
}

fn apply_collection_override(
    integration: &Integration,
    collection: crate::models::ContentCollection,
    collection_override: Option<&str>,
) -> Result<Integration, EngineError> {
    let Some(override_slug) = collection_override
        .map(str::trim)
        .filter(|s| !s.is_empty())
    else {
        if collection != crate::models::ContentCollection::Blog
            && integration.kind == IntegrationKind::LocalMarkdown
        {
            let mut cloned = integration.clone();
            let mut cfg: Value = serde_json::from_str(&cloned.config_json)?;
            if let Some(out_dir) = cfg.get("output_dir").and_then(Value::as_str) {
                let sub = std::path::Path::new(out_dir)
                    .join(collection.as_str())
                    .to_string_lossy()
                    .into_owned();
                cfg["output_dir"] = Value::String(sub);
                cloned.config_json = serde_json::to_string(&cfg)?;
            }
            return Ok(cloned);
        }
        return Ok(integration.clone());
    };

    let mut cloned = integration.clone();
    let mut cfg: Value = serde_json::from_str(&cloned.config_json)?;
    match cloned.kind {
        IntegrationKind::Sanity => {
            cfg["document_type"] = Value::String(override_slug.to_string());
        }
        IntegrationKind::Payload => {
            cfg["collection_slug"] = Value::String(override_slug.to_string());
        }
        IntegrationKind::Wordpress => {
            cfg["post_type"] = Value::String(override_slug.to_string());
        }
        IntegrationKind::LocalMarkdown => {
            if let Some(out_dir) = cfg.get("output_dir").and_then(Value::as_str) {
                let sub = std::path::Path::new(out_dir)
                    .join(override_slug)
                    .to_string_lossy()
                    .into_owned();
                cfg["output_dir"] = Value::String(sub);
            }
        }
        IntegrationKind::OutrankWebhook => {}
    }
    cloned.config_json = serde_json::to_string(&cfg)?;
    Ok(cloned)
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use wiremock::matchers::{header, method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    use super::*;
    use crate::OutWriterEngine;
    use crate::db::init_pool;
    use crate::models::{ArticleStatus, Product, new_uuid_v7, now_utc_iso};

    fn sample_article(product_id: &str) -> Article {
        Article {
            id: "01940c7a-8b12-7000-9a10-3f2b1c4d5e6f".to_string(),
            product_id: product_id.to_string(),
            scheduled_keyword_id: None,
            keyword: "contact enrichment api".to_string(),
            title: "Contact Enrichment API: How It Works and How to Choose One".to_string(),
            slug: "contact-enrichment-api".to_string(),
            meta_description:
                "Compare contact enrichment API fields, hit-rate checks, and webhook patterns for B2B GTM pipelines."
                    .to_string(),
            content_markdown:
                "## What a Contact Enrichment API Returns\n\nVerified company and contact fields."
                    .to_string(),
            content_html:
                "<h2>What a Contact Enrichment API Returns</h2><p>Verified company and contact fields.</p>"
                    .to_string(),
            image_url: Some(
                "https://assets.acmeapi.example/blog/contact-enrichment-api-cover.webp".to_string(),
            ),
            image_local_path: None,
            image_alt: "Contact Enrichment API cover diagram".to_string(),
            tags_json: r#"["contact enrichment","api","gtm"]"#.to_string(),
            seo_score: 92,
            seo_breakdown_json: "{}".to_string(),
            fact_audit_json: r#"{"passed":true,"violations":[]}"#.to_string(),
            slop_lint_json: r#"{"passed":true,"violations":[]}"#.to_string(),
            word_count: 1620,
            status: ArticleStatus::Ready,
            published_at: None,
            publish_error: None,
            force_published: false,
            force_published_at: None,
            content_collection: Default::default(),
            target_path_prefix: None,
            created_at: "2026-12-28T07:58:12Z".to_string(),
            updated_at: "2026-12-28T07:58:12Z".to_string(),
        }
    }

    async fn insert_article(pool: &SqlitePool, article: &Article) {
        sqlx::query(
            "INSERT INTO articles (
                id, product_id, scheduled_keyword_id, keyword, title, slug, meta_description,
                content_markdown, content_html, image_url, image_local_path, image_alt,
                tags_json, seo_score, seo_breakdown_json, fact_audit_json, slop_lint_json,
                word_count, status, published_at, publish_error, content_collection, created_at, updated_at
            ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(&article.id)
        .bind(&article.product_id)
        .bind(&article.scheduled_keyword_id)
        .bind(&article.keyword)
        .bind(&article.title)
        .bind(&article.slug)
        .bind(&article.meta_description)
        .bind(&article.content_markdown)
        .bind(&article.content_html)
        .bind(&article.image_url)
        .bind(&article.image_local_path)
        .bind(&article.image_alt)
        .bind(&article.tags_json)
        .bind(article.seo_score)
        .bind(&article.seo_breakdown_json)
        .bind(&article.fact_audit_json)
        .bind(&article.slop_lint_json)
        .bind(article.word_count)
        .bind(article.status.as_str())
        .bind(&article.published_at)
        .bind(&article.publish_error)
        .bind(article.content_collection.as_str())
        .bind(&article.created_at)
        .bind(&article.updated_at)
        .execute(pool)
        .await
        .unwrap();
    }

    #[tokio::test]
    async fn check_slug_already_live_distinguishes_200_404_405_head_fallback_and_homepage_redirects()
    {
        let server = MockServer::start().await;
        let client = reqwest::Client::new();
        let prefixes = vec!["/blog/".to_string(), "/guides/".to_string()];

        // 1. Live article on /blog/live-post -> 200 on HEAD
        Mock::given(method("HEAD"))
            .and(path("/blog/live-post"))
            .respond_with(ResponseTemplate::new(200))
            .mount(&server)
            .await;

        assert!(
            check_slug_already_live(&client, &server.uri(), &prefixes, "live-post")
                .await
                .unwrap()
        );

        // 2. 404 on both /blog/brand-new and /guides/brand-new -> false
        Mock::given(method("HEAD"))
            .and(path("/blog/brand-new"))
            .respond_with(ResponseTemplate::new(404))
            .mount(&server)
            .await;
        Mock::given(method("HEAD"))
            .and(path("/guides/brand-new"))
            .respond_with(ResponseTemplate::new(404))
            .mount(&server)
            .await;

        assert!(
            !check_slug_already_live(&client, &server.uri(), &prefixes, "brand-new")
                .await
                .unwrap()
        );

        // 3. Server rejects HEAD with 405 Method Not Allowed, GET returns 200 -> true
        Mock::given(method("HEAD"))
            .and(path("/blog/no-head-support"))
            .respond_with(ResponseTemplate::new(405))
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .and(path("/blog/no-head-support"))
            .respond_with(ResponseTemplate::new(200).set_body_string("<html>article</html>"))
            .mount(&server)
            .await;

        assert!(
            check_slug_already_live(&client, &server.uri(), &prefixes, "no-head-support")
                .await
                .unwrap()
        );

        // 4. Soft-404 redirect to homepage `/` -> must return false, NOT true!
        Mock::given(method("HEAD"))
            .and(path("/blog/soft-redirect-post"))
            .respond_with(
                ResponseTemplate::new(302).insert_header("Location", format!("{}/", server.uri())),
            )
            .mount(&server)
            .await;
        Mock::given(method("HEAD"))
            .and(path("/guides/soft-redirect-post"))
            .respond_with(ResponseTemplate::new(404))
            .mount(&server)
            .await;
        Mock::given(method("HEAD"))
            .and(path("/"))
            .respond_with(ResponseTemplate::new(200))
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .and(path("/"))
            .respond_with(ResponseTemplate::new(200))
            .mount(&server)
            .await;

        assert!(
            !check_slug_already_live(&client, &server.uri(), &prefixes, "soft-redirect-post")
                .await
                .unwrap()
        );

        // 5. Found under second prefix `/guides/second-prefix-hit` when `/blog/` returns 404
        Mock::given(method("HEAD"))
            .and(path("/blog/second-prefix-hit"))
            .respond_with(ResponseTemplate::new(404))
            .mount(&server)
            .await;
        Mock::given(method("HEAD"))
            .and(path("/guides/second-prefix-hit"))
            .respond_with(ResponseTemplate::new(200))
            .mount(&server)
            .await;

        assert!(
            check_slug_already_live(&client, &server.uri(), &prefixes, "second-prefix-hit")
                .await
                .unwrap()
        );

        // 6. Soft redirect to `/blog/` index -> false, whereas trailing-slash redirect `/blog/trailing-ok/` -> true
        Mock::given(method("HEAD"))
            .and(path("/blog/blog-index-redirect"))
            .respond_with(
                ResponseTemplate::new(302)
                    .insert_header("Location", format!("{}/blog/", server.uri())),
            )
            .mount(&server)
            .await;
        Mock::given(method("HEAD"))
            .and(path("/guides/blog-index-redirect"))
            .respond_with(ResponseTemplate::new(404))
            .mount(&server)
            .await;
        Mock::given(method("HEAD"))
            .and(path("/blog/"))
            .respond_with(ResponseTemplate::new(200))
            .mount(&server)
            .await;

        assert!(
            !check_slug_already_live(&client, &server.uri(), &prefixes, "blog-index-redirect")
                .await
                .unwrap()
        );

        Mock::given(method("HEAD"))
            .and(path("/blog/trailing-ok"))
            .respond_with(
                ResponseTemplate::new(301)
                    .insert_header("Location", format!("{}/blog/trailing-ok/", server.uri())),
            )
            .mount(&server)
            .await;
        Mock::given(method("HEAD"))
            .and(path("/blog/trailing-ok/"))
            .respond_with(ResponseTemplate::new(200))
            .mount(&server)
            .await;

        assert!(
            check_slug_already_live(&client, &server.uri(), &prefixes, "trailing-ok")
                .await
                .unwrap()
        );
    }

    #[tokio::test]
    async fn check_slug_already_live_enforces_bounded_timeout_on_stalled_origin() {
        let server = MockServer::start().await;
        let prefixes = vec!["/blog/".to_string()];

        // Origin stalls for 400ms on both HEAD and 405->GET fallback
        Mock::given(method("HEAD"))
            .and(path("/blog/stalled-head"))
            .respond_with(ResponseTemplate::new(200).set_delay(Duration::from_millis(400)))
            .mount(&server)
            .await;

        Mock::given(method("HEAD"))
            .and(path("/blog/stalled-get-fallback"))
            .respond_with(ResponseTemplate::new(405))
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .and(path("/blog/stalled-get-fallback"))
            .respond_with(ResponseTemplate::new(200).set_delay(Duration::from_millis(400)))
            .mount(&server)
            .await;

        let bare_client = reqwest::Client::new();
        let err_head = check_slug_already_live_with_timeout(
            &bare_client,
            &server.uri(),
            &prefixes,
            "stalled-head",
            Duration::from_millis(60),
        )
        .await
        .expect_err("stalled HEAD origin must fail with bounded timeout");
        assert!(matches!(err_head, EngineError::External(_)));

        let err_get = check_slug_already_live_with_timeout(
            &bare_client,
            &server.uri(),
            &prefixes,
            "stalled-get-fallback",
            Duration::from_millis(60),
        )
        .await
        .expect_err("stalled GET fallback origin must fail with bounded timeout");
        assert!(matches!(err_get, EngineError::External(_)));

        // Also verify PublisherService::check_article_slug_live honors configured request_timeout
        let tmp = tempfile::tempdir().unwrap();
        let pool = init_pool(&tmp.path().join("preflight-timeout.db"))
            .await
            .unwrap();
        let vault = Vault::new_file(tmp.path().join("secrets.vault"), b"test-master-key");
        let engine = OutWriterEngine::new(pool, vault);

        let product = Product::new_default("StalledSite", &server.uri());
        engine.products().create(&product).await.unwrap();

        let svc = engine
            .publishers()
            .with_request_timeout(Duration::from_millis(60));
        let svc_err = svc
            .check_article_slug_live(&product.id, "stalled-head")
            .await
            .expect_err("PublisherService::check_article_slug_live must time out on stalled origin");
        assert!(matches!(svc_err, EngineError::External(_)));
    }

    #[tokio::test]
    async fn publisher_service_manages_default_integrations_and_transitions_article_publish_status()
    {
        let tmp = tempfile::tempdir().unwrap();
        let pool = init_pool(&tmp.path().join("outwriter.db")).await.unwrap();
        let vault = Vault::new_file(tmp.path().join("secrets.vault"), b"test-master-key");
        let engine = OutWriterEngine::new(pool.clone(), vault);

        let product = Product::new_default("AcmeAPI", "https://acmeapi.example");
        engine.products().create(&product).await.unwrap();

        let server = MockServer::start().await;
        let pub_svc = engine
            .publishers()
            .with_retry_base_delay(Duration::from_millis(5));

        let now = now_utc_iso();
        let int_a = Integration {
            id: new_uuid_v7(),
            product_id: product.id.clone(),
            name: "Primary Outrank Webhook".to_string(),
            kind: IntegrationKind::OutrankWebhook,
            config_json: serde_json::json!({
                "endpoint_url": format!("{}/api/outrank", server.uri())
            })
            .to_string(),
            secret_ref: Some("webhook_acmeapi_a".to_string()),
            handles_updates: true,
            is_default: true,
            created_at: now.clone(),
            updated_at: now.clone(),
        };
        pub_svc
            .upsert_integration(&int_a, Some("token_alpha_secret"))
            .await
            .unwrap();

        assert_eq!(
            pub_svc
                .get_default_integration(&product.id)
                .await
                .unwrap()
                .unwrap()
                .id,
            int_a.id
        );

        // Inserting a second integration with `is_default = true` clears `is_default` on `int_a` atomically
        let md_dir = tmp.path().join("md-export");
        let int_b = Integration {
            id: new_uuid_v7(),
            product_id: product.id.clone(),
            name: "Local Git Export".to_string(),
            kind: IntegrationKind::LocalMarkdown,
            config_json: serde_json::json!({
                "output_dir": md_dir
            })
            .to_string(),
            secret_ref: None,
            handles_updates: true,
            is_default: true,
            created_at: now.clone(),
            updated_at: now,
        };
        pub_svc.upsert_integration(&int_b, None).await.unwrap();

        let all = pub_svc.list_integrations(&product.id).await.unwrap();
        assert_eq!(all.len(), 2);
        let defaults: Vec<&Integration> = all.iter().filter(|i| i.is_default).collect();
        assert_eq!(defaults.len(), 1);
        assert_eq!(defaults[0].id, int_b.id);

        // Flip `int_a` back to default and test `test_webhook_delivery` + `publish_article`
        pub_svc.upsert_integration(&int_a, None).await.unwrap();
        assert_eq!(
            pub_svc
                .get_default_integration(&product.id)
                .await
                .unwrap()
                .unwrap()
                .id,
            int_a.id
        );

        // First simulate webhook failure (401) -> article status becomes `publish_failed` with `publish_error`
        let article = sample_article(&product.id);
        insert_article(&pool, &article).await;

        Mock::given(method("POST"))
            .and(path("/api/outrank"))
            .respond_with(ResponseTemplate::new(401).set_body_string("invalid token"))
            .up_to_n_times(1)
            .mount(&server)
            .await;

        let err = pub_svc
            .publish_article(&article.id, None, PublishMode::Create)
            .await
            .unwrap_err();
        assert!(err.to_string().contains("401"));

        let failed_article = engine.articles().get_article(&article.id).await.unwrap();
        assert_eq!(failed_article.status, ArticleStatus::PublishFailed);
        assert!(failed_article.published_at.is_none());
        assert!(
            failed_article
                .publish_error
                .as_deref()
                .unwrap_or_default()
                .contains("401")
        );

        // Now mount 200 OK -> `test_webhook_delivery` + `publish_article` transitions to `published` and clears `publish_error`
        Mock::given(method("POST"))
            .and(path("/api/outrank"))
            .and(header("authorization", "Bearer token_alpha_secret"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "ok": true
            })))
            .expect(2)
            .mount(&server)
            .await;

        let test_receipt = pub_svc.test_webhook_delivery(&int_a.id).await.unwrap();
        assert_eq!(test_receipt.status_code, Some(200));

        let receipt = pub_svc
            .publish_article(&article.id, None, PublishMode::Create)
            .await
            .unwrap();
        assert_eq!(receipt.status_code, Some(200));

        let published_article = engine.articles().get_article(&article.id).await.unwrap();
        assert_eq!(published_article.status, ArticleStatus::Published);
        assert!(published_article.published_at.is_some());
        assert!(published_article.publish_error.is_none());

        // Delete non-default integration and verify clean removal
        pub_svc.delete_integration(&int_b.id).await.unwrap();
        assert_eq!(pub_svc.list_integrations(&product.id).await.unwrap().len(), 1);
    }

    #[tokio::test]
    async fn publisher_service_enforces_webhook_only_test_delivery_quality_gates_timeout_independence_and_preserves_published_at_on_update()
    {
        let tmp = tempfile::tempdir().unwrap();
        let pool = init_pool(&tmp.path().join("pub-gates.db")).await.unwrap();
        let vault = Vault::new_file(tmp.path().join("secrets.vault"), b"test-master-key");
        let engine = OutWriterEngine::new(pool.clone(), vault);

        let product = Product::new_default("AcmeAPI", "https://acmeapi.example");
        engine.products().create(&product).await.unwrap();

        // 1. Explicit preflight_timeout must NOT be clobbered by a later with_request_timeout call
        let configured = engine
            .publishers()
            .with_preflight_timeout(Duration::from_secs(7))
            .with_request_timeout(Duration::from_secs(45));
        assert_eq!(configured.preflight_timeout(), Duration::from_secs(7));
        assert_eq!(configured.request_timeout(), Duration::from_secs(45));

        // 2. `test_webhook_delivery` must reject `local_markdown` and `wordpress` integrations
        let md_dir = tmp.path().join("md-out");
        let now = now_utc_iso();
        let md_int = Integration {
            id: new_uuid_v7(),
            product_id: product.id.clone(),
            name: "Local Markdown".to_string(),
            kind: IntegrationKind::LocalMarkdown,
            config_json: serde_json::json!({ "output_dir": md_dir }).to_string(),
            secret_ref: None,
            handles_updates: true,
            is_default: true,
            created_at: now.clone(),
            updated_at: now.clone(),
        };
        engine
            .publishers()
            .upsert_integration(&md_int, None)
            .await
            .unwrap();

        let md_test_err = engine
            .publishers()
            .test_webhook_delivery(&md_int.id)
            .await
            .unwrap_err();
        assert!(matches!(
            md_test_err,
            EngineError::Validation(ref msg) if msg.contains("only supported for outrank_webhook")
        ));
        assert!(!md_dir.exists(), "rejected test delivery must not write files");

        let wp_int = Integration {
            id: new_uuid_v7(),
            product_id: product.id.clone(),
            name: "WordPress Site".to_string(),
            kind: IntegrationKind::Wordpress,
            config_json: serde_json::json!({
                "site_url": "https://blog.acmeapi.example",
                "username": "editor"
            })
            .to_string(),
            secret_ref: Some("wp_tok".to_string()),
            handles_updates: true,
            is_default: false,
            created_at: now.clone(),
            updated_at: now,
        };
        engine
            .publishers()
            .upsert_integration(&wp_int, Some("app-pass"))
            .await
            .unwrap();
        let wp_test_err = engine
            .publishers()
            .test_webhook_delivery(&wp_int.id)
            .await
            .unwrap_err();
        assert!(matches!(
            wp_test_err,
            EngineError::Validation(ref msg) if msg.contains("only supported for outrank_webhook")
        ));

        // 3. Quality gating blocks publishing articles with failed fact audit, malformed audit JSON, or slop words
        let mut fact_failed = sample_article(&product.id);
        fact_failed.id = new_uuid_v7();
        fact_failed.slug = "fact-failed-post".to_string();
        fact_failed.fact_audit_json = r#"{"passed":false,"violations":[{"quote":"99.999%","explanation":"wrong SLA","fix":"99.95%"}]}"#.to_string();
        insert_article(&pool, &fact_failed).await;

        let err_fact = engine
            .publishers()
            .publish_article(&fact_failed.id, Some(&md_int.id), PublishMode::Create)
            .await
            .unwrap_err();
        assert!(matches!(err_fact, EngineError::Validation(_)));

        let mut slop_failed = sample_article(&product.id);
        slop_failed.id = new_uuid_v7();
        slop_failed.slug = "slop-failed-post".to_string();
        slop_failed.content_markdown = "## Intro\n\nLet's dive in and delve into metrics.".to_string();
        insert_article(&pool, &slop_failed).await;

        let err_slop = engine
            .publishers()
            .publish_article(&slop_failed.id, Some(&md_int.id), PublishMode::Create)
            .await
            .unwrap_err();
        assert!(matches!(err_slop, EngineError::Validation(_)));

        // Explicit `force = true` (`--force`) overrides quality gate when operator demands it
        engine
            .publishers()
            .publish_article_with_options(&slop_failed.id, Some(&md_int.id), PublishMode::Create, true)
            .await
            .unwrap();

        let forced_slop = engine.articles().get_article(&slop_failed.id).await.unwrap();
        assert_eq!(forced_slop.status, ArticleStatus::Published);
        assert!(forced_slop.force_published);
        assert!(forced_slop.force_published_at.is_some());
        let forced_revs = engine.articles().list_revisions(&slop_failed.id).await.unwrap();
        assert!(forced_revs.iter().any(|r| r.reason == "force_published"));

        // 4. `PublishMode::Update` preserves original `published_at` timestamp
        let mut clean_art = sample_article(&product.id);
        clean_art.id = new_uuid_v7();
        clean_art.slug = "preserve-published-at".to_string();
        clean_art.status = ArticleStatus::Published;
        clean_art.published_at = Some("2026-10-01T08:30:00.000Z".to_string());
        insert_article(&pool, &clean_art).await;

        engine
            .publishers()
            .publish_article(&clean_art.id, Some(&md_int.id), PublishMode::Update)
            .await
            .unwrap();

        let reloaded = engine.articles().get_article(&clean_art.id).await.unwrap();
        assert_eq!(
            reloaded.published_at.as_deref(),
            Some("2026-10-01T08:30:00.000Z"),
            "PublishMode::Update must preserve original published_at timestamp"
        );

        // 5. Pre-publish CMS schema gate blocks scalable hub publish when remote collection is missing
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/api/glossary"))
            .respond_with(ResponseTemplate::new(404))
            .mount(&server)
            .await;

        let payload_int = Integration {
            id: new_uuid_v7(),
            product_id: product.id.clone(),
            name: "Payload Prod".into(),
            kind: IntegrationKind::Payload,
            config_json: serde_json::json!({
                "site_url": server.uri(),
                "collection_slug": "posts",
            })
            .to_string(),
            secret_ref: Some("payload_key".into()),
            handles_updates: true,
            is_default: false,
            created_at: now_utc_iso(),
            updated_at: now_utc_iso(),
        };
        engine
            .publishers()
            .upsert_integration(&payload_int, Some("pk_test_123"))
            .await
            .unwrap();

        let mut prod_updated = engine.products().get(&product.id).await.unwrap();
        prod_updated.scalable_hubs_config_json = serde_json::json!({
            "glossary": {
                "enabled": true,
                "integration_id": payload_int.id,
                "cms_collection_override": "glossary"
            }
        })
        .to_string();
        engine.products().update(&prod_updated).await.unwrap();

        let mut glossary_art = sample_article(&product.id);
        glossary_art.id = new_uuid_v7();
        glossary_art.slug = "what-is-waterfall-enrichment".into();
        glossary_art.content_collection = crate::models::ContentCollection::Glossary;
        insert_article(&pool, &glossary_art).await;

        let schema_err = engine
            .publishers()
            .publish_article(&glossary_art.id, None, PublishMode::Create)
            .await
            .unwrap_err();
        assert!(schema_err.to_string().contains("CMS schema check failed"));
        assert!(schema_err.to_string().contains("glossary"));
    }
}
