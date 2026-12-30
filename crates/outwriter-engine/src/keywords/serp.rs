use std::collections::HashSet;
use std::time::Duration;

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use crate::sqlx::{self, Row, SqlitePool};
use url::Url;

use crate::EngineError;
use crate::models::{DemandTier, VolumeSource};

pub const DEFAULT_GOOGLE_AUTOCOMPLETE_URL: &str =
    "https://suggestqueries.google.com/complete/search";

const STOPWORDS: &[&str] = &[
    "a", "an", "and", "are", "as", "at", "be", "by", "for", "from", "how", "in", "into", "is",
    "it", "of", "on", "or", "that", "the", "this", "to", "what", "when", "where", "which", "who",
    "why", "with",
];

const UGC_DOMAINS: &[&str] = &[
    "reddit.com",
    "quora.com",
    "stackoverflow.com",
    "stackexchange.com",
    "news.ycombinator.com",
    "medium.com",
    "dev.to",
    "substack.com",
    "indiehackers.com",
    "discourse.org",
];

const HIGH_AUTHORITY_DOMAINS: &[&str] = &[
    "wikipedia.org",
    "g2.com",
    "capterra.com",
    "forbes.com",
    "gartner.com",
    "hubspot.com",
    "salesforce.com",
    "investopedia.com",
    "nytimes.com",
    "techcrunch.com",
    "cloudflare.com",
    "aws.amazon.com",
    "cloud.google.com",
    "learn.microsoft.com",
];

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SerpResult {
    pub position: u8,
    pub url: String,
    pub title: String,
    #[serde(default)]
    pub snippet: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SerpSignal {
    ForumOrUgcDomain,
    ExactKeywordInTitle,
    PartialKeywordInTitle,
    WeakTitleOverlap,
    AuthoritativeRootHomepage,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeywordMetrics {
    pub keyword: String,
    pub search_volume: Option<i64>,
    pub demand_tier: DemandTier,
    pub difficulty: u8,
    pub opportunity_score: u8,
    pub volume_source: VolumeSource,
    pub autocomplete_suggestions: Vec<String>,
}

#[async_trait]
pub trait KeywordMetricsProvider: Send + Sync {
    async fn evaluate_keyword(
        &self,
        product_id: &str,
        keyword: &str,
    ) -> Result<KeywordMetrics, EngineError>;

    async fn evaluate_keywords(
        &self,
        product_id: &str,
        keywords: &[String],
    ) -> Result<Vec<KeywordMetrics>, EngineError> {
        let mut out = Vec::with_capacity(keywords.len());
        for kw in keywords {
            out.push(self.evaluate_keyword(product_id, kw).await?);
        }
        Ok(out)
    }
}

pub(crate) fn normalize_phrase(text: &str) -> String {
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|tok| !tok.is_empty())
        .map(str::to_lowercase)
        .collect::<Vec<_>>()
        .join(" ")
}

pub(crate) fn content_tokens(text: &str) -> Vec<String> {
    let all_tokens: Vec<String> = text
        .split(|c: char| !c.is_alphanumeric())
        .filter(|tok| !tok.is_empty())
        .map(str::to_lowercase)
        .collect();

    let mut filtered = Vec::new();
    let mut seen = HashSet::new();
    for tok in &all_tokens {
        if !STOPWORDS.contains(&tok.as_str()) && seen.insert(tok.clone()) {
            filtered.push(tok.clone());
        }
    }

    if filtered.is_empty() {
        for tok in all_tokens {
            if seen.insert(tok.clone()) {
                filtered.push(tok);
            }
        }
    }

    filtered
}

fn domain_matches_suffix(host: &str, domain: &str) -> bool {
    host == domain
        || (host.len() > domain.len()
            && host.ends_with(domain)
            && host.as_bytes()[host.len() - domain.len() - 1] == b'.')
}

fn is_ugc_or_forum_url(url: &Url) -> bool {
    let host = url
        .host_str()
        .unwrap_or("")
        .trim_start_matches("www.")
        .to_ascii_lowercase();
    let path = url.path().to_ascii_lowercase();

    if UGC_DOMAINS.iter().any(|d| domain_matches_suffix(&host, d)) {
        return true;
    }

    if host.starts_with("forum.")
        || host.starts_with("forums.")
        || host.starts_with("community.")
        || host.starts_with("discuss.")
    {
        return true;
    }

    if domain_matches_suffix(&host, "github.com")
        && (path.contains("/discussions") || path.contains("/issues/"))
    {
        return true;
    }

    if domain_matches_suffix(&host, "linkedin.com") && path.starts_with("/pulse/") {
        return true;
    }

    path.starts_with("/forum/")
        || path.starts_with("/forums/")
        || path.starts_with("/community/")
        || path.starts_with("/questions/")
        || path.starts_with("/r/")
        || path.starts_with("/t/")
}

fn is_high_authority_domain(url: &Url) -> bool {
    let host = url
        .host_str()
        .unwrap_or("")
        .trim_start_matches("www.")
        .to_ascii_lowercase();

    if host.ends_with(".gov") || host.ends_with(".edu") {
        return true;
    }

    HIGH_AUTHORITY_DOMAINS
        .iter()
        .any(|d| domain_matches_suffix(&host, d))
}

fn is_root_homepage(url: &Url) -> bool {
    url.path().trim_matches('/').is_empty() && url.query().is_none()
}

pub fn classify_serp_result_signals(keyword: &str, result: &SerpResult) -> Vec<SerpSignal> {
    let mut signals = Vec::new();
    let parsed_url = Url::parse(result.url.trim()).ok();

    let is_ugc = parsed_url.as_ref().is_some_and(is_ugc_or_forum_url);
    if is_ugc {
        signals.push(SerpSignal::ForumOrUgcDomain);
    }

    if !is_ugc
        && let Some(ref u) = parsed_url
        && is_root_homepage(u)
    {
        signals.push(SerpSignal::AuthoritativeRootHomepage);
    }

    let norm_kw = normalize_phrase(keyword);
    let norm_title = normalize_phrase(&result.title);
    let kw_tokens = content_tokens(keyword);
    let title_token_set: HashSet<String> = content_tokens(&result.title).into_iter().collect();

    if !norm_kw.is_empty() && norm_title.contains(&norm_kw) {
        signals.push(SerpSignal::ExactKeywordInTitle);
    } else if !kw_tokens.is_empty() {
        let matched = kw_tokens
            .iter()
            .filter(|t| title_token_set.contains(*t))
            .count();
        if matched * 2 >= kw_tokens.len() {
            signals.push(SerpSignal::PartialKeywordInTitle);
        } else {
            signals.push(SerpSignal::WeakTitleOverlap);
        }
    }

    signals
}

pub fn collect_serp_signals(keyword: &str, top_results: &[SerpResult]) -> Vec<SerpSignal> {
    let mut seen = HashSet::new();
    let mut ordered = Vec::new();
    for res in top_results.iter().take(10) {
        for sig in classify_serp_result_signals(keyword, res) {
            if seen.insert(sig) {
                ordered.push(sig);
            }
        }
    }
    ordered
}

fn estimate_baseline_difficulty_without_serp(keyword: &str) -> u8 {
    let word_count = keyword.split_whitespace().count();
    let lower = keyword.to_lowercase();
    let mut score: i32 = match word_count {
        0..=1 => 68,
        2 => 56,
        3 => 44,
        4 => 34,
        _ => 26,
    };

    if lower.contains(" vs ")
        || lower.contains("alternatives")
        || lower.contains("alternative")
        || lower.starts_with("what is ")
        || lower.contains("how much does ")
    {
        score -= 8;
    }

    score.clamp(10, 85) as u8
}

pub fn score_serp_difficulty(keyword: &str, top_results: &[SerpResult]) -> u8 {
    if top_results.is_empty() {
        return estimate_baseline_difficulty_without_serp(keyword);
    }

    let norm_kw = normalize_phrase(keyword);
    let kw_tokens = content_tokens(keyword);

    let mut weighted_sum = 0.0_f64;
    let mut weight_total = 0.0_f64;

    for (idx, res) in top_results.iter().take(10).enumerate() {
        let effective_pos = if res.position > 0 {
            usize::from(res.position)
        } else {
            idx + 1
        };
        let weight = match effective_pos {
            1..=3 => 1.4,
            4..=6 => 1.0,
            _ => 0.7,
        };

        let mut per_result = 50.0_f64;
        let parsed_url = Url::parse(res.url.trim()).ok();
        let is_ugc = parsed_url.as_ref().is_some_and(is_ugc_or_forum_url);

        if is_ugc {
            per_result -= 32.0;
        } else if let Some(ref u) = parsed_url {
            if is_root_homepage(u) {
                per_result += 24.0;
            }
            if is_high_authority_domain(u) {
                per_result += 12.0;
            }
        }

        let norm_title = normalize_phrase(&res.title);
        let title_tokens: HashSet<String> = content_tokens(&res.title).into_iter().collect();

        if !norm_kw.is_empty() && norm_title.contains(&norm_kw) {
            per_result += 22.0;
        } else if !kw_tokens.is_empty() {
            let matched = kw_tokens
                .iter()
                .filter(|t| title_tokens.contains(*t))
                .count();
            if matched == kw_tokens.len() {
                per_result += 10.0;
            } else if matched * 2 >= kw_tokens.len() {
                per_result -= 4.0;
            } else {
                per_result -= 18.0;
            }
        }

        weighted_sum += weight * per_result.clamp(0.0, 100.0);
        weight_total += weight;
    }

    if weight_total <= f64::EPSILON {
        return estimate_baseline_difficulty_without_serp(keyword);
    }

    (weighted_sum / weight_total).round().clamp(0.0, 100.0) as u8
}

pub fn compute_opportunity_score(
    demand_tier: DemandTier,
    search_volume: Option<i64>,
    difficulty: u8,
) -> u8 {
    let demand_score: f64 = if let Some(vol) = search_volume
        && vol > 0
    {
        if vol >= 5_000 {
            100.0
        } else if vol >= 1_000 {
            92.0
        } else if vol >= 300 {
            78.0
        } else if vol >= 100 {
            66.0
        } else {
            52.0
        }
    } else {
        match demand_tier {
            DemandTier::High => 90.0,
            DemandTier::Medium => 70.0,
            DemandTier::LongTail => 52.0,
        }
    };

    let ease_score = 100.0 - f64::from(difficulty.min(100));
    (0.45 * demand_score + 0.55 * ease_score)
        .round()
        .clamp(0.0, 100.0) as u8
}

pub fn parse_google_autocomplete_json(raw: &str) -> Result<Vec<String>, EngineError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(EngineError::Validation(
            "empty Google Autocomplete response".to_string(),
        ));
    }

    let root: serde_json::Value = serde_json::from_str(trimmed).map_err(|e| {
        EngineError::External(format!("failed to parse Google Autocomplete JSON: {e}"))
    })?;

    let arr = root.as_array().ok_or_else(|| {
        EngineError::External("Google Autocomplete root JSON must be an array".to_string())
    })?;

    let Some(suggestions_val) = arr.get(1) else {
        return Ok(Vec::new());
    };

    let suggestions_arr = suggestions_val.as_array().ok_or_else(|| {
        EngineError::External(
            "Google Autocomplete index 1 must be an array of suggestion strings".to_string(),
        )
    })?;

    let mut seen = HashSet::new();
    let mut out = Vec::with_capacity(suggestions_arr.len());
    for item in suggestions_arr {
        if let Some(s) = item.as_str() {
            let clean = s.trim();
            if !clean.is_empty() && seen.insert(clean.to_lowercase()) {
                out.push(clean.to_string());
            }
        }
    }

    Ok(out)
}

pub async fn fetch_google_autocomplete(
    client: &reqwest::Client,
    base_url: &str,
    query: &str,
) -> Result<Vec<String>, EngineError> {
    let clean_query = query.trim();
    if clean_query.is_empty() {
        return Ok(Vec::new());
    }

    let mut url = Url::parse(base_url.trim()).map_err(|e| {
        EngineError::Validation(format!(
            "invalid Google Autocomplete base URL `{base_url}`: {e}"
        ))
    })?;
    url.query_pairs_mut()
        .append_pair("client", "firefox")
        .append_pair("q", clean_query);

    let resp = client.get(url.as_str()).send().await.map_err(|e| {
        EngineError::External(format!("Google Autocomplete HTTP fetch failed: {e}"))
    })?;

    if !resp.status().is_success() {
        return Err(EngineError::External(format!(
            "Google Autocomplete returned HTTP {}",
            resp.status()
        )));
    }

    let body = resp.text().await.map_err(|e| {
        EngineError::External(format!("failed reading Google Autocomplete body: {e}"))
    })?;

    parse_google_autocomplete_json(&body)
}

#[derive(Debug, Deserialize)]
struct GscQueryEntry {
    #[serde(alias = "keyword")]
    query: String,
    #[serde(default)]
    impressions: i64,
}

#[derive(Clone)]
pub struct SerpAndGscMetricsProvider {
    pool: SqlitePool,
    http_client: reqwest::Client,
    loopback_client: reqwest::Client,
    autocomplete_base_url: String,
    autocomplete_enabled: bool,
}

impl SerpAndGscMetricsProvider {
    pub fn new(pool: SqlitePool) -> Self {
        let http_client = reqwest::Client::builder()
            .user_agent("OutWriter/0.1")
            .timeout(Duration::from_secs(6))
            .build()
            .expect("reqwest rustls client should build");
        let loopback_client = reqwest::Client::builder()
            .user_agent("OutWriter/0.1")
            .timeout(Duration::from_secs(6))
            .no_proxy()
            .build()
            .expect("reqwest loopback client should build");
        Self {
            pool,
            http_client,
            loopback_client,
            autocomplete_base_url: DEFAULT_GOOGLE_AUTOCOMPLETE_URL.to_string(),
            autocomplete_enabled: true,
        }
    }

    pub fn with_autocomplete_base_url(mut self, base_url: impl Into<String>) -> Self {
        self.autocomplete_base_url = base_url.into();
        self
    }

    pub fn with_autocomplete_enabled(mut self, enabled: bool) -> Self {
        self.autocomplete_enabled = enabled;
        self
    }

    fn client_for_base_url(&self) -> &reqwest::Client {
        if let Ok(parsed) = Url::parse(&self.autocomplete_base_url)
            && parsed.host_str().is_some_and(|h| {
                h.eq_ignore_ascii_case("localhost")
                    || h == "127.0.0.1"
                    || h == "::1"
                    || h == "[::1]"
            })
        {
            &self.loopback_client
        } else {
            &self.http_client
        }
    }

    async fn lookup_gsc_impressions(
        &self,
        product_id: &str,
        keyword: &str,
    ) -> Result<Option<i64>, EngineError> {
        let target = normalize_phrase(keyword);
        if target.is_empty() {
            return Ok(None);
        }

        let rows = sqlx::query(
            "SELECT top_queries_json FROM gsc_page_metrics WHERE product_id = ?",
        )
        .bind(product_id)
        .fetch_all(&self.pool)
        .await?;

        let mut total_impressions: i64 = 0;
        let mut matched = false;

        for row in rows {
            let raw_json: String = row.try_get("top_queries_json")?;
            if let Ok(entries) = serde_json::from_str::<Vec<GscQueryEntry>>(&raw_json) {
                for entry in entries {
                    if normalize_phrase(&entry.query) == target && entry.impressions > 0 {
                        matched = true;
                        total_impressions = total_impressions.saturating_add(entry.impressions);
                    }
                }
            }
        }

        if matched && total_impressions > 0 {
            Ok(Some(total_impressions))
        } else {
            Ok(None)
        }
    }

    pub async fn evaluate_keyword_with_serp(
        &self,
        product_id: &str,
        keyword: &str,
        serp_results: &[SerpResult],
    ) -> Result<KeywordMetrics, EngineError> {
        let clean_kw = keyword.trim();
        let gsc_impressions = self.lookup_gsc_impressions(product_id, clean_kw).await?;

        let suggestions = if self.autocomplete_enabled {
            fetch_google_autocomplete(
                self.client_for_base_url(),
                &self.autocomplete_base_url,
                clean_kw,
            )
            .await
            .unwrap_or_default()
        } else {
            Vec::new()
        };

        let (search_volume, volume_source, demand_tier) = if let Some(impr) = gsc_impressions {
            let tier = if impr >= 1_000 {
                DemandTier::High
            } else if impr >= 150 {
                DemandTier::Medium
            } else {
                DemandTier::LongTail
            };
            (Some(impr), VolumeSource::Gsc, tier)
        } else {
            let norm_kw = normalize_phrase(clean_kw);
            let word_count = clean_kw.split_whitespace().count();
            let exact_in_top_three = suggestions
                .iter()
                .take(3)
                .any(|s| normalize_phrase(s) == norm_kw);

            let tier = if (exact_in_top_three && word_count <= 4) || suggestions.len() >= 6 {
                DemandTier::High
            } else if !suggestions.is_empty() || word_count <= 3 {
                DemandTier::Medium
            } else {
                DemandTier::LongTail
            };
            (None, VolumeSource::AutocompleteSerp, tier)
        };

        let difficulty = score_serp_difficulty(clean_kw, serp_results);
        let opportunity_score = compute_opportunity_score(demand_tier, search_volume, difficulty);

        Ok(KeywordMetrics {
            keyword: clean_kw.to_string(),
            search_volume,
            demand_tier,
            difficulty,
            opportunity_score,
            volume_source,
            autocomplete_suggestions: suggestions,
        })
    }
}

#[async_trait]
impl KeywordMetricsProvider for SerpAndGscMetricsProvider {
    async fn evaluate_keyword(
        &self,
        product_id: &str,
        keyword: &str,
    ) -> Result<KeywordMetrics, EngineError> {
        self.evaluate_keyword_with_serp(product_id, keyword, &[])
            .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use wiremock::matchers::{method, path, query_param};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    use crate::db::init_pool;
    use crate::db::products::ProductRepo;
    use crate::models::{Product, now_utc_iso};

    #[test]
    fn score_serp_difficulty_stays_in_0_100_and_separates_ugc_from_root_authority() {
        let keyword = "contact enrichment api";

        let ugc_results = vec![
            SerpResult {
                position: 1,
                url: "https://www.reddit.com/r/sales/comments/abc/best_tools_for_leads/".into(),
                title: "What tools are you using for B2B leads in 2026?".into(),
                snippet: "Discussion thread".into(),
            },
            SerpResult {
                position: 2,
                url: "https://www.quora.com/How-do-I-find-prospect-emails".into(),
                title: "How do I find prospect emails cleanly?".into(),
                snippet: "Community answers".into(),
            },
            SerpResult {
                position: 3,
                url: "https://stackoverflow.com/questions/99123/enrich-user-profile-webhook".into(),
                title: "Webhook pipeline for profile lookup".into(),
                snippet: "StackOverflow Q&A".into(),
            },
        ];

        let mixed_blog_results = vec![
            SerpResult {
                position: 1,
                url: "https://acme-data.io/blog/contact-enrichment-guide".into(),
                title: "Contact Enrichment Guide for RevOps Teams".into(),
                snippet: "Overview of enrichment workflows".into(),
            },
            SerpResult {
                position: 2,
                url: "https://growthops.dev/articles/api-enrichment-comparison".into(),
                title: "Comparing API Enrichment Vendors".into(),
                snippet: "Benchmarks".into(),
            },
            SerpResult {
                position: 3,
                url: "https://www.reddit.com/r/revops/comments/xyz/contact_enrichment/".into(),
                title: "Contact enrichment workflow tips".into(),
                snippet: "Reddit thread".into(),
            },
        ];

        let hard_authority_results = vec![
            SerpResult {
                position: 1,
                url: "https://clearbit.com/".into(),
                title: "Contact Enrichment API | Enterprise B2B Data".into(),
                snippet: "Official homepage".into(),
            },
            SerpResult {
                position: 2,
                url: "https://apollo.io/".into(),
                title: "Contact Enrichment API Platform - Apollo".into(),
                snippet: "Root homepage".into(),
            },
            SerpResult {
                position: 3,
                url: "https://www.g2.com/categories/contact-enrichment-api".into(),
                title: "Best Contact Enrichment API Software in 2027 | G2".into(),
                snippet: "G2 category directory".into(),
            },
        ];

        let easy_score = score_serp_difficulty(keyword, &ugc_results);
        let mid_score = score_serp_difficulty(keyword, &mixed_blog_results);
        let hard_score = score_serp_difficulty(keyword, &hard_authority_results);

        assert!(
            easy_score <= 25,
            "expected easy UGC SERP <= 25, got {easy_score}"
        );
        assert!(
            (30..=75).contains(&mid_score),
            "expected mixed blog SERP in 30..=75, got {mid_score}"
        );
        assert!(
            (80..=100).contains(&hard_score),
            "expected exact-title + root-homepage SERP in 80..=100, got {hard_score}"
        );
        assert!(easy_score < mid_score && mid_score < hard_score);

        // Empty SERP fallback stays within 0..=100
        let fallback_short = score_serp_difficulty("crm", &[]);
        let fallback_long = score_serp_difficulty(
            "how much does b2b waterfall email enrichment api cost",
            &[],
        );
        assert!(fallback_long < fallback_short && fallback_short <= 100);

        let easy_signals = collect_serp_signals(keyword, &ugc_results);
        assert!(easy_signals.contains(&SerpSignal::ForumOrUgcDomain));
        assert!(easy_signals.contains(&SerpSignal::WeakTitleOverlap));

        let hard_signals = collect_serp_signals(keyword, &hard_authority_results);
        assert!(hard_signals.contains(&SerpSignal::ExactKeywordInTitle));
        assert!(hard_signals.contains(&SerpSignal::AuthoritativeRootHomepage));
    }

    #[tokio::test]
    async fn autocomplete_and_metrics_provider_use_gsc_impressions_or_null_volume_without_fabrication()
    {
        let parsed = parse_google_autocomplete_json(
            r#"["contact enrichment", ["contact enrichment api", "contact enrichment api pricing", "Contact Enrichment API"]]"#,
        )
        .unwrap();
        assert_eq!(
            parsed,
            vec![
                "contact enrichment api".to_string(),
                "contact enrichment api pricing".to_string()
            ]
        );

        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/complete/search"))
            .and(query_param("client", "firefox"))
            .and(query_param("q", "waterfall email finder"))
            .respond_with(ResponseTemplate::new(200).set_body_string(
                r#"["waterfall email finder", ["waterfall email finder", "waterfall email finder api", "waterfall email finder python"]]"#,
            ))
            .mount(&server)
            .await;

        let dir = tempfile::tempdir().unwrap();
        let pool = init_pool(&dir.path().join("serp.db")).await.unwrap();
        let repo = ProductRepo::new(pool.clone());
        let prod = Product::new_default("AcmeAPI", "https://acmeapi.example");
        repo.create(&prod).await.unwrap();

        sqlx::query(
            "INSERT INTO gsc_page_metrics (
                product_id, page_url, clicks, impressions, ctr, avg_position, top_queries_json, synced_at
            ) VALUES (?, ?, 42, 1800, 0.023, 8.4, ?, ?)",
        )
        .bind(&prod.id)
        .bind("https://acmeapi.example/blog/company-enrichment")
        .bind(r#"[{"query":"company enrichment api","impressions":1450,"clicks":35}]"#)
        .bind(now_utc_iso())
        .execute(&pool)
        .await
        .unwrap();

        let provider: Arc<dyn KeywordMetricsProvider> = Arc::new(
            SerpAndGscMetricsProvider::new(pool.clone())
                .with_autocomplete_base_url(format!("{}/complete/search", server.uri())),
        );

        let gsc_metrics = provider
            .evaluate_keyword(&prod.id, "company enrichment api")
            .await
            .unwrap();
        assert_eq!(gsc_metrics.search_volume, Some(1450));
        assert_eq!(gsc_metrics.volume_source, VolumeSource::Gsc);
        assert_eq!(gsc_metrics.demand_tier, DemandTier::High);
        assert!(gsc_metrics.opportunity_score > 0);

        let free_metrics = provider
            .evaluate_keyword(&prod.id, "waterfall email finder")
            .await
            .unwrap();
        assert_eq!(
            free_metrics.search_volume, None,
            "free/local mode must never fabricate fake search volume integers"
        );
        assert_eq!(free_metrics.volume_source, VolumeSource::AutocompleteSerp);
        assert!(matches!(
            free_metrics.demand_tier,
            DemandTier::High | DemandTier::Medium
        ));
        assert_eq!(free_metrics.autocomplete_suggestions.len(), 3);
    }
}
