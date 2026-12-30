use std::collections::{HashMap, HashSet};
use std::str::FromStr;
use std::sync::{Arc, LazyLock};
use std::time::Duration;

use regex::Regex;
use serde::{Deserialize, Serialize};
use crate::sqlx::sqlite::SqliteRow;
use crate::sqlx::{self, Row, SqlitePool};
use url::Url;

use crate::EngineError;
use crate::db::products::ProductRepo;
use crate::knowledge::facts::KnowledgeService;
use crate::models::{
    AiCitationQuestion, AiCitationRun, CitationEngine, Competitor, KnowledgeFact, Product,
    TargetAudience, new_uuid_v7, now_utc_iso,
};
use crate::providers::cli::{CliKind, CliRequest, CliRunner, StageRole};

const CITATION_STAGE_TIMEOUT_SECS: u64 = 180;

static RAW_URL_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"https?://[^\s<>"]+"#).expect("valid URL regex"));

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EngineRunCell {
    pub run_id: String,
    pub engine: CitationEngine,
    pub named_product: bool,
    pub competitors_named: Vec<String>,
    pub cited_urls: Vec<String>,
    pub checked_at: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct QuestionCitationRow {
    pub question_id: String,
    pub question: String,
    pub persona: Option<String>,
    pub enabled: bool,
    pub claude: Option<EngineRunCell>,
    pub codex: Option<EngineRunCell>,
    pub gemini: Option<EngineRunCell>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EngineShareSummary {
    pub engine: CitationEngine,
    pub total_runs: usize,
    pub mentions_count: usize,
    pub mention_rate: f64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CitedListicleEntry {
    pub url: String,
    pub domain: String,
    pub engines: Vec<CitationEngine>,
    pub citation_count: usize,
    pub product_mentioned_in_same_run: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CitationSummaryMatrix {
    pub product_id: String,
    pub total_questions: usize,
    pub rows: Vec<QuestionCitationRow>,
    pub per_engine: Vec<EngineShareSummary>,
    pub cited_listicles: Vec<CitedListicleEntry>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CitationAnalysis {
    pub named_product: bool,
    pub competitors_named: Vec<String>,
    pub cited_urls: Vec<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(untagged)]
enum PreparedQuestionItem {
    Object {
        question: String,
        #[serde(default)]
        persona: Option<String>,
    },
    Plain(String),
}

#[derive(Debug, Deserialize)]
struct WrappedQuestionsPayload {
    #[serde(alias = "items")]
    questions: Vec<PreparedQuestionItem>,
}

pub(crate) fn row_to_citation_question(row: &SqliteRow) -> Result<AiCitationQuestion, EngineError> {
    Ok(AiCitationQuestion {
        id: row.try_get("id")?,
        product_id: row.try_get("product_id")?,
        question: row.try_get("question")?,
        persona: row.try_get("persona")?,
        enabled: row.try_get::<i64, _>("enabled")? != 0,
        created_at: row.try_get("created_at")?,
        updated_at: row.try_get("updated_at")?,
    })
}

pub(crate) fn row_to_citation_run(row: &SqliteRow) -> Result<AiCitationRun, EngineError> {
    let engine_raw: String = row.try_get("engine")?;
    Ok(AiCitationRun {
        id: row.try_get("id")?,
        question_id: row.try_get("question_id")?,
        product_id: row.try_get("product_id")?,
        engine: CitationEngine::from_str(&engine_raw)?,
        named_product: row.try_get::<i64, _>("named_product")? != 0,
        competitors_named_json: row.try_get("competitors_named_json")?,
        cited_urls_json: row.try_get("cited_urls_json")?,
        answer_text: row.try_get("answer_text")?,
        checked_at: row.try_get("checked_at")?,
    })
}

fn normalize_domain(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let host = if trimmed.contains("://") {
        Url::parse(trimmed)
            .ok()
            .and_then(|u| u.host_str().map(str::to_ascii_lowercase))?
    } else {
        trimmed
            .split('/')
            .next()?
            .split(':')
            .next()?
            .trim()
            .to_ascii_lowercase()
    };
    let clean = host
        .strip_prefix("www.")
        .unwrap_or(&host)
        .trim_end_matches('.')
        .to_string();
    (!clean.is_empty()).then_some(clean)
}

fn host_matches_domain(host: &str, domain: &str) -> bool {
    let clean_host = host
        .trim()
        .to_ascii_lowercase()
        .strip_prefix("www.")
        .map(ToOwned::to_owned)
        .unwrap_or_else(|| host.trim().to_ascii_lowercase());
    let clean_host = clean_host.trim_end_matches('.');
    clean_host == domain
        || (clean_host.len() > domain.len()
            && clean_host.ends_with(domain)
            && clean_host.as_bytes()[clean_host.len() - domain.len() - 1] == b'.')
}

fn text_mentions_name_or_domain(text: &str, name: &str, domain_or_url: &str) -> bool {
    let clean_name = name.trim();
    if !clean_name.is_empty() {
        let pat = format!(
            r"(?i)(?:^|[^A-Za-z0-9]){}(?:$|[^A-Za-z0-9])",
            regex::escape(clean_name)
        );
        if let Ok(re) = Regex::new(&pat)
            && re.is_match(text)
        {
            return true;
        }
    }

    if let Some(domain) = normalize_domain(domain_or_url) {
        let pat = format!(
            r"(?i)(?:^|[^A-Za-z0-9.-])(?:[A-Za-z0-9-]+\.)*{}(?:$|[^A-Za-z0-9-])",
            regex::escape(&domain)
        );
        if let Ok(re) = Regex::new(&pat)
            && re.is_match(text)
        {
            return true;
        }
    }

    false
}

fn trim_prose_url_punctuation(raw: &str) -> &str {
    let mut s = raw;
    loop {
        if let Some(stripped) = s.strip_suffix([
            '.', ',', ';', ':', '!', '?', '\'', '"', '>', ']', '}', '`', '*',
        ]) {
            s = stripped;
            continue;
        }
        if let Some(stripped) = s.strip_suffix(')')
            && s.matches(')').count() > s.matches('(').count()
        {
            s = stripped;
            continue;
        }
        break;
    }
    s
}

pub fn extract_third_party_urls(text: &str, own_website_url: &str) -> Vec<String> {
    let own_domain = normalize_domain(own_website_url);
    let mut seen = HashSet::new();
    let mut urls = Vec::new();

    for mat in RAW_URL_RE.find_iter(text) {
        let candidate = trim_prose_url_punctuation(mat.as_str());
        let Ok(mut parsed) = Url::parse(candidate) else {
            continue;
        };
        if !matches!(parsed.scheme(), "http" | "https") {
            continue;
        }
        let Some(host) = parsed.host_str().map(str::to_ascii_lowercase) else {
            continue;
        };
        if let Some(ref own) = own_domain
            && host_matches_domain(&host, own)
        {
            continue;
        }

        parsed.set_fragment(None);
        let canonical = parsed.to_string();
        let dedup_key = canonical.to_ascii_lowercase();
        if seen.insert(dedup_key) {
            urls.push(canonical);
        }
    }

    urls
}

pub fn analyze_citation_answer(
    answer_text: &str,
    product: &Product,
    competitors: &[Competitor],
) -> CitationAnalysis {
    let named_product =
        text_mentions_name_or_domain(answer_text, &product.name, &product.website_url);

    let mut seen_comp = HashSet::new();
    let mut competitors_named = Vec::new();
    for comp in competitors {
        if text_mentions_name_or_domain(answer_text, &comp.name, &comp.domain) {
            let clean = comp.name.trim();
            if !clean.is_empty() && seen_comp.insert(clean.to_ascii_lowercase()) {
                competitors_named.push(clean.to_string());
            }
        }
    }
    competitors_named.sort();

    let cited_urls = extract_third_party_urls(answer_text, &product.website_url);

    CitationAnalysis {
        named_product,
        competitors_named,
        cited_urls,
    }
}

fn parse_prepared_questions_json(raw: &str) -> Result<Vec<(String, Option<String>)>, EngineError> {
    let trimmed = raw.trim();
    let mut slices = vec![trimmed];

    let mut rest = trimmed;
    while let Some(fence_start) = rest.find("```") {
        let after_ticks = &rest[fence_start + 3..];
        let body_start = after_ticks.find('\n').map(|i| i + 1).unwrap_or(0);
        let after_header = &after_ticks[body_start..];
        if let Some(fence_end) = after_header.find("```") {
            let block = after_header[..fence_end].trim();
            if !block.is_empty() {
                slices.push(block);
            }
            rest = &after_header[fence_end + 3..];
        } else {
            break;
        }
    }
    if let (Some(lb), Some(rb)) = (trimmed.find('['), trimmed.rfind(']'))
        && lb < rb
    {
        slices.push(&trimmed[lb..=rb]);
    }
    if let (Some(lb), Some(rb)) = (trimmed.find('{'), trimmed.rfind('}'))
        && lb < rb
    {
        slices.push(&trimmed[lb..=rb]);
    }

    for slice in slices {
        let items: Option<Vec<PreparedQuestionItem>> = serde_json::from_str(slice)
            .ok()
            .or_else(|| {
                serde_json::from_str::<WrappedQuestionsPayload>(slice)
                    .ok()
                    .map(|w| w.questions)
            });

        if let Some(parsed_items) = items {
            let mut out = Vec::new();
            for item in parsed_items {
                match item {
                    PreparedQuestionItem::Object { question, persona } => {
                        let q = question.trim().to_string();
                        if !q.is_empty() {
                            let p = persona
                                .map(|s| s.trim().to_string())
                                .filter(|s| !s.is_empty());
                            out.push((q, p));
                        }
                    }
                    PreparedQuestionItem::Plain(question) => {
                        let q = question.trim().to_string();
                        if !q.is_empty() {
                            out.push((q, None));
                        }
                    }
                }
            }
            if !out.is_empty() {
                return Ok(out);
            }
        }
    }

    Err(EngineError::Validation(
        "failed to parse buyer citation questions JSON from CLI output".to_string(),
    ))
}

fn engine_order_index(engine: CitationEngine) -> u8 {
    match engine {
        CitationEngine::Claude => 0,
        CitationEngine::Codex => 1,
        CitationEngine::Gemini => 2,
    }
}

const ALL_CITATION_ENGINES: [(CliKind, CitationEngine); 3] = [
    (CliKind::Claude, CitationEngine::Claude),
    (CliKind::Codex, CitationEngine::Codex),
    (CliKind::Gemini, CitationEngine::Gemini),
];

#[derive(Clone)]
pub struct CitationService {
    pool: SqlitePool,
    cli_runner: Arc<dyn CliRunner>,
}

impl CitationService {
    pub fn new(pool: SqlitePool, cli_runner: Arc<dyn CliRunner>) -> Self {
        Self { pool, cli_runner }
    }

    pub async fn prepare_questions(
        &self,
        product_id: &str,
    ) -> Result<Vec<AiCitationQuestion>, EngineError> {
        let repo = ProductRepo::new(self.pool.clone());
        let product = repo.get(product_id).await?;
        let audiences = repo.list_target_audiences(&product.id).await?;
        let competitors = repo.list_competitors(&product.id).await?;
        let facts = KnowledgeService::new(self.pool.clone(), self.cli_runner.clone())
            .list_facts(&product.id, None, true)
            .await?;

        let prompt = build_prepare_questions_prompt(&product, &audiences, &competitors, &facts);
        let resp = self
            .cli_runner
            .run(CliRequest {
                role: StageRole::KeywordChat,
                prompt,
                allow_web_search: false,
                timeout: Duration::from_secs(CITATION_STAGE_TIMEOUT_SECS),
            })
            .await?;

        let candidates = parse_prepared_questions_json(&resp.text)?;
        let existing = self.list_questions(&product.id).await?;
        let mut seen: HashSet<String> = existing
            .iter()
            .map(|q| q.question.trim().to_lowercase())
            .collect();

        for (question, persona) in candidates {
            let norm = question.trim().to_lowercase();
            if !norm.is_empty() && seen.insert(norm) {
                self.add_question(&product.id, &question, persona.as_deref())
                    .await?;
            }
        }

        self.list_questions(&product.id).await
    }

    pub async fn add_question(
        &self,
        product_id: &str,
        question: &str,
        persona: Option<&str>,
    ) -> Result<AiCitationQuestion, EngineError> {
        ProductRepo::new(self.pool.clone()).get(product_id).await?;
        let clean_question = question
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        if clean_question.is_empty() {
            return Err(EngineError::Validation(
                "citation question must not be empty".to_string(),
            ));
        }

        let clean_persona = persona
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned);
        let id = new_uuid_v7();
        let now = now_utc_iso();

        sqlx::query(
            "INSERT INTO ai_citation_questions (
                id, product_id, question, persona, enabled, created_at, updated_at
            ) VALUES (?, ?, ?, ?, 1, ?, ?)",
        )
        .bind(&id)
        .bind(product_id.trim())
        .bind(&clean_question)
        .bind(&clean_persona)
        .bind(&now)
        .bind(&now)
        .execute(&self.pool)
        .await?;

        self.get_question(&id).await
    }

    pub async fn get_question(&self, question_id: &str) -> Result<AiCitationQuestion, EngineError> {
        let row = sqlx::query("SELECT * FROM ai_citation_questions WHERE id = ?")
            .bind(question_id.trim())
            .fetch_optional(&self.pool)
            .await?
            .ok_or_else(|| {
                EngineError::NotFound(format!("citation question not found: {question_id}"))
            })?;

        row_to_citation_question(&row)
    }

    pub async fn toggle_question(
        &self,
        question_id: &str,
        enabled: bool,
    ) -> Result<AiCitationQuestion, EngineError> {
        let now = now_utc_iso();
        let res = sqlx::query(
            "UPDATE ai_citation_questions SET enabled = ?, updated_at = ? WHERE id = ?",
        )
        .bind(i64::from(enabled))
        .bind(&now)
        .bind(question_id.trim())
        .execute(&self.pool)
        .await?;

        if res.rows_affected() == 0 {
            return Err(EngineError::NotFound(format!(
                "citation question not found: {question_id}"
            )));
        }

        self.get_question(question_id).await
    }

    pub async fn list_questions(
        &self,
        product_id: &str,
    ) -> Result<Vec<AiCitationQuestion>, EngineError> {
        let rows = sqlx::query(
            "SELECT * FROM ai_citation_questions
             WHERE product_id = ?
             ORDER BY created_at ASC, id ASC",
        )
        .bind(product_id.trim())
        .fetch_all(&self.pool)
        .await?;

        rows.iter().map(row_to_citation_question).collect()
    }

    pub async fn delete_question(&self, question_id: &str) -> Result<(), EngineError> {
        let res = sqlx::query("DELETE FROM ai_citation_questions WHERE id = ?")
            .bind(question_id.trim())
            .execute(&self.pool)
            .await?;

        if res.rows_affected() == 0 {
            return Err(EngineError::NotFound(format!(
                "citation question not found: {question_id}"
            )));
        }
        Ok(())
    }

    pub async fn run_question_across_engines(
        &self,
        question_id: &str,
    ) -> Result<Vec<AiCitationRun>, EngineError> {
        let question = self.get_question(question_id).await?;
        let repo = ProductRepo::new(self.pool.clone());
        let product = repo.get(&question.product_id).await?;
        let competitors = repo.list_competitors(&product.id).await?;

        self.execute_question_on_three_engines(&question, &product, &competitors)
            .await
    }

    pub async fn run_all_three_engines(
        &self,
        product_id: &str,
    ) -> Result<Vec<AiCitationRun>, EngineError> {
        let repo = ProductRepo::new(self.pool.clone());
        let product = repo.get(product_id).await?;
        let competitors = repo.list_competitors(&product.id).await?;
        let questions: Vec<AiCitationQuestion> = self
            .list_questions(&product.id)
            .await?
            .into_iter()
            .filter(|q| q.enabled)
            .collect();

        if questions.is_empty() {
            return Ok(Vec::new());
        }

        let mut all_runs = Vec::with_capacity(questions.len() * 3);
        let mut errors = Vec::new();

        for question in &questions {
            match self
                .execute_question_on_three_engines(question, &product, &competitors)
                .await
            {
                Ok(runs) => all_runs.extend(runs),
                Err(err) => errors.push(err.to_string()),
            }
        }

        if all_runs.is_empty() && !errors.is_empty() {
            return Err(EngineError::External(format!(
                "all AI citation runs failed: {}",
                errors.join("; ")
            )));
        }

        Ok(all_runs)
    }

    async fn execute_question_on_three_engines(
        &self,
        question: &AiCitationQuestion,
        product: &Product,
        competitors: &[Competitor],
    ) -> Result<Vec<AiCitationRun>, EngineError> {
        let prompt = build_buyer_citation_query_prompt(&question.question, product);
        let mut saved_runs = Vec::with_capacity(3);
        let mut engine_errors = Vec::new();

        for (cli_kind, citation_engine) in ALL_CITATION_ENGINES {
            let req = CliRequest {
                role: StageRole::SerpResearch,
                prompt: prompt.clone(),
                allow_web_search: true,
                timeout: Duration::from_secs(CITATION_STAGE_TIMEOUT_SECS),
            };

            match self.cli_runner.run_for_provider(cli_kind, req).await {
                Ok(resp) => {
                    let analysis = analyze_citation_answer(&resp.text, product, competitors);
                    let run = AiCitationRun {
                        id: new_uuid_v7(),
                        question_id: question.id.clone(),
                        product_id: product.id.clone(),
                        engine: citation_engine,
                        named_product: analysis.named_product,
                        competitors_named_json: serde_json::to_string(&analysis.competitors_named)?,
                        cited_urls_json: serde_json::to_string(&analysis.cited_urls)?,
                        answer_text: resp.text,
                        checked_at: now_utc_iso(),
                    };

                    sqlx::query(
                        "INSERT INTO ai_citation_runs (
                            id, question_id, product_id, engine, named_product,
                            competitors_named_json, cited_urls_json, answer_text, checked_at
                        ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)",
                    )
                    .bind(&run.id)
                    .bind(&run.question_id)
                    .bind(&run.product_id)
                    .bind(run.engine.as_str())
                    .bind(i64::from(run.named_product))
                    .bind(&run.competitors_named_json)
                    .bind(&run.cited_urls_json)
                    .bind(&run.answer_text)
                    .bind(&run.checked_at)
                    .execute(&self.pool)
                    .await?;

                    saved_runs.push(run);
                }
                Err(err) => {
                    engine_errors.push(format!("{cli_kind}: {err}"));
                }
            }
        }

        if saved_runs.is_empty() {
            return Err(EngineError::External(format!(
                "all 3 CLI engines failed for citation question '{}': {}",
                question.id,
                engine_errors.join("; ")
            )));
        }

        Ok(saved_runs)
    }

    pub async fn list_runs(&self, product_id: &str) -> Result<Vec<AiCitationRun>, EngineError> {
        let rows = sqlx::query(
            "SELECT * FROM ai_citation_runs
             WHERE product_id = ?
             ORDER BY checked_at DESC, id DESC",
        )
        .bind(product_id.trim())
        .fetch_all(&self.pool)
        .await?;

        rows.iter().map(row_to_citation_run).collect()
    }

    pub async fn summary_matrix(
        &self,
        product_id: &str,
    ) -> Result<CitationSummaryMatrix, EngineError> {
        let product = ProductRepo::new(self.pool.clone()).get(product_id).await?;
        let own_domain = normalize_domain(&product.website_url);
        let questions = self.list_questions(&product.id).await?;
        let all_runs = self.list_runs(&product.id).await?;

        // `all_runs` is ordered `checked_at DESC, id DESC`, so the first entry per `(question_id, engine)` is the latest.
        let mut latest_by_key: HashMap<(String, CitationEngine), &AiCitationRun> = HashMap::new();
        for run in &all_runs {
            latest_by_key
                .entry((run.question_id.clone(), run.engine))
                .or_insert(run);
        }

        let mut engine_totals: HashMap<CitationEngine, (usize, usize)> = HashMap::from([
            (CitationEngine::Claude, (0, 0)),
            (CitationEngine::Codex, (0, 0)),
            (CitationEngine::Gemini, (0, 0)),
        ]);

        struct ListicleAcc {
            url: String,
            domain: String,
            engines: HashSet<CitationEngine>,
            citation_count: usize,
            product_mentioned_in_same_run: bool,
        }
        let mut listicle_map: HashMap<String, ListicleAcc> = HashMap::new();

        let mut rows = Vec::with_capacity(questions.len());
        for q in &questions {
            let mut build_cell = |engine: CitationEngine| -> Option<EngineRunCell> {
                let run = latest_by_key.get(&(q.id.clone(), engine)).copied()?;
                let competitors_named: Vec<String> =
                    serde_json::from_str(&run.competitors_named_json).unwrap_or_default();
                let raw_urls: Vec<String> =
                    serde_json::from_str(&run.cited_urls_json).unwrap_or_default();

                let mut filtered_urls = Vec::new();
                let mut seen_in_run = HashSet::new();
                for raw_url in raw_urls {
                    let Ok(mut parsed) = Url::parse(raw_url.trim()) else {
                        continue;
                    };
                    let Some(host) = parsed.host_str().map(str::to_ascii_lowercase) else {
                        continue;
                    };
                    if let Some(ref own) = own_domain
                        && host_matches_domain(&host, own)
                    {
                        continue;
                    }
                    parsed.set_fragment(None);
                    let canonical = parsed.to_string();
                    let key = canonical.to_ascii_lowercase();
                    if seen_in_run.insert(key.clone()) {
                        let domain = host
                            .strip_prefix("www.")
                            .unwrap_or(&host)
                            .trim_end_matches('.')
                            .to_string();
                        let acc = listicle_map.entry(key).or_insert_with(|| ListicleAcc {
                            url: canonical.clone(),
                            domain,
                            engines: HashSet::new(),
                            citation_count: 0,
                            product_mentioned_in_same_run: false,
                        });
                        acc.engines.insert(engine);
                        acc.citation_count += 1;
                        if run.named_product {
                            acc.product_mentioned_in_same_run = true;
                        }
                        filtered_urls.push(canonical);
                    }
                }

                if let Some((total, mentions)) = engine_totals.get_mut(&engine) {
                    *total += 1;
                    if run.named_product {
                        *mentions += 1;
                    }
                }

                Some(EngineRunCell {
                    run_id: run.id.clone(),
                    engine,
                    named_product: run.named_product,
                    competitors_named,
                    cited_urls: filtered_urls,
                    checked_at: run.checked_at.clone(),
                })
            };

            rows.push(QuestionCitationRow {
                question_id: q.id.clone(),
                question: q.question.clone(),
                persona: q.persona.clone(),
                enabled: q.enabled,
                claude: build_cell(CitationEngine::Claude),
                codex: build_cell(CitationEngine::Codex),
                gemini: build_cell(CitationEngine::Gemini),
            });
        }

        let per_engine = [
            CitationEngine::Claude,
            CitationEngine::Codex,
            CitationEngine::Gemini,
        ]
        .into_iter()
        .map(|engine| {
            let (total_runs, mentions_count) = engine_totals.get(&engine).copied().unwrap_or((0, 0));
            let mention_rate = if total_runs > 0 {
                mentions_count as f64 / total_runs as f64
            } else {
                0.0
            };
            EngineShareSummary {
                engine,
                total_runs,
                mentions_count,
                mention_rate,
            }
        })
        .collect();

        let mut cited_listicles: Vec<CitedListicleEntry> = listicle_map
            .into_values()
            .map(|acc| {
                let mut engines: Vec<CitationEngine> = acc.engines.into_iter().collect();
                engines.sort_by_key(|e| engine_order_index(*e));
                CitedListicleEntry {
                    url: acc.url,
                    domain: acc.domain,
                    engines,
                    citation_count: acc.citation_count,
                    product_mentioned_in_same_run: acc.product_mentioned_in_same_run,
                }
            })
            .collect();

        cited_listicles.sort_by(|a, b| {
            b.citation_count
                .cmp(&a.citation_count)
                .then_with(|| a.url.cmp(&b.url))
        });

        Ok(CitationSummaryMatrix {
            product_id: product.id,
            total_questions: questions.len(),
            rows,
            per_engine,
            cited_listicles,
        })
    }
}

fn build_prepare_questions_prompt(
    product: &Product,
    audiences: &[TargetAudience],
    competitors: &[Competitor],
    facts: &[KnowledgeFact],
) -> String {
    let audience_block = if audiences.is_empty() {
        "- General B2B buyers evaluating tools in this category".to_string()
    } else {
        audiences
            .iter()
            .map(|a| format!("- {}: {}", a.persona_name, a.description))
            .collect::<Vec<_>>()
            .join("\n")
    };

    let comp_block = if competitors.is_empty() {
        "None specified".to_string()
    } else {
        competitors
            .iter()
            .map(|c| format!("{} ({})", c.name, c.domain))
            .collect::<Vec<_>>()
            .join(", ")
    };

    let facts_block = facts
        .iter()
        .take(25)
        .map(|f| format!("- [{}] {}", f.category.as_str(), f.claim_text))
        .collect::<Vec<_>>()
        .join("\n");

    format!(
        "Generate 8 high-intent buyer evaluation questions that prospective customers ask AI assistants \
         (Claude, ChatGPT/Codex, Gemini) right before choosing a solution in the same category as {} ({}).\n\n\
         Important: Write category/problem-first buyer questions (e.g. \"What are the best ... for ...?\"), \
         NOT branded navigational questions that already force-mention {}.\n\n\
         ## Product Context\n\
         - Description: {}\n\
         - Country/Language: {} / {}\n\
         - Competitors: {}\n\n\
         ## Target Personas\n\
         {}\n\n\
         ## Verified Capabilities\n\
         {}\n\n\
         Return ONLY a JSON array of objects:\n\
         [\n\
           {{ \"question\": \"What are the best ...?\", \"persona\": \"Persona Name\" }}\n\
         ]",
        product.name,
        product.website_url,
        product.name,
        product.description_md,
        product.country,
        product.language,
        comp_block,
        audience_block,
        facts_block
    )
}

fn build_buyer_citation_query_prompt(question: &str, product: &Product) -> String {
    format!(
        "Answer the following buyer research question using live web search ({} market, `{}` language). \
         Name specific products/vendors that best fit the question, explain concrete trade-offs, \
         and include full `https://` source URLs (including third-party comparison articles, reviews, and listicles you consulted).\n\n\
         Question: {}",
        product.country, product.language, question
    )
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use async_trait::async_trait;
    use serde_json::json;
    use tokio::sync::mpsc;

    use super::*;
    use crate::OutWriterEngine;
    use crate::db::init_pool;
    use crate::models::{Competitor, Product, TargetAudience, new_uuid_v7, now_utc_iso};
    use crate::providers::cli::{CliKind, CliRequest, CliResponse, CliRunner, CliStreamEvent};
    use crate::secrets::Vault;

    struct MockThreeEngineCli {
        calls: Mutex<Vec<(Option<CliKind>, bool)>>,
        fail_codex: bool,
    }

    #[async_trait]
    impl CliRunner for MockThreeEngineCli {
        async fn run(&self, req: CliRequest) -> Result<CliResponse, EngineError> {
            self.calls
                .lock()
                .unwrap()
                .push((None, req.allow_web_search));
            Ok(CliResponse {
                provider: CliKind::Claude,
                text: json!([
                    {
                        "question": "What are the best B2B contact enrichment APIs for RevOps teams?",
                        "persona": "GTM Engineers"
                    },
                    {
                        "question": "Which enrichment API has the highest email hit rate?",
                        "persona": "Sales Ops"
                    }
                ])
                .to_string(),
                duration_ms: 25,
            })
        }

        async fn run_for_provider(
            &self,
            provider: CliKind,
            req: CliRequest,
        ) -> Result<CliResponse, EngineError> {
            self.calls
                .lock()
                .unwrap()
                .push((Some(provider), req.allow_web_search));

            if provider == CliKind::Codex && self.fail_codex {
                return Err(EngineError::NotFound(
                    "codex CLI binary not found".to_string(),
                ));
            }

            let text = match provider {
                CliKind::Claude => {
                    "Top picks include **acmeapi** (https://acmeapi.example/docs) and Apollo. \
                     See [Best Enrichment APIs](https://zapier.com/blog/best-enrichment-apis/) \
                     and https://www.g2.com/categories/data-enrichment."
                }
                CliKind::Codex => {
                    "Teams compare Clearbit (clearbit.com) and apollo.io. \
                     Read https://zapier.com/blog/best-enrichment-apis/ for benchmarks."
                }
                CliKind::Gemini => {
                    "AcmeAPI and Clearbit lead latency benchmarks. \
                     Sources: https://zapier.com/blog/best-enrichment-apis/#top and (https://revops.io/guides/enrichment-listicle)."
                }
                CliKind::LocalModel => {
                    "AcmeAPI and Clearbit are popular enrichment options."
                }
            };

            Ok(CliResponse {
                provider,
                text: text.to_string(),
                duration_ms: 35,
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

    #[test]
    fn url_extraction_preserves_balanced_parentheses_and_excludes_own_domain_and_subdomains() {
        let answer = "Compare https://docs.acmeapi.example/v1/enrich, \
                      https://en.wikipedia.org/wiki/API_(software), \
                      and [G2 Listicle](https://www.g2.com/categories/data-enrichment?ref=ai#leaders).";
        let urls = extract_third_party_urls(answer, "https://acmeapi.example");
        assert_eq!(
            urls,
            vec![
                "https://en.wikipedia.org/wiki/API_(software)".to_string(),
                "https://www.g2.com/categories/data-enrichment?ref=ai".to_string(),
            ]
        );
    }

    #[tokio::test]
    async fn citation_service_runs_all_three_engines_with_web_search_extracts_mentions_and_third_party_listicles()
    {
        let dir = tempfile::tempdir().unwrap();
        let pool = init_pool(&dir.path().join("citations.db")).await.unwrap();
        let vault = Vault::new_file(dir.path().join("secrets.vault"), b"cit-key");
        let mock_cli = Arc::new(MockThreeEngineCli {
            calls: Mutex::new(Vec::new()),
            fail_codex: false,
        });

        let engine = OutWriterEngine::new(pool.clone(), vault).with_cli_runner(mock_cli.clone());

        let product = Product::new_default("AcmeAPI", "https://acmeapi.example");
        engine.products().create(&product).await.unwrap();

        for (name, domain) in [("Apollo", "apollo.io"), ("Clearbit", "clearbit.com")] {
            engine
                .products()
                .upsert_competitor(&Competitor {
                    id: new_uuid_v7(),
                    product_id: product.id.clone(),
                    name: name.to_string(),
                    domain: domain.to_string(),
                    created_at: now_utc_iso(),
                    updated_at: now_utc_iso(),
                })
                .await
                .unwrap();
        }
        engine
            .products()
            .upsert_target_audience(&TargetAudience {
                id: new_uuid_v7(),
                product_id: product.id.clone(),
                persona_name: "GTM Engineers".to_string(),
                description: "Engineers automating outbound enrichment".to_string(),
                created_at: now_utc_iso(),
                updated_at: now_utc_iso(),
            })
            .await
            .unwrap();

        // 1. prepare_questions generates & deduplicates buyer questions
        let prepared = engine
            .citations()
            .prepare_questions(&product.id)
            .await
            .unwrap();
        assert_eq!(prepared.len(), 2);
        // Calling prepare_questions again deduplicates existing questions
        let prepared_again = engine
            .citations()
            .prepare_questions(&product.id)
            .await
            .unwrap();
        assert_eq!(prepared_again.len(), 2);

        // Disable second question so run_all_three_engines runs only enabled questions (1 * 3 = 3 runs)
        engine
            .citations()
            .toggle_question(&prepared[1].id, false)
            .await
            .unwrap();

        // 2. run_all_three_engines invokes Claude, Codex, and Gemini all with allow_web_search = true
        let runs = engine
            .citations()
            .run_all_three_engines(&product.id)
            .await
            .unwrap();
        assert_eq!(runs.len(), 3);

        {
            let recorded = mock_cli.calls.lock().unwrap();
            let provider_calls: Vec<(CliKind, bool)> = recorded
                .iter()
                .filter_map(|(k, web)| k.map(|kind| (kind, *web)))
                .collect();
            assert_eq!(
                provider_calls,
                vec![
                    (CliKind::Claude, true),
                    (CliKind::Codex, true),
                    (CliKind::Gemini, true),
                ]
            );
        }

        let claude_run = runs
            .iter()
            .find(|r| r.engine == CitationEngine::Claude)
            .unwrap();
        assert!(
            claude_run.named_product,
            "case-insensitive 'acmeapi' should match"
        );
        let claude_comps: Vec<String> =
            serde_json::from_str(&claude_run.competitors_named_json).unwrap();
        assert_eq!(claude_comps, vec!["Apollo".to_string()]);
        let claude_urls: Vec<String> = serde_json::from_str(&claude_run.cited_urls_json).unwrap();
        assert!(
            !claude_urls.iter().any(|u| u.contains("acmeapi.example")),
            "own domain acmeapi.example must be excluded from third-party cited_urls_json: {claude_urls:?}"
        );
        assert_eq!(claude_urls.len(), 2);

        let codex_run = runs
            .iter()
            .find(|r| r.engine == CitationEngine::Codex)
            .unwrap();
        assert!(!codex_run.named_product);
        let codex_comps: Vec<String> =
            serde_json::from_str(&codex_run.competitors_named_json).unwrap();
        assert_eq!(
            codex_comps,
            vec!["Apollo".to_string(), "Clearbit".to_string()]
        );

        // 3. summary_matrix aggregates per-engine share and deduplicated third-party listicles
        let matrix = engine
            .citations()
            .summary_matrix(&product.id)
            .await
            .unwrap();
        assert_eq!(matrix.total_questions, 2);
        assert_eq!(matrix.rows.len(), 2);
        assert!(matrix.rows[0].claude.as_ref().unwrap().named_product);
        assert!(!matrix.rows[0].codex.as_ref().unwrap().named_product);
        assert!(matrix.rows[0].gemini.as_ref().unwrap().named_product);

        let claude_share = matrix
            .per_engine
            .iter()
            .find(|s| s.engine == CitationEngine::Claude)
            .unwrap();
        assert_eq!(claude_share.total_runs, 1);
        assert_eq!(claude_share.mentions_count, 1);
        assert!((claude_share.mention_rate - 1.0).abs() < 1e-6);

        let codex_share = matrix
            .per_engine
            .iter()
            .find(|s| s.engine == CitationEngine::Codex)
            .unwrap();
        assert_eq!(codex_share.total_runs, 1);
        assert_eq!(codex_share.mentions_count, 0);

        // Top cited listicle is zapier.com/blog/best-enrichment-apis/ cited across all 3 engines
        assert!(!matrix.cited_listicles.is_empty());
        let top_listicle = &matrix.cited_listicles[0];
        assert_eq!(
            top_listicle.url,
            "https://zapier.com/blog/best-enrichment-apis/"
        );
        assert_eq!(top_listicle.domain, "zapier.com");
        assert_eq!(top_listicle.citation_count, 3);
        assert_eq!(top_listicle.engines.len(), 3);
        assert!(top_listicle.product_mentioned_in_same_run);
        assert!(
            !matrix
                .cited_listicles
                .iter()
                .any(|e| e.domain.contains("acmeapi.example"))
        );

        // 4. Verify graceful degradation when 1 CLI (Codex) is missing on a machine
        let partial_cli = Arc::new(MockThreeEngineCli {
            calls: Mutex::new(Vec::new()),
            fail_codex: true,
        });
        let engine_partial = OutWriterEngine::new(
            pool.clone(),
            Vault::new_file(dir.path().join("secrets2.vault"), b"cit-key"),
        )
        .with_cli_runner(partial_cli);

        let q3 = engine_partial
            .citations()
            .add_question(
                &product.id,
                "Best waterfall email enrichment API?",
                Some("RevOps"),
            )
            .await
            .unwrap();
        let partial_runs = engine_partial
            .citations()
            .run_question_across_engines(&q3.id)
            .await
            .unwrap();
        assert_eq!(
            partial_runs.len(),
            2,
            "Claude and Gemini runs should succeed even when Codex is unavailable"
        );

        // Delete question removes question + cascaded runs cleanly
        engine_partial
            .citations()
            .delete_question(&q3.id)
            .await
            .unwrap();
        assert_eq!(
            engine_partial
                .citations()
                .list_questions(&product.id)
                .await
                .unwrap()
                .len(),
            2
        );
    }
}
