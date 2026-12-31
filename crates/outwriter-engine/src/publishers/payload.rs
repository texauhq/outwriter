use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::EngineError;
use crate::articles::html::compile_article_html;
use crate::models::{Article, Integration, IntegrationKind, now_utc_iso};
use crate::publishers::markdown::validate_safe_slug;
use crate::publishers::sanity::{extract_local_inline_image_refs, resolve_sibling_local_asset};
use crate::publishers::{
    PublishMode, PublishReceipt, Publisher, validate_authenticated_endpoint_url,
};
use crate::secrets::Vault;

fn default_payload_collection() -> String {
    "posts".to_string()
}

fn default_payload_media_collection() -> String {
    "media".to_string()
}

fn default_payload_auth_scheme() -> String {
    "api_key".to_string()
}

fn default_payload_auth_collection() -> String {
    "users".to_string()
}

fn default_payload_status() -> String {
    "published".to_string()
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PayloadConfig {
    pub site_url: String,
    #[serde(default = "default_payload_collection")]
    pub collection_slug: String,
    #[serde(default = "default_payload_media_collection")]
    pub media_collection_slug: String,
    #[serde(default = "default_payload_auth_scheme")]
    pub auth_scheme: String,
    #[serde(default = "default_payload_auth_collection")]
    pub auth_collection: String,
    #[serde(default = "default_payload_status")]
    pub post_status: String,
}

#[derive(Debug, Clone)]
struct UploadedPayloadMedia {
    id: Value,
    public_url: String,
}

fn validate_payload_slug_token(raw: &str, label: &str) -> Result<String, EngineError> {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || !trimmed
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    {
        return Err(EngineError::Validation(format!(
            "Payload CMS {label} must contain only ASCII letters, digits, '-' or '_': {raw:?}"
        )));
    }
    Ok(trimmed.to_string())
}

fn mime_for_path(path: &Path) -> &'static str {
    match path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .as_deref()
    {
        Some("png") => "image/png",
        Some("jpg" | "jpeg") => "image/jpeg",
        _ => "image/webp",
    }
}

fn build_rfc7578_multipart_body(
    alt_text: &str,
    filename: &str,
    content_type: &str,
    file_bytes: &[u8],
) -> (String, Vec<u8>) {
    let boundary = format!("----OutWriterPayloadBoundary{}", uuid::Uuid::now_v7().simple());
    let payload_meta = json!({ "alt": alt_text }).to_string();
    let safe_filename: String = filename
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
        .collect();
    let effective_filename = if safe_filename.is_empty() {
        "image.webp"
    } else {
        safe_filename.as_str()
    };

    let mut body = Vec::with_capacity(file_bytes.len() + 512);
    body.extend_from_slice(format!("--{boundary}\r\n").as_bytes());
    body.extend_from_slice(b"Content-Disposition: form-data; name=\"_payload\"\r\n");
    body.extend_from_slice(b"Content-Type: application/json\r\n\r\n");
    body.extend_from_slice(payload_meta.as_bytes());
    body.extend_from_slice(b"\r\n");

    body.extend_from_slice(format!("--{boundary}\r\n").as_bytes());
    body.extend_from_slice(
        format!(
            "Content-Disposition: form-data; name=\"file\"; filename=\"{effective_filename}\"\r\n"
        )
        .as_bytes(),
    );
    body.extend_from_slice(format!("Content-Type: {content_type}\r\n\r\n").as_bytes());
    body.extend_from_slice(file_bytes);
    body.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());

    (format!("multipart/form-data; boundary={boundary}"), body)
}

#[derive(Clone)]
pub struct PayloadPublisher {
    vault: Arc<Vault>,
    client: reqwest::Client,
    request_timeout: Duration,
}

impl PayloadPublisher {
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

    fn resolve_config_and_auth(
        &self,
        integration: &Integration,
    ) -> Result<(String, PayloadConfig, String), EngineError> {
        if integration.kind != IntegrationKind::Payload {
            return Err(EngineError::Validation(format!(
                "expected payload integration kind, got {}",
                integration.kind.as_str()
            )));
        }

        let cfg: PayloadConfig = serde_json::from_str(&integration.config_json).map_err(|e| {
            EngineError::Validation(format!(
                "invalid PayloadConfig JSON on integration '{}': {e}",
                integration.name
            ))
        })?;

        validate_authenticated_endpoint_url(&cfg.site_url, "Payload CMS site_url")?;
        validate_payload_slug_token(&cfg.collection_slug, "collection_slug")?;
        validate_payload_slug_token(&cfg.media_collection_slug, "media_collection_slug")?;

        let secret_ref = integration
            .secret_ref
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| {
                EngineError::Validation(format!(
                    "Payload CMS integration '{}' is missing secret_ref",
                    integration.name
                ))
            })?;

        let token = self
            .vault
            .get_secret(secret_ref)?
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .ok_or_else(|| {
                EngineError::NotFound(format!(
                    "Payload CMS API key/token not found in Vault for key '{secret_ref}'"
                ))
            })?;

        let auth_header = match cfg.auth_scheme.trim().to_ascii_lowercase().as_str() {
            "bearer" | "jwt" => format!("Bearer {token}"),
            _ => {
                let auth_col =
                    validate_payload_slug_token(&cfg.auth_collection, "auth_collection")?;
                format!("{auth_col} API-Key {token}")
            }
        };

        let base_site = cfg.site_url.trim().trim_end_matches('/').to_string();
        Ok((base_site, cfg, auth_header))
    }

    async fn upload_local_media(
        &self,
        base_site: &str,
        media_collection: &str,
        auth_header: &str,
        alt_text: &str,
        path: &Path,
    ) -> Result<UploadedPayloadMedia, EngineError> {
        let bytes = tokio::fs::read(path).await.map_err(|e| {
            EngineError::Validation(format!("failed reading local Payload image {:?}: {e}", path))
        })?;
        let filename = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("image.webp");
        let (content_type_hdr, multipart_bytes) =
            build_rfc7578_multipart_body(alt_text, filename, mime_for_path(path), &bytes);

        let upload_url = format!("{base_site}/api/{media_collection}");
        let resp = self
            .client
            .post(&upload_url)
            .timeout(self.request_timeout)
            .header(reqwest::header::AUTHORIZATION, auth_header)
            .header(reqwest::header::CONTENT_TYPE, content_type_hdr)
            .body(multipart_bytes)
            .send()
            .await
            .map_err(|e| EngineError::External(format!("Payload media upload failed: {e}")))?;

        let status = resp.status();
        if !status.is_success() {
            let body = resp.text().await.unwrap_or_default();
            return Err(EngineError::External(format!(
                "Payload media upload returned HTTP {status}: {body}"
            )));
        }

        let val: Value = resp.json().await.map_err(|e| {
            EngineError::External(format!("invalid Payload media response JSON: {e}"))
        })?;
        let doc = val.get("doc").unwrap_or(&val);
        let id = doc
            .get("id")
            .cloned()
            .filter(|v| !v.is_null())
            .ok_or_else(|| {
                EngineError::External("Payload media response missing doc.id".to_string())
            })?;
        let raw_url = doc.get("url").and_then(Value::as_str).unwrap_or("");
        let public_url = if raw_url.starts_with("https://") || raw_url.starts_with("http://") {
            raw_url.to_string()
        } else if raw_url.starts_with('/') {
            format!("{base_site}{raw_url}")
        } else {
            String::new()
        };

        Ok(UploadedPayloadMedia { id, public_url })
    }

    async fn find_existing_doc_id_by_slug(
        &self,
        base_site: &str,
        collection_slug: &str,
        auth_header: &str,
        slug: &str,
    ) -> Result<Option<String>, EngineError> {
        let lookup_url = format!("{base_site}/api/{collection_slug}");
        let resp = self
            .client
            .get(&lookup_url)
            .timeout(self.request_timeout)
            .header(reqwest::header::AUTHORIZATION, auth_header)
            .query(&[("where[slug][equals]", slug), ("limit", "1")])
            .send()
            .await
            .map_err(|e| EngineError::External(format!("Payload slug lookup failed: {e}")))?;

        let status = resp.status();
        if !status.is_success() {
            let body = resp.text().await.unwrap_or_default();
            return Err(EngineError::External(format!(
                "Payload slug lookup returned HTTP {status}: {body}"
            )));
        }

        let val: Value = resp.json().await.map_err(|e| {
            EngineError::External(format!("invalid Payload slug lookup JSON: {e}"))
        })?;

        let first_id = val
            .get("docs")
            .and_then(Value::as_array)
            .and_then(|arr| arr.first())
            .and_then(|doc| doc.get("id"))
            .and_then(|id_val| match id_val {
                Value::String(s) if !s.trim().is_empty() => Some(s.clone()),
                Value::Number(n) => Some(n.to_string()),
                _ => None,
            });

        Ok(first_id)
    }
}

#[async_trait]
impl Publisher for PayloadPublisher {
    async fn publish(
        &self,
        article: &Article,
        integration: &Integration,
        mode: PublishMode,
    ) -> Result<PublishReceipt, EngineError> {
        if mode == PublishMode::Update && !integration.handles_updates {
            return Err(EngineError::Validation(format!(
                "integration '{}' has handles_updates=false and cannot update Payload CMS posts",
                integration.name
            )));
        }

        let safe_slug = validate_safe_slug(&article.slug)?;
        let (base_site, cfg, auth_header) = self.resolve_config_and_auth(integration)?;
        let collection = validate_payload_slug_token(&cfg.collection_slug, "collection_slug")?;
        let media_collection =
            validate_payload_slug_token(&cfg.media_collection_slug, "media_collection_slug")?;

        let local_cover_path = article
            .image_local_path
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(PathBuf::from);
        let base_assets_dir = local_cover_path
            .as_deref()
            .and_then(Path::parent)
            .map(Path::to_path_buf);

        let cover_media = if let Some(ref p) = local_cover_path
            && tokio::fs::try_exists(p).await.unwrap_or(false)
        {
            Some(
                self.upload_local_media(
                    &base_site,
                    &media_collection,
                    &auth_header,
                    &article.image_alt,
                    p,
                )
                .await?,
            )
        } else {
            None
        };

        let inline_refs = extract_local_inline_image_refs(&article.content_markdown);
        let mut rewritten_md = article.content_markdown.clone();
        let mut any_rewritten = false;
        for raw_ref in inline_refs {
            if let Some(local_file) =
                resolve_sibling_local_asset(base_assets_dir.as_deref(), &raw_ref).await
            {
                let uploaded = self
                    .upload_local_media(
                        &base_site,
                        &media_collection,
                        &auth_header,
                        &article.title,
                        &local_file,
                    )
                    .await?;
                if !uploaded.public_url.is_empty() {
                    rewritten_md = rewritten_md.replace(&raw_ref, &uploaded.public_url);
                    any_rewritten = true;
                }
            }
        }

        let effective_html = if any_rewritten || article.content_html.trim().is_empty() {
            compile_article_html(&rewritten_md, None)
        } else {
            article.content_html.clone()
        };

        let tags: Vec<String> = serde_json::from_str(&article.tags_json).unwrap_or_default();
        let post_status = if cfg.post_status.trim().is_empty() {
            "published"
        } else {
            cfg.post_status.trim()
        };

        let mut payload = json!({
            "title": article.title,
            "slug": safe_slug,
            "metaDescription": article.meta_description,
            "excerpt": article.meta_description,
            "contentMarkdown": rewritten_md,
            "contentHtml": effective_html,
            "tags": tags,
            "_status": post_status,
        });
        if let Some(ref media) = cover_media {
            payload["featuredImage"] = media.id.clone();
            if !media.public_url.is_empty() {
                payload["imageUrl"] = Value::String(media.public_url.clone());
            }
        }

        let existing_id = self
            .find_existing_doc_id_by_slug(&base_site, &collection, &auth_header, safe_slug)
            .await?;

        let resp = if let Some(ref doc_id) = existing_id {
            let patch_url = format!("{base_site}/api/{collection}/{doc_id}");
            self.client
                .patch(&patch_url)
                .timeout(self.request_timeout)
                .header(reqwest::header::AUTHORIZATION, &auth_header)
                .json(&payload)
                .send()
                .await
                .map_err(|e| {
                    EngineError::External(format!(
                        "Payload PATCH /api/{collection}/{doc_id} failed: {e}"
                    ))
                })?
        } else {
            let post_url = format!("{base_site}/api/{collection}");
            self.client
                .post(&post_url)
                .timeout(self.request_timeout)
                .header(reqwest::header::AUTHORIZATION, &auth_header)
                .json(&payload)
                .send()
                .await
                .map_err(|e| {
                    EngineError::External(format!("Payload POST /api/{collection} failed: {e}"))
                })?
        };

        let status = resp.status();
        if !status.is_success() {
            let body = resp.text().await.unwrap_or_default();
            return Err(EngineError::External(format!(
                "Payload publish returned HTTP {status}: {body}"
            )));
        }

        let resp_json: Value = resp.json().await.map_err(|e| {
            EngineError::External(format!("invalid Payload post response JSON: {e}"))
        })?;
        let doc = resp_json.get("doc").unwrap_or(&resp_json);
        let remote_id = doc.get("id").and_then(|v| match v {
            Value::String(s) => Some(s.clone()),
            Value::Number(n) => Some(n.to_string()),
            _ => None,
        });

        Ok(PublishReceipt {
            integration_id: integration.id.clone(),
            integration_kind: IntegrationKind::Payload,
            mode,
            delivered_at: now_utc_iso(),
            remote_id: remote_id.clone(),
            remote_url: Some(format!("{base_site}/{collection}/{safe_slug}")),
            status_code: Some(status.as_u16()),
            local_paths: Vec::new(),
            message: format!(
                "Payload CMS document {} ({}) synced to '/api/{}' (HTTP {})",
                remote_id.as_deref().unwrap_or(safe_slug),
                mode.as_str(),
                collection,
                status.as_u16()
            ),
        })
    }
}

#[cfg(test)]
mod tests {
    use wiremock::matchers::{header, method, path, query_param};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    use super::*;
    use crate::models::{ArticleStatus, new_uuid_v7};

    #[tokio::test]
    async fn payload_publisher_uploads_multipart_media_rewrites_inline_diagrams_and_upserts_by_slug()
    {
        let server = MockServer::start().await;
        let tmp = tempfile::tempdir().unwrap();
        let assets_dir = tmp.path().join("assets");
        std::fs::create_dir_all(&assets_dir).unwrap();

        let cover_path = assets_dir.join("clay-alt-cover.webp");
        let diag_path = assets_dir.join("clay-alt-infographic.webp");
        std::fs::write(&cover_path, b"RIFFpayloadcoverWEBP").unwrap();
        std::fs::write(&diag_path, b"RIFFpayloaddiagWEBP").unwrap();

        let vault = Arc::new(Vault::new_file(
            tmp.path().join("secrets.vault"),
            b"payload-test-key-32b",
        ));
        vault
            .set_secret("payload_api_key", "pld_live_key_999")
            .unwrap();

        Mock::given(method("POST"))
            .and(path("/api/media"))
            .and(header("authorization", "users API-Key pld_live_key_999"))
            .respond_with(ResponseTemplate::new(201).set_body_json(json!({
                "doc": {
                    "id": 42,
                    "url": "/api/media/file/uploaded-diagram.webp"
                }
            })))
            .expect(4)
            .mount(&server)
            .await;

        // First call: slug lookup returns empty -> POST /api/blogs
        Mock::given(method("GET"))
            .and(path("/api/blogs"))
            .and(query_param("where[slug][equals]", "open-source-clay-alternative"))
            .and(header("authorization", "users API-Key pld_live_key_999"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "docs": [] })))
            .up_to_n_times(1)
            .mount(&server)
            .await;

        Mock::given(method("POST"))
            .and(path("/api/blogs"))
            .and(header("authorization", "users API-Key pld_live_key_999"))
            .respond_with(ResponseTemplate::new(201).set_body_json(json!({
                "doc": { "id": "blog-901", "slug": "open-source-clay-alternative" }
            })))
            .expect(1)
            .mount(&server)
            .await;

        // Second call: slug lookup returns blog-901 -> PATCH /api/blogs/blog-901
        Mock::given(method("GET"))
            .and(path("/api/blogs"))
            .and(query_param("where[slug][equals]", "open-source-clay-alternative"))
            .and(header("authorization", "users API-Key pld_live_key_999"))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_body_json(json!({ "docs": [{ "id": "blog-901" }] })),
            )
            .expect(1)
            .mount(&server)
            .await;

        Mock::given(method("PATCH"))
            .and(path("/api/blogs/blog-901"))
            .and(header("authorization", "users API-Key pld_live_key_999"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "doc": { "id": "blog-901", "slug": "open-source-clay-alternative" }
            })))
            .expect(1)
            .mount(&server)
            .await;

        let now = now_utc_iso();
        let integration = Integration {
            id: new_uuid_v7(),
            product_id: new_uuid_v7(),
            name: "Payload Production".to_string(),
            kind: IntegrationKind::Payload,
            config_json: json!({
                "site_url": server.uri(),
                "collection_slug": "blogs",
                "media_collection_slug": "media",
                "auth_scheme": "api_key",
                "auth_collection": "users",
                "post_status": "published"
            })
            .to_string(),
            secret_ref: Some("payload_api_key".to_string()),
            handles_updates: true,
            is_default: true,
            created_at: now.clone(),
            updated_at: now.clone(),
        };

        let article = Article {
            id: new_uuid_v7(),
            product_id: integration.product_id.clone(),
            scheduled_keyword_id: None,
            keyword: "open source clay alternative".to_string(),
            title: "Open Source Clay Alternative".to_string(),
            slug: "open-source-clay-alternative".to_string(),
            meta_description: "Meta description.".to_string(),
            content_markdown:
                "## Table Setup\n\n![Five columns](./assets/clay-alt-infographic.webp)\n\nSteps."
                    .to_string(),
            content_html: String::new(),
            image_url: Some("./assets/clay-alt-cover.webp".to_string()),
            image_local_path: Some(cover_path.to_string_lossy().into_owned()),
            image_alt: "Cover diagram".to_string(),
            tags_json: r#"["open source","gtm"]"#.to_string(),
            seo_score: 100,
            seo_breakdown_json: "{}".to_string(),
            fact_audit_json: r#"{"passed":true,"violations":[]}"#.to_string(),
            slop_lint_json: r#"{"passed":true,"violations":[]}"#.to_string(),
            word_count: 2000,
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

        let publisher = PayloadPublisher::new(vault);
        let create_receipt = publisher
            .publish(&article, &integration, PublishMode::Create)
            .await
            .unwrap();
        assert_eq!(create_receipt.remote_id.as_deref(), Some("blog-901"));

        let update_receipt = publisher
            .publish(&article, &integration, PublishMode::Update)
            .await
            .unwrap();
        assert_eq!(update_receipt.remote_id.as_deref(), Some("blog-901"));

        let reqs = server.received_requests().await.unwrap();
        // reqs: 0=media1, 1=media2, 2=GET slug, 3=POST /api/blogs, 4=media1, 5=media2, 6=GET slug, 7=PATCH
        let post_body: Value = serde_json::from_slice(&reqs[3].body).unwrap();
        assert_eq!(post_body["featuredImage"], 42);
        assert_eq!(post_body["_status"], "published");
        let expected_media_url = format!("{}/api/media/file/uploaded-diagram.webp", server.uri());
        assert!(
            post_body["contentMarkdown"]
                .as_str()
                .unwrap()
                .contains(&expected_media_url)
        );
    }
}
