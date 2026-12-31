use std::str::FromStr;
use std::sync::{Arc, LazyLock};
use std::time::Duration;

use regex::Regex;
use serde::{Deserialize, Serialize};
use crate::sqlx::sqlite::SqliteRow;
use crate::sqlx::{self, Row, SqlitePool};
use tokio::sync::mpsc;

use crate::EngineError;
use crate::articles::html::{compile_article_html, extract_youtube_video_id};
use crate::articles::scorer::{CheckScore, ScoreInput, SeoScoreReport, score_article};
use crate::articles::slop::{SlopLintReport, build_slop_edit_prompt, lint_slop};
use crate::db::products::ProductRepo;
use crate::keywords::chat::row_to_scheduled_keyword;
use crate::keywords::links::LinkTargetService;
use crate::knowledge::facts::KnowledgeService;
use crate::models::{
    Article, ArticleRevision, ArticleStatus, Competitor, ImagePresetKind, JobRun, JobRunState,
    KnowledgeFact, LinkTarget, Product, ScheduledKeyword, TargetLength, new_uuid_v7, now_utc_iso,
};
use crate::providers::assets::{AssetStore, S3AssetStoreConfig, S3CompatibleAssetStore};
use crate::providers::cli::{CliRequest, CliRunner, StageRole};
use crate::providers::images::{CoverImageRequest, ImageProvider};
use crate::secrets::Vault;
use crate::visuals::{BrandDesignTokens, CoverStyle, InfographicSpec};

const STANDARD_STAGE_TIMEOUT_SECS: u64 = 180;
const FULL_DRAFT_TIMEOUT_SECS: u64 = 300;
const TARGET_SEO_SCORE_THRESHOLD: u8 = 80;

static EXISTING_YT_EMBED_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"https://www\.youtube(?:-nocookie)?\.com/embed/([A-Za-z0-9_-]{6,20})"#)
        .expect("valid youtube embed regex")
});

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FactViolation {
    pub quote: String,
    #[serde(default)]
    pub violated_fact_id: Option<String>,
    pub explanation: String,
    pub fix: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FactAuditReport {
    pub passed: bool,
    #[serde(default)]
    pub violations: Vec<FactViolation>,
}

impl Default for FactAuditReport {
    fn default() -> Self {
        Self {
            passed: true,
            violations: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PipelineProgress {
    pub job_run_id: String,
    pub scheduled_keyword_id: String,
    pub stage_number: u8,
    pub stage: String,
    pub message: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SaveArticleEditsInput {
    pub title: Option<String>,
    pub slug: Option<String>,
    pub meta_description: Option<String>,
    pub content_markdown: Option<String>,
    pub image_alt: Option<String>,
    pub image_url: Option<String>,
    pub image_local_path: Option<String>,
    pub tags: Option<Vec<String>>,
    pub youtube_video_id: Option<String>,
    pub status: Option<ArticleStatus>,
    pub fact_audit: Option<FactAuditReport>,
    pub reason: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct DraftPayload {
    #[serde(default)]
    title: String,
    #[serde(default)]
    slug: String,
    #[serde(default)]
    meta_description: String,
    #[serde(default)]
    tags: Vec<String>,
    #[serde(default)]
    image_alt: String,
    #[serde(default, alias = "content_markdown", alias = "markdown")]
    body_markdown: String,
    #[serde(default)]
    youtube_video_id: Option<String>,
    #[serde(default)]
    infographic_spec: Option<InfographicSpec>,
    #[serde(default)]
    infographics: Vec<InfographicSpec>,
}

pub(crate) fn row_to_article(row: &SqliteRow) -> Result<Article, EngineError> {
    let status: String = row.try_get("status")?;
    Ok(Article {
        id: row.try_get("id")?,
        product_id: row.try_get("product_id")?,
        scheduled_keyword_id: row.try_get("scheduled_keyword_id")?,
        keyword: row.try_get("keyword")?,
        title: row.try_get("title")?,
        slug: row.try_get("slug")?,
        meta_description: row.try_get("meta_description")?,
        content_markdown: row.try_get("content_markdown")?,
        content_html: row.try_get("content_html")?,
        image_url: row.try_get("image_url")?,
        image_local_path: row.try_get("image_local_path")?,
        image_alt: row.try_get("image_alt")?,
        tags_json: row.try_get("tags_json")?,
        seo_score: row.try_get("seo_score")?,
        seo_breakdown_json: row.try_get("seo_breakdown_json")?,
        fact_audit_json: row.try_get("fact_audit_json")?,
        slop_lint_json: row.try_get("slop_lint_json")?,
        word_count: row.try_get("word_count")?,
        status: ArticleStatus::from_str(&status)?,
        published_at: row.try_get("published_at")?,
        publish_error: row.try_get("publish_error")?,
        force_published: row
            .try_get::<i64, _>("force_published")
            .map(|v| v != 0)
            .unwrap_or(false),
        force_published_at: row.try_get("force_published_at").unwrap_or(None),
        content_collection: row
            .try_get::<String, _>("content_collection")
            .ok()
            .and_then(|s| crate::models::ContentCollection::from_str(&s).ok())
            .unwrap_or_default(),
        target_path_prefix: row.try_get("target_path_prefix").unwrap_or(None),
        created_at: row.try_get("created_at")?,
        updated_at: row.try_get("updated_at")?,
    })
}

pub(crate) fn row_to_article_revision(row: &SqliteRow) -> Result<ArticleRevision, EngineError> {
    Ok(ArticleRevision {
        id: row.try_get("id")?,
        article_id: row.try_get("article_id")?,
        product_id: row.try_get("product_id")?,
        revision_number: row.try_get("revision_number")?,
        reason: row.try_get("reason")?,
        title: row.try_get("title")?,
        meta_description: row.try_get("meta_description")?,
        content_markdown: row.try_get("content_markdown")?,
        seo_score: row.try_get("seo_score")?,
        fact_audit_json: row.try_get("fact_audit_json")?,
        slop_lint_json: row.try_get("slop_lint_json")?,
        created_at: row.try_get("created_at")?,
    })
}

pub(crate) fn row_to_job_run(row: &SqliteRow) -> Result<JobRun, EngineError> {
    let state: String = row.try_get("state")?;
    Ok(JobRun {
        id: row.try_get("id")?,
        job_type: row.try_get("job_type")?,
        product_id: row.try_get("product_id")?,
        target_id: row.try_get("target_id")?,
        state: JobRunState::from_str(&state)?,
        stage: row.try_get("stage")?,
        started_at: row.try_get("started_at")?,
        finished_at: row.try_get("finished_at")?,
        error_text: row.try_get("error_text")?,
    })
}

fn extract_json_blocks(raw: &str) -> Vec<&str> {
    let trimmed = raw.trim();
    let mut candidates = vec![trimmed];

    let mut rest = trimmed;
    while let Some(fence_start) = rest.find("```") {
        let after_ticks = &rest[fence_start + 3..];
        let body_start = after_ticks.find('\n').map(|i| i + 1).unwrap_or(0);
        let after_header = &after_ticks[body_start..];
        if let Some(fence_end) = after_header.find("```") {
            let block = after_header[..fence_end].trim();
            if !block.is_empty() {
                candidates.push(block);
            }
            rest = &after_header[fence_end + 3..];
        } else {
            break;
        }
    }

    if let (Some(first_brace), Some(last_brace)) = (trimmed.find('{'), trimmed.rfind('}'))
        && first_brace < last_brace
    {
        candidates.push(&trimmed[first_brace..=last_brace]);
    }

    if let (Some(first_bracket), Some(last_bracket)) = (trimmed.find('['), trimmed.rfind(']'))
        && first_bracket < last_bracket
    {
        candidates.push(&trimmed[first_bracket..=last_bracket]);
    }

    candidates
}

fn parse_draft_payload(raw: &str) -> Result<DraftPayload, EngineError> {
    for slice in extract_json_blocks(raw) {
        if let Ok(parsed) = serde_json::from_str::<DraftPayload>(slice)
            && !parsed.body_markdown.trim().is_empty()
        {
            return Ok(parsed);
        }
    }

    Err(EngineError::Validation(
        "failed to parse article draft JSON payload from CLI output".to_string(),
    ))
}

fn merge_draft_payload(base: &DraftPayload, incoming: DraftPayload) -> DraftPayload {
    DraftPayload {
        title: if incoming.title.trim().is_empty() {
            base.title.clone()
        } else {
            incoming.title.trim().to_string()
        },
        slug: if incoming.slug.trim().is_empty() {
            base.slug.clone()
        } else {
            incoming.slug.trim().to_string()
        },
        meta_description: if incoming.meta_description.trim().is_empty() {
            base.meta_description.clone()
        } else {
            incoming.meta_description.trim().to_string()
        },
        tags: if incoming.tags.is_empty() {
            base.tags.clone()
        } else {
            incoming.tags
        },
        image_alt: if incoming.image_alt.trim().is_empty() {
            base.image_alt.clone()
        } else {
            incoming.image_alt.trim().to_string()
        },
        body_markdown: if incoming.body_markdown.trim().is_empty() {
            base.body_markdown.clone()
        } else {
            incoming.body_markdown.trim().to_string()
        },
        youtube_video_id: incoming
            .youtube_video_id
            .or_else(|| base.youtube_video_id.clone()),
        infographic_spec: incoming
            .infographic_spec
            .or_else(|| base.infographic_spec.clone()),
        infographics: if incoming.infographics.is_empty() {
            base.infographics.clone()
        } else {
            incoming.infographics
        },
    }
}

fn looks_like_clean_article_markdown(raw: &str) -> bool {
    let trimmed = raw.trim();
    trimmed.starts_with("## ") && !trimmed.starts_with('{') && !trimmed.starts_with("```")
}

pub fn parse_stored_fact_audit_fail_closed(raw: &str) -> FactAuditReport {
    match serde_json::from_str::<FactAuditReport>(raw) {
        Ok(mut fa) => {
            fa.passed = fa.passed && fa.violations.is_empty();
            fa
        }
        Err(_) => FactAuditReport {
            passed: false,
            violations: vec![FactViolation {
                quote: String::new(),
                violated_fact_id: None,
                explanation: "Stored fact_audit_json is malformed and requires re-audit"
                    .to_string(),
                fix: "Regenerate or re-audit article facts".to_string(),
            }],
        },
    }
}

pub fn parse_fact_audit_json(raw: &str) -> Result<FactAuditReport, EngineError> {
    for slice in extract_json_blocks(raw) {
        if let Ok(mut report) = serde_json::from_str::<FactAuditReport>(slice) {
            report.passed = report.passed && report.violations.is_empty();
            return Ok(report);
        }
        if let Ok(violations) = serde_json::from_str::<Vec<FactViolation>>(slice) {
            return Ok(FactAuditReport {
                passed: violations.is_empty(),
                violations,
            });
        }
    }

    Err(EngineError::Validation(
        "failed to parse FactAuditReport JSON from FactAuditor CLI output".to_string(),
    ))
}

fn normalize_slug(raw_slug: &str, fallback_title: &str) -> String {
    let source = if raw_slug.trim().is_empty() {
        fallback_title
    } else {
        raw_slug
    };

    let mut tokens = Vec::new();
    let mut current = String::new();
    for ch in source.chars() {
        if ch.is_ascii_alphanumeric() {
            current.push(ch.to_ascii_lowercase());
        } else if !current.is_empty() {
            tokens.push(std::mem::take(&mut current));
        }
    }
    if !current.is_empty() {
        tokens.push(current);
    }

    if tokens.is_empty() {
        return "article".to_string();
    }

    let mut slug = String::new();
    for tok in tokens {
        let candidate_len = if slug.is_empty() {
            tok.len()
        } else {
            slug.len() + 1 + tok.len()
        };
        if candidate_len > 75 {
            if slug.is_empty() {
                slug = tok.chars().take(75).collect();
            }
            break;
        }
        if !slug.is_empty() {
            slug.push('-');
        }
        slug.push_str(&tok);
    }

    slug
}

fn format_infographic_alt(spec: &InfographicSpec, fallback_keyword: &str) -> String {
    let base = if spec.title.trim().is_empty() {
        format!("{fallback_keyword} benchmark infographic chart")
    } else {
        format!("{} data infographic chart", spec.title.trim())
    };

    let trimmed: String = base.chars().take(135).collect();
    if trimmed.chars().count() < 10 {
        format!("{trimmed} benchmark diagram")
    } else {
        trimmed
    }
}

fn embed_inline_infographic_at_slot(
    body_markdown: &str,
    alt: &str,
    public_url: &str,
    slot_idx: usize,
) -> String {
    if body_markdown.contains(public_url) {
        return body_markdown.to_string();
    }

    let image_md = format!("![{alt}]({public_url})");
    let numbered_token = format!("{{{{INFOGRAPHIC_{}}}}}", slot_idx + 1);
    if body_markdown.contains(&numbered_token) {
        return body_markdown.replacen(&numbered_token, &image_md, 1);
    }
    if slot_idx == 0 && body_markdown.contains("{{INFOGRAPHIC}}") {
        return body_markdown.replacen("{{INFOGRAPHIC}}", &image_md, 1);
    }

    // Place slot 0 before the 2nd H2, slot 1 before the 4th H2, slot 2 before the 6th H2
    let target_h2 = 2 + (slot_idx * 2);
    let mut in_fence = false;
    let mut h2_seen = 0_usize;
    let mut byte_offset = 0_usize;
    let mut insert_at: Option<usize> = None;

    for line in body_markdown.split_inclusive('\n') {
        let trimmed = line.trim_start();
        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            in_fence = !in_fence;
        } else if !in_fence && trimmed.starts_with("## ") {
            h2_seen += 1;
            if h2_seen == target_h2 {
                insert_at = Some(byte_offset);
                break;
            }
        }
        byte_offset += line.len();
    }

    match insert_at {
        Some(idx) => {
            let before = body_markdown[..idx].trim_end();
            let after = &body_markdown[idx..];
            format!("{before}\n\n{image_md}\n\n{after}")
        }
        None => format!("{}\n\n{image_md}", body_markdown.trim_end()),
    }
}

fn format_facts_block(facts: &[KnowledgeFact]) -> String {
    if facts.is_empty() {
        return "No enabled Business Knowledge facts stored yet. Do NOT invent unverified product prices, credit rates, or SLAs.".to_string();
    }

    facts
        .iter()
        .map(|f| {
            format!(
                "- [id: {}] ({}) {}",
                f.id,
                f.category.as_str(),
                f.claim_text
            )
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn format_link_targets_block(targets: &[LinkTarget]) -> String {
    if targets.is_empty() {
        return "No internal link targets available.".to_string();
    }

    targets
        .iter()
        .map(|t| {
            let anchors: Vec<String> =
                serde_json::from_str(&t.anchor_texts_json).unwrap_or_default();
            let anchor_hint = if anchors.is_empty() {
                t.title.clone()
            } else {
                anchors.join(" | ")
            };
            format!("- {} (title: \"{}\", suggested anchors: {})", t.url, t.title, anchor_hint)
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn build_stage_1_serp_prompt(
    scheduled: &ScheduledKeyword,
    product: &Product,
    competitors: &[Competitor],
    word_floor: usize,
) -> String {
    let comp_block = if competitors.is_empty() {
        "None configured".to_string()
    } else {
        competitors
            .iter()
            .map(|c| format!("{} ({})", c.name, c.domain))
            .collect::<Vec<_>>()
            .join(", ")
    };

    let video_note = if product.video_enabled {
        match product.youtube_channel_url.as_deref() {
            Some(ch) if !ch.trim().is_empty() => format!(
                "\n- Video embeds enabled (preferred YouTube channel: {ch}): note a relevant YouTube video URL/ID if one fits naturally."
            ),
            _ => "\n- Video embeds enabled: note a relevant YouTube video URL/ID if one fits naturally.".to_string(),
        }
    } else {
        String::new()
    };

    format!(
        "You are running Stage 1 (`serp_research`) for `{product_name}` ({website_url}).\n\
         Research live search intent and SERP expectations for:\n\
         - Primary keyword: \"{keyword}\"\n\
         - Article type: {article_type} / {article_subtype}\n\
         - Target length: {target_length} (minimum {word_floor} words)\n\
         - Language / Country: {lang} / {country}\n\
         - Product context: {desc}\n\
         - Known competitors (never link to competitor domains): {comp_block}{video_note}\n\n\
         Return a concise SERP & Search Intent Brief covering:\n\
         1. Dominant searcher intent and technical depth expected by readers.\n\
         2. Core subtopics, comparison tables, and questions top results answer (and gaps to beat them).\n\
         3. 2-4 authoritative non-competitor HTTPS reference URLs (RFCs, standards, official docs, benchmarks) suitable as external citations.",
        product_name = product.name,
        website_url = product.website_url,
        keyword = scheduled.keyword,
        article_type = scheduled.article_type.as_str(),
        article_subtype = scheduled.article_subtype.as_str(),
        target_length = scheduled.target_length.as_str(),
        lang = product.language,
        country = product.country,
        desc = product.description_md,
    )
}

fn build_stage_2_outline_prompt(
    scheduled: &ScheduledKeyword,
    product: &Product,
    serp_brief: &str,
    facts: &[KnowledgeFact],
    links: &[LinkTarget],
    word_floor: usize,
) -> String {
    format!(
        "You are running Stage 2 (Grounded Outline & Visual Plan) for `{product_name}`.\n\n\
         ## Target Article\n\
         - Primary keyword: \"{keyword}\"\n\
         - Type / Subtype: {article_type} / {article_subtype}\n\
         - Target word count floor: {word_floor} words\n\
         - Quality Questions: {qq}\n\
         - Author Quality Answers: {qa}\n\
         - Toggles: toc_enabled={toc}, cta_enabled={cta}, infographics_enabled={infographics}, video_enabled={video}\n\n\
         ## Stage 1 SERP & Intent Brief\n\
         {serp_brief}\n\n\
         ## Enabled Business Knowledge Facts (Ground Truth)\n\
         {facts_block}\n\n\
         ## Selected Internal Link Targets (target >= {internal_count} distinct links)\n\
         {links_block}\n\n\
         Produce a structured practitioner-grade outline (genuinely helpful to operators and engineers, never filler SEO fluff) with:\n\
         1. Concrete opening scenario: what real workflow, failure mode, or decision brings the reader here.\n\
         2. 6 to 8 `##` (H2) section headings (plus `###` H3 subheadings where helpful, zero skipped heading levels, zero duplicate headings, primary keyword in at least 1 H2/H3).\n\
         3. Copy-pasteable practitioner artifacts to include (e.g. `curl`/JSON request-response snippets, table column schemas, run-condition formulas, AI prompts, or troubleshooting checklists).\n\
         4. Which verified Business Knowledge facts and internal link targets map into each section, plus where a GFM Markdown decision/comparison table fits best.\n\
         5. If `infographics_enabled=true`, plan TWO inline 16:9 brand-schema diagrams (`process_steps` or `architecture_hub` workflow diagram + `comparison_bars` or `metric_table` data benchmark grounded strictly in verified facts).",
        product_name = product.name,
        keyword = scheduled.keyword,
        article_type = scheduled.article_type.as_str(),
        article_subtype = scheduled.article_subtype.as_str(),
        qq = scheduled.quality_questions_json,
        qa = scheduled.quality_answers_json,
        toc = product.toc_enabled,
        cta = product.cta_enabled,
        infographics = product.infographics_enabled,
        video = product.video_enabled,
        facts_block = format_facts_block(facts),
        internal_count = product.internal_links_count.max(0),
        links_block = format_link_targets_block(links),
    )
}

#[allow(clippy::too_many_arguments)]
fn build_stage_3_draft_prompt(
    scheduled: &ScheduledKeyword,
    product: &Product,
    competitors: &[Competitor],
    serp_brief: &str,
    outline: &str,
    facts: &[KnowledgeFact],
    links: &[LinkTarget],
    word_floor: usize,
) -> String {
    let competitor_domains = if competitors.is_empty() {
        "none".to_string()
    } else {
        competitors
            .iter()
            .map(|c| c.domain.as_str())
            .collect::<Vec<_>>()
            .join(", ")
    };

    format!(
        "You are running Stage 3 (`article_draft`) for `{product_name}` ({website_url}).\n\n\
         ## SEO & Structural Requirements (14-Check 100-Point Scorer)\n\
         1. `title`: 30..=65 characters, containing the exact primary keyword \"{keyword}\", 0 em-dashes.\n\
         2. `slug`: lowercase hyphen-separated (`<= 75` chars) containing all significant keyword tokens.\n\
         3. `meta_description`: 120..=160 characters, containing the exact primary keyword \"{keyword}\", 0 em-dashes.\n\
         4. `body_markdown`: at least {word_floor} words; start directly at `##` (H2) (never `#` H1), 5..=24 H2/H3 headings, no skipped levels (`H2 -> H4`), zero duplicate headings, mean H2 section depth 150..=450 words with zero H2 sections under 60 words.\n\
         5. Include the exact primary keyword \"{keyword}\" within the first 150 words and in at least 1 H2/H3 heading (<= 50% of headings).\n\
         6. Include >= {internal_count} distinct internal links from the Selected Internal Link Targets below, and >= 2 outbound `https://` links to authoritative non-competitor external domains (NEVER link to competitor domains: {competitor_domains}).\n\
         7. `image_alt`: descriptive 10..=140 character alt text for the featured cover image.\n\
         8. Use GFM Markdown tables (`| Col | Col |`) where structured comparisons, pricing math, or decision criteria help the reader make a real decision.\n\
         9. Write for practitioners first (helpful to users, not filler SEO): open with a concrete operator scenario, include real copy-pasteable implementation details (code/JSON examples for APIs, or column-by-column workbook setups, prompts, and edge-case recovery steps for GTM tables), and explain real production tradeoffs honestly.\n\n\
         ## Voice, Style & Product Toggles\n\
         - Tone & style: {tone}\n\
         - Sample style articles JSON: {samples}\n\
         - Global article instructions: {global_instr}\n\
         - Quality answers JSON: {qa}\n\
         - `toc_enabled`: {toc} (if true, include brief section jump list near top; if false, omit TOC)\n\
         - `cta_enabled`: {cta} (if true, close with a concrete technical CTA for {product_name}; if false, omit promotional CTA)\n\
         - `infographics_enabled`: {infographics} (if true, populate `infographics` with 2 distinct diagrams: (1) `{{\"kind\":\"process_steps\"|\"architecture_hub\",\"title\":\"...\",\"subtitle\":\"...\",\"steps\":[{{\"title\":\"...\",\"detail\":\"...\"}}]}}` with 3-4 steps/pillars, and (2) `{{\"kind\":\"comparison_bars\"|\"metric_table\",\"title\":\"...\",\"subtitle\":\"...\",\"headers\":[...],\"rows\":[[...]],\"metrics\":[{{\"label\":\"...\",\"value\":100.0,\"display_value\":\"...\",\"secondary_note\":\"...\",\"highlight\":true}}]}}` grounded strictly in verified facts, and optionally place `{{{{INFOGRAPHIC_1}}}}` and `{{{{INFOGRAPHIC_2}}}}` between sections in `body_markdown`; if false, set `infographics` to `[]`)\n\
         - `video_enabled`: {video} (if false, set `youtube_video_id` to `null`)\n\
         - `emojis_enabled`: {emojis} (if false, zero emojis anywhere; NEVER place emojis in `#` headings regardless)\n\
         - `mention_similar_products`: {similar} (if false, do not name rival tools unless the keyword explicitly names one)\n\
         - `first_person_enabled`: {first_person} (if true, use first-person plural \"we\"/\"our\"; if false, use direct technical third/second person)\n\n\
         ## Enabled Business Knowledge Facts (NEVER Contradict or Fabricate Pricing/Metrics)\n\
         {facts_block}\n\n\
         ## Selected Internal Link Targets\n\
         {links_block}\n\n\
         ## Stage 1 SERP Brief\n\
         {serp_brief}\n\n\
         ## Stage 2 Outline\n\
         {outline}\n\n\
         Return ONLY a valid JSON object matching this schema:\n\
         {{\n\
           \"title\": \"...\",\n\
           \"slug\": \"...\",\n\
           \"meta_description\": \"...\",\n\
           \"tags\": [\"...\"],\n\
           \"image_alt\": \"...\",\n\
           \"body_markdown\": \"## ...\",\n\
           \"youtube_video_id\": null,\n\
           \"infographics\": []\n\
         }}",
        product_name = product.name,
        website_url = product.website_url,
        keyword = scheduled.keyword,
        internal_count = product.internal_links_count.max(0),
        tone = product.tone_and_style,
        samples = product.style_sample_articles_json,
        global_instr = product.global_article_instructions,
        qa = scheduled.quality_answers_json,
        toc = product.toc_enabled,
        cta = product.cta_enabled,
        infographics = product.infographics_enabled,
        video = product.video_enabled,
        emojis = product.emojis_enabled,
        similar = product.mention_similar_products,
        first_person = product.first_person_enabled,
        facts_block = format_facts_block(facts),
        links_block = format_link_targets_block(links),
    )
}

fn build_fact_audit_prompt(
    product: &Product,
    draft: &DraftPayload,
    facts: &[KnowledgeFact],
) -> String {
    format!(
        "You are executing Stage 4 (`fact_auditor`) for `{product_name}`.\n\
         Audit the article draft below against the enabled Business Knowledge facts.\n\
         Flag ANY claim about `{product_name}` that contradicts an enabled fact OR fabricates unverified product pricing, credit rates, limits, SLAs, certifications, or capabilities.\n\n\
         ## Enabled Business Knowledge Facts\n\
         {facts_block}\n\n\
         ## Draft Under Audit\n\
         Title: {title}\n\
         Meta Description: {meta}\n\
         Body:\n\
         {body}\n\n\
         Return ONLY a JSON object with this exact shape:\n\
         {{\n\
           \"passed\": true,\n\
           \"violations\": [\n\
             {{\n\
               \"quote\": \"exact offending quote from draft\",\n\
               \"violated_fact_id\": \"optional fact id or null\",\n\
               \"explanation\": \"why this contradicts or fabricates beyond enabled facts\",\n\
               \"fix\": \"exact factual replacement\"\n\
             }}\n\
           ]\n\
         }}",
        product_name = product.name,
        facts_block = format_facts_block(facts),
        title = draft.title,
        meta = draft.meta_description,
        body = draft.body_markdown,
    )
}

fn build_targeted_revision_prompt(
    keyword: &str,
    draft: &DraftPayload,
    facts: &[KnowledgeFact],
    links: &[LinkTarget],
    fact_audit: &FactAuditReport,
    slop_lint: &SlopLintReport,
    seo_report: &SeoScoreReport,
) -> String {
    let fact_issues = if fact_audit.violations.is_empty() {
        "None (passed).".to_string()
    } else {
        fact_audit
            .violations
            .iter()
            .map(|v| {
                format!(
                    "- Quote: \"{}\"\n  Violated Fact ID: {:?}\n  Explanation: {}\n  Required Fix: {}",
                    v.quote, v.violated_fact_id, v.explanation, v.fix
                )
            })
            .collect::<Vec<_>>()
            .join("\n")
    };

    let slop_issues = if slop_lint.violations.is_empty() {
        "None (passed).".to_string()
    } else {
        slop_lint
            .violations
            .iter()
            .map(|v| {
                format!(
                    "- [{:?} in {}] matched `{}`: {}",
                    v.kind,
                    v.location.as_str(),
                    v.matched_text,
                    v.message
                )
            })
            .collect::<Vec<_>>()
            .join("\n")
    };

    let sub_max_checks: Vec<&CheckScore> =
        seo_report.checks.iter().filter(|c| !c.passed).collect();
    let seo_issues = if sub_max_checks.is_empty() {
        format!("Current SEO score: {}/100 (all checks at max).", seo_report.score)
    } else {
        let lines = sub_max_checks
            .iter()
            .map(|c| {
                format!(
                    "- `{}` ({}/{} pts): {}",
                    c.key, c.earned_points, c.max_points, c.detail
                )
            })
            .collect::<Vec<_>>()
            .join("\n");
        format!(
            "Current SEO score: {}/100 (target >= 80). Sub-maximum checks to fix:\n{lines}",
            seo_report.score
        )
    };

    let current_draft_json = serde_json::to_string_pretty(draft).unwrap_or_default();

    format!(
        "You are executing Stage 4 Targeted Revision (`article_draft`) for primary keyword \"{keyword}\".\n\
         Fix EVERY fact violation, slop violation, and sub-maximum SEO check below in a single pass while keeping all valid content, GFM tables, and verified claims intact.\n\n\
         ## 1. Fact Audit Violations (CRITICAL)\n\
         {fact_issues}\n\n\
         ## 2. Deterministic Slop Linter Violations (CRITICAL)\n\
         {slop_issues}\n\n\
         ## 3. Sub-Maximum SEO Checks\n\
         {seo_issues}\n\n\
         ## Authoritative Enabled Business Knowledge Facts\n\
         {facts_block}\n\n\
         ## Available Internal Link Targets\n\
         {links_block}\n\n\
         ## Current Draft JSON\n\
         {current_draft_json}\n\n\
         Return ONLY the corrected JSON object (`title`, `slug`, `meta_description`, `tags`, `image_alt`, `body_markdown`, `youtube_video_id`, `infographic_spec`, `infographics`).",
        facts_block = format_facts_block(facts),
        links_block = format_link_targets_block(links),
    )
}

fn extract_existing_youtube_id_from_html(html: &str) -> Option<String> {
    EXISTING_YT_EMBED_RE
        .captures(html)
        .and_then(|c| c.get(1))
        .map(|m| m.as_str().to_string())
}

#[derive(Clone)]
pub struct ArticlePipeline {
    pool: SqlitePool,
    vault: Arc<Vault>,
    cli_runner: Arc<dyn CliRunner>,
    image_provider: Arc<dyn ImageProvider>,
    asset_store: Arc<dyn AssetStore>,
    asset_store_overridden: bool,
    assets_dir: Option<std::path::PathBuf>,
}

impl ArticlePipeline {
    pub fn new(
        pool: SqlitePool,
        vault: Arc<Vault>,
        cli_runner: Arc<dyn CliRunner>,
        image_provider: Arc<dyn ImageProvider>,
        asset_store: Arc<dyn AssetStore>,
        asset_store_overridden: bool,
    ) -> Self {
        Self {
            pool,
            vault,
            cli_runner,
            image_provider,
            asset_store,
            asset_store_overridden,
            assets_dir: None,
        }
    }

    pub fn with_assets_dir(mut self, assets_dir: Option<std::path::PathBuf>) -> Self {
        self.assets_dir = assets_dir;
        self
    }

    pub fn pool(&self) -> &SqlitePool {
        &self.pool
    }

    pub async fn get_article(&self, article_id: &str) -> Result<Article, EngineError> {
        let row = sqlx::query("SELECT * FROM articles WHERE id = ?")
            .bind(article_id)
            .fetch_optional(&self.pool)
            .await?
            .ok_or_else(|| EngineError::NotFound(format!("article not found: {article_id}")))?;
        row_to_article(&row)
    }

    pub async fn get_article_by_slug(
        &self,
        product_id: &str,
        slug: &str,
    ) -> Result<Option<Article>, EngineError> {
        let row = sqlx::query(
            "SELECT * FROM articles WHERE product_id = ? AND slug = ? ORDER BY updated_at DESC LIMIT 1",
        )
        .bind(product_id)
        .bind(slug.trim())
        .fetch_optional(&self.pool)
        .await?;
        row.as_ref().map(row_to_article).transpose()
    }

    pub async fn list_articles(&self, product_id: &str) -> Result<Vec<Article>, EngineError> {
        let rows = sqlx::query(
            "SELECT * FROM articles WHERE product_id = ? ORDER BY created_at DESC, id DESC",
        )
        .bind(product_id)
        .fetch_all(&self.pool)
        .await?;
        rows.iter().map(row_to_article).collect()
    }

    pub async fn list_revisions(
        &self,
        article_id: &str,
    ) -> Result<Vec<ArticleRevision>, EngineError> {
        let rows = sqlx::query(
            "SELECT * FROM article_revisions WHERE article_id = ? ORDER BY revision_number ASC, created_at ASC",
        )
        .bind(article_id)
        .fetch_all(&self.pool)
        .await?;
        rows.iter().map(row_to_article_revision).collect()
    }

    pub async fn reaudit_article_facts(&self, article_id: &str) -> Result<Article, EngineError> {
        let existing = self.get_article(article_id).await?;
        let product = ProductRepo::new(self.pool.clone())
            .get(&existing.product_id)
            .await?;
        let facts = KnowledgeService::new(self.pool.clone(), self.cli_runner.clone())
            .list_facts(&product.id, None, true)
            .await?;

        let draft = DraftPayload {
            title: existing.title.clone(),
            slug: existing.slug.clone(),
            meta_description: existing.meta_description.clone(),
            body_markdown: existing.content_markdown.clone(),
            ..Default::default()
        };

        let audit_resp = self
            .cli_runner
            .run(CliRequest {
                role: StageRole::FactAuditor,
                prompt: build_fact_audit_prompt(&product, &draft, &facts),
                allow_web_search: false,
                timeout: Duration::from_secs(STANDARD_STAGE_TIMEOUT_SECS),
            })
            .await?;
        let fact_audit = parse_fact_audit_json(&audit_resp.text)?;
        let slop_report = lint_slop(
            &existing.title,
            &existing.meta_description,
            &existing.content_markdown,
        );

        let target_status = if fact_audit.passed && slop_report.passed {
            match existing.status {
                ArticleStatus::Draft | ArticleStatus::HumanReview => ArticleStatus::Ready,
                other => other,
            }
        } else {
            ArticleStatus::HumanReview
        };

        let updated = self
            .save_article_edits(
                article_id,
                SaveArticleEditsInput {
                    status: Some(target_status),
                    fact_audit: Some(fact_audit),
                    reason: "manual_fact_reaudit".to_string(),
                    ..Default::default()
                },
            )
            .await?;

        if updated.status == ArticleStatus::Ready
            && let Some(ref sk_id) = updated.scheduled_keyword_id
        {
            let now = now_utc_iso();
            let _ = sqlx::query(
                "UPDATE scheduled_keywords SET hold_for_human_review = 0, updated_at = ? WHERE id = ?",
            )
            .bind(&now)
            .bind(sk_id)
            .execute(&self.pool)
            .await;
        }

        Ok(updated)
    }

    pub async fn transition_article_status(
        &self,
        article_id: &str,
        target: ArticleStatus,
    ) -> Result<Article, EngineError> {
        let existing = self.get_article(article_id).await?;
        if target == ArticleStatus::Ready {
            let fact_audit = parse_stored_fact_audit_fail_closed(&existing.fact_audit_json);
            if !fact_audit.passed {
                return Err(EngineError::Validation(
                    "cannot mark article Ready: resolve Business Knowledge fact-audit violations or use Force Push".to_string(),
                ));
            }
            let slop_report = lint_slop(
                &existing.title,
                &existing.meta_description,
                &existing.content_markdown,
            );
            if !slop_report.passed {
                return Err(EngineError::Validation(
                    "cannot mark article Ready: resolve no-ai-slop violations before marking ready".to_string(),
                ));
            }
        }

        let now = now_utc_iso();
        sqlx::query("UPDATE articles SET status = ?, updated_at = ? WHERE id = ?")
            .bind(target.as_str())
            .bind(&now)
            .bind(article_id)
            .execute(&self.pool)
            .await?;

        if target == ArticleStatus::Ready
            && let Some(ref sk_id) = existing.scheduled_keyword_id
        {
            let _ = sqlx::query(
                "UPDATE scheduled_keywords SET hold_for_human_review = 0, updated_at = ? WHERE id = ?",
            )
            .bind(&now)
            .bind(sk_id)
            .execute(&self.pool)
            .await;
        }

        self.get_article(article_id).await
    }

    pub async fn get_scheduled_keyword(
        &self,
        scheduled_id: &str,
    ) -> Result<ScheduledKeyword, EngineError> {
        let row = sqlx::query("SELECT * FROM scheduled_keywords WHERE id = ?")
            .bind(scheduled_id)
            .fetch_optional(&self.pool)
            .await?
            .ok_or_else(|| {
                EngineError::NotFound(format!("scheduled keyword not found: {scheduled_id}"))
            })?;
        row_to_scheduled_keyword(&row)
    }

    pub async fn get_job_run(&self, job_run_id: &str) -> Result<JobRun, EngineError> {
        let row = sqlx::query("SELECT * FROM job_runs WHERE id = ?")
            .bind(job_run_id)
            .fetch_optional(&self.pool)
            .await?
            .ok_or_else(|| EngineError::NotFound(format!("job_run not found: {job_run_id}")))?;
        row_to_job_run(&row)
    }

    pub async fn list_job_runs(&self, product_id: &str) -> Result<Vec<JobRun>, EngineError> {
        let rows = sqlx::query(
            "SELECT * FROM job_runs WHERE product_id = ? ORDER BY started_at DESC, id DESC",
        )
        .bind(product_id)
        .fetch_all(&self.pool)
        .await?;
        rows.iter().map(row_to_job_run).collect()
    }

    async fn collect_portfolio_site_urls(&self, primary_product: &Product) -> Vec<String> {
        let mut urls = Vec::new();
        if !primary_product.website_url.trim().is_empty() {
            urls.push(primary_product.website_url.clone());
        }
        if let Ok(all_products) = ProductRepo::new(self.pool.clone()).list().await {
            for p in all_products {
                if p.id != primary_product.id && !p.website_url.trim().is_empty() {
                    urls.push(p.website_url);
                }
            }
        }
        urls
    }

    fn resolve_asset_store(
        &self,
        product: &Product,
    ) -> Result<Arc<dyn AssetStore>, EngineError> {
        if self.asset_store_overridden {
            return Ok(self.asset_store.clone());
        }

        let cfg_raw = product.asset_store_config_json.trim();
        if !cfg_raw.is_empty()
            && cfg_raw != "{}"
            && let Ok(s3_cfg) = serde_json::from_str::<S3AssetStoreConfig>(cfg_raw)
            && !s3_cfg.endpoint_url.trim().is_empty()
            && !s3_cfg.bucket.trim().is_empty()
            && !s3_cfg.public_base_url.trim().is_empty()
        {
            let store = S3CompatibleAssetStore::from_vault(s3_cfg, &self.vault)?;
            return Ok(Arc::new(store));
        }

        Ok(self.asset_store.clone())
    }

    async fn load_featured_cover_preset(
        &self,
        product: &Product,
    ) -> Result<(Option<String>, Option<String>), EngineError> {
        let Some(preset_id) = product
            .custom_featured_preset_id
            .as_deref()
            .filter(|s| !s.trim().is_empty())
        else {
            return Ok((None, None));
        };

        let row = sqlx::query(
            "SELECT style_prompt, svg_layout_template
             FROM image_presets
             WHERE id = ? AND product_id = ? AND preset_kind = ?",
        )
        .bind(preset_id)
        .bind(&product.id)
        .bind(ImagePresetKind::Cover.as_str())
        .fetch_optional(&self.pool)
        .await?;

        if let Some(r) = row {
            let prompt: String = r.try_get("style_prompt")?;
            let svg_tpl: String = r.try_get("svg_layout_template")?;
            let opt_prompt = (!prompt.trim().is_empty()).then(|| prompt.trim().to_string());
            let opt_svg = (!svg_tpl.trim().is_empty()).then(|| svg_tpl.trim().to_string());
            Ok((opt_prompt, opt_svg))
        } else {
            Ok((None, None))
        }
    }

    pub async fn save_article_edits(
        &self,
        article_id: &str,
        input: SaveArticleEditsInput,
    ) -> Result<Article, EngineError> {
        let existing = self.get_article(article_id).await?;
        let product_repo = ProductRepo::new(self.pool.clone());
        let product = product_repo.get(&existing.product_id).await?;
        let competitors = product_repo.list_competitors(&product.id).await?;
        let site_urls = self.collect_portfolio_site_urls(&product).await;

        let target_length = match existing.scheduled_keyword_id.as_deref() {
            Some(sid) => self
                .get_scheduled_keyword(sid)
                .await
                .map(|sk| sk.target_length)
                .unwrap_or(TargetLength::Auto),
            None => TargetLength::Auto,
        };

        let title = input
            .title
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(&existing.title)
            .to_string();
        let slug = match input.slug.as_deref() {
            Some(s) if !s.trim().is_empty() => normalize_slug(s, &title),
            _ => existing.slug.clone(),
        };
        let meta_description = input
            .meta_description
            .as_deref()
            .map(str::trim)
            .unwrap_or(&existing.meta_description)
            .to_string();
        let content_markdown = input
            .content_markdown
            .as_deref()
            .unwrap_or(&existing.content_markdown)
            .to_string();
        let image_alt = input
            .image_alt
            .as_deref()
            .map(str::trim)
            .unwrap_or(&existing.image_alt)
            .to_string();
        let image_url = input.image_url.or_else(|| existing.image_url.clone());
        let image_local_path = input
            .image_local_path
            .or_else(|| existing.image_local_path.clone());
        let tags_json = match input.tags {
            Some(ref tags) => serde_json::to_string(tags)?,
            None => existing.tags_json.clone(),
        };

        let effective_yt = match input.youtube_video_id.as_deref() {
            Some(raw) if raw.trim().is_empty() => None,
            Some(raw) => extract_youtube_video_id(raw),
            None => extract_existing_youtube_id_from_html(&existing.content_html),
        };
        let content_html = compile_article_html(&content_markdown, effective_yt.as_deref());

        let site_refs: Vec<&str> = site_urls.iter().map(String::as_str).collect();
        let comp_refs: Vec<&str> = competitors.iter().map(|c| c.domain.as_str()).collect();
        let has_cover = image_url.is_some() || image_local_path.is_some();

        let seo_report = score_article(&ScoreInput {
            keyword: &existing.keyword,
            title: &title,
            slug: &slug,
            meta_description: &meta_description,
            body_markdown: &content_markdown,
            cover_image_alt: Some(&image_alt),
            has_cover_image: has_cover,
            site_domains: &site_refs,
            competitor_domains: &comp_refs,
            target_internal_links: usize::try_from(product.internal_links_count.max(0))
                .unwrap_or(3),
            target_word_count_floor: ScoreInput::word_floor_for(target_length),
        });
        let slop_report = lint_slop(&title, &meta_description, &content_markdown);

        let seo_score = i64::from(seo_report.score);
        let word_count = i64::try_from(seo_report.word_count).unwrap_or(0);
        let seo_breakdown_json = serde_json::to_string(&seo_report)?;
        let slop_lint_json = serde_json::to_string(&slop_report)?;
        let effective_fact_audit = match input.fact_audit {
            Some(mut fa) => {
                fa.passed = fa.passed && fa.violations.is_empty();
                fa
            }
            None => parse_stored_fact_audit_fail_closed(&existing.fact_audit_json),
        };
        let fact_audit_json = serde_json::to_string(&effective_fact_audit)?;
        let requested_status = input.status.unwrap_or(existing.status);
        let status = if requested_status == ArticleStatus::Ready
            && (!effective_fact_audit.passed || !slop_report.passed)
        {
            ArticleStatus::HumanReview
        } else {
            requested_status
        };
        let reason = if input.reason.trim().is_empty() {
            "manual_edit"
        } else {
            input.reason.trim()
        };
        let now = now_utc_iso();

        let mut tx = self.pool.begin().await?;

        sqlx::query(
            "UPDATE articles SET
                title = ?,
                slug = ?,
                meta_description = ?,
                content_markdown = ?,
                content_html = ?,
                image_url = ?,
                image_local_path = ?,
                image_alt = ?,
                tags_json = ?,
                seo_score = ?,
                seo_breakdown_json = ?,
                fact_audit_json = ?,
                slop_lint_json = ?,
                word_count = ?,
                status = ?,
                updated_at = ?
             WHERE id = ?",
        )
        .bind(&title)
        .bind(&slug)
        .bind(&meta_description)
        .bind(&content_markdown)
        .bind(&content_html)
        .bind(&image_url)
        .bind(&image_local_path)
        .bind(&image_alt)
        .bind(&tags_json)
        .bind(seo_score)
        .bind(&seo_breakdown_json)
        .bind(&fact_audit_json)
        .bind(&slop_lint_json)
        .bind(word_count)
        .bind(status.as_str())
        .bind(&now)
        .bind(article_id)
        .execute(&mut *tx)
        .await?;

        let (max_rev,): (i64,) = sqlx::query_as(
            "SELECT COALESCE(MAX(revision_number), 0) FROM article_revisions WHERE article_id = ?",
        )
        .bind(article_id)
        .fetch_one(&mut *tx)
        .await?;

        sqlx::query(
            "INSERT INTO article_revisions (
                id, article_id, product_id, revision_number, reason,
                title, meta_description, content_markdown, seo_score,
                fact_audit_json, slop_lint_json, created_at
             ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(new_uuid_v7())
        .bind(article_id)
        .bind(&product.id)
        .bind(max_rev + 1)
        .bind(reason)
        .bind(&title)
        .bind(&meta_description)
        .bind(&content_markdown)
        .bind(seo_score)
        .bind(&fact_audit_json)
        .bind(&slop_lint_json)
        .bind(&now)
        .execute(&mut *tx)
        .await?;

        tx.commit().await?;

        self.get_article(article_id).await
    }

    async fn advance_stage(
        &self,
        job_run_id: &str,
        scheduled_id: &str,
        stage_number: u8,
        stage: &str,
        message: &str,
        progress_tx: &Option<mpsc::Sender<PipelineProgress>>,
    ) -> Result<(), EngineError> {
        sqlx::query("UPDATE job_runs SET stage = ? WHERE id = ?")
            .bind(stage)
            .bind(job_run_id)
            .execute(&self.pool)
            .await?;

        if let Some(tx) = progress_tx {
            let _ = tx
                .send(PipelineProgress {
                    job_run_id: job_run_id.to_string(),
                    scheduled_keyword_id: scheduled_id.to_string(),
                    stage_number,
                    stage: stage.to_string(),
                    message: message.to_string(),
                })
                .await;
        }
        Ok(())
    }

    pub async fn generate_for_scheduled(
        &self,
        scheduled_id: &str,
        progress_tx: Option<mpsc::Sender<PipelineProgress>>,
    ) -> Result<Article, EngineError> {
        let scheduled = self.get_scheduled_keyword(scheduled_id).await?;
        let product_repo = ProductRepo::new(self.pool.clone());
        let product = product_repo.get(&scheduled.product_id).await?;
        let competitors = product_repo.list_competitors(&product.id).await?;

        let started_at = now_utc_iso();
        let job_run_id = new_uuid_v7();

        sqlx::query(
            "UPDATE scheduled_keywords
             SET status = 'generating', error_message = NULL, updated_at = ?
             WHERE id = ?",
        )
        .bind(&started_at)
        .bind(&scheduled.id)
        .execute(&self.pool)
        .await?;

        sqlx::query(
            "INSERT INTO job_runs (
                id, job_type, product_id, target_id, state, stage, started_at, finished_at, error_text
             ) VALUES (?, 'article_generation', ?, ?, 'running', 'stage_1_serp_research', ?, NULL, NULL)",
        )
        .bind(&job_run_id)
        .bind(&product.id)
        .bind(&scheduled.id)
        .bind(&started_at)
        .execute(&self.pool)
        .await?;

        let outcome = self
            .execute_five_stages(
                &job_run_id,
                &scheduled,
                &product,
                &competitors,
                &progress_tx,
            )
            .await;

        match outcome {
            Ok(article) => Ok(article),
            Err(err) => {
                let failed_at = now_utc_iso();
                let err_msg = err.to_string();
                let _ = sqlx::query(
                    "UPDATE job_runs
                     SET state = 'failed', finished_at = ?, error_text = ?
                     WHERE id = ?",
                )
                .bind(&failed_at)
                .bind(&err_msg)
                .bind(&job_run_id)
                .execute(&self.pool)
                .await;

                let _ = sqlx::query(
                    "UPDATE scheduled_keywords
                     SET status = 'failed', error_message = ?, updated_at = ?
                     WHERE id = ?",
                )
                .bind(&err_msg)
                .bind(&failed_at)
                .bind(&scheduled.id)
                .execute(&self.pool)
                .await;

                Err(err)
            }
        }
    }

    async fn execute_five_stages(
        &self,
        job_run_id: &str,
        scheduled: &ScheduledKeyword,
        product: &Product,
        competitors: &[Competitor],
        progress_tx: &Option<mpsc::Sender<PipelineProgress>>,
    ) -> Result<Article, EngineError> {
        let word_floor = ScoreInput::word_floor_for(scheduled.target_length);
        let target_internal_links =
            usize::try_from(product.internal_links_count.max(0)).unwrap_or(3);
        let site_urls = self.collect_portfolio_site_urls(product).await;
        let site_refs: Vec<&str> = site_urls.iter().map(String::as_str).collect();
        let comp_refs: Vec<&str> = competitors.iter().map(|c| c.domain.as_str()).collect();

        // =====================================================================
        // Stage 1: Live SERP & Search Intent Brief (`StageRole::SerpResearch`)
        // =====================================================================
        self.advance_stage(
            job_run_id,
            &scheduled.id,
            1,
            "stage_1_serp_research",
            &format!("Researching SERP & intent brief for '{}'", scheduled.keyword),
            progress_tx,
        )
        .await?;

        let serp_prompt = build_stage_1_serp_prompt(scheduled, product, competitors, word_floor);
        let serp_resp = self
            .cli_runner
            .run(CliRequest {
                role: StageRole::SerpResearch,
                prompt: serp_prompt,
                allow_web_search: true,
                timeout: Duration::from_secs(STANDARD_STAGE_TIMEOUT_SECS),
            })
            .await?;
        let serp_brief = serp_resp.text.trim().to_string();

        // =====================================================================
        // Stage 2: Fact Retrieval, Link Selection & Outline (`StageRole::ArticleDraft`)
        // =====================================================================
        self.advance_stage(
            job_run_id,
            &scheduled.id,
            2,
            "stage_2_outline",
            "Retrieving Business Knowledge facts, internal link targets, and building outline",
            progress_tx,
        )
        .await?;

        let knowledge_svc = KnowledgeService::new(self.pool.clone(), self.cli_runner.clone());
        let facts = knowledge_svc
            .retrieve_for_topic(&product.id, &scheduled.keyword)
            .await?;

        let link_svc = LinkTargetService::new(self.pool.clone(), self.cli_runner.clone());
        let selected_links = link_svc
            .select_for_outline(
                &product.id,
                &scheduled.keyword,
                target_internal_links,
                product.only_prioritized_links,
            )
            .await?;

        let outline_prompt = build_stage_2_outline_prompt(
            scheduled,
            product,
            &serp_brief,
            &facts,
            &selected_links,
            word_floor,
        );
        let outline_resp = self
            .cli_runner
            .run(CliRequest {
                role: StageRole::ArticleDraft,
                prompt: outline_prompt,
                allow_web_search: false,
                timeout: Duration::from_secs(STANDARD_STAGE_TIMEOUT_SECS),
            })
            .await?;
        let outline = outline_resp.text.trim().to_string();

        // =====================================================================
        // Stage 3: Full Fact-Grounded Draft -> `SlopEditor` Editorial Pass
        // =====================================================================
        self.advance_stage(
            job_run_id,
            &scheduled.id,
            3,
            "stage_3_draft_and_slop_edit",
            "Drafting article and running voice-preserving no-ai-slop editorial pass",
            progress_tx,
        )
        .await?;

        let draft_prompt = build_stage_3_draft_prompt(
            scheduled,
            product,
            competitors,
            &serp_brief,
            &outline,
            &facts,
            &selected_links,
            word_floor,
        );
        let raw_draft_resp = self
            .cli_runner
            .run(CliRequest {
                role: StageRole::ArticleDraft,
                prompt: draft_prompt,
                allow_web_search: false,
                timeout: Duration::from_secs(FULL_DRAFT_TIMEOUT_SECS),
            })
            .await?;
        let initial_draft = parse_draft_payload(&raw_draft_resp.text)?;

        let serialized_for_slop = serde_json::to_string_pretty(&initial_draft)?;
        let voice_notes = format!(
            "Tone: {}. {}\nPreserve the JSON structure (`title`, `slug`, `meta_description`, `tags`, `image_alt`, `body_markdown`, `youtube_video_id`, `infographic_spec`, `infographics`) while removing all slop from `title`, `meta_description`, and `body_markdown`.",
            product.tone_and_style, product.global_article_instructions
        );
        let slop_edit_prompt = build_slop_edit_prompt(&serialized_for_slop, &voice_notes);
        let slop_edit_resp = self
            .cli_runner
            .run(CliRequest {
                role: StageRole::SlopEditor,
                prompt: slop_edit_prompt,
                allow_web_search: false,
                timeout: Duration::from_secs(STANDARD_STAGE_TIMEOUT_SECS),
            })
            .await?;

        let mut draft = match parse_draft_payload(&slop_edit_resp.text) {
            Ok(edited_payload) => merge_draft_payload(&initial_draft, edited_payload),
            Err(_) if looks_like_clean_article_markdown(&slop_edit_resp.text) => {
                let mut updated = initial_draft.clone();
                updated.body_markdown = slop_edit_resp.text.trim().to_string();
                updated
            }
            Err(_) => initial_draft,
        };

        // =====================================================================
        // Stage 4: `FactAuditor` + 14-Check `score_article` + `lint_slop` + <=1 Fix Pass
        // =====================================================================
        self.advance_stage(
            job_run_id,
            &scheduled.id,
            4,
            "stage_4_audit_and_score",
            "Running cross-model fact audit, 14-check SEO scorer, and deterministic slop linter",
            progress_tx,
        )
        .await?;

        let audit_resp = self
            .cli_runner
            .run(CliRequest {
                role: StageRole::FactAuditor,
                prompt: build_fact_audit_prompt(product, &draft, &facts),
                allow_web_search: false,
                timeout: Duration::from_secs(STANDARD_STAGE_TIMEOUT_SECS),
            })
            .await?;
        let mut fact_audit = parse_fact_audit_json(&audit_resp.text)?;

        let mut seo_report = score_article(&ScoreInput {
            keyword: &scheduled.keyword,
            title: &draft.title,
            slug: &normalize_slug(&draft.slug, &draft.title),
            meta_description: &draft.meta_description,
            body_markdown: &draft.body_markdown,
            cover_image_alt: Some(&draft.image_alt),
            has_cover_image: true,
            site_domains: &site_refs,
            competitor_domains: &comp_refs,
            target_internal_links,
            target_word_count_floor: word_floor,
        });
        let mut slop_lint = lint_slop(&draft.title, &draft.meta_description, &draft.body_markdown);

        if !fact_audit.passed
            || !slop_lint.passed
            || seo_report.score < TARGET_SEO_SCORE_THRESHOLD
        {
            self.advance_stage(
                job_run_id,
                &scheduled.id,
                4,
                "stage_4_targeted_revision",
                "Applying single targeted revision pass to resolve audit, slop, or SEO findings",
                progress_tx,
            )
            .await?;

            let revision_prompt = build_targeted_revision_prompt(
                &scheduled.keyword,
                &draft,
                &facts,
                &selected_links,
                &fact_audit,
                &slop_lint,
                &seo_report,
            );

            let revised_resp = self
                .cli_runner
                .run(CliRequest {
                    role: StageRole::ArticleDraft,
                    prompt: revision_prompt,
                    allow_web_search: false,
                    timeout: Duration::from_secs(FULL_DRAFT_TIMEOUT_SECS),
                })
                .await?;
            let revised_payload = parse_draft_payload(&revised_resp.text)?;
            draft = merge_draft_payload(&draft, revised_payload);

            let reaudit_resp = self
                .cli_runner
                .run(CliRequest {
                    role: StageRole::FactAuditor,
                    prompt: build_fact_audit_prompt(product, &draft, &facts),
                    allow_web_search: false,
                    timeout: Duration::from_secs(STANDARD_STAGE_TIMEOUT_SECS),
                })
                .await?;
            fact_audit = parse_fact_audit_json(&reaudit_resp.text)?;

            seo_report = score_article(&ScoreInput {
                keyword: &scheduled.keyword,
                title: &draft.title,
                slug: &normalize_slug(&draft.slug, &draft.title),
                meta_description: &draft.meta_description,
                body_markdown: &draft.body_markdown,
                cover_image_alt: Some(&draft.image_alt),
                has_cover_image: true,
                site_domains: &site_refs,
                competitor_domains: &comp_refs,
                target_internal_links,
                target_word_count_floor: word_floor,
            });
            slop_lint = lint_slop(&draft.title, &draft.meta_description, &draft.body_markdown);
        }

        // =====================================================================
        // Stage 5: Cover + Infographic Visuals, AssetStore, GFM HTML & DB Save
        // =====================================================================
        self.advance_stage(
            job_run_id,
            &scheduled.id,
            5,
            "stage_5_visuals_and_persist",
            "Rendering visuals, uploading assets, compiling sanitized HTML, and saving article",
            progress_tx,
        )
        .await?;

        let final_title = if draft.title.trim().is_empty() {
            scheduled.keyword.clone()
        } else {
            draft.title.trim().to_string()
        };
        let final_slug = normalize_slug(&draft.slug, &final_title);
        let final_image_alt: String = if draft.image_alt.trim().chars().count() >= 10 {
            draft.image_alt.trim().chars().take(140).collect()
        } else {
            format!("{final_title} featured cover diagram")
                .chars()
                .take(140)
                .collect()
        };

        let cover_style =
            CoverStyle::from_str(&product.featured_image_style).unwrap_or(CoverStyle::Signature);
        let (preset_style_prompt, preset_artwork_svg) =
            self.load_featured_cover_preset(product).await?;

        let product_design_tokens = BrandDesignTokens::from_product(product);
        let product_design_md =
            (!product.design_md.trim().is_empty()).then(|| product.design_md.clone());
        let is_dark_cover = matches!(cover_style, CoverStyle::Signature | CoverStyle::Blueprint);
        let brand_logo = self.assets_dir.as_deref().and_then(|dir| {
            crate::visuals::load_product_brand_logo(dir, product, is_dark_cover)
        });

        let cover_visual = self
            .image_provider
            .generate_cover(&CoverImageRequest {
                title: final_title.clone(),
                keyword: scheduled.keyword.clone(),
                style: cover_style,
                brand_name: product.name.clone(),
                brand_color: product.brand_color.clone(),
                style_prompt: preset_style_prompt,
                artwork_svg_override: preset_artwork_svg,
                design_md: product_design_md,
                design_tokens: product_design_tokens.clone(),
                logo: brand_logo,
            })
            .await?;

        let store = self.resolve_asset_store(product)?;
        let cover_key = format!("{final_slug}-cover.webp");
        let stored_cover = store.put_visual_webp(&cover_key, &cover_visual).await?;

        let mut final_markdown = draft.body_markdown.clone();
        let mut markdown_mutated = false;
        if product.infographics_enabled {
            let mut all_specs: Vec<InfographicSpec> = draft.infographics.clone();
            if all_specs.is_empty()
                && let Some(single) = draft.infographic_spec.clone()
            {
                all_specs.push(single);
            }

            let mut rendered_idx = 0_usize;
            for mut info_spec in all_specs.into_iter().take(3) {
                if !info_spec.has_renderable_data() {
                    continue;
                }
                if info_spec.brand_name.trim().is_empty() {
                    info_spec.brand_name = product.name.clone();
                }
                if info_spec.brand_color.trim().is_empty() {
                    info_spec.brand_color = product.brand_color.clone();
                }
                if info_spec.design_tokens.is_none() {
                    info_spec.design_tokens = product_design_tokens.clone();
                }
                let info_visual = self.image_provider.generate_infographic(&info_spec).await?;
                let info_key = if rendered_idx == 0 {
                    format!("{final_slug}-infographic.webp")
                } else {
                    format!("{final_slug}-infographic-{}.webp", rendered_idx + 1)
                };
                let stored_info = store.put_visual_webp(&info_key, &info_visual).await?;
                let info_alt = format_infographic_alt(&info_spec, &scheduled.keyword);
                final_markdown = embed_inline_infographic_at_slot(
                    &final_markdown,
                    &info_alt,
                    &stored_info.public_url,
                    rendered_idx,
                );
                rendered_idx += 1;
                markdown_mutated = true;
            }
        }

        // Re-evaluate score & slop lint if Stage 5 normalized metadata or embedded an inline infographic
        if markdown_mutated || final_title != draft.title || final_image_alt != draft.image_alt {
            seo_report = score_article(&ScoreInput {
                keyword: &scheduled.keyword,
                title: &final_title,
                slug: &final_slug,
                meta_description: &draft.meta_description,
                body_markdown: &final_markdown,
                cover_image_alt: Some(&final_image_alt),
                has_cover_image: true,
                site_domains: &site_refs,
                competitor_domains: &comp_refs,
                target_internal_links,
                target_word_count_floor: word_floor,
            });
            slop_lint = lint_slop(&final_title, &draft.meta_description, &final_markdown);
        }

        let yt_id = product
            .video_enabled
            .then_some(draft.youtube_video_id.as_deref())
            .flatten();
        let content_html = compile_article_html(&final_markdown, yt_id);

        let article_status =
            if scheduled.hold_for_human_review || !fact_audit.passed || !slop_lint.passed {
                ArticleStatus::HumanReview
            } else {
                ArticleStatus::Ready
            };

        let article_id = new_uuid_v7();
        let now = now_utc_iso();
        let tags_json = serde_json::to_string(&draft.tags)?;
        let seo_score = i64::from(seo_report.score);
        let word_count = i64::try_from(seo_report.word_count).unwrap_or(0);
        let seo_breakdown_json = serde_json::to_string(&seo_report)?;
        let fact_audit_json = serde_json::to_string(&fact_audit)?;
        let slop_lint_json = serde_json::to_string(&slop_lint)?;
        let image_url = Some(stored_cover.public_url);
        let image_local_path = stored_cover
            .local_path
            .map(|p| p.to_string_lossy().into_owned());

        let mut tx = self.pool.begin().await?;

        sqlx::query(
            "INSERT INTO articles (
                id, product_id, scheduled_keyword_id, keyword, title, slug, meta_description,
                content_markdown, content_html, image_url, image_local_path, image_alt,
                tags_json, seo_score, seo_breakdown_json, fact_audit_json, slop_lint_json,
                word_count, status, published_at, publish_error,
                force_published, force_published_at, content_collection, target_path_prefix,
                created_at, updated_at
             ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, NULL, NULL, 0, NULL, ?, ?, ?, ?)",
        )
        .bind(&article_id)
        .bind(&product.id)
        .bind(&scheduled.id)
        .bind(&scheduled.keyword)
        .bind(&final_title)
        .bind(&final_slug)
        .bind(&draft.meta_description)
        .bind(&final_markdown)
        .bind(&content_html)
        .bind(&image_url)
        .bind(&image_local_path)
        .bind(&final_image_alt)
        .bind(&tags_json)
        .bind(seo_score)
        .bind(&seo_breakdown_json)
        .bind(&fact_audit_json)
        .bind(&slop_lint_json)
        .bind(word_count)
        .bind(article_status.as_str())
        .bind(scheduled.content_collection.as_str())
        .bind(&scheduled.target_path_prefix)
        .bind(&now)
        .bind(&now)
        .execute(&mut *tx)
        .await?;

        sqlx::query(
            "INSERT INTO article_revisions (
                id, article_id, product_id, revision_number, reason,
                title, meta_description, content_markdown, seo_score,
                fact_audit_json, slop_lint_json, created_at
             ) VALUES (?, ?, ?, 1, 'initial_generation', ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(new_uuid_v7())
        .bind(&article_id)
        .bind(&product.id)
        .bind(&final_title)
        .bind(&draft.meta_description)
        .bind(&final_markdown)
        .bind(seo_score)
        .bind(&fact_audit_json)
        .bind(&slop_lint_json)
        .bind(&now)
        .execute(&mut *tx)
        .await?;

        sqlx::query(
            "UPDATE scheduled_keywords
             SET status = 'completed', article_id = ?, error_message = NULL, updated_at = ?
             WHERE id = ?",
        )
        .bind(&article_id)
        .bind(&now)
        .bind(&scheduled.id)
        .execute(&mut *tx)
        .await?;

        sqlx::query(
            "UPDATE job_runs
             SET state = 'completed', stage = 'completed', finished_at = ?, error_text = NULL
             WHERE id = ?",
        )
        .bind(&now)
        .bind(job_run_id)
        .execute(&mut *tx)
        .await?;

        tx.commit().await?;

        if let Some(tx_prog) = progress_tx {
            let _ = tx_prog
                .send(PipelineProgress {
                    job_run_id: job_run_id.to_string(),
                    scheduled_keyword_id: scheduled.id.clone(),
                    stage_number: 5,
                    stage: "completed".to_string(),
                    message: format!("Completed article generation ({article_id})"),
                })
                .await;
        }

        self.get_article(&article_id).await
    }
}

#[cfg(test)]
mod tests {
    use std::collections::VecDeque;
    use std::sync::Mutex;

    use async_trait::async_trait;

    use super::*;
    use crate::OutWriterEngine;
    use crate::db::init_pool;
    use crate::keywords::chat::ScheduleKeywordInput;
    use crate::keywords::links::ManualLinkTargetInput;
    use crate::models::{
        Competitor, FactCategory, JobRunState, Product, ScheduledKeywordStatus, TargetLength,
        new_uuid_v7, now_utc_iso,
    };
    use crate::providers::assets::{AssetUploadRequest, LocalAssetStore, StoredAsset};
    use crate::providers::cli::{CliKind, CliRequest, CliResponse, CliStreamEvent, StageRole};

    #[derive(Debug, Clone)]
    struct RecordedCliCall {
        role: StageRole,
        allow_web_search: bool,
        prompt: String,
    }

    struct ScriptedPipelineCli {
        calls: Mutex<Vec<RecordedCliCall>>,
        script: Mutex<VecDeque<(StageRole, Result<String, String>)>>,
    }

    impl ScriptedPipelineCli {
        fn new(steps: Vec<(StageRole, Result<String, String>)>) -> Self {
            Self {
                calls: Mutex::new(Vec::new()),
                script: Mutex::new(steps.into_iter().collect()),
            }
        }

        fn recorded_calls(&self) -> Vec<RecordedCliCall> {
            self.calls.lock().unwrap().clone()
        }
    }

    #[async_trait]
    impl CliRunner for ScriptedPipelineCli {
        async fn run(&self, req: CliRequest) -> Result<CliResponse, EngineError> {
            if req.role == StageRole::SvgDesigner {
                return Ok(CliResponse {
                    provider: CliKind::Claude,
                    text: r##"<svg viewBox="0 0 400 400"><circle cx="200" cy="200" r="140" fill="#4a3fd6" fill-opacity="0.22" stroke="#4a3fd6" stroke-width="4"/></svg>"##.to_string(),
                    duration_ms: 5,
                });
            }

            self.calls.lock().unwrap().push(RecordedCliCall {
                role: req.role,
                allow_web_search: req.allow_web_search,
                prompt: req.prompt.clone(),
            });

            let next = self.script.lock().unwrap().pop_front().unwrap_or_else(|| {
                panic!(
                    "unexpected extra CLI call for role {:?} with prompt:\n{}",
                    req.role, req.prompt
                )
            });

            assert_eq!(
                next.0, req.role,
                "expected scripted role {:?}, got {:?}",
                next.0, req.role
            );

            let provider = match req.role {
                StageRole::SerpResearch => CliKind::Gemini,
                StageRole::FactAuditor | StageRole::FactExtraction => CliKind::Codex,
                _ => CliKind::Claude,
            };

            match next.1 {
                Ok(text) => Ok(CliResponse {
                    provider,
                    text,
                    duration_ms: 25,
                }),
                Err(err) => Err(EngineError::External(err)),
            }
        }

        async fn stream(
            &self,
            req: CliRequest,
            _tx: mpsc::Sender<CliStreamEvent>,
        ) -> Result<CliResponse, EngineError> {
            self.run(req).await
        }
    }

    #[derive(Default)]
    struct SpyAssetStore {
        inner: Option<LocalAssetStore>,
        uploaded: Mutex<Vec<StoredAsset>>,
    }

    impl SpyAssetStore {
        fn new(dir: &std::path::Path) -> Self {
            Self {
                inner: Some(LocalAssetStore::new(dir, "https://assets.acmeapi.example/blog")),
                uploaded: Mutex::new(Vec::new()),
            }
        }

        fn uploads(&self) -> Vec<StoredAsset> {
            self.uploaded.lock().unwrap().clone()
        }
    }

    #[async_trait]
    impl AssetStore for SpyAssetStore {
        async fn put_asset(&self, req: AssetUploadRequest) -> Result<StoredAsset, EngineError> {
            let stored = self.inner.as_ref().unwrap().put_asset(req).await?;
            self.uploaded.lock().unwrap().push(stored.clone());
            Ok(stored)
        }
    }

    fn build_section_prose(seed_sentence: &str, target_words: usize) -> String {
        let mut words = Vec::new();
        while words.len() < target_words {
            for tok in seed_sentence.split_whitespace() {
                words.push(tok);
                if words.len() >= target_words {
                    break;
                }
            }
        }
        words.join(" ")
    }

    fn build_weak_fact_violating_draft_json() -> String {
        let sec1 = build_section_prose(
            "Contact enrichment api endpoints resolve B2B company records from domains and work emails using verified registries.",
            220,
        );
        let sec2 = build_section_prose(
            "At AcmeAPI each lookup is billed at $0.05 per credit across standard webhook batches for revenue teams.",
            220,
        );
        let sec3 = build_section_prose(
            "Queue workers retry HTTP 429 responses with exponential backoff and idempotency headers to prevent duplicate writes.",
            220,
        );
        let body = format!(
            "## What Enrichment Endpoints Return\n\n{sec1}\n\n\
             ## Billing and Throughput\n\n{sec2}\n\n\
             | Endpoint | Rate |\n| --- | --- |\n| Company Enrichment | $0.05 per credit |\n\n\
             ## Handling Retries\n\n{sec3}"
        );

        serde_json::json!({
            "title": "B2B Data Lookup Guide",
            "slug": "data-lookup",
            "meta_description": "Short summary without target phrase.",
            "tags": ["enrichment", "api"],
            "image_alt": "short",
            "body_markdown": body,
            "youtube_video_id": "https://www.youtube.com/watch?v=dQw4w9WgXcQ"
        })
        .to_string()
    }

    fn build_strong_clean_draft_json() -> String {
        let intro_p = build_section_prose(
            "A contact enrichment api turns raw signup emails and domains into structured firmographic and role fields within milliseconds.",
            250,
        );
        let sec2 = build_section_prose(
            "AcmeAPI processes synchronous and batch webhook requests where Company Enrichment costs 1 credit per call with deterministic schema validation.",
            250,
        );
        let sec3 = build_section_prose(
            "Production pipelines validate JSON payloads against RFC standards and track field-level match rates across North American and European domains.",
            250,
        );
        let sec4 = build_section_prose(
            "Idempotency keys and dead-letter queues protect downstream CRM sync workers when upstream providers throttle burst traffic during imports.",
            250,
        );
        let sec5 = build_section_prose(
            "Engineering teams benchmark p95 latency, schema completeness, and webhook signature verification before routing live signup events.",
            250,
        );

        let body = format!(
            "## How a Contact Enrichment API Resolves Records\n\n\
             {intro_p} Explore our [Company Enrichment Docs](https://acmeapi.example/docs/company-enrichment) and [RFC 9110 HTTP Semantics](https://datatracker.ietf.org/doc/html/rfc9110).\n\n\
             ## Credit Usage and Endpoint Benchmarks\n\n\
             {sec2} Review [AcmeAPI Pricing](https://acmeapi.example/pricing) for monthly credit tiers.\n\n\
             | Endpoint | Cost | p95 Latency |\n\
             | :--- | :--- | ---: |\n\
             | Company Enrichment | 1 credit per call | 140ms |\n\
             | Person Waterfall | 2 credits per call | 310ms |\n\n\
             ## Schema Validation and Match Rate Audits\n\n\
             {sec3} Compare against [JSON Schema Draft 2020-12](https://json-schema.org/draft/2020-12/schema).\n\n\
             ## Webhook Retries and Idempotency Patterns\n\n\
             {sec4} Configure callbacks in the [Webhook Integration Guide](https://acmeapi.example/docs/webhooks).\n\n\
             ## Production Rollout Checklist\n\n\
             {sec5}"
        );

        serde_json::json!({
            "title": "Contact Enrichment API: Architecture, Credits, and Webhooks",
            "slug": "contact-enrichment-api-guide",
            "meta_description": "Build a reliable contact enrichment api pipeline with verified credit rates, GFM schema benchmarks, and idempotent webhook retries.",
            "tags": ["contact enrichment api", "b2b data", "webhooks"],
            "image_alt": "Contact enrichment API architecture and credit benchmark diagram",
            "body_markdown": body,
            "youtube_video_id": "https://www.youtube.com/watch?v=dQw4w9WgXcQ",
            "infographic_spec": {
                "kind": "comparison_bars",
                "title": "Endpoint Credit Cost per Call",
                "subtitle": "Verified AcmeAPI endpoint credit consumption",
                "brand_name": "AcmeAPI",
                "brand_color": "#4a3fd6",
                "unit_label": "credits",
                "headers": [],
                "rows": [],
                "metrics": [
                    {
                        "label": "Company Enrichment",
                        "value": 1.0,
                        "display_value": "1 credit",
                        "secondary_note": "140ms p95",
                        "highlight": true
                    },
                    {
                        "label": "Person Waterfall",
                        "value": 2.0,
                        "display_value": "2 credits",
                        "secondary_note": "310ms p95",
                        "highlight": false
                    }
                ],
                "logical_width": 800,
                "logical_height": 450,
                "scale": 2.0
            }
        })
        .to_string()
    }

    #[tokio::test]
    async fn pipeline_triggers_targeted_fix_pass_when_fact_auditor_flags_wrong_credit_price() {
        let tmp = tempfile::tempdir().unwrap();
        let pool = init_pool(&tmp.path().join("pipeline.db")).await.unwrap();
        let vault = Vault::new_file(tmp.path().join("secrets.vault"), b"test-master-key");

        let mut product = Product::new_default("AcmeAPI", "https://acmeapi.example");
        product.featured_image_style = "blueprint".to_string();
        product.infographics_enabled = true;
        product.video_enabled = true;
        product.tone_and_style = "Direct engineering".to_string();
        product.global_article_instructions = "Cite exact credit costs from facts.".to_string();

        let asset_store = Arc::new(SpyAssetStore::new(&tmp.path().join("assets")));
        let base_engine =
            OutWriterEngine::new(pool.clone(), vault).with_asset_store(asset_store.clone());
        let product = base_engine.products().create(&product).await.unwrap();
        base_engine
            .products()
            .upsert_competitor(&Competitor {
                id: new_uuid_v7(),
                product_id: product.id.clone(),
                name: "Apollo".to_string(),
                domain: "apollo.io".to_string(),
                created_at: now_utc_iso(),
                updated_at: now_utc_iso(),
            })
            .await
            .unwrap();

        let price_fact = base_engine
            .knowledge()
            .upsert_manual_fact(
                &product.id,
                None,
                FactCategory::OfferPrices,
                "Company Enrichment costs 1 credit per call",
                true,
            )
            .await
            .unwrap();

        for (url, anchor) in [
            (
                "https://acmeapi.example/docs/company-enrichment",
                "Company Enrichment Docs",
            ),
            ("https://acmeapi.example/pricing", "AcmeAPI Pricing"),
            (
                "https://acmeapi.example/docs/webhooks",
                "Webhook Integration Guide",
            ),
        ] {
            base_engine
                .link_targets()
                .upsert_manual(ManualLinkTargetInput {
                    id: None,
                    product_id: product.id.clone(),
                    url: url.to_string(),
                    title: Some(anchor.to_string()),
                    anchor_texts: vec![anchor.to_string()],
                    is_prioritized: true,
                })
                .await
                .unwrap();
        }

        let mut sched_input = ScheduleKeywordInput::new("contact enrichment api", "2027-01-12");
        sched_input.target_length = TargetLength::Short;
        let batch = base_engine
            .keyword_chat()
            .schedule_keywords(&product.id, &[sched_input])
            .await
            .unwrap();
        let scheduled = &batch.scheduled[0];

        let initial_bad_draft = build_weak_fact_violating_draft_json();
        let fixed_clean_draft = build_strong_clean_draft_json();

        let bad_audit_json = serde_json::json!({
            "passed": false,
            "violations": [
                {
                    "quote": "each lookup is billed at $0.05 per credit",
                    "violated_fact_id": price_fact.id,
                    "explanation": "Draft invented a $0.05 per-credit price contradicting the enabled pricing fact.",
                    "fix": "State that Company Enrichment costs 1 credit per call without inventing dollar credit prices."
                }
            ]
        })
        .to_string();

        let clean_audit_json = serde_json::json!({
            "passed": true,
            "violations": []
        })
        .to_string();

        let scripted_cli = Arc::new(ScriptedPipelineCli::new(vec![
            (
                StageRole::SerpResearch,
                Ok("SERP Intent: Technical B2B guide comparing contact enrichment API endpoints, webhook retries, and credit usage.".to_string()),
            ),
            (
                StageRole::ArticleDraft,
                Ok("## Outline\n1. How a Contact Enrichment API Resolves Records\n2. Credit Usage and Endpoint Benchmarks\n3. Schema Validation\n4. Webhook Retries\n5. Rollout Checklist".to_string()),
            ),
            (StageRole::ArticleDraft, Ok(initial_bad_draft.clone())),
            (StageRole::SlopEditor, Ok(initial_bad_draft)),
            (StageRole::FactAuditor, Ok(bad_audit_json)),
            (StageRole::ArticleDraft, Ok(fixed_clean_draft)),
            (StageRole::FactAuditor, Ok(clean_audit_json)),
        ]));

        let engine = base_engine.with_cli_runner(scripted_cli.clone());

        let (progress_tx, mut progress_rx) = mpsc::channel(32);
        let article = engine
            .articles()
            .generate_for_scheduled(&scheduled.id, Some(progress_tx))
            .await
            .expect("5-stage pipeline should succeed after 1 targeted revision pass");

        let mut seen_stages = Vec::new();
        while let Ok(ev) = progress_rx.try_recv() {
            seen_stages.push(ev.stage_number);
        }
        for s in 1..=5 {
            assert!(
                seen_stages.contains(&s),
                "expected progress notification for stage {s}, got {seen_stages:?}"
            );
        }

        let calls = scripted_cli.recorded_calls();
        assert_eq!(
            calls.len(),
            7,
            "expected 7 scripted CLI calls (with 1 revision pass)"
        );
        assert_eq!(calls[0].role, StageRole::SerpResearch);
        assert!(
            calls[0].allow_web_search,
            "Stage 1 must enable allow_web_search"
        );
        assert_eq!(calls[1].role, StageRole::ArticleDraft);
        assert!(
            !calls[1].allow_web_search,
            "Stage 2 must disable allow_web_search"
        );
        assert!(
            calls[1]
                .prompt
                .contains("Company Enrichment costs 1 credit per call")
                && calls[1].prompt.contains("https://acmeapi.example/pricing"),
            "Stage 2 prompt must include retrieved facts and selected internal link targets"
        );
        assert_eq!(calls[2].role, StageRole::ArticleDraft);
        assert_eq!(calls[3].role, StageRole::SlopEditor);
        assert_eq!(calls[4].role, StageRole::FactAuditor);
        assert_eq!(calls[5].role, StageRole::ArticleDraft);
        assert!(
            calls[5].prompt.contains("$0.05 per credit")
                && calls[5]
                    .prompt
                    .contains("Company Enrichment costs 1 credit per call")
                && calls[5].prompt.contains("keywordInTitle"),
            "Stage 4 revision prompt must supply exact FactViolations and sub-max SEO CheckScores"
        );
        assert_eq!(calls[6].role, StageRole::FactAuditor);

        assert_eq!(article.status, ArticleStatus::Ready);
        assert!(
            article.seo_score >= 80,
            "expected SEO score >= 80 after revision, got {}",
            article.seo_score
        );
        assert!(!article.content_markdown.contains("$0.05 per credit"));
        assert!(article.content_markdown.contains("1 credit per call"));
        assert!(article.content_html.contains("<table>"));
        assert!(
            article.content_html.contains("<td>1 credit per call</td>")
                || article.content_html.contains(">1 credit per call</td>")
        );
        assert!(
            article
                .content_html
                .contains(r#"src="https://www.youtube.com/embed/dQw4w9WgXcQ""#),
            "expected YouTube embed in compiled HTML, got: {}",
            article.content_html
        );

        let final_audit: FactAuditReport = serde_json::from_str(&article.fact_audit_json).unwrap();
        assert!(final_audit.passed && final_audit.violations.is_empty());

        let uploads = asset_store.uploads();
        assert_eq!(
            uploads.len(),
            2,
            "expected Featured Cover + Inline Infographic uploaded via AssetStore"
        );
        assert!(uploads[0].size_bytes > 2_000);
        assert!(uploads[1].size_bytes > 2_000);
        assert_eq!(
            article.image_url.as_deref(),
            Some("https://assets.acmeapi.example/blog/contact-enrichment-api-guide-cover.webp")
        );
        assert!(article.image_local_path.is_some());
        assert!(
            article.content_markdown.contains(
                "https://assets.acmeapi.example/blog/contact-enrichment-api-guide-infographic.webp"
            ),
            "expected inline infographic URL embedded in content_markdown"
        );

        let fetched = engine.articles().get_article(&article.id).await.unwrap();
        assert_eq!(fetched.id, article.id);
        let by_slug = engine
            .articles()
            .get_article_by_slug(&product.id, "contact-enrichment-api-guide")
            .await
            .unwrap();
        assert_eq!(by_slug.as_ref().map(|a| a.id.as_str()), Some(article.id.as_str()));
        let listed = engine.articles().list_articles(&product.id).await.unwrap();
        assert_eq!(listed.len(), 1);

        let revisions = engine.articles().list_revisions(&article.id).await.unwrap();
        assert_eq!(revisions.len(), 1);
        assert_eq!(revisions[0].revision_number, 1);
        assert_eq!(revisions[0].reason, "initial_generation");

        let updated_sched = engine
            .articles()
            .get_scheduled_keyword(&scheduled.id)
            .await
            .unwrap();
        assert_eq!(updated_sched.status, ScheduledKeywordStatus::Completed);
        assert_eq!(
            updated_sched.article_id.as_deref(),
            Some(article.id.as_str())
        );

        let jobs = engine.articles().list_job_runs(&product.id).await.unwrap();
        assert_eq!(jobs.len(), 1);
        assert_eq!(jobs[0].job_type, "article_generation");
        assert_eq!(jobs[0].state, JobRunState::Completed);
        assert!(jobs[0].finished_at.is_some());

        let edited = engine
            .articles()
            .save_article_edits(
                &article.id,
                SaveArticleEditsInput {
                    title: Some(
                        "Contact Enrichment API: Production Credits, Schemas, and Webhooks"
                            .to_string(),
                    ),
                    reason: "editor_polish".to_string(),
                    ..Default::default()
                },
            )
            .await
            .unwrap();
        assert_eq!(
            edited.title,
            "Contact Enrichment API: Production Credits, Schemas, and Webhooks"
        );
        assert!(
            edited
                .content_html
                .contains(r#"src="https://www.youtube.com/embed/dQw4w9WgXcQ""#),
            "save_article_edits should preserve existing YouTube embed when youtube_video_id is omitted"
        );
        let revisions_after_edit = engine.articles().list_revisions(&article.id).await.unwrap();
        assert_eq!(revisions_after_edit.len(), 2);
        assert_eq!(revisions_after_edit[1].revision_number, 2);
        assert_eq!(revisions_after_edit[1].reason, "editor_polish");
    }

    #[tokio::test]
    async fn pipeline_caps_revision_at_one_pass_and_saves_draft_status_when_violations_remain() {
        let tmp = tempfile::tempdir().unwrap();
        let pool = init_pool(&tmp.path().join("cap.db")).await.unwrap();
        let vault = Vault::new_file(tmp.path().join("secrets.vault"), b"test-master-key");

        let mut product = Product::new_default("AcmeAPI", "https://acmeapi.example");
        product.infographics_enabled = false;
        let base_engine = OutWriterEngine::new(pool.clone(), vault);
        let product = base_engine.products().create(&product).await.unwrap();

        let batch = base_engine
            .keyword_chat()
            .schedule_keywords(
                &product.id,
                &[ScheduleKeywordInput::new(
                    "contact enrichment api",
                    "2027-01-13",
                )],
            )
            .await
            .unwrap();
        let scheduled = &batch.scheduled[0];

        let bad_draft = build_weak_fact_violating_draft_json();
        let still_failing_audit = serde_json::json!({
            "passed": false,
            "violations": [{
                "quote": "$0.05 per credit",
                "violated_fact_id": null,
                "explanation": "Unverified dollar price remains.",
                "fix": "Remove unverified dollar price."
            }]
        })
        .to_string();

        let scripted_cli = Arc::new(ScriptedPipelineCli::new(vec![
            (StageRole::SerpResearch, Ok("SERP brief".into())),
            (StageRole::ArticleDraft, Ok("## Outline".into())),
            (StageRole::ArticleDraft, Ok(bad_draft.clone())),
            (StageRole::SlopEditor, Ok(bad_draft.clone())),
            (StageRole::FactAuditor, Ok(still_failing_audit.clone())),
            (StageRole::ArticleDraft, Ok(bad_draft)),
            (StageRole::FactAuditor, Ok(still_failing_audit)),
        ]));

        let engine = base_engine.with_cli_runner(scripted_cli.clone());
        let article = engine
            .articles()
            .generate_for_scheduled(&scheduled.id, None)
            .await
            .unwrap();

        assert_eq!(scripted_cli.recorded_calls().len(), 7);
        assert_eq!(article.status, ArticleStatus::HumanReview);
        let local_cover_path = article
            .image_local_path
            .as_deref()
            .expect("default LocalAssetStore should populate image_local_path");
        assert!(std::path::Path::new(local_cover_path).is_file());
    }

    #[test]
    fn parse_fact_audit_json_handles_fenced_blocks_and_forces_passed_false_when_violations_exist() {
        let inconsistent = "```json\n{\"passed\": true, \"violations\": [{\"quote\": \"$9/mo\", \"violated_fact_id\": null, \"explanation\": \"unverified\", \"fix\": \"remove\"}]}\n```";
        let report = parse_fact_audit_json(inconsistent).unwrap();
        assert!(
            !report.passed,
            "non-empty violations must force passed = false"
        );
        assert_eq!(report.violations.len(), 1);
    }

    #[tokio::test]
    async fn pipeline_marks_job_run_and_scheduled_keyword_failed_when_cli_stage_errors() {
        let tmp = tempfile::tempdir().unwrap();
        let pool = init_pool(&tmp.path().join("fail.db")).await.unwrap();
        let vault = Vault::new_file(tmp.path().join("secrets.vault"), b"test-master-key");

        let product = Product::new_default("AcmeAPI", "https://acmeapi.example");
        let base_engine = OutWriterEngine::new(pool.clone(), vault);
        let product = base_engine.products().create(&product).await.unwrap();

        let batch = base_engine
            .keyword_chat()
            .schedule_keywords(
                &product.id,
                &[ScheduleKeywordInput::new(
                    "contact enrichment api",
                    "2027-01-14",
                )],
            )
            .await
            .unwrap();
        let scheduled = &batch.scheduled[0];

        let scripted_cli = Arc::new(ScriptedPipelineCli::new(vec![
            (StageRole::SerpResearch, Ok("SERP brief".into())),
            (
                StageRole::ArticleDraft,
                Err("claude CLI timed out during Stage 2 outline".into()),
            ),
        ]));

        let engine = base_engine.with_cli_runner(scripted_cli);
        let res = engine
            .articles()
            .generate_for_scheduled(&scheduled.id, None)
            .await;
        assert!(res.is_err());

        let failed_sched = engine
            .articles()
            .get_scheduled_keyword(&scheduled.id)
            .await
            .unwrap();
        assert_eq!(failed_sched.status, ScheduledKeywordStatus::Failed);
        assert!(
            failed_sched
                .error_message
                .as_deref()
                .unwrap_or("")
                .contains("Stage 2 outline")
        );

        let jobs = engine.articles().list_job_runs(&product.id).await.unwrap();
        assert_eq!(jobs.len(), 1);
        assert_eq!(jobs[0].state, JobRunState::Failed);
        assert_eq!(jobs[0].stage, "stage_2_outline");
        assert!(
            jobs[0]
                .error_text
                .as_deref()
                .unwrap_or("")
                .contains("Stage 2 outline")
        );
    }

    #[tokio::test]
    async fn save_article_edits_enforces_ready_gate_against_slop_and_fact_violations() {
        let tmp = tempfile::tempdir().unwrap();
        let pool = init_pool(&tmp.path().join("ready_gate.db")).await.unwrap();
        let vault = Vault::new_file(tmp.path().join("secrets.vault"), b"test-master-key");

        let mut product = Product::new_default("AcmeAPI", "https://acmeapi.example");
        product.infographics_enabled = false;
        let base_engine = OutWriterEngine::new(pool.clone(), vault);
        let product = base_engine.products().create(&product).await.unwrap();

        let mut sched = ScheduleKeywordInput::new("contact enrichment api", "2027-01-15");
        sched.target_length = TargetLength::Short;
        let batch = base_engine
            .keyword_chat()
            .schedule_keywords(&product.id, &[sched])
            .await
            .unwrap();
        let scheduled = &batch.scheduled[0];

        let clean_draft = build_strong_clean_draft_json();
        let clean_audit = serde_json::json!({ "passed": true, "violations": [] }).to_string();

        let scripted_cli = Arc::new(ScriptedPipelineCli::new(vec![
            (StageRole::SerpResearch, Ok("SERP brief".into())),
            (StageRole::ArticleDraft, Ok("## Outline".into())),
            (StageRole::ArticleDraft, Ok(clean_draft.clone())),
            (StageRole::SlopEditor, Ok(clean_draft)),
            (StageRole::FactAuditor, Ok(clean_audit)),
        ]));

        let engine = base_engine.with_cli_runner(scripted_cli);
        let article = engine
            .articles()
            .generate_for_scheduled(&scheduled.id, None)
            .await
            .unwrap();
        assert_eq!(article.status, ArticleStatus::Ready);

        // 1. Introducing banned slop while requesting status = Ready must downgrade to Draft
        let sloppy_edit = engine
            .articles()
            .save_article_edits(
                &article.id,
                SaveArticleEditsInput {
                    content_markdown: Some(
                        "## Overview\n\nLet's dive in and delve into this paradigm shift."
                            .to_string(),
                    ),
                    status: Some(ArticleStatus::Ready),
                    reason: "sloppy_manual_edit".to_string(),
                    ..Default::default()
                },
            )
            .await
            .unwrap();
        assert_eq!(
            sloppy_edit.status,
            ArticleStatus::HumanReview,
            "articles with slop violations must never be saved as Ready"
        );

        // 2. Restoring clean prose while passing inconsistent FactAuditReport (`passed: true` + non-empty violations)
        // must normalize `passed = false` and downgrade Ready to Draft
        let fact_violating_edit = engine
            .articles()
            .save_article_edits(
                &article.id,
                SaveArticleEditsInput {
                    content_markdown: Some(article.content_markdown.clone()),
                    status: Some(ArticleStatus::Ready),
                    fact_audit: Some(FactAuditReport {
                        passed: true,
                        violations: vec![FactViolation {
                            quote: "unverified SLA".to_string(),
                            violated_fact_id: None,
                            explanation: "Unverified 99.999% SLA claim".to_string(),
                            fix: "Remove SLA claim".to_string(),
                        }],
                    }),
                    reason: "audit_flagged_edit".to_string(),
                    ..Default::default()
                },
            )
            .await
            .unwrap();
        assert_eq!(
            fact_violating_edit.status,
            ArticleStatus::HumanReview,
            "articles with unresolved fact violations must downgrade Ready to HumanReview"
        );
        let stored_audit: FactAuditReport =
            serde_json::from_str(&fact_violating_edit.fact_audit_json).unwrap();
        assert!(
            !stored_audit.passed,
            "non-empty violations in input.fact_audit must persist passed = false"
        );

        // 3. Omitting `fact_audit` (`None`) while existing `fact_audit_json` still has violations must keep blocking Ready
        let still_blocked = engine
            .articles()
            .save_article_edits(
                &article.id,
                SaveArticleEditsInput {
                    status: Some(ArticleStatus::Ready),
                    reason: "attempt_force_ready".to_string(),
                    ..Default::default()
                },
            )
            .await
            .unwrap();
        assert_eq!(still_blocked.status, ArticleStatus::HumanReview);

        // 4. Clearing fact violations with clean prose allows promoting back to Ready
        let promoted = engine
            .articles()
            .save_article_edits(
                &article.id,
                SaveArticleEditsInput {
                    status: Some(ArticleStatus::Ready),
                    fact_audit: Some(FactAuditReport {
                        passed: true,
                        violations: Vec::new(),
                    }),
                    reason: "resolved_violations".to_string(),
                    ..Default::default()
                },
            )
            .await
            .unwrap();
        assert_eq!(promoted.status, ArticleStatus::Ready);

        // 5. Corrupting stored `fact_audit_json` in SQLite must fail CLOSED (downgrade Ready -> Draft), never open!
        sqlx::query("UPDATE articles SET fact_audit_json = '{not-valid-json' WHERE id = ?")
            .bind(&article.id)
            .execute(&pool)
            .await
            .unwrap();
        let malformed_saved = engine
            .articles()
            .save_article_edits(
                &article.id,
                SaveArticleEditsInput {
                    status: Some(ArticleStatus::Ready),
                    reason: "malformed_fact_audit_check".to_string(),
                    ..Default::default()
                },
            )
            .await
            .unwrap();
        assert_eq!(
            malformed_saved.status,
            ArticleStatus::HumanReview,
            "malformed stored fact_audit_json must fail closed to HumanReview"
        );
        let parsed_after_malformed: FactAuditReport =
            serde_json::from_str(&malformed_saved.fact_audit_json).unwrap();
        assert!(!parsed_after_malformed.passed);
        assert_eq!(parsed_after_malformed.violations.len(), 1);
    }

    #[tokio::test]
    async fn pipeline_suppresses_youtube_embed_when_video_disabled_and_ignores_truncated_json_from_slop_editor()
    {
        let tmp = tempfile::tempdir().unwrap();
        let pool = init_pool(&tmp.path().join("video_and_slop_guard.db"))
            .await
            .unwrap();
        let vault = Vault::new_file(tmp.path().join("secrets.vault"), b"test-master-key");

        let mut product = Product::new_default("AcmeAPI", "https://acmeapi.example");
        product.video_enabled = false;
        product.infographics_enabled = false;
        let base_engine = OutWriterEngine::new(pool.clone(), vault);
        let product = base_engine.products().create(&product).await.unwrap();

        let mut sched = ScheduleKeywordInput::new("contact enrichment api", "2027-01-16");
        sched.target_length = TargetLength::Short;
        let batch = base_engine
            .keyword_chat()
            .schedule_keywords(&product.id, &[sched])
            .await
            .unwrap();
        let scheduled = &batch.scheduled[0];

        // `build_strong_clean_draft_json()` populates `youtube_video_id`, even though `product.video_enabled` is false.
        let clean_draft = build_strong_clean_draft_json();
        let truncated_slop_json =
            "```json\n{\"title\": \"Contact Enrichment API\", \"body_markdown\": \"## Truncated"
                .to_string();
        let clean_audit = serde_json::json!({ "passed": true, "violations": [] }).to_string();

        let scripted_cli = Arc::new(ScriptedPipelineCli::new(vec![
            (StageRole::SerpResearch, Ok("SERP brief".into())),
            (StageRole::ArticleDraft, Ok("## Outline".into())),
            (StageRole::ArticleDraft, Ok(clean_draft)),
            // Malformed/truncated JSON from SlopEditor must NOT overwrite `body_markdown`!
            (StageRole::SlopEditor, Ok(truncated_slop_json)),
            (StageRole::FactAuditor, Ok(clean_audit)),
        ]));

        let engine = base_engine.with_cli_runner(scripted_cli.clone());
        let article = engine
            .articles()
            .generate_for_scheduled(&scheduled.id, None)
            .await
            .unwrap();

        assert!(
            !article.content_markdown.contains("```json")
                && !article.content_markdown.contains("Truncated")
                && article
                    .content_markdown
                    .contains("Company Enrichment costs 1 credit per call"),
            "truncated JSON from SlopEditor must not clobber initial_draft.body_markdown: {}",
            article.content_markdown
        );
        assert!(
            !article.content_html.contains("<iframe")
                && !article.content_html.contains("youtube.com/embed"),
            "product.video_enabled == false must suppress LLM youtube_video_id embed in Stage 5: {}",
            article.content_html
        );
    }

    #[tokio::test]
    async fn reaudit_article_facts_reruns_stage4_and_promotes_human_review_to_ready_when_clean() {
        let tmp = tempfile::tempdir().unwrap();
        let pool = init_pool(&tmp.path().join("reaudit.db")).await.unwrap();
        let vault = Vault::new_file(tmp.path().join("secrets.vault"), b"test-master-key");

        let mut product = Product::new_default("AcmeAPI", "https://acmeapi.example");
        product.infographics_enabled = false;
        let base_engine = OutWriterEngine::new(pool.clone(), vault);
        let product = base_engine.products().create(&product).await.unwrap();

        let mut sched = ScheduleKeywordInput::new("contact enrichment api", "2027-01-16");
        sched.target_length = TargetLength::Short;
        let batch = base_engine
            .keyword_chat()
            .schedule_keywords(&product.id, &[sched])
            .await
            .unwrap();
        let scheduled = &batch.scheduled[0];

        let bad_draft = build_weak_fact_violating_draft_json();
        let failing_audit = serde_json::json!({
            "passed": false,
            "violations": [{
                "quote": "$0.05 per credit",
                "violated_fact_id": null,
                "explanation": "Unverified dollar price.",
                "fix": "Remove unverified dollar price."
            }]
        })
        .to_string();
        let clean_audit = serde_json::json!({ "passed": true, "violations": [] }).to_string();

        let scripted_cli = Arc::new(ScriptedPipelineCli::new(vec![
            (StageRole::SerpResearch, Ok("SERP brief".into())),
            (StageRole::ArticleDraft, Ok("## Outline".into())),
            (StageRole::ArticleDraft, Ok(bad_draft.clone())),
            (StageRole::SlopEditor, Ok(bad_draft.clone())),
            (StageRole::FactAuditor, Ok(failing_audit)),
            (StageRole::ArticleDraft, Ok(bad_draft)),
            (StageRole::FactAuditor, Ok(serde_json::json!({
                "passed": false,
                "violations": [{ "quote": "$0.05", "violated_fact_id": null, "explanation": "still wrong", "fix": "fix" }]
            }).to_string())),
            // Explicit manual reaudit call
            (StageRole::FactAuditor, Ok(clean_audit)),
        ]));

        let engine = base_engine.with_cli_runner(scripted_cli);
        let blocked = engine
            .articles()
            .generate_for_scheduled(&scheduled.id, None)
            .await
            .unwrap();
        assert_eq!(blocked.status, ArticleStatus::HumanReview);

        // Transition to Ready without reaudit must fail
        assert!(
            engine
                .articles()
                .transition_article_status(&blocked.id, ArticleStatus::Ready)
                .await
                .is_err()
        );

        // Edit body cleanly and run reaudit_article_facts -> promotes to Ready
        let clean_body = build_strong_clean_draft_json();
        let parsed_clean: DraftPayload = serde_json::from_str(&clean_body).unwrap();
        engine
            .articles()
            .save_article_edits(
                &blocked.id,
                SaveArticleEditsInput {
                    content_markdown: Some(parsed_clean.body_markdown),
                    reason: "fixed_facts".to_string(),
                    ..Default::default()
                },
            )
            .await
            .unwrap();

        let reaudited = engine
            .articles()
            .reaudit_article_facts(&blocked.id)
            .await
            .unwrap();
        assert_eq!(reaudited.status, ArticleStatus::Ready);
        let audit_after = parse_stored_fact_audit_fail_closed(&reaudited.fact_audit_json);
        assert!(audit_after.passed);
    }
}
