use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use pulldown_cmark::{Event, Options, Parser, Tag};
use scraper::{Html, Selector};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::EngineError;
use crate::models::{Article, Integration, IntegrationKind, now_utc_iso};
use crate::providers::assets::validate_public_https_url;
use crate::publishers::{
    PublishMode, PublishReceipt, Publisher, validate_authenticated_endpoint_url,
};
use crate::secrets::Vault;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OutrankWebhookConfig {
    #[serde(alias = "url", alias = "webhook_url")]
    pub endpoint_url: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OutrankArticleDto {
    pub id: String,
    pub title: String,
    pub content_markdown: String,
    pub content_html: String,
    pub meta_description: String,
    pub created_at: String,
    pub image_url: String,
    pub image_alt: String,
    pub slug: String,
    pub tags: Vec<String>,
}

impl OutrankArticleDto {
    pub fn from_article(article: &Article) -> Result<Self, EngineError> {
        let tags: Vec<String> = if article.tags_json.trim().is_empty() {
            Vec::new()
        } else {
            serde_json::from_str(&article.tags_json).map_err(|e| {
                EngineError::Validation(format!(
                    "invalid tags_json on article '{}': {e}",
                    article.id
                ))
            })?
        };

        Ok(Self {
            id: article.id.clone(),
            title: article.title.clone(),
            content_markdown: article.content_markdown.clone(),
            content_html: article.content_html.clone(),
            meta_description: article.meta_description.clone(),
            created_at: article.created_at.clone(),
            image_url: article
                .image_url
                .as_deref()
                .map(str::trim)
                .unwrap_or("")
                .to_string(),
            image_alt: article.image_alt.clone(),
            slug: article.slug.clone(),
            tags,
        })
    }
}

#[derive(Debug, Clone, Serialize)]
struct PublishArticlesEnvelope {
    event_type: &'static str,
    timestamp: String,
    data: PublishArticlesData,
}

#[derive(Debug, Clone, Serialize)]
struct PublishArticlesData {
    articles: Vec<OutrankArticleDto>,
}

#[derive(Debug, Clone, Serialize)]
struct UpdateArticleEnvelope {
    event_type: &'static str,
    timestamp: String,
    data: UpdateArticleData,
}

#[derive(Debug, Clone, Serialize)]
struct UpdateArticleData {
    article: OutrankArticleDto,
}

pub fn retry_backoff_schedule(base: Duration) -> [Duration; 3] {
    [base, base.saturating_mul(2), base.saturating_mul(4)]
}

fn validate_html_fragment_image_urls(html_fragment: &str, context: &str) -> Result<(), EngineError> {
    if html_fragment.trim().is_empty() {
        return Ok(());
    }

    let sel = Selector::parse("img, source")
        .map_err(|e| EngineError::Validation(format!("HTML selector error: {e:?}")))?;
    let doc = Html::parse_fragment(html_fragment);

    for el in doc.select(&sel) {
        if let Some(src) = el.value().attr("src") {
            validate_public_https_url(src).map_err(|e| {
                EngineError::Validation(format!(
                    "SSRF check rejected {context} HTML image src {src:?}: {e}"
                ))
            })?;
        }
        if let Some(srcset) = el.value().attr("srcset") {
            for candidate in srcset.split(',') {
                let url_part = candidate.split_whitespace().next().unwrap_or("");
                if !url_part.is_empty() {
                    validate_public_https_url(url_part).map_err(|e| {
                        EngineError::Validation(format!(
                            "SSRF check rejected {context} HTML image srcset URL {url_part:?}: {e}"
                        ))
                    })?;
                }
            }
        }
    }

    Ok(())
}

pub fn validate_article_public_assets(article: &Article) -> Result<(), EngineError> {
    if let Some(ref cover_url) = article.image_url
        && !cover_url.trim().is_empty()
    {
        validate_public_https_url(cover_url).map_err(|e| {
            EngineError::Validation(format!(
                "SSRF check rejected cover image_url {:?}: {e}",
                cover_url
            ))
        })?;
    }

    let mut raw_md_html = String::new();
    for event in Parser::new_ext(&article.content_markdown, Options::all()) {
        match event {
            Event::Start(Tag::Image { dest_url, .. }) => {
                let url_str = dest_url.as_ref();
                validate_public_https_url(url_str).map_err(|e| {
                    EngineError::Validation(format!(
                        "SSRF check rejected inline Markdown image URL {url_str:?}: {e}"
                    ))
                })?;
            }
            Event::Html(html) | Event::InlineHtml(html) => {
                raw_md_html.push_str(html.as_ref());
                raw_md_html.push('\n');
            }
            _ => {}
        }
    }

    if !raw_md_html.is_empty() {
        validate_html_fragment_image_urls(&raw_md_html, "inline Markdown")?;
    }

    validate_html_fragment_image_urls(&article.content_html, "content_html")?;

    Ok(())
}

#[derive(Clone)]
pub struct OutrankWebhookPublisher {
    vault: Arc<Vault>,
    client: reqwest::Client,
    retry_base_delay: Duration,
    request_timeout: Duration,
}

impl OutrankWebhookPublisher {
    pub fn new(vault: Arc<Vault>) -> Self {
        let client = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(10))
            .timeout(Duration::from_secs(60))
            .build()
            .unwrap_or_else(|_| reqwest::Client::new());
        Self {
            vault,
            client,
            retry_base_delay: Duration::from_secs(1),
            request_timeout: Duration::from_secs(30),
        }
    }

    pub fn with_client(mut self, client: reqwest::Client) -> Self {
        self.client = client;
        self
    }

    pub fn with_retry_base_delay(mut self, base_delay: Duration) -> Self {
        self.retry_base_delay = base_delay;
        self
    }

    pub fn with_request_timeout(mut self, timeout: Duration) -> Self {
        self.request_timeout = timeout;
        self
    }

    fn resolve_endpoint_and_token(
        &self,
        integration: &Integration,
    ) -> Result<(url::Url, String), EngineError> {
        if integration.kind != IntegrationKind::OutrankWebhook {
            return Err(EngineError::Validation(format!(
                "expected outrank_webhook integration kind, got {}",
                integration.kind.as_str()
            )));
        }

        let cfg: OutrankWebhookConfig =
            serde_json::from_str(&integration.config_json).map_err(|e| {
                EngineError::Validation(format!(
                    "invalid OutrankWebhookConfig JSON on integration '{}': {e}",
                    integration.name
                ))
            })?;

        let endpoint = validate_authenticated_endpoint_url(
            &cfg.endpoint_url,
            "Outrank webhook endpoint_url",
        )?;

        let secret_ref = integration
            .secret_ref
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| {
                EngineError::Validation(format!(
                    "Outrank webhook integration '{}' is missing secret_ref",
                    integration.name
                ))
            })?;

        let raw_token = self.vault.get_secret(secret_ref)?.ok_or_else(|| {
            EngineError::NotFound(format!(
                "Outrank webhook bearer token not found in Vault for key '{secret_ref}'"
            ))
        })?;

        let token = raw_token.trim().to_string();
        if token.is_empty() || token.contains('\r') || token.contains('\n') {
            return Err(EngineError::Validation(
                "Outrank webhook bearer token must be non-empty and single-line".to_string(),
            ));
        }

        Ok((endpoint, token))
    }

    async fn dispatch_json_with_retries(
        &self,
        integration: &Integration,
        endpoint: &url::Url,
        bearer_token: &str,
        payload_bytes: Vec<u8>,
        timestamp: String,
        mode: PublishMode,
    ) -> Result<PublishReceipt, EngineError> {
        let delays = retry_backoff_schedule(self.retry_base_delay);
        let auth_header = format!("Bearer {bearer_token}");

        for attempt in 0..=delays.len() {
            let send_res = self
                .client
                .post(endpoint.clone())
                .timeout(self.request_timeout)
                .header("Content-Type", "application/json")
                .header("Authorization", &auth_header)
                .body(payload_bytes.clone())
                .send()
                .await;

            match send_res {
                Ok(resp) => {
                    let status = resp.status();
                    if status.is_success() {
                        let body_bytes = resp.bytes().await.unwrap_or_default();
                        let (remote_id, remote_url) = serde_json::from_slice::<Value>(&body_bytes)
                            .ok()
                            .map(|val| {
                                let id = val
                                    .get("id")
                                    .and_then(|v| {
                                        v.as_str()
                                            .map(ToOwned::to_owned)
                                            .or_else(|| v.as_i64().map(|n| n.to_string()))
                                    });
                                let url = val
                                    .get("url")
                                    .or_else(|| val.get("link"))
                                    .and_then(Value::as_str)
                                    .map(ToOwned::to_owned);
                                (id, url)
                            })
                            .unwrap_or((None, None));

                        return Ok(PublishReceipt {
                            integration_id: integration.id.clone(),
                            integration_kind: IntegrationKind::OutrankWebhook,
                            mode,
                            delivered_at: timestamp,
                            remote_id,
                            remote_url,
                            status_code: Some(status.as_u16()),
                            local_paths: Vec::new(),
                            message: format!(
                                "Outrank webhook ({}) delivered with HTTP {}",
                                mode.as_str(),
                                status.as_u16()
                            ),
                        });
                    }

                    let body_snippet = resp.text().await.unwrap_or_default();
                    let retryable =
                        status.is_server_error() || status.as_u16() == 408 || status.as_u16() == 429;
                    if retryable && attempt < delays.len() {
                        tokio::time::sleep(delays[attempt]).await;
                        continue;
                    }

                    return Err(EngineError::External(format!(
                        "Outrank webhook delivery failed with HTTP {status}: {body_snippet}"
                    )));
                }
                Err(err) => {
                    let retryable = err.is_timeout() || err.is_connect() || err.is_request();
                    if retryable && attempt < delays.len() {
                        tokio::time::sleep(delays[attempt]).await;
                        continue;
                    }

                    return Err(EngineError::External(format!(
                        "Outrank webhook request failed after {} attempt(s): {err}",
                        attempt + 1
                    )));
                }
            }
        }

        Err(EngineError::External(
            "Outrank webhook exhausted all retry attempts".to_string(),
        ))
    }

    pub async fn publish_batch(
        &self,
        articles: &[Article],
        integration: &Integration,
    ) -> Result<PublishReceipt, EngineError> {
        if articles.is_empty() {
            return Err(EngineError::Validation(
                "publish_batch requires at least one article".to_string(),
            ));
        }

        let (endpoint, token) = self.resolve_endpoint_and_token(integration)?;
        let mut dtos = Vec::with_capacity(articles.len());
        for article in articles {
            validate_article_public_assets(article)?;
            dtos.push(OutrankArticleDto::from_article(article)?);
        }

        let timestamp = now_utc_iso();
        let envelope = PublishArticlesEnvelope {
            event_type: "publish_articles",
            timestamp: timestamp.clone(),
            data: PublishArticlesData { articles: dtos },
        };
        let payload_bytes = serde_json::to_vec(&envelope)?;

        self.dispatch_json_with_retries(
            integration,
            &endpoint,
            &token,
            payload_bytes,
            timestamp,
            PublishMode::Create,
        )
        .await
    }
}

#[async_trait]
impl Publisher for OutrankWebhookPublisher {
    async fn publish(
        &self,
        article: &Article,
        integration: &Integration,
        mode: PublishMode,
    ) -> Result<PublishReceipt, EngineError> {
        match mode {
            PublishMode::Create => {
                self.publish_batch(std::slice::from_ref(article), integration)
                    .await
            }
            PublishMode::Update => {
                if !integration.handles_updates {
                    return Err(EngineError::Validation(format!(
                        "integration '{}' has handles_updates=false and does not accept update_article",
                        integration.name
                    )));
                }
                if article.slug.trim().is_empty() {
                    return Err(EngineError::Validation(
                        "update_article requires a non-empty article slug".to_string(),
                    ));
                }

                let (endpoint, token) = self.resolve_endpoint_and_token(integration)?;
                validate_article_public_assets(article)?;
                let dto = OutrankArticleDto::from_article(article)?;

                let timestamp = now_utc_iso();
                let envelope = UpdateArticleEnvelope {
                    event_type: "update_article",
                    timestamp: timestamp.clone(),
                    data: UpdateArticleData { article: dto },
                };
                let payload_bytes = serde_json::to_vec(&envelope)?;

                self.dispatch_json_with_retries(
                    integration,
                    &endpoint,
                    &token,
                    payload_bytes,
                    timestamp,
                    PublishMode::Update,
                )
                .await
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::{Duration, Instant};

    use chrono::DateTime;
    use serde_json::Value;
    use wiremock::matchers::{header, method, path};
    use wiremock::{Mock, MockServer, Request, Respond, ResponseTemplate};

    use super::*;
    use crate::models::{ArticleStatus, IntegrationKind, new_uuid_v7, now_utc_iso};

    fn test_vault(tmp: &tempfile::TempDir, secret_ref: &str, token: &str) -> Arc<Vault> {
        let vault = Vault::new_file(tmp.path().join("secrets.vault"), b"webhook-test-key");
        vault.set_secret(secret_ref, token).unwrap();
        Arc::new(vault)
    }

    fn webhook_integration(
        endpoint_url: &str,
        secret_ref: &str,
        handles_updates: bool,
    ) -> Integration {
        let now = now_utc_iso();
        Integration {
            id: new_uuid_v7(),
            product_id: new_uuid_v7(),
            name: "AcmeAPI Outrank Webhook".to_string(),
            kind: IntegrationKind::OutrankWebhook,
            config_json: serde_json::json!({ "endpoint_url": endpoint_url }).to_string(),
            secret_ref: Some(secret_ref.to_string()),
            handles_updates,
            is_default: true,
            created_at: now.clone(),
            updated_at: now,
        }
    }

    fn sample_article() -> Article {
        Article {
            id: "01940c7a-8b12-7000-9a10-3f2b1c4d5e6f".to_string(),
            product_id: "01940c7a-0000-7000-8000-000000000001".to_string(),
            scheduled_keyword_id: None,
            keyword: "contact enrichment api".to_string(),
            title: "Contact Enrichment API: How It Works and How to Choose One".to_string(),
            slug: "contact-enrichment-api".to_string(),
            meta_description:
                "Compare contact enrichment API fields, hit-rate checks, and webhook patterns for B2B GTM pipelines."
                    .to_string(),
            content_markdown: "## What a Contact Enrichment API Returns\n\nDetailed GFM body.\n\n![Architecture](https://assets.acmeapi.example/blog/enrichment-arch.webp)".to_string(),
            content_html: "<h2>What a Contact Enrichment API Returns</h2><p>Detailed GFM body.</p><img src=\"https://assets.acmeapi.example/blog/enrichment-arch.webp\" alt=\"Architecture\">".to_string(),
            image_url: Some("https://assets.acmeapi.example/blog/contact-enrichment-api-cover.webp".to_string()),
            image_local_path: None,
            image_alt: "Contact Enrichment API cover diagram".to_string(),
            tags_json: r#"["contact enrichment","api","gtm"]"#.to_string(),
            seo_score: 94,
            seo_breakdown_json: "{}".to_string(),
            fact_audit_json: "{}".to_string(),
            slop_lint_json: "{}".to_string(),
            word_count: 1650,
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

    #[tokio::test]
    async fn outrank_webhook_matches_verbatim_publish_and_update_envelopes_and_bearer_auth() {
        let server = MockServer::start().await;
        let tmp = tempfile::tempdir().unwrap();
        let vault = test_vault(&tmp, "outrank_secret", "test_secret_token");

        Mock::given(method("POST"))
            .and(path("/api/outrank"))
            .and(header("authorization", "Bearer test_secret_token"))
            .and(header("content-type", "application/json"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "received": true
            })))
            .expect(2)
            .mount(&server)
            .await;

        let endpoint = format!("{}/api/outrank", server.uri());
        let integration = webhook_integration(&endpoint, "outrank_secret", true);
        let publisher = OutrankWebhookPublisher::new(vault.clone());
        let article = sample_article();

        // 1. PublishMode::Create -> publish_articles array envelope
        let create_receipt = publisher
            .publish(&article, &integration, PublishMode::Create)
            .await
            .unwrap();
        assert_eq!(create_receipt.mode, PublishMode::Create);
        assert_eq!(create_receipt.status_code, Some(200));

        // 2. PublishMode::Update -> update_article single-object envelope
        let mut updated_article = article.clone();
        updated_article.title =
            "Contact Enrichment API: Fields, Hit Rates, and Integration".to_string();
        let update_receipt = publisher
            .publish(&updated_article, &integration, PublishMode::Update)
            .await
            .unwrap();
        assert_eq!(update_receipt.mode, PublishMode::Update);
        assert_eq!(update_receipt.status_code, Some(200));

        let received = server.received_requests().await.unwrap();
        assert_eq!(received.len(), 2);

        // Verify Request 1: `publish_articles`
        let body_create: Value = serde_json::from_slice(&received[0].body).unwrap();
        assert_eq!(body_create.as_object().unwrap().len(), 3);
        assert_eq!(body_create["event_type"], "publish_articles");
        let ts_create = body_create["timestamp"].as_str().unwrap();
        assert!(DateTime::parse_from_rfc3339(ts_create).is_ok());

        let articles_arr = body_create["data"]["articles"].as_array().unwrap();
        assert_eq!(articles_arr.len(), 1);
        assert!(body_create["data"].get("article").is_none());

        let dto = articles_arr[0].as_object().unwrap();
        let expected_keys = [
            "id",
            "title",
            "content_markdown",
            "content_html",
            "meta_description",
            "created_at",
            "image_url",
            "image_alt",
            "slug",
            "tags",
        ];
        assert_eq!(dto.len(), expected_keys.len());
        for k in expected_keys {
            assert!(dto.contains_key(k), "missing verbatim article key {k}");
        }
        assert_eq!(dto["id"], "01940c7a-8b12-7000-9a10-3f2b1c4d5e6f");
        assert_eq!(
            dto["title"],
            "Contact Enrichment API: How It Works and How to Choose One"
        );
        assert_eq!(dto["slug"], "contact-enrichment-api");
        assert_eq!(dto["created_at"], "2026-12-28T07:58:12Z");
        assert_eq!(
            dto["image_url"],
            "https://assets.acmeapi.example/blog/contact-enrichment-api-cover.webp"
        );
        assert_eq!(dto["image_alt"], "Contact Enrichment API cover diagram");
        assert_eq!(
            dto["tags"],
            serde_json::json!(["contact enrichment", "api", "gtm"])
        );

        // Verify Request 2: `update_article`
        let body_update: Value = serde_json::from_slice(&received[1].body).unwrap();
        assert_eq!(body_update.as_object().unwrap().len(), 3);
        assert_eq!(body_update["event_type"], "update_article");
        let ts_update = body_update["timestamp"].as_str().unwrap();
        assert!(DateTime::parse_from_rfc3339(ts_update).is_ok());
        assert!(body_update["data"].get("articles").is_none());

        let upd_obj = body_update["data"]["article"].as_object().unwrap();
        assert_eq!(upd_obj.len(), expected_keys.len());
        for k in expected_keys {
            assert!(upd_obj.contains_key(k), "missing verbatim update key {k}");
        }
        assert_eq!(
            upd_obj["title"],
            "Contact Enrichment API: Fields, Hit Rates, and Integration"
        );
        assert_eq!(upd_obj["slug"], "contact-enrichment-api");

        // 3. When `handles_updates == false`, `PublishMode::Update` must fail validation before sending
        let create_only_int = webhook_integration(&endpoint, "outrank_secret", false);
        let err = publisher
            .publish(&updated_article, &create_only_int, PublishMode::Update)
            .await
            .unwrap_err();
        assert!(matches!(err, EngineError::Validation(_)));
    }

    struct SequenceResponder {
        calls: Arc<AtomicUsize>,
        statuses: Vec<u16>,
    }

    impl Respond for SequenceResponder {
        fn respond(&self, _request: &Request) -> ResponseTemplate {
            let idx = self.calls.fetch_add(1, Ordering::SeqCst);
            let code = self
                .statuses
                .get(idx)
                .copied()
                .unwrap_or_else(|| *self.statuses.last().unwrap_or(&500));
            ResponseTemplate::new(code)
        }
    }

    #[tokio::test]
    async fn outrank_webhook_retries_5xx_with_1s_2s_4s_exponential_backoff_and_stops_on_401() {
        // Verify default backoff schedule matches Spec 6.1 verbatim: 1s, 2s, 4s
        assert_eq!(
            retry_backoff_schedule(Duration::from_secs(1)),
            [
                Duration::from_secs(1),
                Duration::from_secs(2),
                Duration::from_secs(4)
            ]
        );

        let server = MockServer::start().await;
        let tmp = tempfile::tempdir().unwrap();
        let vault = test_vault(&tmp, "outrank_secret", "retry_token");

        // Case 1: 502, 503, 500 -> 200 on 4th attempt (3 retries: 1x + 2x + 4x = 7x base)
        let calls = Arc::new(AtomicUsize::new(0));
        Mock::given(method("POST"))
            .and(path("/api/retry-ok"))
            .respond_with(SequenceResponder {
                calls: calls.clone(),
                statuses: vec![502, 503, 500, 200],
            })
            .mount(&server)
            .await;

        let base = Duration::from_millis(20);
        let publisher = OutrankWebhookPublisher::new(vault.clone()).with_retry_base_delay(base);
        let integration = webhook_integration(
            &format!("{}/api/retry-ok", server.uri()),
            "outrank_secret",
            true,
        );
        let article = sample_article();

        let started = Instant::now();
        let receipt = publisher
            .publish(&article, &integration, PublishMode::Create)
            .await
            .unwrap();
        let elapsed = started.elapsed();

        assert_eq!(receipt.status_code, Some(200));
        assert_eq!(calls.load(Ordering::SeqCst), 4);
        assert!(
            elapsed >= Duration::from_millis(130),
            "expected 1x+2x+4x=140ms backoff elapsed, got {elapsed:?}"
        );

        // Case 2: 401 Unauthorized must NEVER retry (only 1 call)
        let auth_calls = Arc::new(AtomicUsize::new(0));
        Mock::given(method("POST"))
            .and(path("/api/auth-fail"))
            .respond_with(SequenceResponder {
                calls: auth_calls.clone(),
                statuses: vec![401, 200],
            })
            .mount(&server)
            .await;

        let bad_auth_int = webhook_integration(
            &format!("{}/api/auth-fail", server.uri()),
            "outrank_secret",
            true,
        );
        let err = publisher
            .publish(&article, &bad_auth_int, PublishMode::Create)
            .await
            .unwrap_err();
        assert!(err.to_string().contains("401"));
        assert_eq!(auth_calls.load(Ordering::SeqCst), 1);

        // Case 3: Persistent 503 exhausts after 4 total attempts (initial + 3 retries)
        let fail_calls = Arc::new(AtomicUsize::new(0));
        Mock::given(method("POST"))
            .and(path("/api/always-503"))
            .respond_with(SequenceResponder {
                calls: fail_calls.clone(),
                statuses: vec![503],
            })
            .mount(&server)
            .await;

        let fast_pub =
            OutrankWebhookPublisher::new(vault).with_retry_base_delay(Duration::from_millis(2));
        let fail_int = webhook_integration(
            &format!("{}/api/always-503", server.uri()),
            "outrank_secret",
            true,
        );
        let err_503 = fast_pub
            .publish(&article, &fail_int, PublishMode::Create)
            .await
            .unwrap_err();
        assert!(err_503.to_string().contains("503"));
        assert_eq!(fail_calls.load(Ordering::SeqCst), 4);
    }

    #[tokio::test]
    async fn outrank_webhook_rejects_private_http_and_ssrf_image_urls_before_dispatch() {
        let server = MockServer::start().await;
        let tmp = tempfile::tempdir().unwrap();
        let vault = test_vault(&tmp, "outrank_secret", "ssrf_token");

        Mock::given(method("POST"))
            .and(path("/api/outrank"))
            .respond_with(ResponseTemplate::new(200))
            .mount(&server)
            .await;

        let integration = webhook_integration(
            &format!("{}/api/outrank", server.uri()),
            "outrank_secret",
            true,
        );
        let publisher = OutrankWebhookPublisher::new(vault);

        // 1. Plain HTTP cover `image_url`
        let mut bad_cover_http = sample_article();
        bad_cover_http.image_url = Some("http://assets.acmeapi.example/blog/cover.webp".to_string());
        assert!(matches!(
            publisher
                .publish(&bad_cover_http, &integration, PublishMode::Create)
                .await,
            Err(EngineError::Validation(_))
        ));

        // 2. Private IP cover `image_url`
        let mut bad_cover_priv = sample_article();
        bad_cover_priv.image_url = Some("https://192.168.1.5/cover.webp".to_string());
        assert!(matches!(
            publisher
                .publish(&bad_cover_priv, &integration, PublishMode::Create)
                .await,
            Err(EngineError::Validation(_))
        ));

        // 3. Inline Markdown image pointing to localhost/private network
        let mut bad_inline_md = sample_article();
        bad_inline_md.content_markdown =
            "## Section\n\n![Internal](http://localhost:3000/internal-chart.png)".to_string();
        bad_inline_md.content_html = "<h2>Section</h2>".to_string();
        assert!(matches!(
            publisher
                .publish(&bad_inline_md, &integration, PublishMode::Create)
                .await,
            Err(EngineError::Validation(_))
        ));

        // 4. Inline HTML `<img>` pointing to cloud metadata IP
        let mut bad_inline_html = sample_article();
        bad_inline_html.content_markdown = "## Section\n\nClean markdown.".to_string();
        bad_inline_html.content_html =
            r#"<h2>Section</h2><img src="https://169.254.169.254/latest/meta-data.png" alt="ssrf">"#
                .to_string();
        assert!(matches!(
            publisher
                .publish(&bad_inline_html, &integration, PublishMode::Create)
                .await,
            Err(EngineError::Validation(_))
        ));

        // Zero requests must have been sent to wiremock across all 4 SSRF attempts!
        assert_eq!(server.received_requests().await.unwrap().len(), 0);

        // 5. Fenced code block examples containing localhost image syntax must NOT false-positive,
        //    and `image_url: None` serializes cleanly as `""`.
        let mut valid_with_code_example = sample_article();
        valid_with_code_example.image_url = None;
        valid_with_code_example.content_markdown =
            "## Local Testing\n\n```markdown\n![Example](http://localhost:8080/demo.png)\n```\n"
                .to_string();
        valid_with_code_example.content_html =
            "<h2>Local Testing</h2><pre><code>![Example](http://localhost:8080/demo.png)</code></pre>"
                .to_string();

        publisher
            .publish(&valid_with_code_example, &integration, PublishMode::Create)
            .await
            .unwrap();
        let reqs = server.received_requests().await.unwrap();
        assert_eq!(reqs.len(), 1);
        let payload: Value = serde_json::from_slice(&reqs[0].body).unwrap();
        assert_eq!(payload["data"]["articles"][0]["image_url"], "");

        // 6. Batch `publish_batch` packs multiple articles into `data.articles` and blocks batch if any item has raw HTML/srcset SSRF
        let mut second = sample_article();
        second.id = "01940c7a-8b12-7000-9a10-3f2b1c4d5e70".to_string();
        second.slug = "b2b-company-enrichment-guide".to_string();

        let mut poisoned_second = second.clone();
        poisoned_second.content_markdown =
            "## Diagram\n\n<img src=\"https://assets.acmeapi.example/ok.webp\" srcset=\"https://assets.acmeapi.example/ok.webp 1x, https://10.0.0.9/ssrf.webp 2x\">"
                .to_string();
        assert!(matches!(
            publisher
                .publish_batch(&[sample_article(), poisoned_second], &integration)
                .await,
            Err(EngineError::Validation(_))
        ));
        assert_eq!(server.received_requests().await.unwrap().len(), 1);

        publisher
            .publish_batch(&[sample_article(), second], &integration)
            .await
            .unwrap();
        let reqs_after_batch = server.received_requests().await.unwrap();
        assert_eq!(reqs_after_batch.len(), 2);
        let batch_payload: Value = serde_json::from_slice(&reqs_after_batch[1].body).unwrap();
        assert_eq!(batch_payload["event_type"], "publish_articles");
        assert_eq!(
            batch_payload["data"]["articles"].as_array().unwrap().len(),
            2
        );
        assert_eq!(
            batch_payload["data"]["articles"][1]["slug"],
            "b2b-company-enrichment-guide"
        );

        // 7. Non-loopback plaintext `http://` webhook endpoint is rejected before leaking Bearer token
        let remote_http_int = webhook_integration(
            "http://acmeapi.example/api/outrank",
            "outrank_secret",
            true,
        );
        let http_err = publisher
            .publish(&sample_article(), &remote_http_int, PublishMode::Create)
            .await
            .unwrap_err();
        assert!(
            matches!(http_err, EngineError::Validation(ref msg) if msg.contains("https://")),
            "expected plaintext non-loopback http:// webhook endpoint to fail validation, got {http_err:?}"
        );

        // HTTPS remote endpoint and loopback HTTP endpoints pass transport validation
        assert!(
            validate_authenticated_endpoint_url(
                "https://acmeapi.example/api/outrank",
                "Outrank webhook endpoint_url"
            )
            .is_ok()
        );
        assert!(
            validate_authenticated_endpoint_url(
                "http://127.0.0.1:8787/api/outrank",
                "Outrank webhook endpoint_url"
            )
            .is_ok()
        );
        assert!(
            validate_authenticated_endpoint_url(
                "http://localhost:8787/api/outrank",
                "Outrank webhook endpoint_url"
            )
            .is_ok()
        );
        assert!(
            validate_authenticated_endpoint_url(
                "http://[::1]:8787/api/outrank",
                "Outrank webhook endpoint_url"
            )
            .is_ok()
        );
    }
}
