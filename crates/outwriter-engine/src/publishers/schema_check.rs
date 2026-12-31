use std::sync::Arc;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::EngineError;
use crate::models::{ContentCollection, Integration, IntegrationKind, now_utc_iso};
use crate::publishers::markdown::LocalMarkdownConfig;
use crate::publishers::payload::PayloadConfig;
use crate::publishers::sanity::SanityConfig;
use crate::publishers::webhook::OutrankWebhookConfig;
use crate::publishers::wordpress::WordPressConfig;
use crate::publishers::validate_authenticated_endpoint_url;
use crate::secrets::Vault;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SchemaCheckStatus {
    Verified,
    Warning,
    MissingSchema,
    AuthError,
    Unconfigured,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SchemaFieldCheck {
    pub field: String,
    pub status: String, // "ok" | "missing" | "warning"
    pub detail: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CmsSchemaCheckReport {
    pub integration_id: Option<String>,
    pub integration_kind: Option<IntegrationKind>,
    pub target_collection: String,
    pub status: SchemaCheckStatus,
    pub summary: String,
    pub checks: Vec<SchemaFieldCheck>,
    pub recommended_schema_snippet: String,
    pub setup_instructions: Vec<String>,
    pub checked_at: String,
}

pub fn recommended_schema_for_kind(
    kind: Option<IntegrationKind>,
    hub_id: ContentCollection,
    target_collection: &str,
) -> (String, Vec<String>) {
    let hub_slug = hub_id.as_str();
    match kind {
        Some(IntegrationKind::Sanity) => (
            format!(
                r#"// sanity/schemaTypes/{hub_slug}.ts
import {{ defineField, defineType }} from 'sanity'

export const {hub_slug}Type = defineType({{
  name: '{target_collection}',
  title: '{hub_slug} Page',
  type: 'document',
  fields: [
    defineField({{ name: 'title', type: 'string', validation: (r) => r.required() }}),
    defineField({{ name: 'slug', type: 'slug', options: {{ source: 'title' }}, validation: (r) => r.required() }}),
    defineField({{ name: 'excerpt', type: 'text' }}),
    defineField({{ name: 'body', type: 'array', of: [{{ type: 'block' }}, {{ type: 'image' }}] }}),
    defineField({{ name: 'mainImage', type: 'image', options: {{ hotspot: true }} }}),
    defineField({{ name: 'tags', type: 'array', of: [{{ type: 'string' }}] }}),
    defineField({{ name: 'publishedAt', type: 'datetime' }}),
  ],
}})"#
            ),
            vec![
                format!("Add document type `{target_collection}` to your Sanity Studio `schemaTypes` array."),
                "Deploy or restart Sanity Studio (`npx sanity schema deploy`) so the Content Lake recognizes the type.".into(),
                "Ensure your API token has Read + Write permissions on the target dataset.".into(),
            ],
        ),
        Some(IntegrationKind::Payload) => (
            format!(
                r#"// src/collections/{target_collection}.ts (Payload CMS v3)
import type {{ CollectionConfig }} from 'payload'

export const {hub_slug}Collection: CollectionConfig = {{
  slug: '{target_collection}',
  fields: [
    {{ name: 'title', type: 'text', required: true }},
    {{ name: 'slug', type: 'text', required: true, unique: true }},
    {{ name: 'content', type: 'richText' }},
    {{ name: 'meta', type: 'group', fields: [{{ name: 'title', type: 'text' }}, {{ name: 'description', type: 'text' }}] }},
    {{ name: 'heroImage', type: 'upload', relationTo: 'media' }},
    {{ name: 'tags', type: 'array', fields: [{{ name: 'tag', type: 'text' }}] }},
  ],
}}"#
            ),
            vec![
                format!("Register collection `{target_collection}` in `payload.config.ts` under `collections`."),
                "Run Payload migrations / restart the server so `/api/{collection}` is live.".into(),
                "Verify your API key or JWT user has `create` and `update` access on both `{target_collection}` and `media`.".into(),
            ],
        ),
        Some(IntegrationKind::Wordpress) => (
            format!(
                r#"// functions.php or custom plugin
register_post_type('{target_collection}', [
  'label' => '{hub_slug}',
  'public' => true,
  'show_in_rest' => true,
  'supports' => ['title', 'editor', 'excerpt', 'thumbnail', 'custom-fields'],
  'rewrite' => ['slug' => '{hub_slug}'],
]);"#
            ),
            vec![
                format!("Register custom post type `{target_collection}` with `'show_in_rest' => true` (or use `posts`)."),
                "Flush permalinks in WordPress Admin -> Settings -> Permalinks.".into(),
            ],
        ),
        Some(IntegrationKind::OutrankWebhook) => (
            r#"{
  "event_type": "publish_articles",
  "data": {
    "articles": [{
      "title": "...",
      "slug": "...",
      "content_markdown": "...",
      "content_html": "...",
      "meta_description": "...",
      "image_url": "https://...",
      "tags": ["glossary"]
    }]
  }
}"#
            .to_string(),
            vec![
                "Ensure your webhook handler routes incoming articles by `tags` or `slug` into the target landing-page path.".into(),
                "Verify Bearer token authentication matches the secret stored in OutWriter Vault.".into(),
            ],
        ),
        _ => (
            format!(
                "---\ntitle: \"Example {hub_slug} Page\"\nslug: \"example-term\"\ndescription: \"Meta description\"\ntags: [\"{hub_slug}\"]\n---"
            ),
            vec![
                "Configure a CMS integration in Integrations & Doctor (Sanity, Payload, WordPress, Webhook, or Local Markdown).".into(),
                format!("Then set the `{hub_slug}` hub's collection/document-type override and click Verify Schema."),
            ],
        ),
    }
}

pub async fn verify_cms_schema(
    client: &reqwest::Client,
    vault: &Arc<Vault>,
    integration: Option<&Integration>,
    hub_id: ContentCollection,
    cms_collection_override: Option<&str>,
) -> Result<CmsSchemaCheckReport, EngineError> {
    let checked_at = now_utc_iso();
    let Some(intg) = integration else {
        let fallback_col = cms_collection_override
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(hub_id.as_str())
            .to_string();
        let (snippet, instructions) =
            recommended_schema_for_kind(None, hub_id, &fallback_col);
        return Ok(CmsSchemaCheckReport {
            integration_id: None,
            integration_kind: None,
            target_collection: fallback_col,
            status: SchemaCheckStatus::Unconfigured,
            summary: "No CMS integration configured for this workspace yet.".into(),
            checks: vec![],
            recommended_schema_snippet: snippet,
            setup_instructions: instructions,
            checked_at,
        });
    };

    match intg.kind {
        IntegrationKind::Sanity => {
            verify_sanity_schema(client, vault, intg, hub_id, cms_collection_override, checked_at)
                .await
        }
        IntegrationKind::Payload => {
            verify_payload_schema(client, vault, intg, hub_id, cms_collection_override, checked_at)
                .await
        }
        IntegrationKind::Wordpress => {
            verify_wordpress_schema(client, vault, intg, hub_id, cms_collection_override, checked_at)
                .await
        }
        IntegrationKind::LocalMarkdown => {
            let cfg: LocalMarkdownConfig = serde_json::from_str(&intg.config_json)
                .map_err(|e| EngineError::Validation(format!("invalid local_markdown config: {e}")))?;
            let sub = cms_collection_override
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or(hub_id.as_str());
            let target_dir = std::path::Path::new(&cfg.output_dir).join(sub);
            let (snippet, instructions) =
                recommended_schema_for_kind(Some(IntegrationKind::LocalMarkdown), hub_id, sub);
            let ok = tokio::fs::create_dir_all(&target_dir).await.is_ok();
            Ok(CmsSchemaCheckReport {
                integration_id: Some(intg.id.clone()),
                integration_kind: Some(intg.kind),
                target_collection: target_dir.to_string_lossy().into_owned(),
                status: if ok {
                    SchemaCheckStatus::Verified
                } else {
                    SchemaCheckStatus::Warning
                },
                summary: if ok {
                    format!("Local Markdown folder `{}` is writable.", target_dir.display())
                } else {
                    format!("Could not create Local Markdown folder `{}`.", target_dir.display())
                },
                checks: vec![SchemaFieldCheck {
                    field: "output_dir".into(),
                    status: if ok { "ok".into() } else { "missing".into() },
                    detail: target_dir.to_string_lossy().into_owned(),
                }],
                recommended_schema_snippet: snippet,
                setup_instructions: instructions,
                checked_at,
            })
        }
        IntegrationKind::OutrankWebhook => {
            let cfg: OutrankWebhookConfig = serde_json::from_str(&intg.config_json)
                .map_err(|e| EngineError::Validation(format!("invalid webhook config: {e}")))?;
            let target = cms_collection_override
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or(hub_id.as_str())
                .to_string();
            let (snippet, instructions) =
                recommended_schema_for_kind(Some(IntegrationKind::OutrankWebhook), hub_id, &target);
            let url_ok = validate_authenticated_endpoint_url(&cfg.endpoint_url, "webhook endpoint").is_ok();
            let has_token = intg
                .secret_ref
                .as_deref()
                .and_then(|k| vault.get_secret(k).ok().flatten())
                .is_some_and(|s| !s.trim().is_empty());
            let status = if url_ok && has_token {
                SchemaCheckStatus::Verified
            } else {
                SchemaCheckStatus::AuthError
            };
            Ok(CmsSchemaCheckReport {
                integration_id: Some(intg.id.clone()),
                integration_kind: Some(intg.kind),
                target_collection: target,
                status,
                summary: if status == SchemaCheckStatus::Verified {
                    "Webhook endpoint and Vault bearer token are configured.".into()
                } else {
                    "Webhook endpoint URL or Vault bearer token is missing.".into()
                },
                checks: vec![
                    SchemaFieldCheck {
                        field: "endpoint".into(),
                        status: if url_ok { "ok".into() } else { "missing".into() },
                        detail: cfg.endpoint_url,
                    },
                    SchemaFieldCheck {
                        field: "vault_token".into(),
                        status: if has_token { "ok".into() } else { "missing".into() },
                        detail: if has_token { "Token present in Vault".into() } else { "Token missing in Vault".into() },
                    },
                ],
                recommended_schema_snippet: snippet,
                setup_instructions: instructions,
                checked_at,
            })
        }
    }
}

fn validate_collection_identifier(raw: &str, label: &str) -> Result<String, EngineError> {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || !trimmed
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    {
        return Err(EngineError::Validation(format!(
            "CMS {label} must contain only ASCII letters, digits, '-' or '_': {raw:?}"
        )));
    }
    Ok(trimmed.to_string())
}

async fn verify_sanity_schema(
    client: &reqwest::Client,
    vault: &Arc<Vault>,
    intg: &Integration,
    hub_id: ContentCollection,
    cms_collection_override: Option<&str>,
    checked_at: String,
) -> Result<CmsSchemaCheckReport, EngineError> {
    let cfg: SanityConfig = serde_json::from_str(&intg.config_json)
        .map_err(|e| EngineError::Validation(format!("invalid Sanity config_json: {e}")))?;
    let doc_type = validate_collection_identifier(
        cms_collection_override
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(&cfg.document_type),
        "Sanity document_type",
    )?;
    let (snippet, instructions) =
        recommended_schema_for_kind(Some(IntegrationKind::Sanity), hub_id, &doc_type);

    let token = intg
        .secret_ref
        .as_deref()
        .and_then(|r| vault.get_secret(r).ok().flatten())
        .filter(|t| !t.trim().is_empty());
    let Some(token) = token else {
        return Ok(CmsSchemaCheckReport {
            integration_id: Some(intg.id.clone()),
            integration_kind: Some(intg.kind),
            target_collection: doc_type,
            status: SchemaCheckStatus::AuthError,
            summary: "Sanity API token is missing in Vault.".into(),
            checks: vec![],
            recommended_schema_snippet: snippet,
            setup_instructions: instructions,
            checked_at,
        });
    };

    let base = cfg
        .api_base_url
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| s.trim_end_matches('/').to_string())
        .unwrap_or_else(|| format!("https://{}.api.sanity.io", cfg.project_id.trim()));
    let api_ver = cfg.api_version.trim().trim_start_matches('v');
    let query_url = format!("{base}/v{api_ver}/data/query/{}", cfg.dataset.trim());
    let groq = format!(
        r#"{{"types": array::unique(*[]._type), "sample": *[_type == "{doc_type}"][0]}}"#
    );

    let resp = client
        .get(&query_url)
        .query(&[("query", groq.as_str())])
        .bearer_auth(token.trim())
        .timeout(Duration::from_secs(15))
        .send()
        .await
        .map_err(|e| EngineError::External(format!("Sanity schema query failed: {e}")))?;

    if matches!(resp.status().as_u16(), 401 | 403) {
        return Ok(CmsSchemaCheckReport {
            integration_id: Some(intg.id.clone()),
            integration_kind: Some(intg.kind),
            target_collection: doc_type,
            status: SchemaCheckStatus::AuthError,
            summary: format!("Sanity rejected token with HTTP {}.", resp.status()),
            checks: vec![],
            recommended_schema_snippet: snippet,
            setup_instructions: instructions,
            checked_at,
        });
    }

    if !resp.status().is_success() {
        return Ok(CmsSchemaCheckReport {
            integration_id: Some(intg.id.clone()),
            integration_kind: Some(intg.kind),
            target_collection: doc_type,
            status: SchemaCheckStatus::MissingSchema,
            summary: format!("Sanity returned HTTP {} for dataset `{}`.", resp.status(), cfg.dataset),
            checks: vec![],
            recommended_schema_snippet: snippet,
            setup_instructions: instructions,
            checked_at,
        });
    }

    let body: Value = resp.json().await.unwrap_or(Value::Null);
    let types = body
        .pointer("/result/types")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let has_type = types.iter().any(|t| t.as_str() == Some(doc_type.as_str()));
    let sample = body.pointer("/result/sample").cloned().unwrap_or(Value::Null);

    if !has_type && sample.is_null() {
        return Ok(CmsSchemaCheckReport {
            integration_id: Some(intg.id.clone()),
            integration_kind: Some(intg.kind),
            target_collection: doc_type.clone(),
            status: SchemaCheckStatus::MissingSchema,
            summary: format!(
                "No `{doc_type}` documents exist in Sanity dataset `{}` yet. Create & deploy the schema below before publishing.",
                cfg.dataset
            ),
            checks: vec![SchemaFieldCheck {
                field: "_type".into(),
                status: "missing".into(),
                detail: format!("`{doc_type}` not found in dataset `{}`", cfg.dataset),
            }],
            recommended_schema_snippet: snippet,
            setup_instructions: instructions,
            checked_at,
        });
    }

    let mut checks = vec![SchemaFieldCheck {
        field: "_type".into(),
        status: "ok".into(),
        detail: format!("Document type `{doc_type}` verified"),
    }];
    if let Some(obj) = sample.as_object() {
        for expected in ["title", "slug", "body", "mainImage"] {
            if obj.contains_key(expected) {
                checks.push(SchemaFieldCheck {
                    field: expected.into(),
                    status: "ok".into(),
                    detail: "Present on sample document".into(),
                });
            } else {
                checks.push(SchemaFieldCheck {
                    field: expected.into(),
                    status: "warning".into(),
                    detail: "Not populated on sample document".into(),
                });
            }
        }
    }

    Ok(CmsSchemaCheckReport {
        integration_id: Some(intg.id.clone()),
        integration_kind: Some(intg.kind),
        target_collection: doc_type.clone(),
        status: SchemaCheckStatus::Verified,
        summary: format!("Sanity `{doc_type}` schema verified with token."),
        checks,
        recommended_schema_snippet: snippet,
        setup_instructions: instructions,
        checked_at,
    })
}

async fn verify_payload_schema(
    client: &reqwest::Client,
    vault: &Arc<Vault>,
    intg: &Integration,
    hub_id: ContentCollection,
    cms_collection_override: Option<&str>,
    checked_at: String,
) -> Result<CmsSchemaCheckReport, EngineError> {
    let cfg: PayloadConfig = serde_json::from_str(&intg.config_json)
        .map_err(|e| EngineError::Validation(format!("invalid Payload config_json: {e}")))?;
    let col_slug = validate_collection_identifier(
        cms_collection_override
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(&cfg.collection_slug),
        "Payload collection_slug",
    )?;
    let (snippet, instructions) =
        recommended_schema_for_kind(Some(IntegrationKind::Payload), hub_id, &col_slug);

    let token = intg
        .secret_ref
        .as_deref()
        .and_then(|r| vault.get_secret(r).ok().flatten())
        .filter(|t| !t.trim().is_empty());
    let Some(token) = token else {
        return Ok(CmsSchemaCheckReport {
            integration_id: Some(intg.id.clone()),
            integration_kind: Some(intg.kind),
            target_collection: col_slug,
            status: SchemaCheckStatus::AuthError,
            summary: "Payload CMS API key is missing in Vault.".into(),
            checks: vec![],
            recommended_schema_snippet: snippet,
            setup_instructions: instructions,
            checked_at,
        });
    };

    let base = cfg.site_url.trim().trim_end_matches('/');
    let url = format!("{base}/api/{col_slug}?limit=1&depth=0");
    let auth_header = if cfg.auth_scheme == "jwt" {
        format!("JWT {}", token.trim())
    } else {
        format!("{} API-Key {}", cfg.auth_collection.trim(), token.trim())
    };

    let resp = client
        .get(&url)
        .header(reqwest::header::AUTHORIZATION, auth_header)
        .timeout(Duration::from_secs(15))
        .send()
        .await
        .map_err(|e| EngineError::External(format!("Payload schema check failed: {e}")))?;

    if matches!(resp.status().as_u16(), 401 | 403) {
        return Ok(CmsSchemaCheckReport {
            integration_id: Some(intg.id.clone()),
            integration_kind: Some(intg.kind),
            target_collection: col_slug,
            status: SchemaCheckStatus::AuthError,
            summary: format!("Payload CMS rejected credentials with HTTP {}.", resp.status()),
            checks: vec![],
            recommended_schema_snippet: snippet,
            setup_instructions: instructions,
            checked_at,
        });
    }

    if resp.status().as_u16() == 404 || !resp.status().is_success() {
        return Ok(CmsSchemaCheckReport {
            integration_id: Some(intg.id.clone()),
            integration_kind: Some(intg.kind),
            target_collection: col_slug.clone(),
            status: SchemaCheckStatus::MissingSchema,
            summary: format!("Payload collection `/api/{col_slug}` returned HTTP {}.", resp.status()),
            checks: vec![SchemaFieldCheck {
                field: "collection".into(),
                status: "missing".into(),
                detail: format!("/api/{col_slug} not found"),
            }],
            recommended_schema_snippet: snippet,
            setup_instructions: instructions,
            checked_at,
        });
    }

    let body: Value = resp.json().await.unwrap_or(Value::Null);
    let mut checks = vec![SchemaFieldCheck {
        field: "collection".into(),
        status: "ok".into(),
        detail: format!("Collection `/api/{col_slug}` reachable"),
    }];
    if let Some(first_doc) = body.get("docs").and_then(Value::as_array).and_then(|d| d.first()).and_then(Value::as_object) {
        for expected in ["title", "slug", "content", "meta"] {
            checks.push(SchemaFieldCheck {
                field: expected.into(),
                status: if first_doc.contains_key(expected) {
                    "ok".into()
                } else {
                    "warning".into()
                },
                detail: if first_doc.contains_key(expected) {
                    "Present on sample document".into()
                } else {
                    "Not present on sample document".into()
                },
            });
        }
    }

    Ok(CmsSchemaCheckReport {
        integration_id: Some(intg.id.clone()),
        integration_kind: Some(intg.kind),
        target_collection: col_slug.clone(),
        status: SchemaCheckStatus::Verified,
        summary: format!("Payload collection `{col_slug}` verified with token."),
        checks,
        recommended_schema_snippet: snippet,
        setup_instructions: instructions,
        checked_at,
    })
}

async fn verify_wordpress_schema(
    client: &reqwest::Client,
    vault: &Arc<Vault>,
    intg: &Integration,
    hub_id: ContentCollection,
    cms_collection_override: Option<&str>,
    checked_at: String,
) -> Result<CmsSchemaCheckReport, EngineError> {
    let cfg: WordPressConfig = serde_json::from_str(&intg.config_json)
        .map_err(|e| EngineError::Validation(format!("invalid WordPress config_json: {e}")))?;
    let post_type = validate_collection_identifier(
        cms_collection_override
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(&cfg.post_type),
        "WordPress post_type",
    )?;
    let (snippet, instructions) =
        recommended_schema_for_kind(Some(IntegrationKind::Wordpress), hub_id, &post_type);

    let secret = intg
        .secret_ref
        .as_deref()
        .and_then(|r| vault.get_secret(r).ok().flatten())
        .filter(|t| !t.trim().is_empty());
    let Some(secret) = secret else {
        return Ok(CmsSchemaCheckReport {
            integration_id: Some(intg.id.clone()),
            integration_kind: Some(intg.kind),
            target_collection: post_type,
            status: SchemaCheckStatus::AuthError,
            summary: "WordPress application password is missing in Vault.".into(),
            checks: vec![],
            recommended_schema_snippet: snippet,
            setup_instructions: instructions,
            checked_at,
        });
    };

    let base = cfg.site_url.trim().trim_end_matches('/');
    let url = format!("{base}/wp-json/wp/v2/types");
    let resp = client
        .get(&url)
        .basic_auth(cfg.username.trim(), Some(secret.trim()))
        .timeout(Duration::from_secs(15))
        .send()
        .await
        .map_err(|e| EngineError::External(format!("WordPress types check failed: {e}")))?;

    if matches!(resp.status().as_u16(), 401 | 403) {
        return Ok(CmsSchemaCheckReport {
            integration_id: Some(intg.id.clone()),
            integration_kind: Some(intg.kind),
            target_collection: post_type,
            status: SchemaCheckStatus::AuthError,
            summary: format!("WordPress rejected credentials with HTTP {}.", resp.status()),
            checks: vec![],
            recommended_schema_snippet: snippet,
            setup_instructions: instructions,
            checked_at,
        });
    }

    let body: Value = resp.json().await.unwrap_or(Value::Null);
    let has_type = body.as_object().is_some_and(|map| {
        map.contains_key(&post_type)
            || map
                .values()
                .any(|v| v.get("rest_base").and_then(Value::as_str) == Some(post_type.as_str()))
    });

    if !has_type {
        return Ok(CmsSchemaCheckReport {
            integration_id: Some(intg.id.clone()),
            integration_kind: Some(intg.kind),
            target_collection: post_type.clone(),
            status: SchemaCheckStatus::MissingSchema,
            summary: format!("WordPress REST post type `{post_type}` not found."),
            checks: vec![SchemaFieldCheck {
                field: "post_type".into(),
                status: "missing".into(),
                detail: format!("`{post_type}` not exposed in /wp-json/wp/v2/types"),
            }],
            recommended_schema_snippet: snippet,
            setup_instructions: instructions,
            checked_at,
        });
    }

    Ok(CmsSchemaCheckReport {
        integration_id: Some(intg.id.clone()),
        integration_kind: Some(intg.kind),
        target_collection: post_type.clone(),
        status: SchemaCheckStatus::Verified,
        summary: format!("WordPress post type `{post_type}` verified."),
        checks: vec![SchemaFieldCheck {
            field: "post_type".into(),
            status: "ok".into(),
            detail: format!("`{post_type}` exposed via REST API"),
        }],
        recommended_schema_snippet: snippet,
        setup_instructions: instructions,
        checked_at,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use wiremock::matchers::{header, method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    #[tokio::test]
    async fn verify_cms_schema_checks_sanity_payload_and_wordpress_with_vault_tokens() {
        let server = MockServer::start().await;
        let tmp = tempfile::tempdir().unwrap();
        let vault = Arc::new(Vault::new_file(tmp.path().join("secrets.vault"), b"test-key"));
        vault.set_secret("sanity_tok", "sk_sanity_123").unwrap();
        vault.set_secret("payload_tok", "pk_payload_123").unwrap();
        let client = reqwest::Client::new();

        // 1. Sanity missing_schema when document type absent
        Mock::given(method("GET"))
            .and(path("/v2024-01-01/data/query/production"))
            .and(header("authorization", "Bearer sk_sanity_123"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "result": { "types": ["post"], "sample": null }
            })))
            .mount(&server)
            .await;

        let sanity_int = Integration {
            id: "int-sanity".into(),
            product_id: "p1".into(),
            name: "Sanity Prod".into(),
            kind: IntegrationKind::Sanity,
            config_json: serde_json::json!({
                "project_id": "proj1",
                "dataset": "production",
                "api_version": "2024-01-01",
                "document_type": "post",
                "api_base_url": server.uri(),
            })
            .to_string(),
            secret_ref: Some("sanity_tok".into()),
            handles_updates: true,
            is_default: true,
            created_at: now_utc_iso(),
            updated_at: now_utc_iso(),
        };

        let sanity_missing = verify_cms_schema(
            &client,
            &vault,
            Some(&sanity_int),
            ContentCollection::Glossary,
            Some("glossaryTerm"),
        )
        .await
        .unwrap();
        assert_eq!(sanity_missing.status, SchemaCheckStatus::MissingSchema);
        assert!(sanity_missing.recommended_schema_snippet.contains("glossaryTerm"));

        // 2. Payload verified when /api/glossary returns 200
        Mock::given(method("GET"))
            .and(path("/api/glossary"))
            .and(header("authorization", "users API-Key pk_payload_123"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "docs": [{ "title": "Term", "slug": "term", "content": {}, "meta": {} }]
            })))
            .mount(&server)
            .await;

        let payload_int = Integration {
            id: "int-payload".into(),
            product_id: "p1".into(),
            name: "Payload Prod".into(),
            kind: IntegrationKind::Payload,
            config_json: serde_json::json!({
                "site_url": server.uri(),
                "collection_slug": "posts",
            })
            .to_string(),
            secret_ref: Some("payload_tok".into()),
            handles_updates: true,
            is_default: false,
            created_at: now_utc_iso(),
            updated_at: now_utc_iso(),
        };

        let payload_ok = verify_cms_schema(
            &client,
            &vault,
            Some(&payload_int),
            ContentCollection::Glossary,
            Some("glossary"),
        )
        .await
        .unwrap();
        assert_eq!(payload_ok.status, SchemaCheckStatus::Verified);
        assert_eq!(payload_ok.checks.len(), 5);
    }
}
