use std::collections::HashSet;
use std::path::Path;
use std::str::FromStr;
use std::sync::Arc;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use crate::sqlx::sqlite::SqliteRow;
use crate::sqlx::{self, Row, SqlitePool};
use url::Url;

use crate::EngineError;
use crate::db::products::ProductRepo;
use crate::knowledge::crawler::{
    ExtractedPage, extract_article_markdown, extract_same_host_links, normalize_markdown,
    normalize_url_string, parse_sitemap_urls, sha256_hex,
};
use crate::models::{
    FactCategory, KnowledgeFact, KnowledgeSource, KnowledgeSourceStatus, KnowledgeSourceType,
    new_uuid_v7, now_utc_iso,
};
use crate::providers::cli::{CliRequest, CliRunner, StageRole};

pub const MAX_PASTED_TEXT_CHARS: usize = 50_000;
pub const FULL_RETRIEVAL_THRESHOLD: usize = 400;
pub const FTS_RETRIEVAL_CAP: usize = 200;
const MAX_WEBSITE_CRAWL_PAGES: usize = 12;
const FACT_EXTRACTION_TIMEOUT_SECS: u64 = 180;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExtractedFactCandidate {
    pub category: FactCategory,
    pub claim_text: String,
    #[serde(default)]
    pub supersedes_fact_id: Option<String>,
}

#[derive(Debug, Deserialize)]
struct WrappedFactsPayload {
    #[serde(alias = "items", alias = "claims")]
    facts: Vec<ExtractedFactCandidate>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IngestSourceInput {
    pub id: Option<String>,
    pub product_id: String,
    pub source_type: KnowledgeSourceType,
    pub title: Option<String>,
    pub url_or_path: Option<String>,
    pub raw_text: Option<String>,
    pub force: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IngestSummary {
    pub source: KnowledgeSource,
    pub skipped_unchanged: bool,
    pub facts_added: usize,
    pub facts_superseded: usize,
    pub facts_deduplicated: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RereadSummary {
    pub pages_discovered: usize,
    pub pages_ingested: usize,
    pub pages_skipped_unchanged: usize,
    pub facts_added: usize,
    pub facts_superseded: usize,
}

pub fn parse_extracted_facts_json(raw: &str) -> Result<Vec<ExtractedFactCandidate>, EngineError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(EngineError::Validation(
            "fact extraction output was empty".to_string(),
        ));
    }

    if let Some(parsed) = try_parse_candidates_slice(trimmed) {
        return Ok(parsed);
    }

    // Try markdown code fence blocks
    let mut rest = trimmed;
    while let Some(fence_start) = rest.find("```") {
        let after_ticks = &rest[fence_start + 3..];
        let body_start = after_ticks.find('\n').map(|i| i + 1).unwrap_or(0);
        let after_header = &after_ticks[body_start..];
        if let Some(fence_end) = after_header.find("```") {
            let block = after_header[..fence_end].trim();
            if let Some(parsed) = try_parse_candidates_slice(block) {
                return Ok(parsed);
            }
            rest = &after_header[fence_end + 3..];
        } else {
            break;
        }
    }

    // Fallback: extract outermost JSON array `[...]` or object `{...}`
    if let (Some(first_bracket), Some(last_bracket)) = (trimmed.find('['), trimmed.rfind(']'))
        && first_bracket < last_bracket
        && let Some(parsed) = try_parse_candidates_slice(&trimmed[first_bracket..=last_bracket])
    {
        return Ok(parsed);
    }

    if let (Some(first_brace), Some(last_brace)) = (trimmed.find('{'), trimmed.rfind('}'))
        && first_brace < last_brace
        && let Some(parsed) = try_parse_candidates_slice(&trimmed[first_brace..=last_brace])
    {
        return Ok(parsed);
    }

    Err(EngineError::Validation(
        "failed to parse extracted facts JSON from CLI output".to_string(),
    ))
}

fn try_parse_candidates_slice(slice: &str) -> Option<Vec<ExtractedFactCandidate>> {
    if let Ok(list) = serde_json::from_str::<Vec<ExtractedFactCandidate>>(slice) {
        return Some(list);
    }
    if let Ok(wrapped) = serde_json::from_str::<WrappedFactsPayload>(slice) {
        return Some(wrapped.facts);
    }
    None
}

pub fn sanitize_fts5_query(query: &str) -> Option<String> {
    let stopwords = [
        "a", "an", "and", "are", "as", "at", "be", "by", "for", "from", "how", "in", "into", "is",
        "it", "not", "of", "on", "or", "that", "the", "this", "to", "what", "when", "where",
        "which", "who", "why", "with",
    ];

    let raw_tokens: Vec<String> = query
        .split(|c: char| !c.is_alphanumeric())
        .filter(|t| !t.is_empty())
        .map(|t| t.to_lowercase())
        .collect();

    if raw_tokens.is_empty() {
        return None;
    }

    let mut filtered = Vec::new();
    let mut seen = HashSet::new();
    for tok in &raw_tokens {
        if tok.chars().count() >= 2
            && !stopwords.contains(&tok.as_str())
            && seen.insert(tok.clone())
        {
            filtered.push(tok.clone());
            if filtered.len() >= 24 {
                break;
            }
        }
    }

    // Fallback to raw deduplicated alphanumeric tokens if every token was short/stopword.
    if filtered.is_empty() {
        for tok in &raw_tokens {
            if seen.insert(tok.clone()) {
                filtered.push(tok.clone());
                if filtered.len() >= 24 {
                    break;
                }
            }
        }
    }

    if filtered.is_empty() {
        None
    } else {
        Some(
            filtered
                .into_iter()
                .map(|t| format!("\"{t}\""))
                .collect::<Vec<_>>()
                .join(" OR "),
        )
    }
}

fn row_to_knowledge_source(row: &SqliteRow) -> Result<KnowledgeSource, EngineError> {
    let source_type: String = row.try_get("source_type")?;
    let status: String = row.try_get("status")?;
    Ok(KnowledgeSource {
        id: row.try_get("id")?,
        product_id: row.try_get("product_id")?,
        source_type: KnowledgeSourceType::from_str(&source_type)?,
        title: row.try_get("title")?,
        url_or_path: row.try_get("url_or_path")?,
        raw_text: row.try_get("raw_text")?,
        content_hash: row.try_get("content_hash")?,
        status: KnowledgeSourceStatus::from_str(&status)?,
        error_message: row.try_get("error_message")?,
        last_read_at: row.try_get("last_read_at")?,
        created_at: row.try_get("created_at")?,
        updated_at: row.try_get("updated_at")?,
    })
}

fn row_to_knowledge_fact(row: &SqliteRow) -> Result<KnowledgeFact, EngineError> {
    let category: String = row.try_get("category")?;
    Ok(KnowledgeFact {
        id: row.try_get("id")?,
        product_id: row.try_get("product_id")?,
        source_id: row.try_get("source_id")?,
        category: FactCategory::from_str(&category)?,
        claim_text: row.try_get("claim_text")?,
        enabled: row.try_get::<i64, _>("enabled")? != 0,
        created_at: row.try_get("created_at")?,
        updated_at: row.try_get("updated_at")?,
    })
}

fn normalize_claim_key(claim: &str) -> String {
    let collapsed = claim.split_whitespace().collect::<Vec<_>>().join(" ");
    collapsed
        .trim()
        .trim_end_matches('.')
        .trim()
        .to_lowercase()
}

#[derive(Debug, PartialEq, Eq)]
enum ClaimToken {
    Numeric(String),
    Word(String),
}

fn normalize_unit_word(w: &str) -> &str {
    match w {
        "credits" => "credit",
        "requests" => "request",
        "lookups" => "lookup",
        "calls" => "call",
        "months" => "month",
        "years" => "year",
        "weeks" => "week",
        "days" => "day",
        "hours" => "hour",
        "minutes" => "minute",
        "seconds" => "second",
        "seats" => "seat",
        "users" => "user",
        "dollars" => "dollar",
        "cents" => "cent",
        "endpoints" => "endpoint",
        other => other,
    }
}

fn tokenize_claim_for_conflict(claim: &str) -> Vec<ClaimToken> {
    let mut out = Vec::new();
    for raw in claim.split_whitespace() {
        let trimmed = raw
            .trim_matches(|c: char| matches!(c, ',' | '.' | ';' | ':' | '(' | ')' | '"' | '\''));
        if trimmed.is_empty() {
            continue;
        }
        let lower = trimmed.to_lowercase();
        let has_digit = lower.chars().any(|c| c.is_ascii_digit());
        let all_numeric_chars = lower.chars().all(|c| {
            c.is_ascii_digit() || matches!(c, '$' | '€' | '£' | '%' | '.' | ',' | '+' | '-' | '/')
        });
        if has_digit && all_numeric_chars {
            out.push(ClaimToken::Numeric(lower.replace(',', "")));
        } else {
            out.push(ClaimToken::Word(normalize_unit_word(&lower).to_string()));
        }
    }
    out
}

fn is_single_numeric_conflict(
    cat_a: FactCategory,
    claim_a: &str,
    cat_b: FactCategory,
    claim_b: &str,
) -> bool {
    if cat_a != cat_b {
        return false;
    }
    let toks_a = tokenize_claim_for_conflict(claim_a);
    let toks_b = tokenize_claim_for_conflict(claim_b);
    if toks_a.len() != toks_b.len() || toks_a.len() < 4 {
        return false;
    }

    let mut numeric_diffs = 0_usize;
    for (ta, tb) in toks_a.iter().zip(toks_b.iter()) {
        match (ta, tb) {
            (ClaimToken::Word(wa), ClaimToken::Word(wb)) => {
                if wa != wb {
                    return false;
                }
            }
            (ClaimToken::Numeric(na), ClaimToken::Numeric(nb)) => {
                if na != nb {
                    numeric_diffs += 1;
                    if numeric_diffs > 1 {
                        return false;
                    }
                }
            }
            _ => return false,
        }
    }

    numeric_diffs == 1
}

const CATEGORY_ORDER_SQL: &str = "CASE category
    WHEN 'offer_prices' THEN 1
    WHEN 'policies_terms' THEN 2
    WHEN 'credentials_proof' THEN 3
    WHEN 'products_services' THEN 4
    WHEN 'how_we_work' THEN 5
    WHEN 'service_area' THEN 6
    WHEN 'customers_say' THEN 7
    WHEN 'founder' THEN 8
    WHEN 'stories' THEN 9
    ELSE 10
END";

#[derive(Clone)]
pub struct KnowledgeService {
    pool: SqlitePool,
    cli_runner: Arc<dyn CliRunner>,
    http_client: reqwest::Client,
    loopback_client: reqwest::Client,
}

impl KnowledgeService {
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

    fn client_for_url(&self, url: &Url) -> &reqwest::Client {
        if url.host_str().is_some_and(|h| {
            h.eq_ignore_ascii_case("localhost") || h == "127.0.0.1" || h == "::1" || h == "[::1]"
        }) {
            &self.loopback_client
        } else {
            &self.http_client
        }
    }

    pub fn pool(&self) -> &SqlitePool {
        &self.pool
    }

    pub fn cli_runner(&self) -> &Arc<dyn CliRunner> {
        &self.cli_runner
    }

    async fn ensure_product_exists(&self, product_id: &str) -> Result<(), EngineError> {
        let exists: Option<(String,)> = sqlx::query_as("SELECT id FROM products WHERE id = ?")
            .bind(product_id)
            .fetch_optional(&self.pool)
            .await?;
        if exists.is_none() {
            return Err(EngineError::NotFound(format!(
                "product not found: {product_id}"
            )));
        }
        Ok(())
    }

    async fn fetch_remote_page(&self, raw_url: &str) -> Result<(String, ExtractedPage, String), EngineError> {
        let parsed = Url::parse(raw_url.trim())
            .map_err(|e| EngineError::Validation(format!("invalid URL `{raw_url}`: {e}")))?;
        if !matches!(parsed.scheme(), "http" | "https") {
            return Err(EngineError::Validation(format!(
                "URL must use http or https scheme: {raw_url}"
            )));
        }
        let canonical_url = normalize_url_string(&parsed);

        let resp = self
            .client_for_url(&parsed)
            .get(parsed.as_str())
            .send()
            .await
            .map_err(|e| EngineError::External(format!("HTTP fetch failed for {canonical_url}: {e}")))?;

        let status = resp.status();
        if !status.is_success() {
            return Err(EngineError::External(format!(
                "HTTP {status} when fetching {canonical_url}"
            )));
        }

        let content_type = resp
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("")
            .to_ascii_lowercase();

        let body = resp
            .text()
            .await
            .map_err(|e| EngineError::External(format!("failed reading response body from {canonical_url}: {e}")))?;

        let page = if content_type.starts_with("text/plain")
            || content_type.starts_with("text/markdown")
        {
            let markdown = normalize_markdown(&body);
            let content_hash = sha256_hex(&markdown);
            ExtractedPage {
                title: canonical_url.clone(),
                markdown,
                content_hash,
            }
        } else {
            extract_article_markdown(&body, &canonical_url)
        };

        Ok((canonical_url, page, body))
    }

    async fn load_document_page(&self, path_str: &str) -> Result<(String, ExtractedPage), EngineError> {
        let trimmed = path_str.trim();
        if trimmed.is_empty() {
            return Err(EngineError::Validation(
                "document source requires a local file path".to_string(),
            ));
        }
        let path = Path::new(trimmed);
        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();

        if !matches!(ext.as_str(), "md" | "markdown" | "txt" | "html" | "htm") {
            return Err(EngineError::Validation(format!(
                "unsupported document extension `.{ext}` (expected .md, .txt, or .html)"
            )));
        }

        let raw = tokio::fs::read_to_string(path).await?;
        let fallback_title = path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("Document")
            .to_string();

        let mut page = if matches!(ext.as_str(), "html" | "htm") {
            extract_article_markdown(&raw, "https://local.document/")
        } else {
            let markdown = normalize_markdown(&raw);
            let content_hash = sha256_hex(&markdown);
            ExtractedPage {
                title: fallback_title.clone(),
                markdown,
                content_hash,
            }
        };

        if page.title.trim().is_empty() {
            page.title = fallback_title;
        }

        Ok((trimmed.to_string(), page))
    }

    pub async fn ingest_source(
        &self,
        input: IngestSourceInput,
    ) -> Result<IngestSummary, EngineError> {
        self.ensure_product_exists(&input.product_id).await?;

        let (url_or_path, page) = match input.source_type {
            KnowledgeSourceType::Website | KnowledgeSourceType::Link => {
                let raw_url = input.url_or_path.as_deref().unwrap_or("").trim();
                if raw_url.is_empty() {
                    return Err(EngineError::Validation(format!(
                        "{} source requires url_or_path",
                        input.source_type.as_str()
                    )));
                }
                let (canonical_url, extracted, _raw_html) = self.fetch_remote_page(raw_url).await?;
                (canonical_url, extracted)
            }
            KnowledgeSourceType::Document => {
                let raw_path = input.url_or_path.as_deref().unwrap_or("");
                self.load_document_page(raw_path).await?
            }
            KnowledgeSourceType::PastedText => {
                let raw_text = input.raw_text.as_deref().unwrap_or("");
                let char_count = raw_text.chars().count();
                if char_count > MAX_PASTED_TEXT_CHARS {
                    return Err(EngineError::Validation(format!(
                        "pasted_text length ({char_count} chars) exceeds limit of {MAX_PASTED_TEXT_CHARS} characters"
                    )));
                }
                let markdown = normalize_markdown(raw_text);
                if markdown.is_empty() {
                    return Err(EngineError::Validation(
                        "pasted_text cannot be empty".to_string(),
                    ));
                }
                let content_hash = sha256_hex(&markdown);
                (
                    String::new(),
                    ExtractedPage {
                        title: input
                            .title
                            .clone()
                            .filter(|t| !t.trim().is_empty())
                            .unwrap_or_else(|| "Pasted Notes".to_string()),
                        markdown,
                        content_hash,
                    },
                )
            }
        };

        let resolved_title = input
            .title
            .as_deref()
            .map(str::trim)
            .filter(|t| !t.is_empty())
            .map(ToString::to_string)
            .or_else(|| {
                let t = page.title.trim();
                if t.is_empty() {
                    None
                } else {
                    Some(t.to_string())
                }
            })
            .unwrap_or_else(|| {
                if url_or_path.is_empty() {
                    "Knowledge Source".to_string()
                } else {
                    url_or_path.clone()
                }
            });

        self.ingest_prepared_page(
            input.id.as_deref(),
            &input.product_id,
            input.source_type,
            &resolved_title,
            &url_or_path,
            &page,
            input.force,
        )
        .await
    }

    #[allow(clippy::too_many_arguments)]
    async fn ingest_prepared_page(
        &self,
        explicit_id: Option<&str>,
        product_id: &str,
        source_type: KnowledgeSourceType,
        title: &str,
        url_or_path: &str,
        page: &ExtractedPage,
        force: bool,
    ) -> Result<IngestSummary, EngineError> {
        let existing = self
            .find_existing_source(
                explicit_id,
                product_id,
                source_type,
                url_or_path,
                &page.content_hash,
            )
            .await?;

        if let Some(existing_src) = &existing
            && !force
            && existing_src.status == KnowledgeSourceStatus::Ready
            && existing_src.content_hash == page.content_hash
        {
            let now = now_utc_iso();
            sqlx::query(
                "UPDATE knowledge_sources SET last_read_at = ?, updated_at = ? WHERE id = ?",
            )
            .bind(&now)
            .bind(&now)
            .bind(&existing_src.id)
            .execute(&self.pool)
            .await?;

            let refreshed = self.get_source(&existing_src.id).await?;
            return Ok(IngestSummary {
                source: refreshed,
                skipped_unchanged: true,
                facts_added: 0,
                facts_superseded: 0,
                facts_deduplicated: 0,
            });
        }

        let now = now_utc_iso();
        let source_id = existing
            .as_ref()
            .map(|s| s.id.clone())
            .or_else(|| explicit_id.map(ToString::to_string))
            .unwrap_or_else(new_uuid_v7);
        let created_at = existing
            .as_ref()
            .map(|s| s.created_at.clone())
            .unwrap_or_else(|| now.clone());

        sqlx::query(
            "INSERT INTO knowledge_sources (
                id, product_id, source_type, title, url_or_path, raw_text, content_hash,
                status, error_message, last_read_at, created_at, updated_at
            ) VALUES (?, ?, ?, ?, ?, ?, ?, 'processing', NULL, ?, ?, ?)
            ON CONFLICT(id) DO UPDATE SET
                source_type = excluded.source_type,
                title = excluded.title,
                url_or_path = excluded.url_or_path,
                raw_text = excluded.raw_text,
                content_hash = excluded.content_hash,
                status = 'processing',
                error_message = NULL,
                last_read_at = excluded.last_read_at,
                updated_at = excluded.updated_at",
        )
        .bind(&source_id)
        .bind(product_id)
        .bind(source_type.as_str())
        .bind(title)
        .bind(url_or_path)
        .bind(&page.markdown)
        .bind(&page.content_hash)
        .bind(&now)
        .bind(&created_at)
        .bind(&now)
        .execute(&self.pool)
        .await?;

        if page.markdown.trim().is_empty() {
            let ready_now = now_utc_iso();
            sqlx::query(
                "UPDATE knowledge_sources SET status = 'ready', error_message = NULL, last_read_at = ?, updated_at = ? WHERE id = ?",
            )
            .bind(&ready_now)
            .bind(&ready_now)
            .bind(&source_id)
            .execute(&self.pool)
            .await?;

            let source = self.get_source(&source_id).await?;
            return Ok(IngestSummary {
                source,
                skipped_unchanged: false,
                facts_added: 0,
                facts_superseded: 0,
                facts_deduplicated: 0,
            });
        }

        let active_facts = self.list_facts(product_id, None, true).await?;
        let prompt = build_fact_extraction_prompt(title, url_or_path, &page.markdown, &active_facts);

        let cli_result = self
            .cli_runner
            .run(CliRequest {
                role: StageRole::FactExtraction,
                prompt,
                allow_web_search: false,
                timeout: Duration::from_secs(FACT_EXTRACTION_TIMEOUT_SECS),
            })
            .await;

        let cli_resp = match cli_result {
            Ok(resp) => resp,
            Err(err) => {
                self.mark_source_failed(&source_id, &err.to_string()).await?;
                return Err(err);
            }
        };

        let candidates = match parse_extracted_facts_json(&cli_resp.text) {
            Ok(c) => c,
            Err(err) => {
                self.mark_source_failed(&source_id, &err.to_string()).await?;
                return Err(err);
            }
        };

        let (facts_added, facts_superseded, facts_deduplicated) = self
            .reconcile_extracted_facts(product_id, &source_id, candidates)
            .await?;

        let done_now = now_utc_iso();
        sqlx::query(
            "UPDATE knowledge_sources
             SET status = 'ready', error_message = NULL, last_read_at = ?, updated_at = ?
             WHERE id = ?",
        )
        .bind(&done_now)
        .bind(&done_now)
        .bind(&source_id)
        .execute(&self.pool)
        .await?;

        let source = self.get_source(&source_id).await?;
        Ok(IngestSummary {
            source,
            skipped_unchanged: false,
            facts_added,
            facts_superseded,
            facts_deduplicated,
        })
    }

    async fn mark_source_failed(&self, source_id: &str, message: &str) -> Result<(), EngineError> {
        let now = now_utc_iso();
        sqlx::query(
            "UPDATE knowledge_sources SET status = 'failed', error_message = ?, updated_at = ? WHERE id = ?",
        )
        .bind(message)
        .bind(&now)
        .bind(source_id)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    async fn get_source(&self, source_id: &str) -> Result<KnowledgeSource, EngineError> {
        let row = sqlx::query("SELECT * FROM knowledge_sources WHERE id = ?")
            .bind(source_id)
            .fetch_optional(&self.pool)
            .await?
            .ok_or_else(|| EngineError::NotFound(format!("knowledge source not found: {source_id}")))?;
        row_to_knowledge_source(&row)
    }

    async fn find_existing_source(
        &self,
        explicit_id: Option<&str>,
        product_id: &str,
        source_type: KnowledgeSourceType,
        url_or_path: &str,
        content_hash: &str,
    ) -> Result<Option<KnowledgeSource>, EngineError> {
        if let Some(id) = explicit_id {
            let row = sqlx::query(
                "SELECT * FROM knowledge_sources WHERE id = ? AND product_id = ?",
            )
            .bind(id)
            .bind(product_id)
            .fetch_optional(&self.pool)
            .await?;
            return row.as_ref().map(row_to_knowledge_source).transpose();
        }

        if !url_or_path.is_empty() {
            let row = sqlx::query(
                "SELECT * FROM knowledge_sources
                 WHERE product_id = ? AND source_type = ? AND url_or_path = ?
                 ORDER BY updated_at DESC LIMIT 1",
            )
            .bind(product_id)
            .bind(source_type.as_str())
            .bind(url_or_path)
            .fetch_optional(&self.pool)
            .await?;
            return row.as_ref().map(row_to_knowledge_source).transpose();
        }

        let row = sqlx::query(
            "SELECT * FROM knowledge_sources
             WHERE product_id = ? AND source_type = ? AND content_hash = ?
             ORDER BY updated_at DESC LIMIT 1",
        )
        .bind(product_id)
        .bind(source_type.as_str())
        .bind(content_hash)
        .fetch_optional(&self.pool)
        .await?;
        row.as_ref().map(row_to_knowledge_source).transpose()
    }

    async fn reconcile_extracted_facts(
        &self,
        product_id: &str,
        source_id: &str,
        candidates: Vec<ExtractedFactCandidate>,
    ) -> Result<(usize, usize, usize), EngineError> {
        let existing_all = self.list_facts(product_id, None, false).await?;
        let mut existing_keys: HashSet<String> = existing_all
            .iter()
            .map(|f| normalize_claim_key(&f.claim_text))
            .collect();
        let mut pre_existing_enabled: Vec<KnowledgeFact> =
            existing_all.into_iter().filter(|f| f.enabled).collect();
        let mut superseded_ids: HashSet<String> = HashSet::new();

        let mut tx = self.pool.begin().await?;
        let mut facts_added = 0_usize;
        let mut facts_superseded = 0_usize;
        let mut facts_deduplicated = 0_usize;

        for cand in candidates {
            let clean_claim = cand
                .claim_text
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ");
            if clean_claim.is_empty() {
                continue;
            }
            let norm_key = normalize_claim_key(&clean_claim);
            if norm_key.is_empty() {
                continue;
            }

            if existing_keys.contains(&norm_key) {
                facts_deduplicated += 1;
                continue;
            }

            // 1. Honor explicit `supersedes_fact_id` if it points to an active fact on this product.
            if let Some(target_id) = cand
                .supersedes_fact_id
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                && !superseded_ids.contains(target_id)
            {
                let now = now_utc_iso();
                let res = sqlx::query(
                    "UPDATE knowledge_facts
                     SET enabled = 0, updated_at = ?
                     WHERE id = ? AND product_id = ? AND enabled = 1",
                )
                .bind(&now)
                .bind(target_id)
                .bind(product_id)
                .execute(&mut *tx)
                .await?;
                if res.rows_affected() > 0 {
                    superseded_ids.insert(target_id.to_string());
                    facts_superseded += 1;
                }
            }

            // 2. Deterministic single-number conflict replacement against pre-existing enabled facts.
            for old in &pre_existing_enabled {
                if superseded_ids.contains(&old.id) {
                    continue;
                }
                if is_single_numeric_conflict(
                    old.category,
                    &old.claim_text,
                    cand.category,
                    &clean_claim,
                ) {
                    let now = now_utc_iso();
                    let res = sqlx::query(
                        "UPDATE knowledge_facts
                         SET enabled = 0, updated_at = ?
                         WHERE id = ? AND product_id = ? AND enabled = 1",
                    )
                    .bind(&now)
                    .bind(&old.id)
                    .bind(product_id)
                    .execute(&mut *tx)
                    .await?;
                    if res.rows_affected() > 0 {
                        superseded_ids.insert(old.id.clone());
                        facts_superseded += 1;
                    }
                }
            }

            let now = now_utc_iso();
            sqlx::query(
                "INSERT INTO knowledge_facts (
                    id, product_id, source_id, category, claim_text, enabled, created_at, updated_at
                ) VALUES (?, ?, ?, ?, ?, 1, ?, ?)",
            )
            .bind(new_uuid_v7())
            .bind(product_id)
            .bind(source_id)
            .bind(cand.category.as_str())
            .bind(&clean_claim)
            .bind(&now)
            .bind(&now)
            .execute(&mut *tx)
            .await?;

            existing_keys.insert(norm_key);
            facts_added += 1;
        }

        pre_existing_enabled.clear();
        tx.commit().await?;

        Ok((facts_added, facts_superseded, facts_deduplicated))
    }

    pub async fn reread_website(
        &self,
        product_id: &str,
        force: bool,
    ) -> Result<RereadSummary, EngineError> {
        let product = ProductRepo::new(self.pool.clone()).get(product_id).await?;
        let base_url = Url::parse(product.website_url.trim()).map_err(|e| {
            EngineError::Validation(format!(
                "product website_url `{}` is invalid: {e}",
                product.website_url
            ))
        })?;
        if !matches!(base_url.scheme(), "http" | "https") {
            return Err(EngineError::Validation(format!(
                "product website_url `{}` must use http or https",
                product.website_url
            )));
        }

        let base_host = base_url
            .host_str()
            .ok_or_else(|| EngineError::Validation("product website_url missing host".to_string()))?
            .to_ascii_lowercase();
        let homepage_url = normalize_url_string(&base_url);
        let blog_prefixes = product.blog_path_prefixes();

        let sitemap_urls = self.discover_sitemap_pages(&base_url, &base_host).await;

        let mut summary = RereadSummary {
            pages_discovered: 0,
            pages_ingested: 0,
            pages_skipped_unchanged: 0,
            facts_added: 0,
            facts_superseded: 0,
        };

        if !sitemap_urls.is_empty() {
            let mut candidates = vec![homepage_url];
            candidates.extend(sitemap_urls);
            let ordered = prioritize_and_cap_urls(candidates, &blog_prefixes, MAX_WEBSITE_CRAWL_PAGES);
            summary.pages_discovered = ordered.len();

            let mut any_succeeded = false;
            let mut first_err: Option<EngineError> = None;

            for url in ordered {
                match self
                    .ingest_source(IngestSourceInput {
                        id: None,
                        product_id: product_id.to_string(),
                        source_type: KnowledgeSourceType::Website,
                        title: None,
                        url_or_path: Some(url),
                        raw_text: None,
                        force,
                    })
                    .await
                {
                    Ok(ingested) => {
                        any_succeeded = true;
                        if ingested.skipped_unchanged {
                            summary.pages_skipped_unchanged += 1;
                        } else {
                            summary.pages_ingested += 1;
                            summary.facts_added += ingested.facts_added;
                            summary.facts_superseded += ingested.facts_superseded;
                        }
                    }
                    Err(e) => {
                        if first_err.is_none() {
                            first_err = Some(e);
                        }
                    }
                }
            }

            if !any_succeeded
                && let Some(err) = first_err
            {
                return Err(err);
            }
            return Ok(summary);
        }

        // Fallback when sitemap.xml is absent or empty: fetch homepage once, extract same-host links,
        // ingest homepage from the already-fetched HTML, and crawl prioritized discovered pages.
        let (canonical_home, home_page, home_html) = self.fetch_remote_page(&homepage_url).await?;
        let discovered_links = extract_same_host_links(&home_html, &canonical_home);
        let mut all_urls = vec![canonical_home.clone()];
        all_urls.extend(discovered_links);
        let ordered = prioritize_and_cap_urls(all_urls, &blog_prefixes, MAX_WEBSITE_CRAWL_PAGES);
        summary.pages_discovered = ordered.len();

        let home_title = if home_page.title.trim().is_empty() {
            product.name.clone()
        } else {
            home_page.title.clone()
        };
        let home_ingest = self
            .ingest_prepared_page(
                None,
                product_id,
                KnowledgeSourceType::Website,
                &home_title,
                &canonical_home,
                &home_page,
                force,
            )
            .await?;

        if home_ingest.skipped_unchanged {
            summary.pages_skipped_unchanged += 1;
        } else {
            summary.pages_ingested += 1;
            summary.facts_added += home_ingest.facts_added;
            summary.facts_superseded += home_ingest.facts_superseded;
        }

        for url in ordered.into_iter().filter(|u| u != &canonical_home) {
            if let Ok(ingested) = self
                .ingest_source(IngestSourceInput {
                    id: None,
                    product_id: product_id.to_string(),
                    source_type: KnowledgeSourceType::Website,
                    title: None,
                    url_or_path: Some(url),
                    raw_text: None,
                    force,
                })
                .await
            {
                if ingested.skipped_unchanged {
                    summary.pages_skipped_unchanged += 1;
                } else {
                    summary.pages_ingested += 1;
                    summary.facts_added += ingested.facts_added;
                    summary.facts_superseded += ingested.facts_superseded;
                }
            }
        }

        Ok(summary)
    }

    async fn discover_sitemap_pages(&self, base_url: &Url, base_host: &str) -> Vec<String> {
        let Ok(sitemap_url) = base_url.join("/sitemap.xml") else {
            return Vec::new();
        };
        let Some(root_xml) = self.fetch_optional_text(sitemap_url.as_str()).await else {
            return Vec::new();
        };

        let initial_locs = parse_sitemap_urls(&root_xml);
        let mut page_urls = Vec::new();
        let mut child_sitemaps = Vec::new();

        for loc in initial_locs {
            let Ok(parsed) = Url::parse(&loc) else {
                continue;
            };
            if !parsed
                .host_str()
                .is_some_and(|h| h.eq_ignore_ascii_case(base_host))
            {
                continue;
            }
            if parsed.path().to_ascii_lowercase().ends_with(".xml") {
                child_sitemaps.push(parsed.to_string());
            } else {
                page_urls.push(normalize_url_string(&parsed));
            }
        }

        for child_url in child_sitemaps.into_iter().take(3) {
            if let Some(child_xml) = self.fetch_optional_text(&child_url).await {
                for loc in parse_sitemap_urls(&child_xml) {
                    if let Ok(parsed) = Url::parse(&loc)
                        && parsed
                            .host_str()
                            .is_some_and(|h| h.eq_ignore_ascii_case(base_host))
                        && !parsed.path().to_ascii_lowercase().ends_with(".xml")
                    {
                        page_urls.push(normalize_url_string(&parsed));
                    }
                }
            }
        }

        page_urls
    }

    async fn fetch_optional_text(&self, url: &str) -> Option<String> {
        let parsed = Url::parse(url).ok()?;
        let resp = self.client_for_url(&parsed).get(parsed.as_str()).send().await.ok()?;
        if !resp.status().is_success() {
            return None;
        }
        resp.text().await.ok()
    }

    pub async fn list_sources(
        &self,
        product_id: &str,
    ) -> Result<Vec<KnowledgeSource>, EngineError> {
        let rows = sqlx::query(
            "SELECT * FROM knowledge_sources WHERE product_id = ? ORDER BY created_at ASC, id ASC",
        )
        .bind(product_id)
        .fetch_all(&self.pool)
        .await?;
        rows.iter().map(row_to_knowledge_source).collect()
    }

    pub async fn delete_source(&self, source_id: &str) -> Result<(), EngineError> {
        let res = sqlx::query("DELETE FROM knowledge_sources WHERE id = ?")
            .bind(source_id)
            .execute(&self.pool)
            .await?;
        if res.rows_affected() == 0 {
            return Err(EngineError::NotFound(format!(
                "knowledge source not found: {source_id}"
            )));
        }
        Ok(())
    }

    pub async fn list_facts(
        &self,
        product_id: &str,
        category: Option<FactCategory>,
        enabled_only: bool,
    ) -> Result<Vec<KnowledgeFact>, EngineError> {
        let mut sql = String::from("SELECT * FROM knowledge_facts WHERE product_id = ?");
        if category.is_some() {
            sql.push_str(" AND category = ?");
        }
        if enabled_only {
            sql.push_str(" AND enabled = 1");
        }
        sql.push_str(" ORDER BY ");
        sql.push_str(CATEGORY_ORDER_SQL);
        sql.push_str(" ASC, created_at ASC, id ASC");

        let mut query = sqlx::query(&sql).bind(product_id);
        if let Some(cat) = category {
            query = query.bind(cat.as_str());
        }

        let rows = query.fetch_all(&self.pool).await?;
        rows.iter().map(row_to_knowledge_fact).collect()
    }

    pub async fn toggle_fact(
        &self,
        fact_id: &str,
        enabled: bool,
    ) -> Result<KnowledgeFact, EngineError> {
        let now = now_utc_iso();
        let res = sqlx::query(
            "UPDATE knowledge_facts SET enabled = ?, updated_at = ? WHERE id = ?",
        )
        .bind(i64::from(enabled))
        .bind(&now)
        .bind(fact_id)
        .execute(&self.pool)
        .await?;

        if res.rows_affected() == 0 {
            return Err(EngineError::NotFound(format!(
                "knowledge fact not found: {fact_id}"
            )));
        }

        let row = sqlx::query("SELECT * FROM knowledge_facts WHERE id = ?")
            .bind(fact_id)
            .fetch_one(&self.pool)
            .await?;
        row_to_knowledge_fact(&row)
    }

    pub async fn upsert_manual_fact(
        &self,
        product_id: &str,
        fact_id: Option<&str>,
        category: FactCategory,
        claim_text: &str,
        enabled: bool,
    ) -> Result<KnowledgeFact, EngineError> {
        self.ensure_product_exists(product_id).await?;
        let clean = claim_text
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        if clean.is_empty() {
            return Err(EngineError::Validation(
                "claim_text cannot be empty".to_string(),
            ));
        }

        let id = fact_id
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string)
            .unwrap_or_else(new_uuid_v7);
        let now = now_utc_iso();

        if let Some(existing_owner) =
            sqlx::query_as::<_, (String,)>("SELECT product_id FROM knowledge_facts WHERE id = ?")
                .bind(&id)
                .fetch_optional(&self.pool)
                .await?
            && existing_owner.0 != product_id
        {
            return Err(EngineError::Conflict(format!(
                "knowledge fact {id} belongs to a different product"
            )));
        }

        sqlx::query(
            "INSERT INTO knowledge_facts (
                id, product_id, source_id, category, claim_text, enabled, created_at, updated_at
            ) VALUES (?, ?, NULL, ?, ?, ?, ?, ?)
            ON CONFLICT(id) DO UPDATE SET
                category = excluded.category,
                claim_text = excluded.claim_text,
                enabled = excluded.enabled,
                updated_at = excluded.updated_at",
        )
        .bind(&id)
        .bind(product_id)
        .bind(category.as_str())
        .bind(&clean)
        .bind(i64::from(enabled))
        .bind(&now)
        .bind(&now)
        .execute(&self.pool)
        .await?;

        let row = sqlx::query("SELECT * FROM knowledge_facts WHERE id = ?")
            .bind(&id)
            .fetch_one(&self.pool)
            .await?;
        row_to_knowledge_fact(&row)
    }

    pub async fn delete_fact(&self, fact_id: &str) -> Result<(), EngineError> {
        let res = sqlx::query("DELETE FROM knowledge_facts WHERE id = ?")
            .bind(fact_id)
            .execute(&self.pool)
            .await?;
        if res.rows_affected() == 0 {
            return Err(EngineError::NotFound(format!(
                "knowledge fact not found: {fact_id}"
            )));
        }
        Ok(())
    }

    pub async fn search_facts(
        &self,
        product_id: &str,
        query: &str,
        enabled_only: bool,
    ) -> Result<Vec<KnowledgeFact>, EngineError> {
        self.ensure_product_exists(product_id).await?;
        let trimmed = query.trim();
        if trimmed.is_empty() {
            return self.list_facts(product_id, None, enabled_only).await;
        }

        let limit = i64::try_from(FTS_RETRIEVAL_CAP).unwrap_or(200);
        if let Some(fts_expr) = sanitize_fts5_query(trimmed) {
            let fts_rows = sqlx::query(
                "SELECT kf.*
                 FROM knowledge_facts_fts
                 JOIN knowledge_facts kf ON kf.rowid = knowledge_facts_fts.rowid
                 WHERE knowledge_facts_fts MATCH ?
                   AND kf.product_id = ?
                   AND (? = 0 OR kf.enabled = 1)
                 ORDER BY bm25(knowledge_facts_fts) ASC, kf.created_at ASC, kf.id ASC
                 LIMIT ?",
            )
            .bind(&fts_expr)
            .bind(product_id)
            .bind(i64::from(enabled_only))
            .bind(limit)
            .fetch_all(&self.pool)
            .await?;

            if !fts_rows.is_empty() {
                return fts_rows.iter().map(row_to_knowledge_fact).collect();
            }
        }

        let like_pattern = format!("%{}%", trimmed.to_lowercase());
        let fallback_rows = sqlx::query(
            "SELECT * FROM knowledge_facts
             WHERE product_id = ?
               AND (? = 0 OR enabled = 1)
               AND LOWER(claim_text) LIKE ?
             ORDER BY created_at ASC, id ASC
             LIMIT ?",
        )
        .bind(product_id)
        .bind(i64::from(enabled_only))
        .bind(&like_pattern)
        .bind(limit)
        .fetch_all(&self.pool)
        .await?;

        fallback_rows.iter().map(row_to_knowledge_fact).collect()
    }

    pub async fn retrieve_for_topic(
        &self,
        product_id: &str,
        query: &str,
    ) -> Result<Vec<KnowledgeFact>, EngineError> {
        let (enabled_count,): (i64,) = sqlx::query_as(
            "SELECT COUNT(*) FROM knowledge_facts WHERE product_id = ? AND enabled = 1",
        )
        .bind(product_id)
        .fetch_one(&self.pool)
        .await?;

        if usize::try_from(enabled_count.max(0)).unwrap_or(0) <= FULL_RETRIEVAL_THRESHOLD {
            return self.list_facts(product_id, None, true).await;
        }

        let core_sql = format!(
            "SELECT * FROM knowledge_facts
             WHERE product_id = ?
               AND enabled = 1
               AND category IN ('offer_prices', 'policies_terms', 'credentials_proof')
             ORDER BY {CATEGORY_ORDER_SQL} ASC, created_at ASC, id ASC"
        );
        let core_rows = sqlx::query(&core_sql)
            .bind(product_id)
            .fetch_all(&self.pool)
            .await?;
        let core_facts: Vec<KnowledgeFact> = core_rows
            .iter()
            .map(row_to_knowledge_fact)
            .collect::<Result<Vec<_>, _>>()?;

        let fts_matches: Vec<KnowledgeFact> = if let Some(fts_expr) = sanitize_fts5_query(query) {
            let fts_rows = sqlx::query(
                "SELECT kf.*
                 FROM knowledge_facts_fts
                 JOIN knowledge_facts kf ON kf.rowid = knowledge_facts_fts.rowid
                 WHERE knowledge_facts_fts MATCH ?
                   AND kf.product_id = ?
                   AND kf.enabled = 1
                 ORDER BY bm25(knowledge_facts_fts) ASC, kf.created_at ASC, kf.id ASC
                 LIMIT ?",
            )
            .bind(&fts_expr)
            .bind(product_id)
            .bind(i64::try_from(FTS_RETRIEVAL_CAP).unwrap_or(200))
            .fetch_all(&self.pool)
            .await?;

            fts_rows
                .iter()
                .map(row_to_knowledge_fact)
                .collect::<Result<Vec<_>, _>>()?
        } else {
            Vec::new()
        };

        let mut selected = Vec::with_capacity(FTS_RETRIEVAL_CAP);
        let mut seen_ids = HashSet::new();

        // Reserve room for at least the top 50 FTS5 topic matches even if core categories are huge.
        let reserved_for_fts = fts_matches.len().min(50);
        let core_budget = FTS_RETRIEVAL_CAP.saturating_sub(reserved_for_fts);

        for fact in core_facts.iter().take(core_budget) {
            if seen_ids.insert(fact.id.clone()) {
                selected.push(fact.clone());
            }
        }

        for fact in &fts_matches {
            if selected.len() >= FTS_RETRIEVAL_CAP {
                break;
            }
            if seen_ids.insert(fact.id.clone()) {
                selected.push(fact.clone());
            }
        }

        // If slots remain and some core facts were deferred or query had no FTS tokens, fill deterministically.
        for fact in core_facts.into_iter().skip(core_budget) {
            if selected.len() >= FTS_RETRIEVAL_CAP {
                break;
            }
            if seen_ids.insert(fact.id.clone()) {
                selected.push(fact);
            }
        }

        if selected.is_empty() {
            let fallback_sql = format!(
                "SELECT * FROM knowledge_facts
                 WHERE product_id = ? AND enabled = 1
                 ORDER BY {CATEGORY_ORDER_SQL} ASC, created_at ASC, id ASC
                 LIMIT ?"
            );
            let fallback_rows = sqlx::query(&fallback_sql)
                .bind(product_id)
                .bind(i64::try_from(FTS_RETRIEVAL_CAP).unwrap_or(200))
                .fetch_all(&self.pool)
                .await?;
            return fallback_rows
                .iter()
                .map(row_to_knowledge_fact)
                .collect();
        }

        Ok(selected)
    }
}

fn prioritize_and_cap_urls(
    urls: Vec<String>,
    blog_prefixes: &[String],
    max_pages: usize,
) -> Vec<String> {
    let mut deduped = Vec::new();
    let mut seen = HashSet::new();
    for u in urls {
        if seen.insert(u.clone()) {
            deduped.push(u);
        }
    }

    let score_url = |raw: &str| -> i32 {
        let Ok(parsed) = Url::parse(raw) else {
            return 100;
        };
        let path = parsed.path().to_ascii_lowercase();
        if path == "/" || path.is_empty() {
            return 0;
        }
        let is_blog = blog_prefixes.iter().any(|prefix| {
            let trimmed = prefix.trim().trim_matches('/').to_ascii_lowercase();
            if trimmed.is_empty() {
                return false;
            }
            let seg = format!("/{trimmed}");
            path == seg || path.starts_with(&format!("{seg}/"))
        });
        if is_blog {
            return 50;
        }
        let high_signal = [
            "/pricing",
            "/features",
            "/product",
            "/products",
            "/about",
            "/docs",
            "/security",
            "/terms",
            "/privacy",
            "/customers",
            "/case-studies",
            "/integrations",
        ];
        if high_signal
            .iter()
            .any(|hp| path == *hp || path.starts_with(&format!("{hp}/")))
        {
            return 10;
        }
        20
    };

    let mut indexed: Vec<(usize, i32, String)> = deduped
        .into_iter()
        .enumerate()
        .map(|(idx, u)| {
            let sc = score_url(&u);
            (idx, sc, u)
        })
        .collect();

    indexed.sort_by_key(|(idx, sc, _)| (*sc, *idx));
    indexed
        .into_iter()
        .take(max_pages)
        .map(|(_, _, u)| u)
        .collect()
}

fn build_fact_extraction_prompt(
    source_title: &str,
    url_or_path: &str,
    markdown: &str,
    existing_facts: &[KnowledgeFact],
) -> String {
    let existing_json: Vec<serde_json::Value> = existing_facts
        .iter()
        .take(300)
        .map(|f| {
            serde_json::json!({
                "id": f.id,
                "category": f.category.as_str(),
                "claim_text": f.claim_text,
            })
        })
        .collect();
    let existing_rendered =
        serde_json::to_string_pretty(&existing_json).unwrap_or_else(|_| "[]".to_string());

    format!(
        "You are an atomic business fact extractor for OutWriter.\n\
Extract concrete, verifiable factual claims about the product/company from the source Markdown below.\n\n\
Allowed `category` values (choose exactly one per claim):\n\
- `how_we_work`\n\
- `policies_terms`\n\
- `offer_prices`\n\
- `products_services`\n\
- `credentials_proof`\n\
- `service_area`\n\
- `customers_say`\n\
- `founder`\n\
- `stories`\n\n\
Rules:\n\
1. Each `claim_text` must be a self-contained, single atomic sentence stating a specific fact (numbers, pricing, credits, limits, guarantees, architecture, policies, proof points, founder background, or customer outcomes). Never invent facts.\n\
2. Skip vague marketing fluff and generic taglines.\n\
3. Compare against `EXISTING_ACTIVE_FACTS`. Do not repeat claims that already exist unchanged. If a claim updates or contradicts an existing fact (for example, an updated price, credit cost, quota, or policy), set `\"supersedes_fact_id\"` to that existing fact's `\"id\"`.\n\
4. Respond with ONLY a JSON array matching:\n\
`[{{\"category\": \"offer_prices\", \"claim_text\": \"...\", \"supersedes_fact_id\": null}}]`\n\n\
EXISTING_ACTIVE_FACTS:\n\
{existing_rendered}\n\n\
SOURCE_TITLE: {source_title}\n\
SOURCE_LOCATION: {url_or_path}\n\
SOURCE_MARKDOWN:\n\
{markdown}\n"
    )
}

#[cfg(test)]
mod tests {
    use std::collections::VecDeque;
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use async_trait::async_trait;
    use tokio::sync::mpsc;
    use wiremock::matchers::{method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    use super::*;
    use crate::OutWriterEngine;
    use crate::db::init_pool;
    use crate::models::Product;
    use crate::providers::cli::{CliKind, CliResponse, CliStreamEvent};
    use crate::secrets::Vault;

    struct MockFactCliRunner {
        calls: AtomicUsize,
        requests: Mutex<Vec<CliRequest>>,
        responses: Mutex<VecDeque<String>>,
    }

    impl MockFactCliRunner {
        fn new(responses: Vec<String>) -> Self {
            Self {
                calls: AtomicUsize::new(0),
                requests: Mutex::new(Vec::new()),
                responses: Mutex::new(VecDeque::from(responses)),
            }
        }

        fn call_count(&self) -> usize {
            self.calls.load(Ordering::SeqCst)
        }

        fn push_response(&self, resp: impl Into<String>) {
            self.responses.lock().unwrap().push_back(resp.into());
        }
    }

    #[async_trait]
    impl CliRunner for MockFactCliRunner {
        async fn run(&self, req: CliRequest) -> Result<CliResponse, EngineError> {
            assert_eq!(req.role, StageRole::FactExtraction);
            assert!(
                !req.allow_web_search,
                "FactExtraction must run with allow_web_search = false"
            );
            self.calls.fetch_add(1, Ordering::SeqCst);
            self.requests.lock().unwrap().push(req);
            let text = self
                .responses
                .lock()
                .unwrap()
                .pop_front()
                .unwrap_or_else(|| "[]".to_string());
            Ok(CliResponse {
                provider: CliKind::Codex,
                text,
                duration_ms: 12,
            })
        }

        async fn stream(
            &self,
            req: CliRequest,
            _tx: mpsc::Sender<CliStreamEvent>,
        ) -> Result<CliResponse, EngineError> {
            self.run(req).await
        }
    }

    async fn setup_engine(
        responses: Vec<String>,
    ) -> (
        tempfile::TempDir,
        OutWriterEngine,
        Arc<MockFactCliRunner>,
        Product,
    ) {
        let dir = tempfile::tempdir().unwrap();
        let pool = init_pool(&dir.path().join("knowledge.db")).await.unwrap();
        let vault = Vault::new_file(dir.path().join("secrets.vault"), b"test-master-key");
        let runner = Arc::new(MockFactCliRunner::new(responses));
        let engine = OutWriterEngine::new(pool, vault).with_cli_runner(runner.clone());
        let product = Product::new_default("AcmeAPI", "https://acmeapi.example");
        engine.products().create(&product).await.unwrap();
        (dir, engine, runner, product)
    }

    #[tokio::test]
    async fn reread_website_crawls_sitemap_skips_unchanged_hash_and_supersedes_updated_pricing() {
        let server = MockServer::start().await;
        let base = server.uri();

        let sitemap_xml = format!(
            r#"<?xml version="1.0" encoding="UTF-8"?>
            <urlset xmlns="http://www.sitemaps.org/schemas/sitemap/0.9">
              <url><loc>{base}/</loc></url>
              <url><loc>{base}/pricing</loc></url>
            </urlset>"#
        );

        Mock::given(method("GET"))
            .and(path("/sitemap.xml"))
            .respond_with(ResponseTemplate::new(200).set_body_string(sitemap_xml))
            .mount(&server)
            .await;

        Mock::given(method("GET"))
            .and(path("/"))
            .respond_with(ResponseTemplate::new(200).set_body_string(
                "<html><body><nav>Nav</nav><main><h1>AcmeAPI</h1><p>Real-time B2B enrichment API.</p></main></body></html>",
            ))
            .mount(&server)
            .await;

        Mock::given(method("GET"))
            .and(path("/pricing"))
            .respond_with(ResponseTemplate::new(200).set_body_string(
                "<html><body><article><h1>Pricing</h1><p>Company Enrichment endpoint costs 1 credit per lookup.</p></article></body></html>",
            ))
            .up_to_n_times(2)
            .mount(&server)
            .await;

        let (_dir, engine, runner, mut product) = setup_engine(vec![
            r#"```json
            [
              {"category": "products_services", "claim_text": "AcmeAPI provides a real-time B2B enrichment API."}
            ]
            ```"#
            .to_string(),
            r#"[
              {"category": "offer_prices", "claim_text": "Company Enrichment endpoint costs 1 credit per lookup."},
              {"category": "offer_prices", "claim_text": "Tier 1 plan includes 1,000 credits per month."},
              {"category": "offer_prices", "claim_text": "Tier 2 plan includes 5,000 credits per month."}
            ]"#
            .to_string(),
        ])
        .await;

        product.website_url = base.clone();
        engine.products().update(&product).await.unwrap();

        let svc = engine.knowledge();
        let first = svc.reread_website(&product.id, false).await.unwrap();
        assert_eq!(first.pages_discovered, 2);
        assert_eq!(first.pages_ingested, 2);
        assert_eq!(first.pages_skipped_unchanged, 0);
        assert_eq!(runner.call_count(), 2);

        let sources = svc.list_sources(&product.id).await.unwrap();
        assert_eq!(sources.len(), 2);
        assert!(
            sources
                .iter()
                .all(|s| s.status == KnowledgeSourceStatus::Ready && s.content_hash.len() == 64)
        );

        let enabled_facts = svc.list_facts(&product.id, None, true).await.unwrap();
        assert_eq!(enabled_facts.len(), 4);

        // Second reread with identical HTML must skip LLM calls entirely.
        let second = svc.reread_website(&product.id, false).await.unwrap();
        assert_eq!(second.pages_ingested, 0);
        assert_eq!(second.pages_skipped_unchanged, 2);
        assert_eq!(
            runner.call_count(),
            2,
            "unchanged content_hash must skip CliRunner"
        );

        // Update /pricing HTML so Company Enrichment changes from 1 credit to 2 credits.
        Mock::given(method("GET"))
            .and(path("/pricing"))
            .respond_with(ResponseTemplate::new(200).set_body_string(
                "<html><body><article><h1>Pricing</h1><p>Company Enrichment endpoint costs 2 credits per lookup.</p></article></body></html>",
            ))
            .mount(&server)
            .await;

        // Even without explicit `supersedes_fact_id`, single-number conflict on the same claim template
        // must disable the old 1-credit claim while keeping Tier 1 and Tier 2 untouched.
        runner.push_response(
            r#"{
              "facts": [
                {"category": "offer_prices", "claim_text": "Company Enrichment endpoint costs 2 credits per lookup"},
                {"category": "offer_prices", "claim_text": "  tier 1 plan   includes 1,000 credits per month "}
              ]
            }"#,
        );

        let third = svc.reread_website(&product.id, false).await.unwrap();
        assert_eq!(third.pages_ingested, 1, "only /pricing changed");
        assert_eq!(third.pages_skipped_unchanged, 1, "/ homepage unchanged");
        assert_eq!(runner.call_count(), 3);
        assert_eq!(third.facts_superseded, 1);

        let active_prices = svc
            .list_facts(&product.id, Some(FactCategory::OfferPrices), true)
            .await
            .unwrap();
        let claims: Vec<&str> = active_prices.iter().map(|f| f.claim_text.as_str()).collect();
        assert_eq!(active_prices.len(), 3, "got active prices: {claims:?}");
        assert!(claims.iter().any(|c| c.contains("2 credits per lookup")));
        assert!(
            !claims.iter().any(|c| c.contains("1 credit per lookup")),
            "old 1-credit fact must be disabled"
        );
        assert!(
            claims
                .iter()
                .any(|c| c.contains("Tier 1 plan includes 1,000"))
        );
        assert!(
            claims
                .iter()
                .any(|c| c.contains("Tier 2 plan includes 5,000"))
        );
    }

    #[tokio::test]
    async fn ingest_source_validates_50k_pasted_text_reads_local_docs_and_honors_explicit_supersedes_id()
    {
        let (dir, engine, runner, product) = setup_engine(vec![]).await;
        let svc = engine.knowledge();

        // > 50,000 chars pasted_text must fail validation without calling CliRunner.
        let oversized = "a".repeat(50_001);
        let err = svc
            .ingest_source(IngestSourceInput {
                id: None,
                product_id: product.id.clone(),
                source_type: KnowledgeSourceType::PastedText,
                title: Some("Too Big".to_string()),
                url_or_path: None,
                raw_text: Some(oversized),
                force: false,
            })
            .await
            .unwrap_err();
        assert!(matches!(err, EngineError::Validation(_)));
        assert_eq!(runner.call_count(), 0);

        // Unsupported file extension rejected.
        let bad_file = dir.path().join("archive.zip");
        std::fs::write(&bad_file, b"PK\x03\x04").unwrap();
        let bad_doc_err = svc
            .ingest_source(IngestSourceInput {
                id: None,
                product_id: product.id.clone(),
                source_type: KnowledgeSourceType::Document,
                title: None,
                url_or_path: Some(bad_file.to_string_lossy().to_string()),
                raw_text: None,
                force: false,
            })
            .await
            .unwrap_err();
        assert!(matches!(bad_doc_err, EngineError::Validation(_)));

        // Seed manual fact, then supersede it explicitly via local .md document ingestion.
        let old_fact = svc
            .upsert_manual_fact(
                &product.id,
                None,
                FactCategory::PoliciesTerms,
                "Rate limit on standard API keys is 60 requests per minute.",
                true,
            )
            .await
            .unwrap();

        let doc_path = dir.path().join("sla-policy.md");
        std::fs::write(
            &doc_path,
            "# API Policies\n\nStandard keys now support 300 RPM burst capacity.\n",
        )
        .unwrap();

        runner.push_response(format!(
            r#"[
              {{
                "category": "policies_terms",
                "claim_text": "Standard API keys allow up to 300 requests per minute burst capacity.",
                "supersedes_fact_id": "{}"
              }},
              {{
                "category": "founder",
                "claim_text": "Founded by distributed systems engineers in 2024."
              }},
              {{
                "category": "founder",
                "claim_text": "  founded by distributed systems engineers in 2024 "
              }}
            ]"#,
            old_fact.id
        ));

        let summary = svc
            .ingest_source(IngestSourceInput {
                id: None,
                product_id: product.id.clone(),
                source_type: KnowledgeSourceType::Document,
                title: None,
                url_or_path: Some(doc_path.to_string_lossy().to_string()),
                raw_text: None,
                force: false,
            })
            .await
            .unwrap();

        assert!(!summary.skipped_unchanged);
        assert_eq!(summary.facts_added, 2);
        assert_eq!(summary.facts_superseded, 1);
        assert_eq!(summary.facts_deduplicated, 1);

        // Verify prompt sent to CliRunner included existing active fact ID so LLM could reference it.
        {
            let captured = runner.requests.lock().unwrap();
            assert!(captured[0].prompt.contains(&old_fact.id));
        }

        let enabled = svc.list_facts(&product.id, None, true).await.unwrap();
        assert_eq!(enabled.len(), 2);
        assert!(enabled.iter().all(|f| f.id != old_fact.id));

        // Toggle fact off and back on.
        let founder_fact = enabled
            .iter()
            .find(|f| f.category == FactCategory::Founder)
            .unwrap();
        let toggled_off = svc.toggle_fact(&founder_fact.id, false).await.unwrap();
        assert!(!toggled_off.enabled);
        assert_eq!(
            svc.list_facts(&product.id, None, true).await.unwrap().len(),
            1
        );
    }

    #[tokio::test]
    async fn retrieve_for_topic_returns_all_enabled_at_or_below_400_and_uses_fts5_plus_core_above_400()
    {
        let (_dir, engine, _runner, product) = setup_engine(vec![]).await;
        let svc = engine.knowledge();

        // Seed 50 enabled facts + 2 disabled facts (<= 400 threshold).
        for idx in 0..50 {
            let now = now_utc_iso();
            sqlx::query(
                "INSERT INTO knowledge_facts (
                    id, product_id, source_id, category, claim_text, enabled, created_at, updated_at
                ) VALUES (?, ?, NULL, 'products_services', ?, 1, ?, ?)",
            )
            .bind(new_uuid_v7())
            .bind(&product.id)
            .bind(format!(
                "General capability claim number {idx} for B2B data pipeline"
            ))
            .bind(&now)
            .bind(&now)
            .execute(svc.pool())
            .await
            .unwrap();
        }
        for idx in 0..2 {
            let now = now_utc_iso();
            sqlx::query(
                "INSERT INTO knowledge_facts (
                    id, product_id, source_id, category, claim_text, enabled, created_at, updated_at
                ) VALUES (?, ?, NULL, 'offer_prices', ?, 0, ?, ?)",
            )
            .bind(new_uuid_v7())
            .bind(&product.id)
            .bind(format!("Disabled legacy pricing fact {idx}"))
            .bind(&now)
            .bind(&now)
            .execute(svc.pool())
            .await
            .unwrap();
        }

        let small_retrieved = svc
            .retrieve_for_topic(&product.id, "unrelated topic")
            .await
            .unwrap();
        assert_eq!(
            small_retrieved.len(),
            50,
            "<= 400 enabled facts must return all enabled facts"
        );

        // Now push total enabled facts to 450 (> 400):
        // - 1 offer_prices core fact
        // - 1 policies_terms core fact
        // - 1 credentials_proof core fact
        // - 1 topic-specific how_we_work needle fact
        // - 396 filler stories facts (total 50 + 4 + 396 = 450 enabled facts)
        let price_fact = svc
            .upsert_manual_fact(
                &product.id,
                None,
                FactCategory::OfferPrices,
                "Company enrichment costs 1 credit per HTTP 200 match.",
                true,
            )
            .await
            .unwrap();
        let policy_fact = svc
            .upsert_manual_fact(
                &product.id,
                None,
                FactCategory::PoliciesTerms,
                "Zero credits are deducted on 404 not-found responses.",
                true,
            )
            .await
            .unwrap();
        let proof_fact = svc
            .upsert_manual_fact(
                &product.id,
                None,
                FactCategory::CredentialsProof,
                "SOC 2 Type II audited infrastructure across US-East and EU-Central.",
                true,
            )
            .await
            .unwrap();
        let needle_fact = svc
            .upsert_manual_fact(
                &product.id,
                None,
                FactCategory::HowWeWork,
                "Waterfall webhook callbacks sign payloads with HMAC-SHA256 headers.",
                true,
            )
            .await
            .unwrap();

        for idx in 0..396 {
            let now = now_utc_iso();
            sqlx::query(
                "INSERT INTO knowledge_facts (
                    id, product_id, source_id, category, claim_text, enabled, created_at, updated_at
                ) VALUES (?, ?, NULL, 'stories', ?, 1, ?, ?)",
            )
            .bind(new_uuid_v7())
            .bind(&product.id)
            .bind(format!(
                "Customer story #{idx}: regional logistics team automated CRM hygiene workflow."
            ))
            .bind(&now)
            .bind(&now)
            .execute(svc.pool())
            .await
            .unwrap();
        }

        // Query includes hostile FTS5 syntax characters: `-`, `:`, `"`, `*`, `/`, `(`, `)`, `NOT`, `OR`.
        let hostile_query = r#"waterfall-webhook: "HMAC/SHA256"* (callbacks/v2) - NOT OR https://acmeapi.example/webhooks"#;
        let large_retrieved = svc
            .retrieve_for_topic(&product.id, hostile_query)
            .await
            .unwrap();

        assert!(
            large_retrieved.len() <= 200,
            "expected <= 200 facts when > 400 enabled, got {}",
            large_retrieved.len()
        );
        let ids: HashSet<&str> = large_retrieved.iter().map(|f| f.id.as_str()).collect();
        assert_eq!(
            ids.len(),
            large_retrieved.len(),
            "retrieved facts must be deduplicated"
        );
        assert!(
            ids.contains(price_fact.id.as_str()),
            "missing offer_prices core fact"
        );
        assert!(
            ids.contains(policy_fact.id.as_str()),
            "missing policies_terms core fact"
        );
        assert!(
            ids.contains(proof_fact.id.as_str()),
            "missing credentials_proof core fact"
        );
        assert!(
            ids.contains(needle_fact.id.as_str()),
            "missing FTS5 BM25 topic match"
        );

        // Punctuation-only query must also succeed cleanly without FTS5 syntax error.
        let punct_only = svc
            .retrieve_for_topic(&product.id, "--- ::: /*** \"\" ()")
            .await
            .unwrap();
        assert!(!punct_only.is_empty());
        assert!(punct_only.len() <= 200);
    }

    #[tokio::test]
    async fn retries_failed_source_even_with_same_hash_and_crawls_homepage_links_when_sitemap_404s()
    {
        // Verify exact segment boundary on blog_path_prefixes: `/blog/` demotes `/blog/post-1`
        // without demoting `/blogging-use-cases`.
        let ranked = prioritize_and_cap_urls(
            vec![
                "https://acmeapi.example/blog/post-1".to_string(),
                "https://acmeapi.example/blogging-use-cases".to_string(),
            ],
            &["/blog/".to_string()],
            1,
        );
        assert_eq!(
            ranked,
            vec!["https://acmeapi.example/blogging-use-cases".to_string()],
            "`/blog/` prefix must not treat `/blogging-use-cases` as a blog route"
        );

        let server = MockServer::start().await;
        let base = server.uri();

        Mock::given(method("GET"))
            .and(path("/sitemap.xml"))
            .respond_with(ResponseTemplate::new(404))
            .mount(&server)
            .await;

        Mock::given(method("GET"))
            .and(path("/"))
            .respond_with(ResponseTemplate::new(200).set_body_string(
                r#"<html><body>
                    <nav><a href="/security">Security</a><a href="https://external.example/x">Ext</a></nav>
                    <main><h1>Home</h1><p>API platform overview.</p></main>
                </body></html>"#,
            ))
            .mount(&server)
            .await;

        Mock::given(method("GET"))
            .and(path("/security"))
            .respond_with(ResponseTemplate::new(200).set_body_string(
                "<html><body><article><h1>Security</h1><p>All payloads encrypted with TLS 1.3.</p></article></body></html>",
            ))
            .mount(&server)
            .await;

        // First call returns invalid non-JSON for a link source -> marks source Failed with content_hash saved.
        let (_dir, engine, runner, mut product) =
            setup_engine(vec!["not valid json at all".to_string()]).await;
        product.website_url = base.clone();
        engine.products().update(&product).await.unwrap();
        let svc = engine.knowledge();

        let first_attempt = svc
            .ingest_source(IngestSourceInput {
                id: None,
                product_id: product.id.clone(),
                source_type: KnowledgeSourceType::Link,
                title: None,
                url_or_path: Some(format!("{base}/security")),
                raw_text: None,
                force: false,
            })
            .await;
        assert!(first_attempt.is_err());
        let failed_sources = svc.list_sources(&product.id).await.unwrap();
        assert_eq!(failed_sources.len(), 1);
        assert_eq!(failed_sources[0].status, KnowledgeSourceStatus::Failed);
        assert_eq!(failed_sources[0].content_hash.len(), 64);

        // Retry with force = false: since status is Failed (not Ready), it must NOT skip even though content_hash matches.
        runner.push_response(
            r#"[{"category": "credentials_proof", "claim_text": "All API payloads are encrypted in transit with TLS 1.3."}]"#,
        );
        let retry_summary = svc
            .ingest_source(IngestSourceInput {
                id: None,
                product_id: product.id.clone(),
                source_type: KnowledgeSourceType::Link,
                title: None,
                url_or_path: Some(format!("{base}/security")),
                raw_text: None,
                force: false,
            })
            .await
            .unwrap();
        assert!(!retry_summary.skipped_unchanged);
        assert_eq!(retry_summary.source.status, KnowledgeSourceStatus::Ready);
        assert_eq!(retry_summary.facts_added, 1);

        // Also verify reread_website falls back to homepage same-host `<a href>` discovery when /sitemap.xml is 404.
        runner.push_response(
            r#"[{"category": "products_services", "claim_text": "Provides unified B2B enrichment endpoints."}]"#,
        );
        runner.push_response("[]");
        let fallback_crawl = svc.reread_website(&product.id, false).await.unwrap();
        assert_eq!(fallback_crawl.pages_discovered, 2);
        assert_eq!(fallback_crawl.pages_ingested, 2);
    }
}
