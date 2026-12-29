use std::collections::HashSet;
use std::fmt;
use std::sync::LazyLock;

use pulldown_cmark::{Event, HeadingLevel, Options, Parser, Tag, TagEnd};
use scraper::{Html, Selector};
use serde::{Deserialize, Serialize};
use url::Url;

use crate::models::TargetLength;

pub const MAX_RAW_SEO_POINTS: u16 = 106;

const STOPWORDS: &[&str] = &[
    "a", "an", "and", "are", "as", "at", "be", "by", "for", "from", "how", "in", "into", "is",
    "it", "of", "on", "or", "that", "the", "their", "this", "to", "vs", "what", "when", "where",
    "which", "who", "why", "with", "your",
];

static ANCHOR_SELECTOR: LazyLock<Selector> =
    LazyLock::new(|| Selector::parse("a[href]").expect("valid a[href] selector"));
static IMG_SELECTOR: LazyLock<Selector> =
    LazyLock::new(|| Selector::parse("img").expect("valid img selector"));

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ScoreTier {
    Strong,
    Fair,
    Weak,
}

impl ScoreTier {
    pub fn from_score(score: u8) -> Self {
        if score >= 80 {
            Self::Strong
        } else if score >= 56 {
            Self::Fair
        } else {
            Self::Weak
        }
    }

    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Strong => "strong",
            Self::Fair => "fair",
            Self::Weak => "weak",
        }
    }
}

impl fmt::Display for ScoreTier {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScoreInput<'a> {
    pub keyword: &'a str,
    pub title: &'a str,
    pub slug: &'a str,
    pub meta_description: &'a str,
    pub body_markdown: &'a str,
    pub cover_image_alt: Option<&'a str>,
    pub has_cover_image: bool,
    pub site_domains: &'a [&'a str],
    pub competitor_domains: &'a [&'a str],
    pub target_internal_links: usize,
    pub target_word_count_floor: usize,
}

impl<'a> Default for ScoreInput<'a> {
    fn default() -> Self {
        Self {
            keyword: "",
            title: "",
            slug: "",
            meta_description: "",
            body_markdown: "",
            cover_image_alt: None,
            has_cover_image: false,
            site_domains: &[],
            competitor_domains: &[],
            target_internal_links: 3,
            target_word_count_floor: 1500,
        }
    }
}

impl<'a> ScoreInput<'a> {
    pub fn word_floor_for(target_length: TargetLength) -> usize {
        match target_length {
            TargetLength::Short => 1200,
            TargetLength::Auto
            | TargetLength::Medium
            | TargetLength::Long
            | TargetLength::Comprehensive => 1500,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CheckScore {
    pub key: String,
    pub label: String,
    pub earned_points: u8,
    pub max_points: u8,
    pub passed: bool,
    pub detail: String,
}

impl CheckScore {
    fn new(key: &str, label: &str, earned_points: u8, max_points: u8, detail: String) -> Self {
        let clamped = earned_points.min(max_points);
        Self {
            key: key.to_string(),
            label: label.to_string(),
            earned_points: clamped,
            max_points,
            passed: clamped == max_points,
            detail,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SeoScoreReport {
    pub score: u8,
    pub raw_points: u16,
    pub max_raw_points: u16,
    pub tier: ScoreTier,
    pub word_count: usize,
    pub checks: Vec<CheckScore>,
}

#[derive(Debug, Clone)]
struct ParsedHeading {
    level: u8,
    text: String,
}

#[derive(Debug, Default)]
struct ParsedBody {
    words: Vec<String>,
    headings: Vec<ParsedHeading>,
    h2_section_word_counts: Vec<usize>,
    links: Vec<String>,
    inline_image_alts: Vec<String>,
}

fn heading_level_to_u8(level: HeadingLevel) -> u8 {
    match level {
        HeadingLevel::H1 => 1,
        HeadingLevel::H2 => 2,
        HeadingLevel::H3 => 3,
        HeadingLevel::H4 => 4,
        HeadingLevel::H5 => 5,
        HeadingLevel::H6 => 6,
    }
}

fn split_prose_words(fragment: &str) -> Vec<String> {
    fragment
        .split_whitespace()
        .filter(|tok| tok.chars().any(char::is_alphanumeric))
        .map(ToString::to_string)
        .collect()
}

fn tokenize_alphanumeric(text: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut current = String::new();
    for ch in text.chars() {
        if ch.is_alphanumeric() {
            for lower in ch.to_lowercase() {
                current.push(lower);
            }
        } else if !current.is_empty() {
            tokens.push(std::mem::take(&mut current));
        }
    }
    if !current.is_empty() {
        tokens.push(current);
    }
    tokens
}

fn extract_significant_keyword_tokens(keyword: &str) -> Vec<String> {
    let all = tokenize_alphanumeric(keyword);
    if all.is_empty() {
        return Vec::new();
    }
    let stop_set: HashSet<&str> = STOPWORDS.iter().copied().collect();
    let mut seen = HashSet::new();
    let mut filtered = Vec::new();
    for tok in &all {
        if !stop_set.contains(tok.as_str()) && seen.insert(tok.clone()) {
            filtered.push(tok.clone());
        }
    }
    if filtered.is_empty() {
        for tok in all {
            if seen.insert(tok.clone()) {
                filtered.push(tok);
            }
        }
    }
    filtered
}

fn contains_exact_keyword_phrase(haystack_tokens: &[String], keyword_seq: &[String]) -> bool {
    if keyword_seq.is_empty() || haystack_tokens.len() < keyword_seq.len() {
        return false;
    }
    haystack_tokens
        .windows(keyword_seq.len())
        .any(|win| win == keyword_seq)
}

fn count_matching_tokens(haystack_tokens: &[String], kw_tokens: &[String]) -> usize {
    if kw_tokens.is_empty() {
        return 0;
    }
    let set: HashSet<&str> = haystack_tokens.iter().map(String::as_str).collect();
    kw_tokens
        .iter()
        .filter(|tok| set.contains(tok.as_str()))
        .count()
}

fn parse_body_markdown(markdown: &str) -> ParsedBody {
    let opts = Options::ENABLE_TABLES
        | Options::ENABLE_STRIKETHROUGH
        | Options::ENABLE_HEADING_ATTRIBUTES;
    let parser = Parser::new_ext(markdown, opts);

    let mut out = ParsedBody::default();
    let mut code_block_depth: usize = 0;
    let mut image_alt_stack: Vec<String> = Vec::new();
    let mut current_heading: Option<(u8, String)> = None;
    let mut in_h2_section = false;

    for event in parser {
        match event {
            Event::Start(Tag::CodeBlock(_)) => {
                code_block_depth += 1;
            }
            Event::End(TagEnd::CodeBlock) => {
                code_block_depth = code_block_depth.saturating_sub(1);
            }
            Event::Start(Tag::Image { .. }) if code_block_depth == 0 => {
                image_alt_stack.push(String::new());
            }
            Event::End(TagEnd::Image) if code_block_depth == 0 => {
                if let Some(alt) = image_alt_stack.pop() {
                    if image_alt_stack.is_empty() {
                        out.inline_image_alts.push(alt);
                    } else if let Some(parent) = image_alt_stack.last_mut() {
                        parent.push_str(&alt);
                    }
                }
            }
            Event::Start(Tag::Link { dest_url, .. }) if code_block_depth == 0 => {
                out.links.push(dest_url.to_string());
            }
            Event::Start(Tag::Heading { level, .. }) if code_block_depth == 0 => {
                let lvl = heading_level_to_u8(level);
                if lvl <= 2 {
                    in_h2_section = false;
                }
                current_heading = Some((lvl, String::new()));
            }
            Event::End(TagEnd::Heading(level)) if code_block_depth == 0 => {
                if let Some((lvl, text)) = current_heading.take() {
                    out.headings.push(ParsedHeading { level: lvl, text });
                }
                if level == HeadingLevel::H2 {
                    out.h2_section_word_counts.push(0);
                    in_h2_section = true;
                }
            }
            Event::Text(text) if code_block_depth == 0 => {
                if let Some(alt_buf) = image_alt_stack.last_mut() {
                    alt_buf.push_str(&text);
                } else {
                    if let Some((_, h_buf)) = &mut current_heading {
                        h_buf.push_str(&text);
                    }
                    let fragment_words = split_prose_words(&text);
                    if in_h2_section
                        && current_heading.as_ref().is_none_or(|(lvl, _)| *lvl > 2)
                        && let Some(section_count) = out.h2_section_word_counts.last_mut()
                    {
                        *section_count += fragment_words.len();
                    }
                    out.words.extend(fragment_words);
                }
            }
            Event::Code(code) if code_block_depth == 0 => {
                if let Some(alt_buf) = image_alt_stack.last_mut() {
                    alt_buf.push_str(&code);
                } else {
                    if let Some((_, h_buf)) = &mut current_heading {
                        h_buf.push_str(&code);
                    }
                    let fragment_words = split_prose_words(&code);
                    if in_h2_section
                        && current_heading.as_ref().is_none_or(|(lvl, _)| *lvl > 2)
                        && let Some(section_count) = out.h2_section_word_counts.last_mut()
                    {
                        *section_count += fragment_words.len();
                    }
                    out.words.extend(fragment_words);
                }
            }
            Event::SoftBreak | Event::HardBreak if code_block_depth == 0 => {
                if let Some(alt_buf) = image_alt_stack.last_mut() {
                    alt_buf.push(' ');
                } else if let Some((_, h_buf)) = &mut current_heading {
                    h_buf.push(' ');
                }
            }
            Event::Html(html) | Event::InlineHtml(html) if code_block_depth == 0 => {
                extract_html_links_and_images(&html, &mut out.links, &mut out.inline_image_alts);
            }
            _ => {}
        }
    }

    out
}

fn extract_html_links_and_images(
    raw_html: &str,
    links: &mut Vec<String>,
    image_alts: &mut Vec<String>,
) {
    let trimmed = raw_html.trim();
    if !trimmed.contains('<') || trimmed.starts_with("</") {
        return;
    }
    let lower = trimmed.to_ascii_lowercase();
    let has_a = lower.contains("<a ") || lower.contains("<a>");
    let has_img = lower.contains("<img ") || lower.contains("<img/>") || lower.contains("<img>");
    if !has_a && !has_img {
        return;
    }

    let fragment = Html::parse_fragment(trimmed);
    if has_a {
        for el in fragment.select(&ANCHOR_SELECTOR) {
            if let Some(href) = el.value().attr("href") {
                links.push(href.to_string());
            }
        }
    }
    if has_img {
        for el in fragment.select(&IMG_SELECTOR) {
            let alt = el.value().attr("alt").unwrap_or("").to_string();
            image_alts.push(alt);
        }
    }
}

fn normalize_domain(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let candidate_host = if trimmed.contains("://") {
        Url::parse(trimmed)
            .ok()
            .and_then(|u| u.host_str().map(str::to_lowercase))?
    } else {
        trimmed
            .split('/')
            .next()?
            .split(':')
            .next()?
            .trim()
            .to_lowercase()
    };
    let stripped = candidate_host
        .strip_prefix("www.")
        .unwrap_or(&candidate_host)
        .trim_end_matches('.')
        .to_string();
    if stripped.is_empty() {
        None
    } else {
        Some(stripped)
    }
}

fn host_matches_domain(host: &str, domain: &str) -> bool {
    host == domain
        || (host.len() > domain.len()
            && host.ends_with(domain)
            && host.as_bytes()[host.len() - domain.len() - 1] == b'.')
}

fn classify_links(
    links: &[String],
    site_domains: &[String],
    competitor_domains: &[String],
) -> (HashSet<String>, HashSet<String>) {
    let mut internal = HashSet::new();
    let mut external_https = HashSet::new();
    let primary_site = site_domains.first().map(String::as_str);

    for raw in links {
        let href = raw.trim();
        if href.is_empty()
            || href.starts_with('#')
            || href.starts_with("mailto:")
            || href.starts_with("tel:")
            || href.starts_with("javascript:")
            || href.starts_with("data:")
        {
            continue;
        }

        if href.starts_with('/') && !href.starts_with("//") {
            let without_frag = href.split('#').next().unwrap_or(href);
            let (path_part, query_part) = match without_frag.split_once('?') {
                Some((p, q)) => (p, Some(q)),
                None => (without_frag, None),
            };
            let norm_path = normalize_url_path(path_part);
            let host_key = primary_site.unwrap_or("__relative__");
            let canonical = match query_part {
                Some(q) if !q.is_empty() => format!("{host_key}{norm_path}?{q}"),
                _ => format!("{host_key}{norm_path}"),
            };
            internal.insert(canonical);
            continue;
        }

        let Ok(parsed) = Url::parse(href) else {
            continue;
        };
        let scheme = parsed.scheme();
        if scheme != "http" && scheme != "https" {
            continue;
        }
        let Some(raw_host) = parsed.host_str() else {
            continue;
        };
        let host_lower = raw_host.to_lowercase();
        let host = host_lower
            .strip_prefix("www.")
            .unwrap_or(&host_lower)
            .trim_end_matches('.');
        let norm_path = normalize_url_path(parsed.path());
        let canonical = match parsed.query() {
            Some(q) if !q.is_empty() => format!("{host}{norm_path}?{q}"),
            _ => format!("{host}{norm_path}"),
        };

        if site_domains.iter().any(|d| host_matches_domain(host, d)) {
            internal.insert(canonical);
        } else if scheme == "https"
            && !competitor_domains
                .iter()
                .any(|d| host_matches_domain(host, d))
        {
            external_https.insert(canonical);
        }
    }

    (internal, external_https)
}

fn normalize_url_path(path: &str) -> String {
    let trimmed = path.trim_end_matches('/');
    if trimmed.is_empty() {
        "/".to_string()
    } else if trimmed.starts_with('/') {
        trimmed.to_string()
    } else {
        format!("/{trimmed}")
    }
}

fn is_valid_image_alt(alt: &str) -> bool {
    let len = alt.trim().chars().count();
    (10..=140).contains(&len)
}

pub fn score_article(input: &ScoreInput<'_>) -> SeoScoreReport {
    let parsed = parse_body_markdown(input.body_markdown);
    let kw_seq = tokenize_alphanumeric(input.keyword);
    let kw_tokens = extract_significant_keyword_tokens(input.keyword);

    let site_domains: Vec<String> = input
        .site_domains
        .iter()
        .filter_map(|d| normalize_domain(d))
        .collect();
    let competitor_domains: Vec<String> = input
        .competitor_domains
        .iter()
        .filter_map(|d| normalize_domain(d))
        .collect();

    let (internal_links, external_links) =
        classify_links(&parsed.links, &site_domains, &competitor_domains);

    let mut checks = Vec::with_capacity(14);

    // 1. keywordInTitle (12 pts)
    let title_tokens = tokenize_alphanumeric(input.title);
    let (kw_title_pts, kw_title_detail) = if kw_seq.is_empty() {
        (0, "No primary keyword supplied.".to_string())
    } else if contains_exact_keyword_phrase(&title_tokens, &kw_seq) {
        (12, "Exact primary keyword appears in title.".to_string())
    } else if !kw_tokens.is_empty() && count_matching_tokens(&title_tokens, &kw_tokens) == kw_tokens.len() {
        (
            6,
            "All non-stopword keyword tokens appear in title (partial credit).".to_string(),
        )
    } else {
        (0, "Primary keyword is missing from title.".to_string())
    };
    checks.push(CheckScore::new(
        "keywordInTitle",
        "Keyword in Title",
        kw_title_pts,
        12,
        kw_title_detail,
    ));

    // 2. wordCount (12 pts)
    let body_word_count = parsed.words.len();
    let floor = input.target_word_count_floor.max(1);
    let (wc_pts, wc_detail) = if body_word_count >= floor {
        (
            12,
            format!("Body word count ({body_word_count}) meets target floor ({floor})."),
        )
    } else if body_word_count * 2 >= floor {
        let pro_rata = ((12.0 * body_word_count as f64) / floor as f64).round() as u8;
        (
            pro_rata,
            format!("Body word count ({body_word_count}) is below target floor ({floor})."),
        )
    } else {
        (
            0,
            format!("Body word count ({body_word_count}) is under 50% of target floor ({floor})."),
        )
    };
    checks.push(CheckScore::new(
        "wordCount",
        "Word Count",
        wc_pts,
        12,
        wc_detail,
    ));

    // 3. internalLinks (10 pts)
    let internal_count = internal_links.len();
    let target_internal = input.target_internal_links;
    let (int_pts, int_detail) = if target_internal == 0 || internal_count >= target_internal {
        (
            10,
            format!("Found {internal_count} distinct internal links (target {target_internal})."),
        )
    } else if internal_count >= 1 {
        let pro_rata = ((10.0 * internal_count as f64) / target_internal as f64).round() as u8;
        (
            pro_rata,
            format!("Found {internal_count} of {target_internal} target distinct internal links."),
        )
    } else {
        (0, "No internal links found.".to_string())
    };
    checks.push(CheckScore::new(
        "internalLinks",
        "Internal Links",
        int_pts,
        10,
        int_detail,
    ));

    // 4. titleLength (8 pts)
    let title_len = input.title.trim().chars().count();
    let (tlen_pts, tlen_detail) = if (30..=65).contains(&title_len) {
        (
            8,
            format!("Title length ({title_len} chars) is within optimal 30..=65 range."),
        )
    } else if (20..=29).contains(&title_len) || (66..=75).contains(&title_len) {
        (
            4,
            format!("Title length ({title_len} chars) is near optimal 30..=65 range."),
        )
    } else {
        (
            0,
            format!("Title length ({title_len} chars) is outside acceptable 20..=75 range."),
        )
    };
    checks.push(CheckScore::new(
        "titleLength",
        "Title Length",
        tlen_pts,
        8,
        tlen_detail,
    ));

    // 5. metaLength (8 pts)
    let meta_len = input.meta_description.trim().chars().count();
    let (mlen_pts, mlen_detail) = if (120..=160).contains(&meta_len) {
        (
            8,
            format!("Meta description length ({meta_len} chars) is within optimal 120..=160 range."),
        )
    } else if (80..=119).contains(&meta_len) || (161..=180).contains(&meta_len) {
        (
            4,
            format!("Meta description length ({meta_len} chars) is near optimal 120..=160 range."),
        )
    } else {
        (
            0,
            format!("Meta description length ({meta_len} chars) is outside acceptable 80..=180 range."),
        )
    };
    checks.push(CheckScore::new(
        "metaLength",
        "Meta Description Length",
        mlen_pts,
        8,
        mlen_detail,
    ));

    // 6. keywordInIntro (8 pts)
    let intro_slice_end = parsed.words.len().min(150);
    let intro_joined = parsed.words[..intro_slice_end].join(" ");
    let intro_tokens = tokenize_alphanumeric(&intro_joined);
    let (intro_pts, intro_detail) = if kw_seq.is_empty() {
        (0, "No primary keyword supplied.".to_string())
    } else if contains_exact_keyword_phrase(&intro_tokens, &kw_seq) {
        (
            8,
            "Exact primary keyword appears within the first 150 words.".to_string(),
        )
    } else if !kw_tokens.is_empty()
        && count_matching_tokens(&intro_tokens, &kw_tokens) == kw_tokens.len()
    {
        (
            4,
            "All non-stopword keyword tokens appear within the first 150 words.".to_string(),
        )
    } else {
        (
            0,
            "Primary keyword is missing from the first 150 words.".to_string(),
        )
    };
    checks.push(CheckScore::new(
        "keywordInIntro",
        "Keyword in Introduction",
        intro_pts,
        8,
        intro_detail,
    ));

    // 7. headingCount (8 pts)
    let h2_h3_headings: Vec<&ParsedHeading> = parsed
        .headings
        .iter()
        .filter(|h| h.level == 2 || h.level == 3)
        .collect();
    let h2_h3_count = h2_h3_headings.len();
    let (hcnt_pts, hcnt_detail) = if (5..=24).contains(&h2_h3_count) {
        (
            8,
            format!("Found {h2_h3_count} H2/H3 headings (optimal 5..=24)."),
        )
    } else if (3..=4).contains(&h2_h3_count) {
        (
            4,
            format!("Found {h2_h3_count} H2/H3 headings (target at least 5)."),
        )
    } else {
        (
            0,
            format!("Found {h2_h3_count} H2/H3 headings (outside 3..=24 range)."),
        )
    };
    checks.push(CheckScore::new(
        "headingCount",
        "Heading Count",
        hcnt_pts,
        8,
        hcnt_detail,
    ));

    // 8. sectionDepth (8 pts)
    let (depth_pts, depth_detail) = if parsed.h2_section_word_counts.is_empty() {
        (0, "No H2 sections found to measure section depth.".to_string())
    } else {
        let total_sec_words: usize = parsed.h2_section_word_counts.iter().sum();
        let mean = total_sec_words as f64 / parsed.h2_section_word_counts.len() as f64;
        let short_sections = parsed
            .h2_section_word_counts
            .iter()
            .filter(|&&c| c < 60)
            .count();
        if (150.0..=450.0).contains(&mean) && short_sections == 0 {
            (
                8,
                format!(
                    "Mean H2 section depth is {:.0} words with 0 sections under 60 words.",
                    mean
                ),
            )
        } else if (100.0..=550.0).contains(&mean) && short_sections <= 1 {
            (
                4,
                format!(
                    "Mean H2 section depth is {:.0} words with {short_sections} short section(s).",
                    mean
                ),
            )
        } else {
            (
                0,
                format!(
                    "Mean H2 section depth is {:.0} words with {short_sections} section(s) under 60 words.",
                    mean
                ),
            )
        }
    };
    checks.push(CheckScore::new(
        "sectionDepth",
        "Section Depth",
        depth_pts,
        8,
        depth_detail,
    ));

    // 9. externalLinks (8 pts)
    let ext_count = external_links.len();
    let (ext_pts, ext_detail) = if ext_count >= 2 {
        (
            8,
            format!("Found {ext_count} outbound HTTPS non-competitor links."),
        )
    } else if ext_count == 1 {
        (
            4,
            "Found 1 outbound HTTPS non-competitor link (target >= 2).".to_string(),
        )
    } else {
        (
            0,
            "No outbound HTTPS non-competitor links found.".to_string(),
        )
    };
    checks.push(CheckScore::new(
        "externalLinks",
        "External Links",
        ext_pts,
        8,
        ext_detail,
    ));

    // 10. keywordInMeta (6 pts)
    let meta_tokens = tokenize_alphanumeric(input.meta_description);
    let (kw_meta_pts, kw_meta_detail) = if kw_seq.is_empty() {
        (0, "No primary keyword supplied.".to_string())
    } else if contains_exact_keyword_phrase(&meta_tokens, &kw_seq) {
        (
            6,
            "Exact primary keyword appears in meta description.".to_string(),
        )
    } else if !kw_tokens.is_empty()
        && count_matching_tokens(&meta_tokens, &kw_tokens) == kw_tokens.len()
    {
        (
            3,
            "All non-stopword keyword tokens appear in meta description.".to_string(),
        )
    } else {
        (
            0,
            "Primary keyword is missing from meta description.".to_string(),
        )
    };
    checks.push(CheckScore::new(
        "keywordInMeta",
        "Keyword in Meta Description",
        kw_meta_pts,
        6,
        kw_meta_detail,
    ));

    // 11. keywordInHeadings (6 pts)
    let (kw_head_pts, kw_head_detail) = if kw_seq.is_empty() || h2_h3_headings.is_empty() {
        (
            0,
            "No H2/H3 headings or primary keyword available.".to_string(),
        )
    } else {
        let mut full_heading_matches = 0usize;
        let mut partial_heading_matches = 0usize;
        for heading in &h2_h3_headings {
            let h_tokens = tokenize_alphanumeric(&heading.text);
            let matched = count_matching_tokens(&h_tokens, &kw_tokens);
            let is_full = contains_exact_keyword_phrase(&h_tokens, &kw_seq)
                || (!kw_tokens.is_empty() && matched == kw_tokens.len());
            if is_full {
                full_heading_matches += 1;
            } else if !kw_tokens.is_empty() && matched * 4 >= kw_tokens.len() * 3 {
                partial_heading_matches += 1;
            }
        }
        let total_h = h2_h3_headings.len();
        if full_heading_matches >= 1 && full_heading_matches * 2 <= total_h {
            (
                6,
                format!(
                    "Keyword appears in {full_heading_matches} of {total_h} H2/H3 headings (<= 50%)."
                ),
            )
        } else if full_heading_matches > 0 && full_heading_matches * 2 > total_h {
            (
                0,
                format!(
                    "Keyword over-stuffed into {full_heading_matches} of {total_h} H2/H3 headings (> 50%)."
                ),
            )
        } else if partial_heading_matches >= 1 {
            (
                3,
                "At least one H2/H3 heading matches >= 75% of keyword tokens.".to_string(),
            )
        } else {
            (0, "Primary keyword is missing from H2/H3 headings.".to_string())
        }
    };
    checks.push(CheckScore::new(
        "keywordInHeadings",
        "Keyword in Headings",
        kw_head_pts,
        6,
        kw_head_detail,
    ));

    // 12. keywordInSlug (4 pts)
    let trimmed_slug = input.slug.trim();
    let slug_char_len = trimmed_slug.chars().count();
    let (slug_pts, slug_detail) = if kw_tokens.is_empty()
        || trimmed_slug.is_empty()
        || slug_char_len > 75
        || trimmed_slug.chars().any(char::is_whitespace)
    {
        (
            0,
            format!("Slug '{trimmed_slug}' is empty, contains whitespace, or exceeds 75 chars."),
        )
    } else {
        let slug_segments: HashSet<String> = trimmed_slug
            .split('-')
            .filter(|seg| !seg.is_empty())
            .map(str::to_lowercase)
            .collect();
        let matched = kw_tokens
            .iter()
            .filter(|tok| slug_segments.contains(tok.as_str()))
            .count();
        if matched == kw_tokens.len() {
            (
                4,
                "All non-stopword keyword tokens appear hyphen-separated in slug.".to_string(),
            )
        } else if matched * 5 >= kw_tokens.len() * 3 {
            (
                2,
                format!(
                    "Matched {matched} of {} keyword tokens in slug (>= 60%).",
                    kw_tokens.len()
                ),
            )
        } else {
            (
                0,
                format!(
                    "Matched only {matched} of {} keyword tokens in slug.",
                    kw_tokens.len()
                ),
            )
        }
    };
    checks.push(CheckScore::new(
        "keywordInSlug",
        "Keyword in Slug",
        slug_pts,
        4,
        slug_detail,
    ));

    // 13. headingHierarchy (4 pts)
    let (hier_pts, hier_detail) = validate_heading_hierarchy(&parsed.headings);
    checks.push(CheckScore::new(
        "headingHierarchy",
        "Heading Hierarchy",
        hier_pts,
        4,
        hier_detail,
    ));

    // 14. imageAlts (4 pts)
    let mut total_images = 0usize;
    let mut valid_images = 0usize;
    if input.has_cover_image {
        total_images += 1;
        if input.cover_image_alt.is_some_and(is_valid_image_alt) {
            valid_images += 1;
        }
    }
    for alt in &parsed.inline_image_alts {
        total_images += 1;
        if is_valid_image_alt(alt) {
            valid_images += 1;
        }
    }
    let (img_pts, img_detail) = if total_images == 0 {
        (0, "No cover or inline images present.".to_string())
    } else if valid_images == total_images {
        (
            4,
            format!("All {total_images} image alt descriptions are 10..=140 chars."),
        )
    } else {
        let pro_rata = ((4.0 * valid_images as f64) / total_images as f64).round() as u8;
        (
            pro_rata,
            format!("{valid_images} of {total_images} images have valid 10..=140 char alt text."),
        )
    };
    checks.push(CheckScore::new(
        "imageAlts",
        "Image Alt Text",
        img_pts,
        4,
        img_detail,
    ));

    let raw_points: u16 = checks.iter().map(|c| u16::from(c.earned_points)).sum();
    let score = ((f64::from(raw_points) / f64::from(MAX_RAW_SEO_POINTS)) * 100.0)
        .round()
        .clamp(0.0, 100.0) as u8;
    let tier = ScoreTier::from_score(score);

    SeoScoreReport {
        score,
        raw_points,
        max_raw_points: MAX_RAW_SEO_POINTS,
        tier,
        word_count: body_word_count,
        checks,
    }
}

fn validate_heading_hierarchy(headings: &[ParsedHeading]) -> (u8, String) {
    let Some(first) = headings.first() else {
        return (0, "No headings found in body.".to_string());
    };
    if first.level != 2 {
        return (
            0,
            format!("Body starts at H{} instead of H2.", first.level),
        );
    }

    let mut seen_normalized = HashSet::new();
    let mut prev_level = first.level;

    for (idx, h) in headings.iter().enumerate() {
        if h.level < 2 {
            return (0, "H1 heading is not allowed inside article body.".to_string());
        }
        if idx > 0 && h.level > prev_level + 1 {
            return (
                0,
                format!("Skipped heading level from H{prev_level} to H{}.", h.level),
            );
        }
        let norm = h
            .text
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .to_lowercase();
        if norm.is_empty() {
            return (0, "Empty heading text found.".to_string());
        }
        if !seen_normalized.insert(norm) {
            return (
                0,
                format!("Duplicate heading '{}' found.", h.text.trim()),
            );
        }
        prev_level = h.level;
    }

    (
        4,
        "Body starts at H2 with valid hierarchy and zero duplicate headings.".to_string(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    const EXPECTED_KEYS_AND_MAX: [(&str, u8); 14] = [
        ("keywordInTitle", 12),
        ("wordCount", 12),
        ("internalLinks", 10),
        ("titleLength", 8),
        ("metaLength", 8),
        ("keywordInIntro", 8),
        ("headingCount", 8),
        ("sectionDepth", 8),
        ("externalLinks", 8),
        ("keywordInMeta", 6),
        ("keywordInHeadings", 6),
        ("keywordInSlug", 4),
        ("headingHierarchy", 4),
        ("imageAlts", 4),
    ];

    fn make_filler_words(count: usize) -> String {
        (0..count)
            .map(|idx| format!("payload{}", idx % 17))
            .collect::<Vec<_>>()
            .join(" ")
    }

    fn sample_perfect_body() -> String {
        let s1 = format!(
            "## How a Contact Enrichment API Works\n\nA contact enrichment api turns a work email or domain into verified firmographic fields for routing. \
             See our [authentication reference](/docs/authentication) and [webhook payload schema](https://acmeapi.example/blog/webhook-payloads) \
             plus [batch enrichment guide](https://northstar.example/blog/batch-enrichment) before wiring retries. {}",
            make_filler_words(200)
        );
        let s2 = format!(
            "## Core Fields and Hit Rate Benchmarks\n\n### Email and Domain Resolution\n\nReview [RFC 9110 HTTP Semantics](https://datatracker.ietf.org/doc/html/rfc9110) \
             and [MDN HTTP Status Codes](https://developer.mozilla.org/en-US/docs/Web/HTTP/Status) when handling rate limits. \
             ![Contact enrichment waterfall architecture diagram](https://assets.acmeapi.example/blog/waterfall.webp)\n\n{}",
            make_filler_words(210)
        );
        let s3 = format!(
            "## Webhook Delivery and Retry Idempotency\n\n{}",
            make_filler_words(250)
        );
        let s4 = format!(
            "## Caching Enriched Records in SQLite and Postgres\n\n{}",
            make_filler_words(250)
        );
        let s5 = format!(
            "## Handling Rate Limits and Backoff Queues\n\n{}",
            make_filler_words(250)
        );
        let s6 = format!(
            "## Production Checklist Before Launch\n\n{}",
            make_filler_words(250)
        );
        [s1, s2, s3, s4, s5, s6].join("\n\n")
    }

    fn sample_perfect_score_input<'a>(body: &'a str) -> ScoreInput<'a> {
        const SITE_DOMAINS: &[&str] = &["acmeapi.example", "northstar.example"];
        const COMPETITOR_DOMAINS: &[&str] = &["clearbit.com", "apollo.io"];
        ScoreInput {
            keyword: "contact enrichment api",
            title: "Contact Enrichment API: Fields, Hit Rates, and Webhooks",
            slug: "contact-enrichment-api-guide",
            meta_description: "Compare contact enrichment api fields, waterfall hit-rate benchmarks, webhook retries, and caching patterns for production B2B pipelines.",
            body_markdown: body,
            cover_image_alt: Some("Contact enrichment API cover diagram showing fields"),
            has_cover_image: true,
            site_domains: SITE_DOMAINS,
            competitor_domains: COMPETITOR_DOMAINS,
            target_internal_links: 3,
            target_word_count_floor: 1500,
        }
    }

    fn find_check<'a>(report: &'a SeoScoreReport, key: &str) -> &'a CheckScore {
        report
            .checks
            .iter()
            .find(|c| c.key == key)
            .unwrap_or_else(|| panic!("missing check key {key}"))
    }

    #[test]
    fn perfect_article_earns_106_raw_points_normalized_to_100_strong() {
        let body = sample_perfect_body();
        let report = score_article(&sample_perfect_score_input(&body));
        assert_eq!(report.raw_points, 106);
        assert_eq!(report.max_raw_points, 106);
        assert_eq!(report.score, 100);
        assert_eq!(report.tier, ScoreTier::Strong);
        assert_eq!(report.checks.len(), 14);

        for (idx, (expected_key, expected_max)) in EXPECTED_KEYS_AND_MAX.iter().enumerate() {
            let check = &report.checks[idx];
            assert_eq!(check.key, *expected_key);
            assert_eq!(check.max_points, *expected_max);
            assert_eq!(
                check.earned_points, *expected_max,
                "check {} failed: {}",
                check.key, check.detail
            );
            assert!(check.passed);
        }

        let json = serde_json::to_string(&report).expect("serialize SeoScoreReport");
        let roundtrip: SeoScoreReport =
            serde_json::from_str(&json).expect("deserialize SeoScoreReport");
        assert_eq!(roundtrip, report);
    }

    #[test]
    fn word_floor_for_target_length_matches_spec() {
        assert_eq!(ScoreInput::word_floor_for(TargetLength::Short), 1200);
        assert_eq!(ScoreInput::word_floor_for(TargetLength::Auto), 1500);
        assert_eq!(ScoreInput::word_floor_for(TargetLength::Medium), 1500);
        assert_eq!(ScoreInput::word_floor_for(TargetLength::Long), 1500);
        assert_eq!(ScoreInput::word_floor_for(TargetLength::Comprehensive), 1500);
    }

    #[test]
    fn check_1_keyword_in_title_full_partial_and_zero() {
        let body = sample_perfect_body();
        let mut input = sample_perfect_score_input(&body);

        input.title = "Contact Enrichment API Guide for GTM Teams";
        assert_eq!(
            find_check(&score_article(&input), "keywordInTitle").earned_points,
            12
        );

        // Non-stopword tokens ("contact", "enrichment", "api") present out of order -> 6 pts
        input.title = "API Patterns for B2B Contact and Lead Enrichment";
        assert_eq!(
            find_check(&score_article(&input), "keywordInTitle").earned_points,
            6
        );

        // Missing "enrichment" -> 0 pts
        input.title = "Contact Routing API Guide for Modern GTM";
        assert_eq!(
            find_check(&score_article(&input), "keywordInTitle").earned_points,
            0
        );
    }

    #[test]
    fn check_2_word_count_full_pro_rata_and_below_half_floor() {
        let full_body = format!("## Overview\n\n{}", make_filler_words(1200));
        let mut input = ScoreInput {
            keyword: "contact enrichment api",
            body_markdown: &full_body,
            target_word_count_floor: ScoreInput::word_floor_for(TargetLength::Short),
            ..Default::default()
        };
        assert_eq!(
            find_check(&score_article(&input), "wordCount").earned_points,
            12
        );

        // 900 / 1200 = 75% -> round(12 * 900 / 1200) = 9 pts
        let partial_body = format!("## Overview\n\n{}", make_filler_words(899));
        input.body_markdown = &partial_body;
        assert_eq!(
            find_check(&score_article(&input), "wordCount").earned_points,
            9
        );

        // 500 / 1200 < 50% -> 0 pts
        let short_body = format!("## Overview\n\n{}", make_filler_words(499));
        input.body_markdown = &short_body;
        assert_eq!(
            find_check(&score_article(&input), "wordCount").earned_points,
            0
        );
    }

    #[test]
    fn check_3_internal_links_deduplicates_same_url_and_supports_portfolio_and_html_anchors() {
        const SITES: &[&str] = &["acmeapi.example", "northstar.example"];
        // Two duplicate links to /docs/auth (relative + full URL) count as 1 distinct internal link
        let one_distinct =
            "## Setup\n\nSee [Auth](/docs/auth) and [Auth Again](https://www.acmeapi.example/docs/auth#tokens).";
        let mut input = ScoreInput {
            keyword: "api",
            body_markdown: one_distinct,
            site_domains: SITES,
            target_internal_links: 3,
            ..Default::default()
        };
        // round(10 * 1 / 3) = 3 pts
        assert_eq!(
            find_check(&score_article(&input), "internalLinks").earned_points,
            3
        );

        // Two distinct (Markdown + inline HTML <a>) -> round(10 * 2 / 3) = 7 pts
        let two_distinct = "## Setup\n\nSee [Auth](/docs/auth) and <a href=\"https://northstar.example/blog/workflows\">Workflows</a>.";
        input.body_markdown = two_distinct;
        assert_eq!(
            find_check(&score_article(&input), "internalLinks").earned_points,
            7
        );

        // Zero internal links (anchor-only #top and external domain ignored) -> 0 pts
        let zero_internal =
            "## Setup\n\nJump [top](#top) or visit [Rust](https://www.rust-lang.org/).";
        input.body_markdown = zero_internal;
        assert_eq!(
            find_check(&score_article(&input), "internalLinks").earned_points,
            0
        );
    }

    #[test]
    fn check_4_and_5_title_and_meta_lengths_full_partial_and_zero() {
        let t_full = "a".repeat(45);
        let m_full = "m".repeat(140);
        let t_low = "a".repeat(25);
        let m_low = "m".repeat(100);
        let t_high = "a".repeat(70);
        let m_high = "m".repeat(170);
        let t_zero = "a".repeat(15);
        let m_zero = "m".repeat(60);

        let mut input = ScoreInput {
            keyword: "api",
            title: &t_full,            // 30..=65 -> 8
            meta_description: &m_full, // 120..=160 -> 8
            ..Default::default()
        };
        let r_full = score_article(&input);
        assert_eq!(find_check(&r_full, "titleLength").earned_points, 8);
        assert_eq!(find_check(&r_full, "metaLength").earned_points, 8);

        input.title = &t_low; // 20..=29 -> 4
        input.meta_description = &m_low; // 80..=119 -> 4
        let r_partial_low = score_article(&input);
        assert_eq!(find_check(&r_partial_low, "titleLength").earned_points, 4);
        assert_eq!(find_check(&r_partial_low, "metaLength").earned_points, 4);

        input.title = &t_high; // 66..=75 -> 4
        input.meta_description = &m_high; // 161..=180 -> 4
        let r_partial_high = score_article(&input);
        assert_eq!(find_check(&r_partial_high, "titleLength").earned_points, 4);
        assert_eq!(find_check(&r_partial_high, "metaLength").earned_points, 4);

        input.title = &t_zero; // < 20 -> 0
        input.meta_description = &m_zero; // < 80 -> 0
        let r_zero = score_article(&input);
        assert_eq!(find_check(&r_zero, "titleLength").earned_points, 0);
        assert_eq!(find_check(&r_zero, "metaLength").earned_points, 0);
    }

    #[test]
    fn check_6_keyword_in_intro_checks_only_first_150_words() {
        let exact_intro = format!(
            "## Intro\n\nUse a Contact Enrichment API early. {}",
            make_filler_words(200)
        );
        let token_intro = format!(
            "## Intro\n\nEnrichment for B2B contact records via REST API works fast. {}",
            make_filler_words(200)
        );
        let late_keyword = format!(
            "## Intro\n\n{} Now mention contact enrichment api after word 150.",
            make_filler_words(160)
        );

        let mut input = ScoreInput {
            keyword: "contact enrichment api",
            body_markdown: &exact_intro,
            ..Default::default()
        };
        assert_eq!(
            find_check(&score_article(&input), "keywordInIntro").earned_points,
            8
        );

        input.body_markdown = &token_intro;
        assert_eq!(
            find_check(&score_article(&input), "keywordInIntro").earned_points,
            4
        );

        input.body_markdown = &late_keyword;
        assert_eq!(
            find_check(&score_article(&input), "keywordInIntro").earned_points,
            0
        );
    }

    #[test]
    fn check_7_heading_count_ignores_bash_comments_inside_fenced_code_blocks() {
        let body_with_code_comments = "## One\n\nText.\n\n## Two\n\n```bash\n# not an h1\n## not an h2\n### not an h3\n#### not an h4\necho ok\n```\n\n### Three\n\nMore text.";
        let input = ScoreInput {
            keyword: "api",
            body_markdown: body_with_code_comments,
            ..Default::default()
        };
        let report = score_article(&input);
        // Only 3 real H2/H3 headings -> partial 4 pts (NOT 6 headings / 8 pts!)
        assert_eq!(find_check(&report, "headingCount").earned_points, 4);
        assert_eq!(find_check(&report, "headingHierarchy").earned_points, 4);

        let too_few = "## One\n\nText.\n\n## Two\n\nText.";
        assert_eq!(
            find_check(
                &score_article(&ScoreInput {
                    keyword: "api",
                    body_markdown: too_few,
                    ..Default::default()
                }),
                "headingCount"
            )
            .earned_points,
            0
        );

        let too_many = (1..=25)
            .map(|i| format!("## Heading {i}\n\nParagraph {i}."))
            .collect::<Vec<_>>()
            .join("\n\n");
        assert_eq!(
            find_check(
                &score_article(&ScoreInput {
                    keyword: "api",
                    body_markdown: &too_many,
                    ..Default::default()
                }),
                "headingCount"
            )
            .earned_points,
            0
        );
    }

    #[test]
    fn check_8_section_depth_full_partial_and_zero() {
        let full_sections = format!(
            "## First\n\n{}\n\n## Second\n\n{}",
            make_filler_words(200),
            make_filler_words(220)
        );
        assert_eq!(
            find_check(
                &score_article(&ScoreInput {
                    keyword: "api",
                    body_markdown: &full_sections,
                    ..Default::default()
                }),
                "sectionDepth"
            )
            .earned_points,
            8
        );

        // One short section (40 words) + one 200-word section -> mean 120 in 100..=550, 1 short section -> 4 pts
        let partial_sections = format!(
            "## Short Intro\n\n{}\n\n## Deep Dive\n\n{}",
            make_filler_words(40),
            make_filler_words(200)
        );
        assert_eq!(
            find_check(
                &score_article(&ScoreInput {
                    keyword: "api",
                    body_markdown: &partial_sections,
                    ..Default::default()
                }),
                "sectionDepth"
            )
            .earned_points,
            4
        );

        // Two short sections (< 60 words) -> 0 pts
        let two_short = format!(
            "## Short A\n\n{}\n\n## Short B\n\n{}\n\n## Long C\n\n{}",
            make_filler_words(30),
            make_filler_words(30),
            make_filler_words(300)
        );
        assert_eq!(
            find_check(
                &score_article(&ScoreInput {
                    keyword: "api",
                    body_markdown: &two_short,
                    ..Default::default()
                }),
                "sectionDepth"
            )
            .earned_points,
            0
        );
    }

    #[test]
    fn check_9_external_links_excludes_http_site_domains_and_competitor_domains() {
        const SITES: &[&str] = &["acmeapi.example"];
        const COMPETITORS: &[&str] = &["clearbit.com"];

        // 1 valid https external link; http link, site link, and competitor link are excluded -> 4 pts
        let body_one_valid = "## Links\n\n\
            - [Internal](https://acmeapi.example/docs)\n\
            - [Competitor](https://blog.clearbit.com/enrichment)\n\
            - [Insecure HTTP](http://ietf.org/rfc)\n\
            - [MDN](https://developer.mozilla.org/en-US/docs/Web/HTTP)";
        let input = ScoreInput {
            keyword: "api",
            body_markdown: body_one_valid,
            site_domains: SITES,
            competitor_domains: COMPETITORS,
            ..Default::default()
        };
        assert_eq!(
            find_check(&score_article(&input), "externalLinks").earned_points,
            4
        );

        let body_zero_valid = "## Links\n\n- [Competitor](https://clearbit.com/docs)";
        assert_eq!(
            find_check(
                &score_article(&ScoreInput {
                    body_markdown: body_zero_valid,
                    ..input.clone()
                }),
                "externalLinks"
            )
            .earned_points,
            0
        );
    }

    #[test]
    fn check_10_11_12_keyword_in_meta_headings_and_slug() {
        // Check 10: keywordInMeta partial (3) and zero (0)
        let r_meta_partial = score_article(&ScoreInput {
            keyword: "contact enrichment api",
            meta_description: "Enrichment pipelines for B2B contact records over a JSON API.",
            ..Default::default()
        });
        assert_eq!(find_check(&r_meta_partial, "keywordInMeta").earned_points, 3);

        // Check 11: keywordInHeadings partial (>= 75% tokens: 3 of 4 non-stopword tokens) -> 3 pts
        let headings_partial =
            "## Contact Enrichment Webhook Patterns\n\nText.\n\n## Rate Limits\n\nText.";
        let r_headings_partial = score_article(&ScoreInput {
            keyword: "contact enrichment webhook api",
            body_markdown: headings_partial,
            ..Default::default()
        });
        assert_eq!(
            find_check(&r_headings_partial, "keywordInHeadings").earned_points,
            3
        );

        // Check 11: keyword stuffed in > 50% of H2/H3 headings (2 of 3) -> 0 pts
        let headings_stuffed = "## Contact Enrichment API Setup\n\nA.\n\n## Contact Enrichment API Pricing\n\nB.\n\n## Summary\n\nC.";
        let r_headings_stuffed = score_article(&ScoreInput {
            keyword: "contact enrichment api",
            body_markdown: headings_stuffed,
            ..Default::default()
        });
        assert_eq!(
            find_check(&r_headings_stuffed, "keywordInHeadings").earned_points,
            0
        );

        // Check 12: keywordInSlug partial (2 of 3 tokens = 66.7% >= 60%) -> 2 pts; 1 of 3 -> 0 pts
        let r_slug_partial = score_article(&ScoreInput {
            keyword: "contact enrichment api",
            slug: "contact-enrichment-guide",
            ..Default::default()
        });
        assert_eq!(
            find_check(&r_slug_partial, "keywordInSlug").earned_points,
            2
        );

        let r_slug_zero = score_article(&ScoreInput {
            keyword: "contact enrichment api",
            slug: "contact-guide",
            ..Default::default()
        });
        assert_eq!(find_check(&r_slug_zero, "keywordInSlug").earned_points, 0);
    }

    #[test]
    fn check_13_heading_hierarchy_rejects_h1_start_skipped_level_and_duplicates() {
        let starts_at_h1 = "# Top Level\n\n## Section\n\nBody.";
        assert_eq!(
            find_check(
                &score_article(&ScoreInput {
                    keyword: "api",
                    body_markdown: starts_at_h1,
                    ..Default::default()
                }),
                "headingHierarchy"
            )
            .earned_points,
            0
        );

        let skipped_h2_to_h4 = "## Section\n\n#### Skipped H3\n\nBody.";
        assert_eq!(
            find_check(
                &score_article(&ScoreInput {
                    keyword: "api",
                    body_markdown: skipped_h2_to_h4,
                    ..Default::default()
                }),
                "headingHierarchy"
            )
            .earned_points,
            0
        );

        let duplicate_headings = "## Rate Limits\n\nFirst.\n\n## rate   limits\n\nSecond.";
        assert_eq!(
            find_check(
                &score_article(&ScoreInput {
                    keyword: "api",
                    body_markdown: duplicate_headings,
                    ..Default::default()
                }),
                "headingHierarchy"
            )
            .earned_points,
            0
        );
    }

    #[test]
    fn check_14_image_alts_handles_zero_images_pro_rata_and_inline_html_img() {
        // Zero images -> 0 pts
        let no_images = "## Section\n\nPlain text only.";
        assert_eq!(
            find_check(
                &score_article(&ScoreInput {
                    keyword: "api",
                    body_markdown: no_images,
                    has_cover_image: false,
                    cover_image_alt: None,
                    ..Default::default()
                }),
                "imageAlts"
            )
            .earned_points,
            0
        );

        // Cover valid (1) + Markdown image too short "chart" (0) + HTML <img> valid (1) -> 2/3 -> round(4 * 2/3) = 3 pts
        let mixed_images = "## Visuals\n\n![chart](https://assets.acmeapi.example/a.webp)\n\n<img src=\"https://assets.acmeapi.example/b.webp\" alt=\"Latency comparison bar chart across endpoints\" />";
        assert_eq!(
            find_check(
                &score_article(&ScoreInput {
                    keyword: "api",
                    body_markdown: mixed_images,
                    has_cover_image: true,
                    cover_image_alt: Some("Cover illustration for API latency guide"),
                    ..Default::default()
                }),
                "imageAlts"
            )
            .earned_points,
            3
        );
    }

    #[test]
    fn score_tiers_and_normalization_follow_106_point_curve() {
        assert_eq!(ScoreTier::from_score(100), ScoreTier::Strong);
        assert_eq!(ScoreTier::from_score(80), ScoreTier::Strong);
        assert_eq!(ScoreTier::from_score(79), ScoreTier::Fair);
        assert_eq!(ScoreTier::from_score(56), ScoreTier::Fair);
        assert_eq!(ScoreTier::from_score(55), ScoreTier::Weak);
        assert_eq!(ScoreTier::from_score(0), ScoreTier::Weak);
    }
}
