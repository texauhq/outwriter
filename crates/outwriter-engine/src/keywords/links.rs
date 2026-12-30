use std::collections::HashSet;
use std::sync::Arc;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use crate::sqlx::sqlite::SqliteRow;
use crate::sqlx::{self, Row, SqlitePool};
use url::Url;

use crate::EngineError;
use crate::db::products::ProductRepo;
use crate::keywords::serp::{content_tokens, normalize_phrase};
use crate::knowledge::crawler::{normalize_url_string, parse_sitemap_urls};
use crate::models::{LinkTarget, new_uuid_v7, now_utc_iso};
use crate::providers::cli::{CliRequest, CliRunner, StageRole};

const MAX_CHILD_SITEMAPS: usize = 16;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SitemapSyncSummary {
    pub sitemaps_fetched: usize,
    pub urls_discovered: usize,
    pub targets_inserted: usize,
    pub targets_updated: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ManualLinkTargetInput {
    pub id: Option<String>,
    pub product_id: String,
    pub url: String,
    pub title: Option<String>,
    pub anchor_texts: Vec<String>,
    pub is_prioritized: bool,
}

#[derive(Debug, Deserialize)]
struct EnrichedAnchorEntry {
    url: String,
    #[serde(alias = "anchor_texts")]
    anchors: Vec<String>,
}

pub(crate) fn row_to_link_target(row: &SqliteRow) -> Result<LinkTarget, EngineError> {
    Ok(LinkTarget {
        id: row.try_get("id")?,
        product_id: row.try_get("product_id")?,
        url: row.try_get("url")?,
        title: row.try_get("title")?,
        anchor_texts_json: row.try_get("anchor_texts_json")?,
        is_prioritized: row.try_get::<i64, _>("is_prioritized")? != 0,
        is_manual: row.try_get::<i64, _>("is_manual")? != 0,
        source_domain: row.try_get("source_domain")?,
        last_seen_at: row.try_get("last_seen_at")?,
        created_at: row.try_get("created_at")?,
        updated_at: row.try_get("updated_at")?,
    })
}

fn format_slug_word(word: &str) -> String {
    let lower = word.to_ascii_lowercase();
    match lower.as_str() {
        "api" => "API".to_string(),
        "apis" => "APIs".to_string(),
        "seo" => "SEO".to_string(),
        "pseo" => "pSEO".to_string(),
        "gsc" => "GSC".to_string(),
        "b2b" => "B2B".to_string(),
        "b2c" => "B2C".to_string(),
        "gtm" => "GTM".to_string(),
        "crm" => "CRM".to_string(),
        "sdk" => "SDK".to_string(),
        "ai" => "AI".to_string(),
        "llm" => "LLM".to_string(),
        "llms" => "LLMs".to_string(),
        "url" => "URL".to_string(),
        "urls" => "URLs".to_string(),
        "html" => "HTML".to_string(),
        "json" => "JSON".to_string(),
        "sql" => "SQL".to_string(),
        "csv" => "CSV".to_string(),
        "sso" => "SSO".to_string(),
        "sla" => "SLA".to_string(),
        "mcp" => "MCP".to_string(),
        "cli" => "CLI".to_string(),
        "rest" => "REST".to_string(),
        "gfm" => "GFM".to_string(),
        "svg" => "SVG".to_string(),
        "ssrf" => "SSRF".to_string(),
        "oauth" => "OAuth".to_string(),
        "saas" => "SaaS".to_string(),
        "vs" => "vs".to_string(),
        _ => {
            let mut chars = lower.chars();
            match chars.next() {
                None => String::new(),
                Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
            }
        }
    }
}

fn format_anchor_word(word: &str) -> String {
    let lower = word.to_ascii_lowercase();
    match lower.as_str() {
        "api" => "API".to_string(),
        "apis" => "APIs".to_string(),
        "seo" => "SEO".to_string(),
        "gsc" => "GSC".to_string(),
        "b2b" => "B2B".to_string(),
        "gtm" => "GTM".to_string(),
        "crm" => "CRM".to_string(),
        "sdk" => "SDK".to_string(),
        "ai" => "AI".to_string(),
        "llm" => "LLM".to_string(),
        "oauth" => "OAuth".to_string(),
        "saas" => "SaaS".to_string(),
        _ => lower,
    }
}

fn extract_source_domain(url: &Url) -> String {
    url.host_str()
        .unwrap_or("")
        .trim_start_matches("www.")
        .to_ascii_lowercase()
}

pub fn derive_title_and_anchors_from_url(raw_url: &str) -> (String, Vec<String>) {
    let Ok(parsed) = Url::parse(raw_url.trim()) else {
        return (raw_url.trim().to_string(), Vec::new());
    };

    let domain = extract_source_domain(&parsed);
    let segments: Vec<&str> = parsed
        .path_segments()
        .into_iter()
        .flatten()
        .filter(|s| !s.is_empty())
        .collect();

    if segments.is_empty() {
        let title = if domain.is_empty() {
            "Homepage".to_string()
        } else {
            format!("{domain} Homepage")
        };
        let anchors = if domain.is_empty() {
            vec!["homepage".to_string()]
        } else {
            vec![domain]
        };
        return (title, anchors);
    }

    let last_raw = segments[segments.len() - 1];
    let stripped_ext = last_raw
        .strip_suffix(".html")
        .or_else(|| last_raw.strip_suffix(".htm"))
        .or_else(|| last_raw.strip_suffix(".mdx"))
        .or_else(|| last_raw.strip_suffix(".md"))
        .or_else(|| last_raw.strip_suffix(".php"))
        .unwrap_or(last_raw);

    let tokens: Vec<&str> = stripped_ext
        .split(['-', '_', '+'])
        .filter(|t| !t.is_empty())
        .collect();

    if tokens.is_empty() {
        return (domain.clone(), vec![domain]);
    }

    let title = tokens
        .iter()
        .map(|w| format_slug_word(w))
        .collect::<Vec<_>>()
        .join(" ");

    let primary_anchor = tokens
        .iter()
        .map(|w| format_anchor_word(w))
        .collect::<Vec<_>>()
        .join(" ");

    let mut anchors = Vec::new();
    let mut seen = HashSet::new();
    if !primary_anchor.is_empty() && seen.insert(primary_anchor.to_lowercase()) {
        anchors.push(primary_anchor.clone());
    }

    if segments.len() >= 2 {
        let parent = segments[0].to_ascii_lowercase();
        let contextual = match parent.as_str() {
            "docs" | "documentation" => Some(format!("{primary_anchor} documentation")),
            "integrations" | "integration" => {
                if primary_anchor.to_lowercase().contains("integration") {
                    None
                } else {
                    Some(format!("{primary_anchor} integration"))
                }
            }
            "blog" | "guides" | "articles" => Some(format!("{primary_anchor} guide")),
            _ => None,
        };
        if let Some(ctx_anchor) = contextual
            && seen.insert(ctx_anchor.to_lowercase())
        {
            anchors.push(ctx_anchor);
        }
    } else if primary_anchor.eq_ignore_ascii_case("pricing") && !domain.is_empty() {
        let brand_stem = domain.split('.').next().unwrap_or(&domain);
        let brand_pricing = format!("{brand_stem} pricing");
        if seen.insert(brand_pricing.to_lowercase()) {
            anchors.push(brand_pricing);
        }
    }

    (title, anchors)
}

fn resolve_sitemap_entry_url(site_or_sitemap_url: &str) -> Result<Url, EngineError> {
    let trimmed = site_or_sitemap_url.trim();
    let parsed = Url::parse(trimmed).map_err(|e| {
        EngineError::Validation(format!("invalid site or sitemap URL `{trimmed}`: {e}"))
    })?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return Err(EngineError::Validation(format!(
            "sitemap URL must use http or https: {trimmed}"
        )));
    }

    let lower_path = parsed.path().to_ascii_lowercase();
    if lower_path.ends_with(".xml") {
        return Ok(parsed);
    }

    let mut base = parsed;
    if !base.path().ends_with('/') {
        let new_path = format!("{}/", base.path());
        base.set_path(&new_path);
    }
    base.join("sitemap.xml")
        .map_err(|e| EngineError::Validation(format!("failed constructing sitemap.xml URL: {e}")))
}

fn is_xml_sitemap_url(raw_url: &str) -> bool {
    Url::parse(raw_url)
        .ok()
        .is_some_and(|u| {
            let p = u.path().to_ascii_lowercase();
            p.ends_with(".xml") || p.ends_with(".xml.gz")
        })
}

fn clean_anchor_list(anchors: &[String]) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for a in anchors {
        let clean = a.trim();
        if !clean.is_empty() && seen.insert(clean.to_lowercase()) {
            out.push(clean.to_string());
        }
    }
    out
}

fn parse_enriched_anchors_json(raw: &str) -> Option<Vec<EnrichedAnchorEntry>> {
    let trimmed = raw.trim();
    if let Ok(list) = serde_json::from_str::<Vec<EnrichedAnchorEntry>>(trimmed) {
        return Some(list);
    }
    if let (Some(start), Some(end)) = (trimmed.find('['), trimmed.rfind(']'))
        && start < end
        && let Ok(list) = serde_json::from_str::<Vec<EnrichedAnchorEntry>>(&trimmed[start..=end])
    {
        return Some(list);
    }
    None
}

#[derive(Clone)]
pub struct LinkTargetService {
    pool: SqlitePool,
    cli_runner: Arc<dyn CliRunner>,
    http_client: reqwest::Client,
    loopback_client: reqwest::Client,
}

impl LinkTargetService {
    pub fn new(pool: SqlitePool, cli_runner: Arc<dyn CliRunner>) -> Self {
        let http_client = reqwest::Client::builder()
            .user_agent("OutWriter/0.1")
            .timeout(Duration::from_secs(20))
            .build()
            .expect("reqwest rustls client should build");
        let loopback_client = reqwest::Client::builder()
            .user_agent("OutWriter/0.1")
            .timeout(Duration::from_secs(20))
            .no_proxy()
            .build()
            .expect("reqwest loopback client should build");
        Self {
            pool,
            cli_runner,
            http_client,
            loopback_client,
        }
    }

    pub fn with_http_client(mut self, http_client: reqwest::Client) -> Self {
        self.loopback_client = http_client.clone();
        self.http_client = http_client;
        self
    }

    pub fn pool(&self) -> &SqlitePool {
        &self.pool
    }

    pub fn cli_runner(&self) -> &Arc<dyn CliRunner> {
        &self.cli_runner
    }

    fn client_for_url(&self, url: &Url) -> &reqwest::Client {
        if url.host_str().is_some_and(|h| {
            h.eq_ignore_ascii_case("localhost") || h == "127.0.0.1" || h == "::1" || h == "[::1]"
        }) {
            &self.loopback_client
        } else {
            &self.http_client
        }
    }

    async fn fetch_xml(&self, url: &Url) -> Result<String, EngineError> {
        let resp = self
            .client_for_url(url)
            .get(url.as_str())
            .send()
            .await
            .map_err(|e| EngineError::External(format!("failed fetching sitemap {url}: {e}")))?;

        if !resp.status().is_success() {
            return Err(EngineError::External(format!(
                "HTTP {} when fetching sitemap {url}",
                resp.status()
            )));
        }

        resp.text()
            .await
            .map_err(|e| EngineError::External(format!("failed reading sitemap body {url}: {e}")))
    }

    pub async fn sync_sitemap(&self, product_id: &str) -> Result<SitemapSyncSummary, EngineError> {
        let product = ProductRepo::new(self.pool.clone()).get(product_id).await?;
        self.sync_sitemap_url(product_id, &product.website_url).await
    }

    pub async fn sync_portfolio_sitemaps(
        &self,
        product_id: &str,
    ) -> Result<SitemapSyncSummary, EngineError> {
        let repo = ProductRepo::new(self.pool.clone());
        let _primary = repo.get(product_id).await?;
        let all_products = repo.list().await?;

        let mut total = SitemapSyncSummary {
            sitemaps_fetched: 0,
            urls_discovered: 0,
            targets_inserted: 0,
            targets_updated: 0,
        };

        for prod in all_products {
            if prod.website_url.trim().is_empty() {
                continue;
            }
            let summary = self.sync_sitemap_url(product_id, &prod.website_url).await?;
            total.sitemaps_fetched += summary.sitemaps_fetched;
            total.urls_discovered += summary.urls_discovered;
            total.targets_inserted += summary.targets_inserted;
            total.targets_updated += summary.targets_updated;
        }

        Ok(total)
    }

    pub async fn sync_sitemap_url(
        &self,
        product_id: &str,
        site_or_sitemap_url: &str,
    ) -> Result<SitemapSyncSummary, EngineError> {
        let _product = ProductRepo::new(self.pool.clone()).get(product_id).await?;
        let root_sitemap_url = resolve_sitemap_entry_url(site_or_sitemap_url)?;

        let mut visited_sitemaps = HashSet::new();
        visited_sitemaps.insert(normalize_url_string(&root_sitemap_url));

        let root_xml = self.fetch_xml(&root_sitemap_url).await?;
        let mut sitemaps_fetched = 1_usize;

        let root_locs = parse_sitemap_urls(&root_xml);
        let is_index = root_xml.to_ascii_lowercase().contains("<sitemapindex")
            || (!root_locs.is_empty() && root_locs.iter().all(|u| is_xml_sitemap_url(u)));

        let mut discovered_pages = Vec::new();
        let mut seen_pages = HashSet::new();

        if is_index {
            for child_raw in root_locs.into_iter().take(MAX_CHILD_SITEMAPS) {
                let Ok(child_url) = Url::parse(&child_raw) else {
                    continue;
                };
                let norm_child = normalize_url_string(&child_url);
                if !visited_sitemaps.insert(norm_child) {
                    continue;
                }
                if let Ok(child_xml) = self.fetch_xml(&child_url).await {
                    sitemaps_fetched += 1;
                    for loc in parse_sitemap_urls(&child_xml) {
                        if is_xml_sitemap_url(&loc) {
                            continue;
                        }
                        if let Ok(page_url) = Url::parse(&loc) {
                            let canonical = normalize_url_string(&page_url);
                            if seen_pages.insert(canonical.clone()) {
                                discovered_pages.push(page_url);
                            }
                        }
                    }
                }
            }
        } else {
            for loc in root_locs {
                if is_xml_sitemap_url(&loc) {
                    continue;
                }
                if let Ok(page_url) = Url::parse(&loc) {
                    let canonical = normalize_url_string(&page_url);
                    if seen_pages.insert(canonical.clone()) {
                        discovered_pages.push(page_url);
                    }
                }
            }
        }

        let now = now_utc_iso();
        let mut tx = self.pool.begin().await?;
        let mut targets_inserted = 0_usize;
        let mut targets_updated = 0_usize;

        for page_url in &discovered_pages {
            let canonical_url = normalize_url_string(page_url);
            let source_domain = extract_source_domain(page_url);
            let (derived_title, derived_anchors) = derive_title_and_anchors_from_url(&canonical_url);

            let existing_row = sqlx::query(
                "SELECT * FROM link_targets WHERE product_id = ? AND url = ? ORDER BY updated_at DESC LIMIT 1",
            )
            .bind(product_id)
            .bind(&canonical_url)
            .fetch_optional(&mut *tx)
            .await?;

            if let Some(row) = existing_row {
                let existing = row_to_link_target(&row)?;
                let existing_anchors: Vec<String> =
                    serde_json::from_str(&existing.anchor_texts_json).unwrap_or_default();

                let preserved_anchors_json = if existing_anchors.is_empty() {
                    serde_json::to_string(&derived_anchors)?
                } else {
                    existing.anchor_texts_json
                };

                let preserved_title = if existing.title.trim().is_empty() {
                    derived_title
                } else {
                    existing.title
                };

                sqlx::query(
                    "UPDATE link_targets
                     SET title = ?,
                         anchor_texts_json = ?,
                         source_domain = ?,
                         last_seen_at = ?,
                         updated_at = ?
                     WHERE id = ?",
                )
                .bind(&preserved_title)
                .bind(&preserved_anchors_json)
                .bind(&source_domain)
                .bind(&now)
                .bind(&now)
                .bind(&existing.id)
                .execute(&mut *tx)
                .await?;

                targets_updated += 1;
            } else {
                let anchors_json = serde_json::to_string(&derived_anchors)?;
                sqlx::query(
                    "INSERT INTO link_targets (
                        id, product_id, url, title, anchor_texts_json,
                        is_prioritized, is_manual, source_domain, last_seen_at, created_at, updated_at
                    ) VALUES (?, ?, ?, ?, ?, 0, 0, ?, ?, ?, ?)",
                )
                .bind(new_uuid_v7())
                .bind(product_id)
                .bind(&canonical_url)
                .bind(&derived_title)
                .bind(&anchors_json)
                .bind(&source_domain)
                .bind(&now)
                .bind(&now)
                .bind(&now)
                .execute(&mut *tx)
                .await?;

                targets_inserted += 1;
            }
        }

        tx.commit().await?;

        Ok(SitemapSyncSummary {
            sitemaps_fetched,
            urls_discovered: discovered_pages.len(),
            targets_inserted,
            targets_updated,
        })
    }

    pub async fn enrich_anchors_with_cli(
        &self,
        product_id: &str,
        limit: usize,
    ) -> Result<usize, EngineError> {
        if limit == 0 {
            return Ok(0);
        }
        let targets = self.list_targets(product_id).await?;
        let candidates: Vec<&LinkTarget> = targets
            .iter()
            .filter(|t| !t.is_manual)
            .take(limit)
            .collect();

        if candidates.is_empty() {
            return Ok(0);
        }

        let listing = candidates
            .iter()
            .map(|t| format!("- url: {}\n  title: {}", t.url, t.title))
            .collect::<Vec<_>>()
            .join("\n");

        let prompt = format!(
            "Generate 2 to 3 concise, natural internal-link anchor phrases for each URL below.\n\
             Return ONLY a JSON array of objects `{{\"url\": \"...\", \"anchors\": [\"...\", \"...\"]}}`.\n\n\
             Targets:\n{listing}"
        );

        let resp = self
            .cli_runner
            .run(CliRequest {
                role: StageRole::KeywordChat,
                prompt,
                allow_web_search: false,
                timeout: Duration::from_secs(90),
            })
            .await?;

        let Some(entries) = parse_enriched_anchors_json(&resp.text) else {
            return Ok(0);
        };

        let now = now_utc_iso();
        let mut updated_count = 0_usize;
        for entry in entries {
            let cleaned = clean_anchor_list(&entry.anchors);
            if cleaned.is_empty() {
                continue;
            }
            let Ok(parsed_url) = Url::parse(entry.url.trim()) else {
                continue;
            };
            let canonical = normalize_url_string(&parsed_url);
            let anchors_json = serde_json::to_string(&cleaned)?;
            let res = sqlx::query(
                "UPDATE link_targets
                 SET anchor_texts_json = ?, updated_at = ?
                 WHERE product_id = ? AND url = ? AND is_manual = 0",
            )
            .bind(&anchors_json)
            .bind(&now)
            .bind(product_id)
            .bind(&canonical)
            .execute(&self.pool)
            .await?;
            if res.rows_affected() > 0 {
                updated_count += 1;
            }
        }

        Ok(updated_count)
    }

    pub async fn list_targets(&self, product_id: &str) -> Result<Vec<LinkTarget>, EngineError> {
        let rows = sqlx::query(
            "SELECT * FROM link_targets
             WHERE product_id = ?
             ORDER BY is_prioritized DESC, updated_at DESC, url ASC",
        )
        .bind(product_id)
        .fetch_all(&self.pool)
        .await?;

        rows.iter().map(row_to_link_target).collect()
    }

    pub async fn set_prioritized(
        &self,
        target_id: &str,
        is_prioritized: bool,
    ) -> Result<LinkTarget, EngineError> {
        let now = now_utc_iso();
        let res = sqlx::query(
            "UPDATE link_targets SET is_prioritized = ?, updated_at = ? WHERE id = ?",
        )
        .bind(i64::from(is_prioritized))
        .bind(&now)
        .bind(target_id)
        .execute(&self.pool)
        .await?;

        if res.rows_affected() == 0 {
            return Err(EngineError::NotFound(format!(
                "link target not found: {target_id}"
            )));
        }

        let row = sqlx::query("SELECT * FROM link_targets WHERE id = ?")
            .bind(target_id)
            .fetch_one(&self.pool)
            .await?;
        row_to_link_target(&row)
    }

    pub async fn upsert_manual(
        &self,
        input: ManualLinkTargetInput,
    ) -> Result<LinkTarget, EngineError> {
        let _product = ProductRepo::new(self.pool.clone())
            .get(&input.product_id)
            .await?;

        let parsed = Url::parse(input.url.trim()).map_err(|e| {
            EngineError::Validation(format!("invalid manual link target URL `{}`: {e}", input.url))
        })?;
        if !matches!(parsed.scheme(), "http" | "https") {
            return Err(EngineError::Validation(format!(
                "manual link target URL must use http or https: {}",
                input.url
            )));
        }

        let canonical_url = normalize_url_string(&parsed);
        let source_domain = extract_source_domain(&parsed);
        let (derived_title, derived_anchors) = derive_title_and_anchors_from_url(&canonical_url);

        let title = input
            .title
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string)
            .unwrap_or(derived_title);

        let cleaned_anchors = clean_anchor_list(&input.anchor_texts);
        let anchors = if cleaned_anchors.is_empty() {
            derived_anchors
        } else {
            cleaned_anchors
        };
        let anchors_json = serde_json::to_string(&anchors)?;
        let now = now_utc_iso();

        let existing_row = if let Some(ref id) = input.id {
            sqlx::query("SELECT * FROM link_targets WHERE id = ? AND product_id = ?")
                .bind(id)
                .bind(&input.product_id)
                .fetch_optional(&self.pool)
                .await?
        } else {
            sqlx::query(
                "SELECT * FROM link_targets WHERE product_id = ? AND url = ? ORDER BY updated_at DESC LIMIT 1",
            )
            .bind(&input.product_id)
            .bind(&canonical_url)
            .fetch_optional(&self.pool)
            .await?
        };

        let target_id = if let Some(row) = existing_row {
            let existing = row_to_link_target(&row)?;
            sqlx::query(
                "UPDATE link_targets
                 SET url = ?,
                     title = ?,
                     anchor_texts_json = ?,
                     is_prioritized = ?,
                     is_manual = 1,
                     source_domain = ?,
                     updated_at = ?
                 WHERE id = ?",
            )
            .bind(&canonical_url)
            .bind(&title)
            .bind(&anchors_json)
            .bind(i64::from(input.is_prioritized))
            .bind(&source_domain)
            .bind(&now)
            .bind(&existing.id)
            .execute(&self.pool)
            .await?;
            existing.id
        } else {
            let id = input.id.unwrap_or_else(new_uuid_v7);
            sqlx::query(
                "INSERT INTO link_targets (
                    id, product_id, url, title, anchor_texts_json,
                    is_prioritized, is_manual, source_domain, last_seen_at, created_at, updated_at
                ) VALUES (?, ?, ?, ?, ?, ?, 1, ?, NULL, ?, ?)",
            )
            .bind(&id)
            .bind(&input.product_id)
            .bind(&canonical_url)
            .bind(&title)
            .bind(&anchors_json)
            .bind(i64::from(input.is_prioritized))
            .bind(&source_domain)
            .bind(&now)
            .bind(&now)
            .execute(&self.pool)
            .await?;
            id
        };

        let row = sqlx::query("SELECT * FROM link_targets WHERE id = ?")
            .bind(&target_id)
            .fetch_one(&self.pool)
            .await?;
        row_to_link_target(&row)
    }

    pub async fn select_for_outline(
        &self,
        product_id: &str,
        topic: &str,
        count: usize,
        only_prioritized: bool,
    ) -> Result<Vec<LinkTarget>, EngineError> {
        if count == 0 {
            return Ok(Vec::new());
        }

        let product = ProductRepo::new(self.pool.clone()).get(product_id).await?;
        let primary_domain = Url::parse(&product.website_url)
            .ok()
            .map(|u| extract_source_domain(&u))
            .unwrap_or_default();

        let rows = if only_prioritized {
            sqlx::query(
                "SELECT * FROM link_targets WHERE product_id = ? AND is_prioritized = 1",
            )
            .bind(product_id)
            .fetch_all(&self.pool)
            .await?
        } else {
            sqlx::query("SELECT * FROM link_targets WHERE product_id = ?")
                .bind(product_id)
                .fetch_all(&self.pool)
                .await?
        };

        let mut targets: Vec<LinkTarget> = rows
            .iter()
            .map(row_to_link_target)
            .collect::<Result<Vec<_>, _>>()?;

        let topic_tokens = content_tokens(topic);
        let norm_topic = normalize_phrase(topic);

        let score_target = |target: &LinkTarget| -> i64 {
            let anchors: Vec<String> =
                serde_json::from_str(&target.anchor_texts_json).unwrap_or_default();
            let combined = format!("{} {} {}", target.title, anchors.join(" "), target.url);
            let target_token_set: HashSet<String> = content_tokens(&combined).into_iter().collect();
            let norm_combined = normalize_phrase(&combined);

            let mut score = 0_i64;
            for tok in &topic_tokens {
                if target_token_set.contains(tok) {
                    score += 10;
                }
            }
            if !norm_topic.is_empty() && norm_combined.contains(&norm_topic) {
                score += 25;
            }
            if !primary_domain.is_empty() && target.source_domain == primary_domain {
                score += 2;
            }
            score
        };

        targets.sort_by(|a, b| {
            b.is_prioritized
                .cmp(&a.is_prioritized)
                .then_with(|| score_target(b).cmp(&score_target(a)))
                .then_with(|| a.url.cmp(&b.url))
        });

        targets.truncate(count);
        Ok(targets)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::sync::mpsc;
    use wiremock::matchers::{method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    use crate::db::init_pool;
    use crate::db::products::ProductRepo;
    use crate::models::Product;
    use crate::providers::cli::{CliKind, CliRequest, CliResponse, CliStreamEvent};

    struct NoopCliRunner;

    #[async_trait::async_trait]
    impl CliRunner for NoopCliRunner {
        async fn run(&self, _req: CliRequest) -> Result<CliResponse, EngineError> {
            Ok(CliResponse {
                provider: CliKind::Claude,
                text: "[]".to_string(),
                duration_ms: 1,
            })
        }

        async fn stream(
            &self,
            req: CliRequest,
            tx: mpsc::Sender<CliStreamEvent>,
        ) -> Result<CliResponse, EngineError> {
            let resp = self.run(req).await?;
            let _ = tx.send(CliStreamEvent::Done(resp.clone())).await;
            Ok(resp)
        }
    }

    #[tokio::test]
    async fn sync_sitemap_handles_sitemapindex_preserves_prioritized_and_custom_anchors_and_supports_portfolio_domains()
    {
        let primary_server = MockServer::start().await;
        let portfolio_server = MockServer::start().await;

        let index_xml = format!(
            r#"<?xml version="1.0" encoding="UTF-8"?>
            <sitemapindex xmlns="http://www.sitemaps.org/schemas/sitemap/0.9">
              <sitemap><loc>{base}/sitemap-pages.xml</loc></sitemap>
              <sitemap><loc>{base}/sitemap-blog.xml</loc></sitemap>
            </sitemapindex>"#,
            base = primary_server.uri()
        );
        let pages_xml = format!(
            r#"<?xml version="1.0" encoding="UTF-8"?>
            <urlset xmlns="http://www.sitemaps.org/schemas/sitemap/0.9">
              <url><loc>{base}/pricing</loc></url>
              <url><loc>{base}/docs/contact-enrichment-api</loc></url>
            </urlset>"#,
            base = primary_server.uri()
        );
        let blog_xml = format!(
            r#"<?xml version="1.0" encoding="UTF-8"?>
            <urlset xmlns="http://www.sitemaps.org/schemas/sitemap/0.9">
              <url><loc>{base}/blog/waterfall-email-verification</loc></url>
            </urlset>"#,
            base = primary_server.uri()
        );
        let portfolio_xml = format!(
            r#"<?xml version="1.0" encoding="UTF-8"?>
            <urlset xmlns="http://www.sitemaps.org/schemas/sitemap/0.9">
              <url><loc>{base}/integrations/linkedin-automation-workflow</loc></url>
            </urlset>"#,
            base = portfolio_server.uri()
        );

        Mock::given(method("GET"))
            .and(path("/sitemap.xml"))
            .respond_with(ResponseTemplate::new(200).set_body_string(index_xml))
            .mount(&primary_server)
            .await;
        Mock::given(method("GET"))
            .and(path("/sitemap-pages.xml"))
            .respond_with(ResponseTemplate::new(200).set_body_string(pages_xml))
            .mount(&primary_server)
            .await;
        Mock::given(method("GET"))
            .and(path("/sitemap-blog.xml"))
            .respond_with(ResponseTemplate::new(200).set_body_string(blog_xml))
            .mount(&primary_server)
            .await;
        Mock::given(method("GET"))
            .and(path("/sitemap.xml"))
            .respond_with(ResponseTemplate::new(200).set_body_string(portfolio_xml))
            .mount(&portfolio_server)
            .await;

        let dir = tempfile::tempdir().unwrap();
        let pool = init_pool(&dir.path().join("links.db")).await.unwrap();
        let repo = ProductRepo::new(pool.clone());
        let prod = Product::new_default("AcmeAPI", &primary_server.uri());
        repo.create(&prod).await.unwrap();

        let service = LinkTargetService::new(pool.clone(), Arc::new(NoopCliRunner));

        let first_sync = service.sync_sitemap(&prod.id).await.unwrap();
        assert_eq!(first_sync.sitemaps_fetched, 3);
        assert_eq!(first_sync.urls_discovered, 3);
        assert_eq!(first_sync.targets_inserted, 3);

        let targets = service.list_targets(&prod.id).await.unwrap();
        assert_eq!(targets.len(), 3);

        let api_doc = targets
            .iter()
            .find(|t| t.url.ends_with("/docs/contact-enrichment-api"))
            .unwrap();
        assert!(!api_doc.is_manual);
        assert_eq!(api_doc.title, "Contact Enrichment API");
        let anchors: Vec<String> = serde_json::from_str(&api_doc.anchor_texts_json).unwrap();
        assert!(!anchors.is_empty());

        let starred = service.set_prioritized(&api_doc.id, true).await.unwrap();
        assert!(starred.is_prioritized);

        let pricing = targets
            .iter()
            .find(|t| t.url.ends_with("/pricing"))
            .unwrap();
        sqlx::query("UPDATE link_targets SET anchor_texts_json = ? WHERE id = ?")
            .bind(r#"["credit-based API pricing"]"#)
            .bind(&pricing.id)
            .execute(&pool)
            .await
            .unwrap();

        service
            .upsert_manual(ManualLinkTargetInput {
                id: None,
                product_id: prod.id.clone(),
                url: "https://northstar.example/playbooks/outbound-enrichment".to_string(),
                title: Some("Northstar Outbound Enrichment Playbook".to_string()),
                anchor_texts: vec!["outbound enrichment playbook".to_string()],
                is_prioritized: true,
            })
            .await
            .unwrap();

        service
            .sync_sitemap_url(&prod.id, &portfolio_server.uri())
            .await
            .unwrap();

        let resync = service.sync_sitemap(&prod.id).await.unwrap();
        assert_eq!(resync.targets_inserted, 0);
        assert_eq!(resync.targets_updated, 3);

        let after = service.list_targets(&prod.id).await.unwrap();
        assert_eq!(after.len(), 5);

        let api_doc_after = after
            .iter()
            .find(|t| t.url.ends_with("/docs/contact-enrichment-api"))
            .unwrap();
        assert!(
            api_doc_after.is_prioritized,
            "re-sync must preserve is_prioritized"
        );

        let pricing_after = after.iter().find(|t| t.url.ends_with("/pricing")).unwrap();
        assert_eq!(
            pricing_after.anchor_texts_json,
            r#"["credit-based API pricing"]"#,
            "re-sync must preserve existing custom anchor_texts_json"
        );

        let manual_after = after
            .iter()
            .find(|t| t.url == "https://northstar.example/playbooks/outbound-enrichment")
            .unwrap();
        assert!(manual_after.is_manual);
        assert_eq!(manual_after.source_domain, "northstar.example");
    }

    #[tokio::test]
    async fn select_for_outline_ranks_prioritized_first_with_topic_overlap_and_honors_only_prioritized()
    {
        let dir = tempfile::tempdir().unwrap();
        let pool = init_pool(&dir.path().join("outline_links.db"))
            .await
            .unwrap();
        let repo = ProductRepo::new(pool.clone());
        let prod = Product::new_default("AcmeAPI", "https://acmeapi.example");
        repo.create(&prod).await.unwrap();

        let service = LinkTargetService::new(pool, Arc::new(NoopCliRunner));

        service
            .upsert_manual(ManualLinkTargetInput {
                id: None,
                product_id: prod.id.clone(),
                url: "https://acmeapi.example/pricing".into(),
                title: Some("AcmeAPI Pricing Plans".into()),
                anchor_texts: vec!["AcmeAPI pricing".into()],
                is_prioritized: true,
            })
            .await
            .unwrap();

        service
            .upsert_manual(ManualLinkTargetInput {
                id: None,
                product_id: prod.id.clone(),
                url: "https://acmeapi.example/blog/waterfall-email-verification".into(),
                title: Some("Waterfall Email Verification Benchmark".into()),
                anchor_texts: vec!["waterfall email verification".into()],
                is_prioritized: false,
            })
            .await
            .unwrap();

        service
            .upsert_manual(ManualLinkTargetInput {
                id: None,
                product_id: prod.id.clone(),
                url: "https://acmeapi.example/company/careers".into(),
                title: Some("Careers at AcmeAPI".into()),
                anchor_texts: vec!["open engineering roles".into()],
                is_prioritized: false,
            })
            .await
            .unwrap();

        let selected = service
            .select_for_outline(&prod.id, "waterfall email verification api", 2, false)
            .await
            .unwrap();
        assert_eq!(selected.len(), 2);
        assert_eq!(
            selected[0].url, "https://acmeapi.example/pricing",
            "prioritized target must rank first"
        );
        assert_eq!(
            selected[1].url, "https://acmeapi.example/blog/waterfall-email-verification",
            "topic-matching target must beat unrelated careers page"
        );

        let strict_prioritized = service
            .select_for_outline(&prod.id, "waterfall email verification api", 3, true)
            .await
            .unwrap();
        assert_eq!(strict_prioritized.len(), 1);
        assert_eq!(strict_prioritized[0].url, "https://acmeapi.example/pricing");
    }

    #[tokio::test]
    async fn enrich_anchors_with_cli_updates_non_manual_targets_and_skips_manual_targets() {
        struct EnrichCliRunner;

        #[async_trait::async_trait]
        impl CliRunner for EnrichCliRunner {
            async fn run(&self, _req: CliRequest) -> Result<CliResponse, EngineError> {
                Ok(CliResponse {
                    provider: CliKind::Claude,
                    text: r#"[
                        {"url": "https://acmeapi.example/docs/rate-limits", "anchors": ["API rate limits", "AcmeAPI throughput limits"]},
                        {"url": "https://acmeapi.example/manual-page", "anchors": ["should not overwrite manual"]}
                    ]"#
                    .to_string(),
                    duration_ms: 5,
                })
            }

            async fn stream(
                &self,
                req: CliRequest,
                tx: mpsc::Sender<CliStreamEvent>,
            ) -> Result<CliResponse, EngineError> {
                let resp = self.run(req).await?;
                let _ = tx.send(CliStreamEvent::Done(resp.clone())).await;
                Ok(resp)
            }
        }

        let dir = tempfile::tempdir().unwrap();
        let pool = init_pool(&dir.path().join("enrich_links.db"))
            .await
            .unwrap();
        let repo = ProductRepo::new(pool.clone());
        let prod = Product::new_default("AcmeAPI", "https://acmeapi.example");
        repo.create(&prod).await.unwrap();

        let now = now_utc_iso();
        sqlx::query(
            "INSERT INTO link_targets (
                id, product_id, url, title, anchor_texts_json, is_prioritized, is_manual,
                source_domain, last_seen_at, created_at, updated_at
            ) VALUES (?, ?, 'https://acmeapi.example/docs/rate-limits', 'Rate Limits', '[\"rate limits\"]', 0, 0, 'acmeapi.example', ?, ?, ?)",
        )
        .bind(new_uuid_v7())
        .bind(&prod.id)
        .bind(&now)
        .bind(&now)
        .bind(&now)
        .execute(&pool)
        .await
        .unwrap();

        let service = LinkTargetService::new(pool, Arc::new(EnrichCliRunner));
        service
            .upsert_manual(ManualLinkTargetInput {
                id: None,
                product_id: prod.id.clone(),
                url: "https://acmeapi.example/manual-page".into(),
                title: Some("Manual Page".into()),
                anchor_texts: vec!["protected manual anchor".into()],
                is_prioritized: false,
            })
            .await
            .unwrap();

        let updated = service.enrich_anchors_with_cli(&prod.id, 10).await.unwrap();
        assert_eq!(updated, 1);

        let targets = service.list_targets(&prod.id).await.unwrap();
        let auto_target = targets
            .iter()
            .find(|t| t.url == "https://acmeapi.example/docs/rate-limits")
            .unwrap();
        assert_eq!(
            auto_target.anchor_texts_json,
            r#"["API rate limits","AcmeAPI throughput limits"]"#
        );

        let manual_target = targets
            .iter()
            .find(|t| t.url == "https://acmeapi.example/manual-page")
            .unwrap();
        assert_eq!(
            manual_target.anchor_texts_json,
            r#"["protected manual anchor"]"#
        );
    }
}
