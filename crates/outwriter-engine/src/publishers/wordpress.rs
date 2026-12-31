use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use base64::Engine;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::EngineError;
use crate::articles::html::compile_article_html;
use crate::models::{Article, Integration, IntegrationKind, now_utc_iso};
use crate::providers::assets::validate_public_https_url;
use crate::publishers::markdown::validate_safe_slug;
use crate::publishers::{
    PublishMode, PublishReceipt, Publisher, validate_authenticated_endpoint_url,
};
use crate::secrets::Vault;

const MAX_REMOTE_COVER_BYTES: usize = 15 * 1024 * 1024;

fn default_wp_post_status() -> String {
    "publish".to_string()
}

fn default_wp_post_type() -> String {
    "posts".to_string()
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WordPressConfig {
    pub site_url: String,
    pub username: String,
    #[serde(default = "default_wp_post_status")]
    pub post_status: String,
    #[serde(default = "default_wp_post_type")]
    pub post_type: String,
}

#[derive(Debug, Deserialize)]
struct WpMediaUploadResponse {
    id: i64,
}

#[derive(Debug, Deserialize)]
struct WpPostResponse {
    id: i64,
    #[serde(default)]
    link: Option<String>,
}

#[derive(Debug, Serialize)]
struct WpPostPayload<'a> {
    title: &'a str,
    slug: &'a str,
    content: &'a str,
    excerpt: &'a str,
    status: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    featured_media: Option<i64>,
}

fn mime_for_extension(ext: &str) -> &'static str {
    match ext {
        "webp" => "image/webp",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "svg" => "image/svg+xml",
        _ => "application/octet-stream",
    }
}

fn extension_and_mime_from_url_or_content_type(
    image_url: &str,
    content_type_header: Option<&str>,
) -> (&'static str, &'static str) {
    if let Some(ct) = content_type_header {
        let base_ct = ct
            .split(';')
            .next()
            .unwrap_or("")
            .trim()
            .to_ascii_lowercase();
        match base_ct.as_str() {
            "image/webp" => return ("webp", "image/webp"),
            "image/png" => return ("png", "image/png"),
            "image/jpeg" | "image/jpg" => return ("jpg", "image/jpeg"),
            "image/gif" => return ("gif", "image/gif"),
            "image/svg+xml" => return ("svg", "image/svg+xml"),
            _ => {}
        }
    }

    if let Ok(parsed) = url::Url::parse(image_url)
        && let Some(ext) = Path::new(parsed.path())
            .extension()
            .and_then(|e| e.to_str())
    {
        match ext.to_ascii_lowercase().as_str() {
            "webp" => return ("webp", "image/webp"),
            "png" => return ("png", "image/png"),
            "jpg" | "jpeg" => return ("jpg", "image/jpeg"),
            "gif" => return ("gif", "image/gif"),
            "svg" => return ("svg", "image/svg+xml"),
            _ => {}
        }
    }

    ("webp", "image/webp")
}

fn extract_app_password(raw_secret: &str) -> Result<String, EngineError> {
    let trimmed = raw_secret.trim();
    if trimmed.is_empty() {
        return Err(EngineError::Validation(
            "WordPress application password in Vault must not be empty".to_string(),
        ));
    }

    if trimmed.starts_with('{')
        && let Ok(val) = serde_json::from_str::<Value>(trimmed)
        && let Some(pw) = val
            .get("app_password")
            .or_else(|| val.get("application_password"))
            .or_else(|| val.get("password"))
            .and_then(Value::as_str)
    {
        let clean = pw.trim();
        if !clean.is_empty() {
            return Ok(clean.to_string());
        }
    }

    Ok(trimmed.to_string())
}

#[derive(Clone)]
pub struct WordPressRestPublisher {
    vault: Arc<Vault>,
    client: reqwest::Client,
    request_timeout: Duration,
    allow_loopback_asset_urls: bool,
}

impl WordPressRestPublisher {
    pub fn new(vault: Arc<Vault>) -> Self {
        let client = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(10))
            .timeout(Duration::from_secs(60))
            .build()
            .unwrap_or_else(|_| reqwest::Client::new());
        Self {
            vault,
            client,
            request_timeout: Duration::from_secs(30),
            allow_loopback_asset_urls: false,
        }
    }

    pub fn with_client(mut self, client: reqwest::Client) -> Self {
        self.client = client;
        self
    }

    pub fn with_request_timeout(mut self, timeout: Duration) -> Self {
        self.request_timeout = timeout;
        self
    }

    pub fn with_allow_loopback_asset_urls(mut self, allow: bool) -> Self {
        self.allow_loopback_asset_urls = allow;
        self
    }

    fn resolve_config_and_auth(
        &self,
        integration: &Integration,
    ) -> Result<(String, WordPressConfig, String), EngineError> {
        if integration.kind != IntegrationKind::Wordpress {
            return Err(EngineError::Validation(format!(
                "expected wordpress integration kind, got {}",
                integration.kind.as_str()
            )));
        }

        let cfg: WordPressConfig = serde_json::from_str(&integration.config_json).map_err(|e| {
            EngineError::Validation(format!(
                "invalid WordPressConfig JSON on integration '{}': {e}",
                integration.name
            ))
        })?;

        let _parsed_site =
            validate_authenticated_endpoint_url(&cfg.site_url, "WordPress site_url")?;

        let username = cfg.username.trim();
        if username.is_empty() || username.contains(':') {
            return Err(EngineError::Validation(
                "WordPress username must be non-empty and must not contain ':'".to_string(),
            ));
        }

        let secret_ref = integration
            .secret_ref
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| {
                EngineError::Validation(format!(
                    "WordPress integration '{}' is missing secret_ref",
                    integration.name
                ))
            })?;

        let raw_secret = self.vault.get_secret(secret_ref)?.ok_or_else(|| {
            EngineError::NotFound(format!(
                "WordPress application password not found in Vault for key '{secret_ref}'"
            ))
        })?;
        let app_password = extract_app_password(&raw_secret)?;

        let basic_credentials = format!("{username}:{app_password}");
        let auth_header = format!(
            "Basic {}",
            base64::engine::general_purpose::STANDARD.encode(basic_credentials.as_bytes())
        );

        let base_site = cfg.site_url.trim().trim_end_matches('/').to_string();
        Ok((base_site, cfg, auth_header))
    }

    async fn upload_featured_media(
        &self,
        base_site: &str,
        auth_header: &str,
        safe_slug: &str,
        local_image_path: &str,
    ) -> Result<i64, EngineError> {
        let img_path = Path::new(local_image_path.trim());
        let bytes = tokio::fs::read(img_path).await.map_err(|e| {
            EngineError::Validation(format!(
                "failed reading WordPress cover image {:?}: {e}",
                img_path
            ))
        })?;

        let ext = img_path
            .extension()
            .and_then(|e| e.to_str())
            .filter(|e| !e.is_empty() && e.chars().all(|c| c.is_ascii_alphanumeric()))
            .unwrap_or("webp")
            .to_ascii_lowercase();
        let content_type = mime_for_extension(&ext);
        self.upload_media_bytes(base_site, auth_header, safe_slug, &ext, content_type, bytes)
            .await
    }

    async fn download_and_upload_remote_featured_media(
        &self,
        base_site: &str,
        auth_header: &str,
        safe_slug: &str,
        remote_url: &str,
    ) -> Result<i64, EngineError> {
        let trimmed = remote_url.trim();
        if self.allow_loopback_asset_urls {
            validate_authenticated_endpoint_url(trimmed, "WordPress cover image_url")?;
        } else {
            validate_public_https_url(trimmed).map_err(|e| {
                EngineError::Validation(format!(
                    "WordPress remote cover image_url rejected by SSRF validator: {e}"
                ))
            })?;
        }

        let mut resp = self
            .client
            .get(trimmed)
            .timeout(self.request_timeout)
            .send()
            .await
            .map_err(|e| {
                EngineError::External(format!(
                    "failed downloading remote WordPress cover image {trimmed}: {e}"
                ))
            })?;

        let status = resp.status();
        if !status.is_success() {
            return Err(EngineError::External(format!(
                "remote WordPress cover image download returned HTTP {status} for {trimmed}"
            )));
        }

        if let Some(len) = resp.content_length()
            && len > MAX_REMOTE_COVER_BYTES as u64
        {
            return Err(EngineError::Validation(format!(
                "remote WordPress cover image exceeds {} byte limit ({len} bytes)",
                MAX_REMOTE_COVER_BYTES
            )));
        }

        let ct_hdr = resp
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .map(ToOwned::to_owned);

        let mut bytes = Vec::new();
        while let Some(chunk) = resp.chunk().await.map_err(|e| {
            EngineError::External(format!(
                "failed reading remote WordPress cover image stream: {e}"
            ))
        })? {
            if bytes.len().saturating_add(chunk.len()) > MAX_REMOTE_COVER_BYTES {
                return Err(EngineError::Validation(format!(
                    "remote WordPress cover image exceeds {} byte limit",
                    MAX_REMOTE_COVER_BYTES
                )));
            }
            bytes.extend_from_slice(&chunk);
        }

        if bytes.is_empty() {
            return Err(EngineError::Validation(
                "remote WordPress cover image body was empty".to_string(),
            ));
        }

        let (ext, content_type) =
            extension_and_mime_from_url_or_content_type(trimmed, ct_hdr.as_deref());
        self.upload_media_bytes(base_site, auth_header, safe_slug, ext, content_type, bytes)
            .await
    }

    async fn upload_media_bytes(
        &self,
        base_site: &str,
        auth_header: &str,
        safe_slug: &str,
        ext: &str,
        content_type: &str,
        bytes: Vec<u8>,
    ) -> Result<i64, EngineError> {
        let filename = format!("{safe_slug}.{ext}");
        let media_url = format!("{base_site}/wp-json/wp/v2/media");

        let resp = self
            .client
            .post(&media_url)
            .timeout(self.request_timeout)
            .header("Authorization", auth_header)
            .header("Content-Type", content_type)
            .header(
                "Content-Disposition",
                format!("attachment; filename=\"{filename}\""),
            )
            .body(bytes)
            .send()
            .await
            .map_err(|e| EngineError::External(format!("WordPress media upload failed: {e}")))?;

        let status = resp.status();
        if !status.is_success() {
            let body = resp.text().await.unwrap_or_default();
            return Err(EngineError::External(format!(
                "WordPress media upload returned HTTP {status}: {body}"
            )));
        }

        let uploaded: WpMediaUploadResponse = resp.json().await.map_err(|e| {
            EngineError::External(format!("invalid WordPress media response JSON: {e}"))
        })?;

        Ok(uploaded.id)
    }

    async fn find_existing_post_id_by_slug(
        &self,
        base_site: &str,
        auth_header: &str,
        post_type: &str,
        slug: &str,
    ) -> Result<Option<i64>, EngineError> {
        let lookup_url = format!("{base_site}/wp-json/wp/v2/{post_type}");
        let resp = self
            .client
            .get(&lookup_url)
            .timeout(self.request_timeout)
            .header("Authorization", auth_header)
            .query(&[("slug", slug), ("status", "any")])
            .send()
            .await
            .map_err(|e| EngineError::External(format!("WordPress slug lookup failed: {e}")))?;

        let status = resp.status();
        if !status.is_success() {
            let body = resp.text().await.unwrap_or_default();
            return Err(EngineError::External(format!(
                "WordPress slug lookup returned HTTP {status}: {body}"
            )));
        }

        let matches: Vec<WpPostResponse> = resp.json().await.map_err(|e| {
            EngineError::External(format!("invalid WordPress posts lookup JSON: {e}"))
        })?;

        Ok(matches.first().map(|p| p.id))
    }
}

#[async_trait]
impl Publisher for WordPressRestPublisher {
    async fn publish(
        &self,
        article: &Article,
        integration: &Integration,
        mode: PublishMode,
    ) -> Result<PublishReceipt, EngineError> {
        if mode == PublishMode::Update && !integration.handles_updates {
            return Err(EngineError::Validation(format!(
                "integration '{}' has handles_updates=false and cannot update WordPress posts",
                integration.name
            )));
        }

        let safe_slug = validate_safe_slug(&article.slug)?;
        let (base_site, cfg, auth_header) = self.resolve_config_and_auth(integration)?;

        let remote_cover_url = article
            .image_url
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let local_cover_path = article
            .image_local_path
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());

        let featured_media = match (local_cover_path, remote_cover_url) {
            (Some(path), Some(remote_url)) => {
                if tokio::fs::try_exists(path).await.unwrap_or(false) {
                    Some(
                        self.upload_featured_media(&base_site, &auth_header, safe_slug, path)
                            .await?,
                    )
                } else {
                    Some(
                        self.download_and_upload_remote_featured_media(
                            &base_site,
                            &auth_header,
                            safe_slug,
                            remote_url,
                        )
                        .await?,
                    )
                }
            }
            (Some(path), None) => Some(
                self.upload_featured_media(&base_site, &auth_header, safe_slug, path)
                    .await?,
            ),
            (None, Some(remote_url)) => Some(
                self.download_and_upload_remote_featured_media(
                    &base_site,
                    &auth_header,
                    safe_slug,
                    remote_url,
                )
                .await?,
            ),
            (None, None) => None,
        };

        let compiled_fallback;
        let effective_html = if article.content_html.trim().is_empty()
            && !article.content_markdown.trim().is_empty()
        {
            compiled_fallback = compile_article_html(&article.content_markdown, None);
            compiled_fallback.as_str()
        } else {
            article.content_html.as_str()
        };

        let post_status = if cfg.post_status.trim().is_empty() {
            "publish"
        } else {
            cfg.post_status.trim()
        };

        let payload = WpPostPayload {
            title: &article.title,
            slug: safe_slug,
            content: effective_html,
            excerpt: &article.meta_description,
            status: post_status,
            featured_media,
        };

        let post_type = {
            let trimmed = cfg.post_type.trim();
            if trimmed.is_empty() {
                "posts"
            } else {
                trimmed
            }
        };
        let resp = match mode {
            PublishMode::Create => {
                let posts_url = format!("{base_site}/wp-json/wp/v2/{post_type}");
                self.client
                    .post(&posts_url)
                    .timeout(self.request_timeout)
                    .header("Authorization", &auth_header)
                    .json(&payload)
                    .send()
                    .await
                    .map_err(|e| {
                        EngineError::External(format!("WordPress POST /{post_type} failed: {e}"))
                    })?
            }
            PublishMode::Update => {
                if let Some(existing_id) = self
                    .find_existing_post_id_by_slug(&base_site, &auth_header, post_type, safe_slug)
                    .await?
                {
                    let put_url = format!("{base_site}/wp-json/wp/v2/{post_type}/{existing_id}");
                    self.client
                        .put(&put_url)
                        .timeout(self.request_timeout)
                        .header("Authorization", &auth_header)
                        .json(&payload)
                        .send()
                        .await
                        .map_err(|e| {
                            EngineError::External(format!(
                                "WordPress PUT /{post_type}/{existing_id} failed: {e}"
                            ))
                        })?
                } else {
                    let posts_url = format!("{base_site}/wp-json/wp/v2/{post_type}");
                    self.client
                        .post(&posts_url)
                        .timeout(self.request_timeout)
                        .header("Authorization", &auth_header)
                        .json(&payload)
                        .send()
                        .await
                        .map_err(|e| {
                            EngineError::External(format!(
                                "WordPress upsert POST /{post_type} failed: {e}"
                            ))
                        })?
                }
            }
        };

        let status = resp.status();
        if !status.is_success() {
            let body = resp.text().await.unwrap_or_default();
            return Err(EngineError::External(format!(
                "WordPress post publish returned HTTP {status}: {body}"
            )));
        }

        let wp_post: WpPostResponse = resp.json().await.map_err(|e| {
            EngineError::External(format!("invalid WordPress post response JSON: {e}"))
        })?;

        Ok(PublishReceipt {
            integration_id: integration.id.clone(),
            integration_kind: IntegrationKind::Wordpress,
            mode,
            delivered_at: now_utc_iso(),
            remote_id: Some(wp_post.id.to_string()),
            remote_url: wp_post.link,
            status_code: Some(status.as_u16()),
            local_paths: Vec::new(),
            message: format!(
                "WordPress post {} ({}) succeeded with HTTP {}",
                wp_post.id,
                mode.as_str(),
                status.as_u16()
            ),
        })
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use base64::Engine;
    use serde_json::Value;
    use wiremock::matchers::{header, method, path, query_param};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    use super::*;
    use crate::models::{ArticleStatus, IntegrationKind, new_uuid_v7, now_utc_iso};

    #[tokio::test]
    async fn wordpress_rest_publisher_uploads_cover_media_and_creates_or_updates_post_by_slug() {
        let server = MockServer::start().await;
        let tmp = tempfile::tempdir().unwrap();

        let img_path = tmp.path().join("cover.webp");
        let img_bytes = b"RIFF\x10\x00\x00\x00WEBPVP8Lwpmedia";
        std::fs::write(&img_path, img_bytes).unwrap();

        let vault = Vault::new_file(tmp.path().join("secrets.vault"), b"wp-test-key");
        vault
            .set_secret("wp_acmeapi", "abcd efgh ijkl mnop")
            .unwrap();
        let vault = Arc::new(vault);

        let expected_basic = format!(
            "Basic {}",
            base64::engine::general_purpose::STANDARD.encode("editor_bot:abcd efgh ijkl mnop")
        );

        // Media upload endpoint
        Mock::given(method("POST"))
            .and(path("/wp-json/wp/v2/media"))
            .and(header("authorization", expected_basic.as_str()))
            .and(header("content-type", "image/webp"))
            .and(header(
                "content-disposition",
                "attachment; filename=\"contact-enrichment-api.webp\"",
            ))
            .respond_with(ResponseTemplate::new(201).set_body_json(serde_json::json!({
                "id": 77,
                "source_url": format!("{}/wp-content/uploads/contact-enrichment-api.webp", server.uri())
            })))
            .expect(2)
            .mount(&server)
            .await;

        // 1. Create post endpoint
        Mock::given(method("POST"))
            .and(path("/wp-json/wp/v2/posts"))
            .and(header("authorization", expected_basic.as_str()))
            .respond_with(ResponseTemplate::new(201).set_body_json(serde_json::json!({
                "id": 501,
                "link": format!("{}/blog/contact-enrichment-api/", server.uri())
            })))
            .expect(1)
            .mount(&server)
            .await;

        // 2. Update post lookup + PUT by existing post ID 501
        Mock::given(method("GET"))
            .and(path("/wp-json/wp/v2/posts"))
            .and(query_param("slug", "contact-enrichment-api"))
            .and(query_param("status", "any"))
            .and(header("authorization", expected_basic.as_str()))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!([
                {
                    "id": 501,
                    "link": format!("{}/blog/contact-enrichment-api/", server.uri())
                }
            ])))
            .expect(1)
            .mount(&server)
            .await;

        Mock::given(method("PUT"))
            .and(path("/wp-json/wp/v2/posts/501"))
            .and(header("authorization", expected_basic.as_str()))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "id": 501,
                "link": format!("{}/blog/contact-enrichment-api/", server.uri())
            })))
            .expect(1)
            .mount(&server)
            .await;

        let now = now_utc_iso();
        let integration = Integration {
            id: new_uuid_v7(),
            product_id: new_uuid_v7(),
            name: "WordPress Production".to_string(),
            kind: IntegrationKind::Wordpress,
            config_json: serde_json::json!({
                "site_url": server.uri(),
                "username": "editor_bot",
                "post_status": "publish"
            })
            .to_string(),
            secret_ref: Some("wp_acmeapi".to_string()),
            handles_updates: true,
            is_default: true,
            created_at: now.clone(),
            updated_at: now,
        };

        let article = Article {
            id: "01940c7a-8b12-7000-9a10-3f2b1c4d5e6f".to_string(),
            product_id: integration.product_id.clone(),
            scheduled_keyword_id: None,
            keyword: "contact enrichment api".to_string(),
            title: "Contact Enrichment API Guide".to_string(),
            slug: "contact-enrichment-api".to_string(),
            meta_description: "WordPress excerpt meta description.".to_string(),
            content_markdown: "## Heading\n\nParagraph.".to_string(),
            content_html: "<h2>Heading</h2><p>Paragraph.</p>".to_string(),
            image_url: None,
            image_local_path: Some(img_path.to_string_lossy().to_string()),
            image_alt: "Cover diagram".to_string(),
            tags_json: r#"["api"]"#.to_string(),
            seo_score: 88,
            seo_breakdown_json: "{}".to_string(),
            fact_audit_json: "{}".to_string(),
            slop_lint_json: "{}".to_string(),
            word_count: 1500,
            status: ArticleStatus::Ready,
            published_at: None,
            publish_error: None,
            force_published: false,
            force_published_at: None,
            content_collection: Default::default(),
            target_path_prefix: None,
            created_at: "2026-12-28T07:58:12Z".to_string(),
            updated_at: "2026-12-28T07:58:12Z".to_string(),
        };

        let publisher = WordPressRestPublisher::new(vault);

        // Execute Create
        let create_receipt = publisher
            .publish(&article, &integration, PublishMode::Create)
            .await
            .unwrap();
        assert_eq!(create_receipt.remote_id.as_deref(), Some("501"));
        assert_eq!(
            create_receipt.remote_url.as_deref(),
            Some(format!("{}/blog/contact-enrichment-api/", server.uri()).as_str())
        );

        // Execute Update
        let mut updated = article.clone();
        updated.title = "Contact Enrichment API Guide (Updated)".to_string();
        let update_receipt = publisher
            .publish(&updated, &integration, PublishMode::Update)
            .await
            .unwrap();
        assert_eq!(update_receipt.remote_id.as_deref(), Some("501"));

        // Inspect POST & PUT JSON payloads
        let reqs = server.received_requests().await.unwrap();
        assert_eq!(reqs.len(), 5);
        assert_eq!(reqs[0].body, img_bytes);

        let create_body: Value = serde_json::from_slice(&reqs[1].body).unwrap();
        assert_eq!(create_body["title"], "Contact Enrichment API Guide");
        assert_eq!(create_body["slug"], "contact-enrichment-api");
        assert_eq!(create_body["content"], "<h2>Heading</h2><p>Paragraph.</p>");
        assert_eq!(create_body["excerpt"], "WordPress excerpt meta description.");
        assert_eq!(create_body["status"], "publish");
        assert_eq!(create_body["featured_media"], 77);

        let update_body: Value = serde_json::from_slice(&reqs[4].body).unwrap();
        assert_eq!(
            update_body["title"],
            "Contact Enrichment API Guide (Updated)"
        );
        assert_eq!(update_body["featured_media"], 77);
    }

    #[tokio::test]
    async fn wordpress_rest_publisher_upserts_via_post_when_update_slug_missing_and_omits_absent_media()
    {
        let server = MockServer::start().await;
        let tmp = tempfile::tempdir().unwrap();
        let vault = Vault::new_file(tmp.path().join("secrets.vault"), b"wp-test-key");
        vault
            .set_secret("wp_json_secret", r#"{"app_password":"json_app_pw_999"}"#)
            .unwrap();
        let vault = Arc::new(vault);

        Mock::given(method("GET"))
            .and(path("/wp-json/wp/v2/posts"))
            .and(query_param("slug", "new-improvement-slug"))
            .and(query_param("status", "any"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!([])))
            .expect(1)
            .mount(&server)
            .await;

        Mock::given(method("POST"))
            .and(path("/wp-json/wp/v2/posts"))
            .respond_with(ResponseTemplate::new(201).set_body_json(serde_json::json!({
                "id": 812,
                "link": format!("{}/blog/new-improvement-slug/", server.uri())
            })))
            .expect(1)
            .mount(&server)
            .await;

        let now = now_utc_iso();
        let integration = Integration {
            id: new_uuid_v7(),
            product_id: new_uuid_v7(),
            name: "WordPress Upsert".to_string(),
            kind: IntegrationKind::Wordpress,
            config_json: serde_json::json!({
                "site_url": server.uri(),
                "username": "editor_bot"
            })
            .to_string(),
            secret_ref: Some("wp_json_secret".to_string()),
            handles_updates: true,
            is_default: true,
            created_at: now.clone(),
            updated_at: now,
        };

        let article = Article {
            id: new_uuid_v7(),
            product_id: integration.product_id.clone(),
            scheduled_keyword_id: None,
            keyword: "new improvement".to_string(),
            title: "Pre-Existing Post Refreshed".to_string(),
            slug: "new-improvement-slug".to_string(),
            meta_description: "Updated excerpt.".to_string(),
            content_markdown: "## Refreshed Section\n\nUpdated facts.".to_string(),
            content_html: String::new(),
            image_url: None,
            image_local_path: None,
            image_alt: String::new(),
            tags_json: "[]".to_string(),
            seo_score: 91,
            seo_breakdown_json: "{}".to_string(),
            fact_audit_json: "{}".to_string(),
            slop_lint_json: "{}".to_string(),
            word_count: 800,
            status: ArticleStatus::Ready,
            published_at: None,
            publish_error: None,
            force_published: false,
            force_published_at: None,
            content_collection: Default::default(),
            target_path_prefix: None,
            created_at: "2026-12-28T09:00:00Z".to_string(),
            updated_at: "2026-12-28T09:00:00Z".to_string(),
        };

        let publisher = WordPressRestPublisher::new(vault);
        let receipt = publisher
            .publish(&article, &integration, PublishMode::Update)
            .await
            .unwrap();
        assert_eq!(receipt.remote_id.as_deref(), Some("812"));

        let reqs = server.received_requests().await.unwrap();
        assert_eq!(reqs.len(), 2);
        let body: Value = serde_json::from_slice(&reqs[1].body).unwrap();
        assert!(body.get("featured_media").is_none());
        assert!(
            body["content"]
                .as_str()
                .unwrap()
                .contains("<h2>Refreshed Section</h2>")
        );
    }

    #[tokio::test]
    async fn wordpress_rest_publisher_fetches_remote_s3_cover_image_and_rejects_plaintext_remote_http_site_url()
    {
        let server = MockServer::start().await;
        let tmp = tempfile::tempdir().unwrap();
        let vault = Vault::new_file(tmp.path().join("secrets.vault"), b"wp-remote-cover-key");
        vault.set_secret("wp_s3_secret", "wp_app_pw_123").unwrap();
        let vault = Arc::new(vault);

        let cover_bytes = b"RIFF\x12\x00\x00\x00WEBPVP8Ls3remoteimg";
        Mock::given(method("GET"))
            .and(path("/cdn/covers/s3-cover.webp"))
            .respond_with(
                ResponseTemplate::new(200)
                    .insert_header("content-type", "image/webp")
                    .set_body_bytes(cover_bytes.as_slice()),
            )
            .expect(1)
            .mount(&server)
            .await;

        Mock::given(method("POST"))
            .and(path("/wp-json/wp/v2/media"))
            .and(header("content-type", "image/webp"))
            .and(header(
                "content-disposition",
                "attachment; filename=\"s3-cover-post.webp\"",
            ))
            .respond_with(ResponseTemplate::new(201).set_body_json(serde_json::json!({
                "id": 904
            })))
            .expect(1)
            .mount(&server)
            .await;

        Mock::given(method("POST"))
            .and(path("/wp-json/wp/v2/posts"))
            .respond_with(ResponseTemplate::new(201).set_body_json(serde_json::json!({
                "id": 905,
                "link": format!("{}/blog/s3-cover-post/", server.uri())
            })))
            .expect(1)
            .mount(&server)
            .await;

        let now = now_utc_iso();
        let integration = Integration {
            id: new_uuid_v7(),
            product_id: new_uuid_v7(),
            name: "WordPress S3 Cover".to_string(),
            kind: IntegrationKind::Wordpress,
            config_json: serde_json::json!({
                "site_url": server.uri(),
                "username": "editor_bot"
            })
            .to_string(),
            secret_ref: Some("wp_s3_secret".to_string()),
            handles_updates: true,
            is_default: true,
            created_at: now.clone(),
            updated_at: now.clone(),
        };

        let article = Article {
            id: new_uuid_v7(),
            product_id: integration.product_id.clone(),
            scheduled_keyword_id: None,
            keyword: "s3 cover post".to_string(),
            title: "S3 Cover Post".to_string(),
            slug: "s3-cover-post".to_string(),
            meta_description: "Meta description.".to_string(),
            content_markdown: "## Section\n\nBody.".to_string(),
            content_html: "<h2>Section</h2><p>Body.</p>".to_string(),
            image_url: Some(format!("{}/cdn/covers/s3-cover.webp", server.uri())),
            image_local_path: None,
            image_alt: "Remote S3 cover".to_string(),
            tags_json: "[]".to_string(),
            seo_score: 90,
            seo_breakdown_json: "{}".to_string(),
            fact_audit_json: r#"{"passed":true,"violations":[]}"#.to_string(),
            slop_lint_json: r#"{"passed":true,"violations":[]}"#.to_string(),
            word_count: 1500,
            status: ArticleStatus::Ready,
            published_at: None,
            publish_error: None,
            force_published: false,
            force_published_at: None,
            content_collection: Default::default(),
            target_path_prefix: None,
            created_at: now.clone(),
            updated_at: now.clone(),
        };

        // Default strict publisher rejects non-HTTPS loopback asset URL unless test flag is enabled
        let strict_publisher = WordPressRestPublisher::new(vault.clone());
        assert!(matches!(
            strict_publisher
                .publish(&article, &integration, PublishMode::Create)
                .await,
            Err(EngineError::Validation(_))
        ));

        // With explicit test flag for wiremock loopback asset fetch, downloads cover and attaches featured_media = 904
        let test_publisher =
            WordPressRestPublisher::new(vault.clone()).with_allow_loopback_asset_urls(true);
        let receipt = test_publisher
            .publish(&article, &integration, PublishMode::Create)
            .await
            .unwrap();
        assert_eq!(receipt.remote_id.as_deref(), Some("905"));

        let reqs = server.received_requests().await.unwrap();
        assert_eq!(reqs.len(), 3);
        assert_eq!(reqs[1].body, cover_bytes);
        let post_payload: Value = serde_json::from_slice(&reqs[2].body).unwrap();
        assert_eq!(post_payload["featured_media"], 904);

        // Plaintext non-loopback `http://blog.example.com` site_url is rejected so Basic credentials never leak
        let remote_http_wp = Integration {
            config_json: serde_json::json!({
                "site_url": "http://blog.example.com",
                "username": "editor_bot"
            })
            .to_string(),
            ..integration
        };
        let http_err = strict_publisher
            .publish(&article, &remote_http_wp, PublishMode::Create)
            .await
            .unwrap_err();
        assert!(matches!(
            http_err,
            EngineError::Validation(ref msg) if msg.contains("https://")
        ));
    }
}
