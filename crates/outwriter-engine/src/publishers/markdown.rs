use std::path::{Component, Path, PathBuf};

use async_trait::async_trait;
use serde::{Deserialize, Serialize};

use crate::EngineError;
use crate::models::{Article, Integration, IntegrationKind, new_uuid_v7, now_utc_iso};
use crate::publishers::{PublishMode, PublishReceipt, Publisher};

fn default_images_subdir() -> String {
    "images".to_string()
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LocalMarkdownConfig {
    pub output_dir: String,
    #[serde(default)]
    pub write_html: bool,
    #[serde(default = "default_images_subdir")]
    pub images_subdir: String,
    #[serde(default)]
    pub image_url_prefix: Option<String>,
}

fn is_windows_reserved_device_name(name: &str) -> bool {
    let lower = name.trim().to_lowercase();
    matches!(
        lower.as_str(),
        "con"
            | "prn"
            | "aux"
            | "nul"
            | "com1"
            | "com2"
            | "com3"
            | "com4"
            | "com5"
            | "com6"
            | "com7"
            | "com8"
            | "com9"
            | "com\u{00b9}"
            | "com\u{00b2}"
            | "com\u{00b3}"
            | "lpt1"
            | "lpt2"
            | "lpt3"
            | "lpt4"
            | "lpt5"
            | "lpt6"
            | "lpt7"
            | "lpt8"
            | "lpt9"
            | "lpt\u{00b9}"
            | "lpt\u{00b2}"
            | "lpt\u{00b3}"
    )
}

pub(crate) fn validate_safe_slug(raw_slug: &str) -> Result<&str, EngineError> {
    let slug = raw_slug.trim();
    if slug.is_empty() {
        return Err(EngineError::Validation(
            "article slug must not be empty".to_string(),
        ));
    }
    if slug.len() > 200 {
        return Err(EngineError::Validation(
            "article slug exceeds 200 characters".to_string(),
        ));
    }
    if slug.starts_with('.') || slug.ends_with('.') {
        return Err(EngineError::Validation(format!(
            "unsafe leading or trailing dot in slug: {raw_slug:?}"
        )));
    }
    if slug.contains('/')
        || slug.contains('\\')
        || slug.contains(':')
        || slug.contains('\0')
        || slug.chars().any(char::is_control)
    {
        return Err(EngineError::Validation(format!(
            "path separator or control character rejected in slug: {raw_slug:?}"
        )));
    }

    let stem = slug.split('.').next().unwrap_or(slug);
    if is_windows_reserved_device_name(slug) || is_windows_reserved_device_name(stem) {
        return Err(EngineError::Validation(format!(
            "Windows reserved device name rejected in slug: {raw_slug:?}"
        )));
    }

    let mut comps = Path::new(slug).components();
    match (comps.next(), comps.next()) {
        (Some(Component::Normal(_)), None) => Ok(slug),
        _ => Err(EngineError::Validation(format!(
            "path traversal rejected in slug: {raw_slug:?}"
        ))),
    }
}

fn normalize_safe_relative_subdir(raw_subdir: &str) -> Result<String, EngineError> {
    let trimmed = raw_subdir.trim().trim_matches('/');
    if trimmed.is_empty() {
        return Err(EngineError::Validation(
            "images_subdir must not be empty".to_string(),
        ));
    }
    if trimmed.contains('\\') || trimmed.contains(':') || trimmed.contains('\0') {
        return Err(EngineError::Validation(format!(
            "invalid separator in images_subdir: {raw_subdir:?}"
        )));
    }

    let mut segments = Vec::new();
    for comp in Path::new(trimmed).components() {
        match comp {
            Component::Normal(seg) => {
                let s = seg.to_str().ok_or_else(|| {
                    EngineError::Validation("images_subdir must be UTF-8".to_string())
                })?;
                if s.is_empty() || s.starts_with('.') {
                    return Err(EngineError::Validation(format!(
                        "unsafe segment in images_subdir: {raw_subdir:?}"
                    )));
                }
                segments.push(s);
            }
            _ => {
                return Err(EngineError::Validation(format!(
                    "path traversal rejected in images_subdir: {raw_subdir:?}"
                )));
            }
        }
    }

    if segments.is_empty() {
        return Err(EngineError::Validation(
            "images_subdir resolved to empty path".to_string(),
        ));
    }

    Ok(segments.join("/"))
}

fn yaml_quote(val: &str) -> String {
    let mut out = String::with_capacity(val.len() + 2);
    out.push('"');
    for ch in val.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c.is_control() => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

async fn write_atomic(dest: &Path, bytes: &[u8]) -> Result<(), EngineError> {
    let parent = dest.parent().ok_or_else(|| {
        EngineError::Validation(format!("destination path has no parent directory: {dest:?}"))
    })?;
    tokio::fs::create_dir_all(parent).await?;

    let file_name = dest
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("outwriter");
    let tmp_path = parent.join(format!(".{file_name}.tmp.{}", new_uuid_v7()));

    if let Err(err) = tokio::fs::write(&tmp_path, bytes).await {
        let _ = tokio::fs::remove_file(&tmp_path).await;
        return Err(EngineError::Io(err));
    }

    if let Err(err) = tokio::fs::rename(&tmp_path, dest).await {
        let _ = tokio::fs::remove_file(&tmp_path).await;
        return Err(EngineError::Io(err));
    }

    Ok(())
}

fn format_markdown_document(
    article: &Article,
    safe_slug: &str,
    frontmatter_image: &str,
    tags: &[String],
) -> String {
    let date = article
        .published_at
        .as_deref()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or(&article.created_at);

    let tags_block = if tags.is_empty() {
        "tags: []".to_string()
    } else {
        let items = tags
            .iter()
            .map(|t| format!("  - {}", yaml_quote(t)))
            .collect::<Vec<_>>()
            .join("\n");
        format!("tags:\n{items}")
    };

    let body = article.content_markdown.trim_end_matches('\n');
    format!(
        "---\n\
         title: {title}\n\
         slug: {slug}\n\
         description: {description}\n\
         date: {date}\n\
         image: {image}\n\
         image_alt: {image_alt}\n\
         {tags_block}\n\
         ---\n\n\
         {body}\n",
        title = yaml_quote(&article.title),
        slug = yaml_quote(safe_slug),
        description = yaml_quote(&article.meta_description),
        date = yaml_quote(date),
        image = yaml_quote(frontmatter_image),
        image_alt = yaml_quote(&article.image_alt),
    )
}

#[derive(Debug, Clone, Default)]
pub struct LocalMarkdownPublisher;

impl LocalMarkdownPublisher {
    pub fn new() -> Self {
        Self
    }
}

#[async_trait]
impl Publisher for LocalMarkdownPublisher {
    async fn publish(
        &self,
        article: &Article,
        integration: &Integration,
        mode: PublishMode,
    ) -> Result<PublishReceipt, EngineError> {
        if integration.kind != IntegrationKind::LocalMarkdown {
            return Err(EngineError::Validation(format!(
                "expected local_markdown integration kind, got {}",
                integration.kind.as_str()
            )));
        }

        if mode == PublishMode::Update && !integration.handles_updates {
            return Err(EngineError::Validation(format!(
                "integration '{}' has handles_updates=false and cannot update local Markdown",
                integration.name
            )));
        }

        let safe_slug = validate_safe_slug(&article.slug)?;

        let cfg: LocalMarkdownConfig =
            serde_json::from_str(&integration.config_json).map_err(|e| {
                EngineError::Validation(format!(
                    "invalid LocalMarkdownConfig JSON on integration '{}': {e}",
                    integration.name
                ))
            })?;

        let output_dir_trimmed = cfg.output_dir.trim();
        if output_dir_trimmed.is_empty() {
            return Err(EngineError::Validation(
                "LocalMarkdownConfig.output_dir must not be empty".to_string(),
            ));
        }
        let output_dir = PathBuf::from(output_dir_trimmed);
        let images_subdir = normalize_safe_relative_subdir(&cfg.images_subdir)?;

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

        let mut written_paths = Vec::new();

        let frontmatter_image = if let Some(ref local_img_str) = article.image_local_path
            && !local_img_str.trim().is_empty()
        {
            let src_path = Path::new(local_img_str.trim());
            let img_bytes = tokio::fs::read(src_path).await.map_err(|e| {
                EngineError::Validation(format!(
                    "failed to read article.image_local_path {:?}: {e}",
                    src_path
                ))
            })?;
            let ext = src_path
                .extension()
                .and_then(|e| e.to_str())
                .filter(|e| !e.is_empty() && e.chars().all(|c| c.is_ascii_alphanumeric()))
                .unwrap_or("webp")
                .to_ascii_lowercase();

            let mut dest_img = output_dir.clone();
            for seg in images_subdir.split('/') {
                dest_img.push(seg);
            }
            dest_img.push(format!("{safe_slug}.{ext}"));

            write_atomic(&dest_img, &img_bytes).await?;
            written_paths.push(dest_img.to_string_lossy().to_string());

            match cfg.image_url_prefix.as_deref().map(str::trim) {
                Some(prefix) if !prefix.is_empty() => {
                    format!("{}/{safe_slug}.{ext}", prefix.trim_end_matches('/'))
                }
                _ => format!("./{images_subdir}/{safe_slug}.{ext}"),
            }
        } else {
            article
                .image_url
                .as_deref()
                .map(str::trim)
                .unwrap_or("")
                .to_string()
        };

        let md_doc = format_markdown_document(article, safe_slug, &frontmatter_image, &tags);
        let md_path = output_dir.join(format!("{safe_slug}.md"));
        write_atomic(&md_path, md_doc.as_bytes()).await?;
        written_paths.insert(0, md_path.to_string_lossy().to_string());

        if cfg.write_html {
            let html_path = output_dir.join(format!("{safe_slug}.html"));
            write_atomic(&html_path, article.content_html.as_bytes()).await?;
            written_paths.push(html_path.to_string_lossy().to_string());
        }

        Ok(PublishReceipt {
            integration_id: integration.id.clone(),
            integration_kind: IntegrationKind::LocalMarkdown,
            mode,
            delivered_at: now_utc_iso(),
            remote_id: None,
            remote_url: None,
            status_code: None,
            local_paths: written_paths,
            message: format!("exported {}.md to {}", safe_slug, output_dir.display()),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{ArticleStatus, IntegrationKind, new_uuid_v7, now_utc_iso};

    fn markdown_integration(output_dir: &std::path::Path, write_html: bool) -> Integration {
        let now = now_utc_iso();
        Integration {
            id: new_uuid_v7(),
            product_id: new_uuid_v7(),
            name: "Local Markdown Git Dir".to_string(),
            kind: IntegrationKind::LocalMarkdown,
            config_json: serde_json::json!({
                "output_dir": output_dir,
                "write_html": write_html
            })
            .to_string(),
            secret_ref: None,
            handles_updates: true,
            is_default: true,
            created_at: now.clone(),
            updated_at: now,
        }
    }

    fn sample_article(slug: &str, local_image: Option<String>) -> Article {
        Article {
            id: "01940c7a-8b12-7000-9a10-3f2b1c4d5e6f".to_string(),
            product_id: "01940c7a-0000-7000-8000-000000000001".to_string(),
            scheduled_keyword_id: None,
            keyword: "contact enrichment api".to_string(),
            title: r#"Contact Enrichment API: "Fast" Lookup & #1 Checklist"#.to_string(),
            slug: slug.to_string(),
            meta_description:
                "Compare fields: emails, phones & webhooks for \"modern\" B2B GTM teams."
                    .to_string(),
            content_markdown: "## What a Contact Enrichment API Returns\n\nBody paragraph."
                .to_string(),
            content_html: "<h2>What a Contact Enrichment API Returns</h2><p>Body paragraph.</p>"
                .to_string(),
            image_url: None,
            image_local_path: local_image,
            image_alt: "Contact Enrichment API: cover \"diagram\"".to_string(),
            tags_json: r#"["contact enrichment","api:v2","gtm"]"#.to_string(),
            seo_score: 90,
            seo_breakdown_json: "{}".to_string(),
            fact_audit_json: "{}".to_string(),
            slop_lint_json: "{}".to_string(),
            word_count: 1550,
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
    async fn local_markdown_publisher_writes_escaped_yaml_frontmatter_copies_image_and_optional_html()
    {
        let tmp = tempfile::tempdir().unwrap();
        let src_img = tmp.path().join("source-cover.webp");
        let img_bytes = b"RIFF\x14\x00\x00\x00WEBPVP8Llocalcover";
        std::fs::write(&src_img, img_bytes).unwrap();

        let out_dir = tmp.path().join("content/blog");
        let integration = markdown_integration(&out_dir, true);
        let article = sample_article(
            "contact-enrichment-api",
            Some(src_img.to_string_lossy().to_string()),
        );

        let publisher = LocalMarkdownPublisher::new();
        let receipt = publisher
            .publish(&article, &integration, PublishMode::Create)
            .await
            .unwrap();

        let md_path = out_dir.join("contact-enrichment-api.md");
        let html_path = out_dir.join("contact-enrichment-api.html");
        let copied_img_path = out_dir.join("images/contact-enrichment-api.webp");

        assert!(md_path.exists());
        assert!(html_path.exists());
        assert!(copied_img_path.exists());
        assert_eq!(std::fs::read(&copied_img_path).unwrap(), img_bytes);
        assert_eq!(receipt.local_paths.len(), 3);

        let md = std::fs::read_to_string(&md_path).unwrap();
        assert!(md.starts_with("---\n"));
        assert!(
            md.contains(r#"title: "Contact Enrichment API: \"Fast\" Lookup & #1 Checklist""#)
        );
        assert!(md.contains(r#"slug: "contact-enrichment-api""#));
        assert!(md.contains(
            r#"description: "Compare fields: emails, phones & webhooks for \"modern\" B2B GTM teams.""#
        ));
        assert!(md.contains(r#"date: "2026-12-28T07:58:12Z""#));
        assert!(md.contains(r#"image: "./images/contact-enrichment-api.webp""#));
        assert!(md.contains(r#"image_alt: "Contact Enrichment API: cover \"diagram\"""#));
        assert!(md.contains(r#"  - "contact enrichment""#));
        assert!(md.contains(r#"  - "api:v2""#));
        assert!(md.contains("## What a Contact Enrichment API Returns\n\nBody paragraph."));

        let html = std::fs::read_to_string(&html_path).unwrap();
        assert_eq!(html, article.content_html);
    }

    #[tokio::test]
    async fn local_markdown_publisher_blocks_slug_path_traversal() {
        let tmp = tempfile::tempdir().unwrap();
        let out_dir = tmp.path().join("content/blog");
        let integration = markdown_integration(&out_dir, false);
        let publisher = LocalMarkdownPublisher::new();

        for unsafe_slug in [
            "",
            ".",
            "..",
            "../escaped",
            "nested/slug",
            "nested\\slug",
            "/etc/passwd",
            ".hidden-dot",
            "con",
            "PRN",
            "aux.backup",
            "NUL",
            "com1",
            "COM9.v2",
            "lpt1",
            "LPT9",
            "COM\u{00b9}",
            "com\u{00b2}",
            "COM\u{00b3}.draft",
            "LPT\u{00b9}",
            "lpt\u{00b2}",
            "lpt\u{00b3}",
        ] {
            let article = sample_article(unsafe_slug, None);
            let res = publisher
                .publish(&article, &integration, PublishMode::Create)
                .await;
            assert!(
                matches!(res, Err(EngineError::Validation(_))),
                "expected Validation error for unsafe slug {unsafe_slug:?}, got {res:?}"
            );
        }

        // Non-reserved prefixes like `contact-enrichment` or `console-guide` remain valid
        assert!(validate_safe_slug("contact-enrichment").is_ok());
        assert!(validate_safe_slug("console-guide").is_ok());
        assert!(validate_safe_slug("com10-guide").is_ok());

        assert!(!tmp.path().join("content/escaped.md").exists());
    }
}
