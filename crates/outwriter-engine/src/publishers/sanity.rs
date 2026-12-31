use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::EngineError;
use crate::articles::html::compile_article_html;
use crate::models::{Article, Integration, IntegrationKind, now_utc_iso};
use crate::publishers::markdown::validate_safe_slug;
use crate::publishers::portable_text::{PortableTextOptions, markdown_to_portable_text};
use crate::publishers::{
    PublishMode, PublishReceipt, Publisher, validate_authenticated_endpoint_url,
};
use crate::secrets::Vault;

fn default_sanity_dataset() -> String {
    "production".to_string()
}

fn default_sanity_api_version() -> String {
    "2024-01-01".to_string()
}

fn default_sanity_doc_type() -> String {
    "post".to_string()
}

fn default_true() -> bool {
    true
}

fn default_sanity_body_field() -> String {
    "body".to_string()
}

fn default_sanity_image_block_type() -> String {
    "image".to_string()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SanityBodyFormat {
    #[default]
    PortableText,
    Markdown,
    Html,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SanityConfig {
    pub project_id: String,
    #[serde(default = "default_sanity_dataset")]
    pub dataset: String,
    #[serde(default = "default_sanity_api_version")]
    pub api_version: String,
    #[serde(default = "default_sanity_doc_type")]
    pub document_type: String,
    #[serde(default = "default_true")]
    pub publish_immediately: bool,
    #[serde(default)]
    pub site_blog_url_prefix: Option<String>,
    #[serde(default)]
    pub api_base_url: Option<String>,
    #[serde(default = "default_sanity_body_field")]
    pub body_field: String,
    #[serde(default)]
    pub body_format: SanityBodyFormat,
    #[serde(default = "default_sanity_image_block_type")]
    pub image_block_type: String,
    #[serde(default)]
    pub code_block_type: Option<String>,
    #[serde(default)]
    pub table_block_type: Option<String>,
    #[serde(default)]
    pub include_raw_content_fields: bool,
}

#[derive(Debug, Clone)]
struct UploadedSanityAsset {
    asset_id: String,
    cdn_url: String,
}

fn validate_sanity_identifier(raw: &str, field_name: &str) -> Result<String, EngineError> {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || !trimmed
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    {
        return Err(EngineError::Validation(format!(
            "Sanity {field_name} must contain only ASCII letters, digits, '-' or '_': {raw:?}"
        )));
    }
    Ok(trimmed.to_string())
}

fn validate_sanity_api_version(raw: &str) -> Result<String, EngineError> {
    let trimmed = raw.trim().trim_start_matches('v');
    if trimmed.is_empty()
        || !trimmed
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-')
    {
        return Err(EngineError::Validation(format!(
            "invalid Sanity api_version: {raw:?}"
        )));
    }
    Ok(trimmed.to_string())
}

pub(crate) fn extract_local_inline_image_refs(markdown: &str) -> Vec<String> {
    let mut refs = Vec::new();
    let mut seen = std::collections::HashSet::new();
    if let Ok(re) = Regex::new(r"!\[[^\]]*\]\(([^)\s]+)\)") {
        for cap in re.captures_iter(markdown) {
            let url = cap[1].trim();
            if !url.is_empty()
                && !url.starts_with("https://")
                && !url.starts_with("http://")
                && !url.starts_with("data:")
                && seen.insert(url.to_string())
            {
                refs.push(url.to_string());
            }
        }
    }
    refs
}

pub(crate) async fn resolve_sibling_local_asset(
    base_assets_dir: Option<&Path>,
    raw_ref: &str,
) -> Option<PathBuf> {
    let candidate = Path::new(raw_ref.trim());
    if candidate
        .components()
        .any(|c| matches!(c, std::path::Component::ParentDir))
    {
        return None;
    }
    if candidate.is_absolute() && tokio::fs::try_exists(candidate).await.unwrap_or(false) {
        return Some(candidate.to_path_buf());
    }
    let dir = base_assets_dir?;
    let canonical_dir = tokio::fs::canonicalize(dir).await.ok()?;
    let file_name = candidate.file_name()?.to_str()?;
    let joined = dir.join(file_name);
    let canonical_file = tokio::fs::canonicalize(&joined).await.ok()?;
    if canonical_file.starts_with(&canonical_dir) {
        Some(canonical_file)
    } else {
        None
    }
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

#[derive(Clone)]
pub struct SanityPublisher {
    vault: Arc<Vault>,
    client: reqwest::Client,
    request_timeout: Duration,
}

impl SanityPublisher {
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

    fn resolve_config_and_token(
        &self,
        integration: &Integration,
    ) -> Result<(String, SanityConfig, String), EngineError> {
        if integration.kind != IntegrationKind::Sanity {
            return Err(EngineError::Validation(format!(
                "expected sanity integration kind, got {}",
                integration.kind.as_str()
            )));
        }

        let cfg: SanityConfig = serde_json::from_str(&integration.config_json).map_err(|e| {
            EngineError::Validation(format!(
                "invalid SanityConfig JSON on integration '{}': {e}",
                integration.name
            ))
        })?;

        let project_id = validate_sanity_identifier(&cfg.project_id, "project_id")?;
        let _dataset = validate_sanity_identifier(&cfg.dataset, "dataset")?;
        let _version = validate_sanity_api_version(&cfg.api_version)?;
        let _doc_type = validate_sanity_identifier(&cfg.document_type, "document_type")?;
        let body_field = validate_sanity_identifier(&cfg.body_field, "body_field")?;
        if body_field.starts_with('_') {
            return Err(EngineError::Validation(format!(
                "Sanity body_field cannot start with '_': {body_field:?}"
            )));
        }
        let _image_block_type =
            validate_sanity_identifier(&cfg.image_block_type, "image_block_type")?;
        if let Some(code_type) = cfg
            .code_block_type
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            validate_sanity_identifier(code_type, "code_block_type")?;
        }
        if let Some(table_type) = cfg
            .table_block_type
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            validate_sanity_identifier(table_type, "table_block_type")?;
        }

        let base_url = match cfg
            .api_base_url
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            Some(override_base) => {
                validate_authenticated_endpoint_url(override_base, "Sanity api_base_url")?;
                override_base.trim_end_matches('/').to_string()
            }
            None => format!("https://{project_id}.api.sanity.io"),
        };

        let secret_ref = integration
            .secret_ref
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| {
                EngineError::Validation(format!(
                    "Sanity integration '{}' is missing secret_ref",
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
                    "Sanity API write token not found in Vault for key '{secret_ref}'"
                ))
            })?;

        Ok((base_url, cfg, token))
    }

    async fn upload_local_image(
        &self,
        base_url: &str,
        api_version: &str,
        dataset: &str,
        token: &str,
        path: &Path,
    ) -> Result<UploadedSanityAsset, EngineError> {
        let bytes = tokio::fs::read(path).await.map_err(|e| {
            EngineError::Validation(format!("failed reading local image {:?}: {e}", path))
        })?;
        let filename = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("image.webp");
        let upload_url = format!("{base_url}/v{api_version}/assets/images/{dataset}");

        let resp = self
            .client
            .post(&upload_url)
            .timeout(self.request_timeout)
            .bearer_auth(token)
            .header(reqwest::header::CONTENT_TYPE, mime_for_path(path))
            .query(&[("filename", filename)])
            .body(bytes)
            .send()
            .await
            .map_err(|e| EngineError::External(format!("Sanity image upload failed: {e}")))?;

        let status = resp.status();
        if !status.is_success() {
            let body = resp.text().await.unwrap_or_default();
            return Err(EngineError::External(format!(
                "Sanity image upload returned HTTP {status}: {body}"
            )));
        }

        let val: Value = resp.json().await.map_err(|e| {
            EngineError::External(format!("invalid Sanity asset upload JSON: {e}"))
        })?;
        let doc = val.get("document").unwrap_or(&val);
        let asset_id = doc
            .get("_id")
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty())
            .ok_or_else(|| {
                EngineError::External("Sanity asset upload response missing document._id".into())
            })?
            .to_string();
        let cdn_url = doc
            .get("url")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();

        Ok(UploadedSanityAsset { asset_id, cdn_url })
    }
}

#[async_trait]
impl Publisher for SanityPublisher {
    async fn publish(
        &self,
        article: &Article,
        integration: &Integration,
        mode: PublishMode,
    ) -> Result<PublishReceipt, EngineError> {
        if mode == PublishMode::Update && !integration.handles_updates {
            return Err(EngineError::Validation(format!(
                "integration '{}' has handles_updates=false and cannot update Sanity documents",
                integration.name
            )));
        }

        let safe_slug = validate_safe_slug(&article.slug)?;
        let (base_url, cfg, token) = self.resolve_config_and_token(integration)?;
        let dataset = validate_sanity_identifier(&cfg.dataset, "dataset")?;
        let api_version = validate_sanity_api_version(&cfg.api_version)?;
        let doc_type = validate_sanity_identifier(&cfg.document_type, "document_type")?;
        let body_field = validate_sanity_identifier(&cfg.body_field, "body_field")?;
        let image_block_type =
            validate_sanity_identifier(&cfg.image_block_type, "image_block_type")?;
        let code_block_type = cfg
            .code_block_type
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| validate_sanity_identifier(s, "code_block_type"))
            .transpose()?;
        let table_block_type = cfg
            .table_block_type
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| validate_sanity_identifier(s, "table_block_type"))
            .transpose()?;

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

        let cover_asset = if let Some(ref p) = local_cover_path
            && tokio::fs::try_exists(p).await.unwrap_or(false)
        {
            Some(
                self.upload_local_image(&base_url, &api_version, &dataset, &token, p)
                    .await?,
            )
        } else {
            None
        };

        // Upload any local inline diagrams referenced in content_markdown and rewrite URLs to cdn.sanity.io
        let inline_refs = extract_local_inline_image_refs(&article.content_markdown);
        let mut rewritten_md = article.content_markdown.clone();
        let mut url_rewrites: HashMap<String, String> = HashMap::new();
        let mut inline_asset_ids: HashMap<String, String> = HashMap::new();
        for raw_ref in inline_refs {
            if let Some(local_file) =
                resolve_sibling_local_asset(base_assets_dir.as_deref(), &raw_ref).await
            {
                let uploaded = self
                    .upload_local_image(&base_url, &api_version, &dataset, &token, &local_file)
                    .await?;
                inline_asset_ids.insert(raw_ref.clone(), uploaded.asset_id.clone());
                if !uploaded.cdn_url.is_empty() {
                    inline_asset_ids
                        .insert(uploaded.cdn_url.clone(), uploaded.asset_id.clone());
                    rewritten_md = rewritten_md.replace(&raw_ref, &uploaded.cdn_url);
                    url_rewrites.insert(raw_ref, uploaded.cdn_url);
                }
            }
        }

        let effective_html = if !url_rewrites.is_empty() || article.content_html.trim().is_empty()
        {
            compile_article_html(&rewritten_md, None)
        } else {
            article.content_html.clone()
        };

        let pt_options = PortableTextOptions {
            image_block_type: image_block_type.clone(),
            code_block_type,
            table_block_type,
        };
        let body_value = match cfg.body_format {
            SanityBodyFormat::PortableText => Value::Array(markdown_to_portable_text(
                &rewritten_md,
                &inline_asset_ids,
                &pt_options,
            )),
            SanityBodyFormat::Markdown => Value::String(rewritten_md.clone()),
            SanityBodyFormat::Html => Value::String(effective_html.clone()),
        };

        let tags: Vec<String> = serde_json::from_str(&article.tags_json).unwrap_or_default();
        let doc_id = if cfg.publish_immediately {
            format!("outwriter-{safe_slug}")
        } else {
            format!("drafts.outwriter-{safe_slug}")
        };
        let delivered_at = now_utc_iso();
        let published_at = article
            .published_at
            .as_deref()
            .unwrap_or(delivered_at.as_str());

        let effective_image_url = cover_asset
            .as_ref()
            .map(|a| a.cdn_url.clone())
            .filter(|s| !s.is_empty())
            .or_else(|| article.image_url.clone());

        let mut doc = json!({
            "_id": doc_id,
            "_type": doc_type,
            "title": article.title,
            "slug": {
                "_type": "slug",
                "current": safe_slug,
            },
            "excerpt": article.meta_description,
            "publishedAt": published_at,
        });
        doc[&body_field] = body_value;

        if let Some(ref asset) = cover_asset {
            doc["mainImage"] = json!({
                "_type": image_block_type,
                "alt": article.image_alt,
                "asset": {
                    "_type": "reference",
                    "_ref": asset.asset_id,
                }
            });
        }

        if cfg.include_raw_content_fields {
            doc["metaDescription"] = Value::String(article.meta_description.clone());
            doc["contentMarkdown"] = Value::String(rewritten_md);
            doc["contentHtml"] = Value::String(effective_html);
            doc["tags"] = json!(tags);
            if let Some(ref url) = effective_image_url {
                doc["imageUrl"] = Value::String(url.clone());
            }
        }

        let mutate_url = format!("{base_url}/v{api_version}/data/mutate/{dataset}");
        let resp = self
            .client
            .post(&mutate_url)
            .timeout(self.request_timeout)
            .bearer_auth(&token)
            .json(&json!({
                "mutations": [
                    { "createOrReplace": doc }
                ]
            }))
            .send()
            .await
            .map_err(|e| EngineError::External(format!("Sanity mutate request failed: {e}")))?;

        let status = resp.status();
        if !status.is_success() {
            let body = resp.text().await.unwrap_or_default();
            return Err(EngineError::External(format!(
                "Sanity mutate returned HTTP {status}: {body}"
            )));
        }

        let remote_url = cfg
            .site_blog_url_prefix
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|prefix| format!("{}/{safe_slug}", prefix.trim_end_matches('/')));

        Ok(PublishReceipt {
            integration_id: integration.id.clone(),
            integration_kind: IntegrationKind::Sanity,
            mode,
            delivered_at,
            remote_id: Some(doc_id.clone()),
            remote_url,
            status_code: Some(status.as_u16()),
            local_paths: Vec::new(),
            message: format!(
                "Sanity document {} ({}) upserted into dataset '{}' (HTTP {})",
                doc_id,
                mode.as_str(),
                dataset,
                status.as_u16()
            ),
        })
    }
}

#[cfg(test)]
mod tests {
    use wiremock::matchers::{header, method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    use super::*;
    use crate::models::{ArticleStatus, ContentCollection, new_uuid_v7};

    #[tokio::test]
    async fn sanity_publisher_uploads_cover_and_inline_diagrams_and_upserts_document() {
        let server = MockServer::start().await;
        let tmp = tempfile::tempdir().unwrap();
        let assets_dir = tmp.path().join("assets");
        std::fs::create_dir_all(&assets_dir).unwrap();

        let cover_path = assets_dir.join("sample-cover.webp");
        let diag_path = assets_dir.join("sample-infographic.webp");
        std::fs::write(&cover_path, b"RIFFcoverWEBP").unwrap();
        std::fs::write(&diag_path, b"RIFFdiagWEBP").unwrap();

        let vault = Arc::new(Vault::new_file(
            tmp.path().join("secrets.vault"),
            b"sanity-test-key-32b",
        ));
        vault
            .set_secret("sanity_prod_token", "sk_sanity_secret_123")
            .unwrap();

        Mock::given(method("POST"))
            .and(path("/v2024-01-01/assets/images/production"))
            .and(header("authorization", "Bearer sk_sanity_secret_123"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "document": {
                    "_id": "image-uploaded-2400x1260-webp",
                    "url": "https://cdn.sanity.io/images/proj123/production/uploaded.webp"
                }
            })))
            .expect(2)
            .mount(&server)
            .await;

        Mock::given(method("POST"))
            .and(path("/v2024-01-01/data/mutate/production"))
            .and(header("authorization", "Bearer sk_sanity_secret_123"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "transactionId": "txn-999",
                "results": [{ "id": "outwriter-meta-ad-library-api", "operation": "create" }]
            })))
            .expect(1)
            .mount(&server)
            .await;

        let now = now_utc_iso();
        let integration = Integration {
            id: new_uuid_v7(),
            product_id: new_uuid_v7(),
            name: "Sanity Production".to_string(),
            kind: IntegrationKind::Sanity,
            config_json: json!({
                "project_id": "proj123",
                "dataset": "production",
                "api_version": "2024-01-01",
                "document_type": "post",
                "publish_immediately": true,
                "site_blog_url_prefix": "https://example.com/blog",
                "api_base_url": server.uri(),
            })
            .to_string(),
            secret_ref: Some("sanity_prod_token".to_string()),
            handles_updates: true,
            is_default: true,
            created_at: now.clone(),
            updated_at: now.clone(),
        };

        let article = Article {
            id: new_uuid_v7(),
            product_id: integration.product_id.clone(),
            scheduled_keyword_id: None,
            keyword: "meta ad library api".to_string(),
            title: "Meta Ad Library API Guide".to_string(),
            slug: "meta-ad-library-api".to_string(),
            meta_description: "Meta description.".to_string(),
            content_markdown:
                "## Workflow\n\n![Flow diagram](./assets/sample-infographic.webp)\n\nDetails."
                    .to_string(),
            content_html: String::new(),
            image_url: Some("./assets/sample-cover.webp".to_string()),
            image_local_path: Some(cover_path.to_string_lossy().into_owned()),
            image_alt: "Cover diagram".to_string(),
            tags_json: r#"["api","ads"]"#.to_string(),
            seo_score: 100,
            seo_breakdown_json: "{}".to_string(),
            fact_audit_json: r#"{"passed":true,"violations":[]}"#.to_string(),
            slop_lint_json: r#"{"passed":true,"violations":[]}"#.to_string(),
            word_count: 1800,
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

        let publisher = SanityPublisher::new(vault);
        let receipt = publisher
            .publish(&article, &integration, PublishMode::Create)
            .await
            .unwrap();

        assert_eq!(
            receipt.remote_id.as_deref(),
            Some("outwriter-meta-ad-library-api")
        );
        assert_eq!(
            receipt.remote_url.as_deref(),
            Some("https://example.com/blog/meta-ad-library-api")
        );

        let reqs = server.received_requests().await.unwrap();
        assert_eq!(reqs.len(), 3);
        let mutate_payload: Value = serde_json::from_slice(&reqs[2].body).unwrap();
        let doc = &mutate_payload["mutations"][0]["createOrReplace"];
        assert_eq!(doc["_type"], "post");
        assert_eq!(doc["slug"]["current"], "meta-ad-library-api");
        assert_eq!(doc["mainImage"]["_type"], "image");
        assert_eq!(
            doc["mainImage"]["asset"]["_ref"],
            "image-uploaded-2400x1260-webp"
        );
        assert!(doc.get("contentMarkdown").is_none());
        assert!(doc.get("contentHtml").is_none());

        let body = doc["body"].as_array().unwrap();
        assert_eq!(body.len(), 3);
        assert_eq!(body[0]["_type"], "block");
        assert_eq!(body[0]["style"], "h2");
        assert_eq!(body[0]["children"][0]["text"], "Workflow");

        assert_eq!(body[1]["_type"], "image");
        assert_eq!(body[1]["alt"], "Flow diagram");
        assert_eq!(body[1]["asset"]["_ref"], "image-uploaded-2400x1260-webp");

        assert_eq!(body[2]["_type"], "block");
        assert_eq!(body[2]["style"], "normal");
        assert_eq!(body[2]["children"][0]["text"], "Details.");
    }

    #[tokio::test]
    async fn sanity_publisher_supports_custom_schema_blocks_and_draft_mode() {
        let server = MockServer::start().await;
        let tmp = tempfile::tempdir().unwrap();
        let assets_dir = tmp.path().join("assets");
        std::fs::create_dir_all(&assets_dir).unwrap();
        let cover_path = assets_dir.join("cover.webp");
        std::fs::write(&cover_path, b"RIFFcoverWEBP").unwrap();

        let vault = Arc::new(Vault::new_file(
            tmp.path().join("secrets.vault"),
            b"sanity-test-key-32b",
        ));
        vault
            .set_secret("sanity_prod_token", "sk_sanity_secret_123")
            .unwrap();

        Mock::given(method("POST"))
            .and(path("/v2024-01-01/assets/images/production"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "document": {
                    "_id": "image-cover-123",
                    "url": "https://cdn.sanity.io/images/proj123/production/cover.webp"
                }
            })))
            .expect(1)
            .mount(&server)
            .await;

        Mock::given(method("POST"))
            .and(path("/v2024-01-01/data/mutate/production"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "transactionId": "txn-custom",
                "results": [{ "id": "drafts.outwriter-custom-schema", "operation": "create" }]
            })))
            .expect(1)
            .mount(&server)
            .await;

        let now = now_utc_iso();
        let integration = Integration {
            id: new_uuid_v7(),
            product_id: new_uuid_v7(),
            name: "Sanity Custom".to_string(),
            kind: IntegrationKind::Sanity,
            config_json: json!({
                "project_id": "proj123",
                "dataset": "production",
                "api_version": "2024-01-01",
                "document_type": "post",
                "publish_immediately": false,
                "image_block_type": "figure",
                "code_block_type": "codeBlock",
                "table_block_type": "table",
                "api_base_url": server.uri(),
            })
            .to_string(),
            secret_ref: Some("sanity_prod_token".to_string()),
            handles_updates: true,
            is_default: true,
            created_at: now.clone(),
            updated_at: now.clone(),
        };

        let article = Article {
            id: new_uuid_v7(),
            product_id: integration.product_id.clone(),
            scheduled_keyword_id: None,
            keyword: "custom schema".to_string(),
            title: "Custom Schema Post".to_string(),
            slug: "custom-schema".to_string(),
            meta_description: "Custom schema summary.".to_string(),
            content_markdown: "## Setup\n\n```bash\necho ok\n```\n\n| Key | Val |\n| --- | --- |\n| a | 1 |".to_string(),
            content_html: String::new(),
            image_url: None,
            image_local_path: Some(cover_path.to_string_lossy().into_owned()),
            image_alt: "Cover".to_string(),
            tags_json: "[]".to_string(),
            seo_score: 100,
            seo_breakdown_json: "{}".to_string(),
            fact_audit_json: r#"{"passed":true,"violations":[]}"#.to_string(),
            slop_lint_json: r#"{"passed":true,"violations":[]}"#.to_string(),
            word_count: 20,
            status: ArticleStatus::Ready,
            published_at: None,
            publish_error: None,
            force_published: false,
            force_published_at: None,
            content_collection: ContentCollection::Blog,
            target_path_prefix: None,
            created_at: now.clone(),
            updated_at: now,
        };

        let publisher = SanityPublisher::new(vault);
        let receipt = publisher
            .publish(&article, &integration, PublishMode::Create)
            .await
            .unwrap();

        assert_eq!(
            receipt.remote_id.as_deref(),
            Some("drafts.outwriter-custom-schema")
        );

        let reqs = server.received_requests().await.unwrap();
        let mutate_payload: Value = serde_json::from_slice(&reqs[1].body).unwrap();
        let doc = &mutate_payload["mutations"][0]["createOrReplace"];
        assert_eq!(doc["_id"], "drafts.outwriter-custom-schema");
        assert_eq!(doc["mainImage"]["_type"], "figure");
        let body = doc["body"].as_array().unwrap();
        assert_eq!(body[0]["_type"], "block");
        assert_eq!(body[1]["_type"], "codeBlock");
        assert_eq!(body[1]["language"], "bash");
        assert_eq!(body[2]["_type"], "table");
        assert_eq!(body[2]["rows"][0]["_type"], "tableRow");
    }

    #[tokio::test]
    async fn sanity_publisher_supports_markdown_body_and_raw_content_fields() {
        let server = MockServer::start().await;
        let tmp = tempfile::tempdir().unwrap();
        let vault = Arc::new(Vault::new_file(
            tmp.path().join("secrets.vault"),
            b"sanity-test-key-32b",
        ));
        vault
            .set_secret("sanity_prod_token", "sk_sanity_secret_123")
            .unwrap();

        Mock::given(method("POST"))
            .and(path("/v2024-01-01/data/mutate/production"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "transactionId": "txn-md",
                "results": [{ "id": "outwriter-md-post", "operation": "create" }]
            })))
            .expect(1)
            .mount(&server)
            .await;

        let now = now_utc_iso();
        let integration = Integration {
            id: new_uuid_v7(),
            product_id: new_uuid_v7(),
            name: "Sanity Markdown".to_string(),
            kind: IntegrationKind::Sanity,
            config_json: json!({
                "project_id": "proj123",
                "dataset": "production",
                "api_version": "2024-01-01",
                "document_type": "post",
                "body_field": "content",
                "body_format": "markdown",
                "include_raw_content_fields": true,
                "api_base_url": server.uri(),
            })
            .to_string(),
            secret_ref: Some("sanity_prod_token".to_string()),
            handles_updates: true,
            is_default: true,
            created_at: now.clone(),
            updated_at: now.clone(),
        };

        let article = Article {
            id: new_uuid_v7(),
            product_id: integration.product_id.clone(),
            scheduled_keyword_id: None,
            keyword: "md post".to_string(),
            title: "Markdown Post".to_string(),
            slug: "md-post".to_string(),
            meta_description: "Markdown summary.".to_string(),
            content_markdown: "## Heading\n\nBody text.".to_string(),
            content_html: String::new(),
            image_url: None,
            image_local_path: None,
            image_alt: String::new(),
            tags_json: r#"["md"]"#.to_string(),
            seo_score: 100,
            seo_breakdown_json: "{}".to_string(),
            fact_audit_json: r#"{"passed":true,"violations":[]}"#.to_string(),
            slop_lint_json: r#"{"passed":true,"violations":[]}"#.to_string(),
            word_count: 10,
            status: ArticleStatus::Ready,
            published_at: None,
            publish_error: None,
            force_published: false,
            force_published_at: None,
            content_collection: ContentCollection::Blog,
            target_path_prefix: None,
            created_at: now.clone(),
            updated_at: now,
        };

        let publisher = SanityPublisher::new(vault);
        publisher
            .publish(&article, &integration, PublishMode::Create)
            .await
            .unwrap();

        let reqs = server.received_requests().await.unwrap();
        let mutate_payload: Value = serde_json::from_slice(&reqs[0].body).unwrap();
        let doc = &mutate_payload["mutations"][0]["createOrReplace"];
        assert_eq!(doc["content"], "## Heading\n\nBody text.");
        assert_eq!(doc["contentMarkdown"], "## Heading\n\nBody text.");
        assert!(doc["contentHtml"].as_str().unwrap().contains("<h2>Heading</h2>"));
        assert_eq!(doc["metaDescription"], "Markdown summary.");
        assert_eq!(doc["tags"], json!(["md"]));
    }
}
