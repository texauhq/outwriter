use std::sync::LazyLock;

use pulldown_cmark::{Event, Options, Parser, Tag, TagEnd};
use regex::Regex;
use serde::{Deserialize, Serialize};

pub const HARD_BANNED_WORDS: [&str; 26] = [
    "delve",
    "foster",
    "leverage",
    "utilize",
    "facilitate",
    "empower",
    "streamline",
    "robust",
    "cutting-edge",
    "paradigm shift",
    "game changer",
    "this is huge",
    "this changes everything",
    "tapestry",
    "realm",
    "beacon",
    "multifaceted",
    "meticulous",
    "intricate",
    "paramount",
    "transformative",
    "elevate",
    "embark",
    "supercharge",
    "harness",
    "ever-evolving",
];

pub const HARD_BANNED_PHRASES: [&str; 18] = [
    "it's worth noting",
    "it's important to note",
    "at the end of the day",
    "in today's world",
    "in the age of",
    "in the world of",
    "let's dive in",
    "in this article",
    "here's the thing",
    "let me be clear",
    "what most people get wrong",
    "here's what nobody tells you",
    "stands as a testament",
    "marks a pivotal moment",
    "plays a vital role",
    "underscores its significance",
    "in conclusion,",
    "ultimately,",
];

struct CompiledTermRule {
    canonical: &'static str,
    regex: Regex,
}

static BANNED_WORD_RULES: LazyLock<Vec<CompiledTermRule>> = LazyLock::new(|| {
    let specs: [(&str, &str); 26] = [
        ("delve", r"(?i)\bdelv(?:e|es|ed|ing)\b"),
        ("foster", r"(?i)\bfoster(?:s|ed|ing)?\b"),
        ("leverage", r"(?i)\bleverag(?:e|es|ed|ing)\b"),
        ("utilize", r"(?i)\butiliz(?:e|es|ed|ing|ation)\b"),
        ("facilitate", r"(?i)\bfacilitat(?:e|es|ed|ing)\b"),
        ("empower", r"(?i)\bempower(?:s|ed|ing|ment)?\b"),
        ("streamline", r"(?i)\bstreamlin(?:e|es|ed|ing)\b"),
        ("robust", r"(?i)\brobust(?:ly|ness)?\b"),
        ("cutting-edge", r"(?i)\bcutting[- ]edge\b"),
        ("paradigm shift", r"(?i)\bparadigm[- ]shifts?\b"),
        ("game changer", r"(?i)\bgame[- ]chang(?:er|ers|ing)\b"),
        ("this is huge", r"(?i)\bthis\s+is\s+huge\b"),
        (
            "this changes everything",
            r"(?i)\bthis\s+changes\s+everything\b",
        ),
        ("tapestry", r"(?i)\btapestr(?:y|ies)\b"),
        ("realm", r"(?i)\brealms?\b"),
        ("beacon", r"(?i)\bbeacons?\b"),
        ("multifaceted", r"(?i)\bmulti-?faceted\b"),
        ("meticulous", r"(?i)\bmeticulous(?:ly)?\b"),
        ("intricate", r"(?i)\bintricate(?:ly)?\b"),
        ("paramount", r"(?i)\bparamount\b"),
        ("transformative", r"(?i)\btransformative\b"),
        ("elevate", r"(?i)\belevat(?:e|es|ed|ing)\b"),
        ("embark", r"(?i)\bembark(?:s|ed|ing)?\b"),
        ("supercharge", r"(?i)\bsupercharg(?:e|es|ed|ing)\b"),
        ("harness", r"(?i)\bharness(?:es|ed|ing)?\b"),
        ("ever-evolving", r"(?i)\bever[- ]evolving\b"),
    ];
    specs
        .into_iter()
        .map(|(canonical, pat)| CompiledTermRule {
            canonical,
            regex: Regex::new(pat).expect("valid banned word regex"),
        })
        .collect()
});

static BANNED_PHRASE_RULES: LazyLock<Vec<CompiledTermRule>> = LazyLock::new(|| {
    let specs: [(&str, &str); 18] = [
        (
            "it's worth noting",
            r"(?i)\bit(?:'s|\s+is)\s+worth\s+noting\b",
        ),
        (
            "it's important to note",
            r"(?i)\bit(?:'s|\s+is)\s+important\s+to\s+note\b",
        ),
        ("at the end of the day", r"(?i)\bat\s+the\s+end\s+of\s+the\s+day\b"),
        ("in today's world", r"(?i)\bin\s+today's\s+world\b"),
        ("in the age of", r"(?i)\bin\s+the\s+age\s+of\b"),
        ("in the world of", r"(?i)\bin\s+the\s+world\s+of\b"),
        ("let's dive in", r"(?i)\blet's\s+dive\s+in\b"),
        ("in this article", r"(?i)\bin\s+this\s+article\b"),
        ("here's the thing", r"(?i)\bhere's\s+the\s+thing\b"),
        ("let me be clear", r"(?i)\blet\s+me\s+be\s+clear\b"),
        (
            "what most people get wrong",
            r"(?i)\bwhat\s+most\s+people\s+get\s+wrong\b",
        ),
        (
            "here's what nobody tells you",
            r"(?i)\bhere's\s+what\s+nobody\s+tells\s+you\b",
        ),
        ("stands as a testament", r"(?i)\bstands?\s+as\s+a\s+testament\b"),
        ("marks a pivotal moment", r"(?i)\bmarks?\s+a\s+pivotal\s+moment\b"),
        ("plays a vital role", r"(?i)\bplay(?:s|ed|ing)?\s+a\s+vital\s+role\b"),
        (
            "underscores its significance",
            r"(?i)\bunderscores?\s+its\s+significance\b",
        ),
        ("in conclusion,", r"(?i)\bin\s+conclusion,"),
        ("ultimately,", r"(?i)\bultimately,"),
    ];
    specs
        .into_iter()
        .map(|(canonical, pat)| CompiledTermRule {
            canonical,
            regex: Regex::new(pat).expect("valid banned phrase regex"),
        })
        .collect()
});

static HEADING_EMOJI_REGEX: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"[\p{Extended_Pictographic}\u{1F1E6}-\u{1F1FF}\u{20E3}]")
        .expect("valid Unicode Extended_Pictographic regex")
});

static BINARY_CONTRAST_REGEXES: LazyLock<[Regex; 2]> = LazyLock::new(|| {
    [
        Regex::new(r"(?i)\bthis\s+(?:is\s+not|isn't)\s+[^.!?\n]+[.!?]\s*it(?:'s|\s+is)\s+")
            .expect("valid 'This is not X. It's Y' regex"),
        Regex::new(r"(?i)\bthe\s+question\s+(?:isn't|is\s+not)\s+[^.!?\n]*[.,;]\s*it(?:'s|\s+is)\s+")
            .expect("valid 'The question isn't X, it's Y' regex"),
    ]
});

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SlopViolationKind {
    BannedWord,
    BannedPhrase,
    HeadingEmoji,
    EmDashLimit,
    BinaryContrast,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SlopLocation {
    Title,
    MetaDescription,
    Heading,
    Body,
}

impl SlopLocation {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Title => "title",
            Self::MetaDescription => "meta_description",
            Self::Heading => "heading",
            Self::Body => "body",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SlopViolation {
    pub kind: SlopViolationKind,
    pub location: SlopLocation,
    pub matched_text: String,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SlopLintReport {
    pub passed: bool,
    pub violations: Vec<SlopViolation>,
}

pub fn parse_stored_slop_lint_fail_closed(raw: &str) -> SlopLintReport {
    match serde_json::from_str::<SlopLintReport>(raw) {
        Ok(mut rep) => {
            rep.passed = rep.passed && rep.violations.is_empty();
            rep
        }
        Err(_) => SlopLintReport {
            passed: false,
            violations: vec![SlopViolation {
                kind: SlopViolationKind::BannedPhrase,
                location: SlopLocation::Body,
                matched_text: "malformed_slop_lint_json".to_string(),
                message: "Stored slop_lint_json is malformed and requires re-linting".to_string(),
            }],
        },
    }
}

struct ExtractedBodyProse {
    prose: String,
    headings: Vec<String>,
}

fn normalize_apostrophes(input: &str) -> String {
    input
        .chars()
        .map(|c| match c {
            '\u{2018}' | '\u{2019}' => '\'',
            other => other,
        })
        .collect()
}

fn extract_non_code_non_quote_prose(body_markdown: &str) -> ExtractedBodyProse {
    let opts = Options::ENABLE_TABLES
        | Options::ENABLE_STRIKETHROUGH
        | Options::ENABLE_HEADING_ATTRIBUTES;
    let parser = Parser::new_ext(body_markdown, opts);

    let mut prose = String::with_capacity(body_markdown.len());
    let mut headings = Vec::new();
    let mut code_block_depth: usize = 0;
    let mut blockquote_depth: usize = 0;
    let mut current_heading: Option<String> = None;

    for event in parser {
        match event {
            Event::Start(Tag::CodeBlock(_)) => {
                code_block_depth += 1;
            }
            Event::End(TagEnd::CodeBlock) => {
                code_block_depth = code_block_depth.saturating_sub(1);
            }
            Event::Start(Tag::BlockQuote(_)) => {
                blockquote_depth += 1;
            }
            Event::End(TagEnd::BlockQuote(_)) => {
                blockquote_depth = blockquote_depth.saturating_sub(1);
            }
            Event::Start(Tag::Heading { .. })
                if code_block_depth == 0 && blockquote_depth == 0 =>
            {
                current_heading = Some(String::new());
            }
            Event::End(TagEnd::Heading(_)) if code_block_depth == 0 && blockquote_depth == 0 => {
                if let Some(h) = current_heading.take() {
                    headings.push(h);
                }
                prose.push_str("\n\n");
            }
            Event::Text(text) if code_block_depth == 0 && blockquote_depth == 0 => {
                if let Some(h) = &mut current_heading {
                    h.push_str(&text);
                }
                prose.push_str(&text);
            }
            Event::Code(_) if code_block_depth == 0 && blockquote_depth == 0 => {
                prose.push_str(" __code__ ");
            }
            Event::SoftBreak | Event::HardBreak
                if code_block_depth == 0 && blockquote_depth == 0 =>
            {
                if let Some(h) = &mut current_heading {
                    h.push(' ');
                }
                prose.push(' ');
            }
            Event::End(
                TagEnd::Paragraph
                | TagEnd::Item
                | TagEnd::TableCell
                | TagEnd::TableRow
                | TagEnd::TableHead,
            ) if code_block_depth == 0 && blockquote_depth == 0 => {
                prose.push_str("\n\n");
            }
            _ => {}
        }
    }

    ExtractedBodyProse { prose, headings }
}

fn scan_text_for_banned_terms_and_contrasts(
    raw_text: &str,
    location: SlopLocation,
    violations: &mut Vec<SlopViolation>,
) {
    if raw_text.trim().is_empty() {
        return;
    }
    let normalized = normalize_apostrophes(raw_text);

    for rule in BANNED_WORD_RULES.iter() {
        for mat in rule.regex.find_iter(&normalized) {
            violations.push(SlopViolation {
                kind: SlopViolationKind::BannedWord,
                location,
                matched_text: mat.as_str().to_string(),
                message: format!(
                    "Hard-banned word '{}' found in {}.",
                    rule.canonical,
                    location.as_str()
                ),
            });
        }
    }

    for rule in BANNED_PHRASE_RULES.iter() {
        for mat in rule.regex.find_iter(&normalized) {
            violations.push(SlopViolation {
                kind: SlopViolationKind::BannedPhrase,
                location,
                matched_text: mat.as_str().to_string(),
                message: format!(
                    "Hard-banned phrase '{}' found in {}.",
                    rule.canonical,
                    location.as_str()
                ),
            });
        }
    }

    for contrast_re in BINARY_CONTRAST_REGEXES.iter() {
        for mat in contrast_re.find_iter(&normalized) {
            let snippet = mat.as_str().trim().to_string();
            violations.push(SlopViolation {
                kind: SlopViolationKind::BinaryContrast,
                location,
                matched_text: snippet.clone(),
                message: format!(
                    "Binary-contrast formula ('{snippet}') found in {}.",
                    location.as_str()
                ),
            });
        }
    }
}

pub fn lint_slop(title: &str, meta_description: &str, body_markdown: &str) -> SlopLintReport {
    let mut violations = Vec::new();

    // 1. Scan title and meta_description for banned words, banned phrases, and binary contrasts
    scan_text_for_banned_terms_and_contrasts(title, SlopLocation::Title, &mut violations);
    scan_text_for_banned_terms_and_contrasts(
        meta_description,
        SlopLocation::MetaDescription,
        &mut violations,
    );

    // 2. Em-dash limit: 0 allowed in title and meta_description
    let title_em_dashes = title.chars().filter(|&c| c == '\u{2014}').count();
    if title_em_dashes > 0 {
        violations.push(SlopViolation {
            kind: SlopViolationKind::EmDashLimit,
            location: SlopLocation::Title,
            matched_text: "\u{2014}".to_string(),
            message: format!(
                "Title contains {title_em_dashes} em-dash(es); 0 em-dashes are allowed in title."
            ),
        });
    }

    let meta_em_dashes = meta_description.chars().filter(|&c| c == '\u{2014}').count();
    if meta_em_dashes > 0 {
        violations.push(SlopViolation {
            kind: SlopViolationKind::EmDashLimit,
            location: SlopLocation::MetaDescription,
            matched_text: "\u{2014}".to_string(),
            message: format!(
                "Meta description contains {meta_em_dashes} em-dash(es); 0 em-dashes are allowed in meta description."
            ),
        });
    }

    // 3. Extract non-code, non-blockquote body prose + heading strings
    let extracted = extract_non_code_non_quote_prose(body_markdown);

    // 4. Heading emoji check
    for heading in &extracted.headings {
        if let Some(mat) = HEADING_EMOJI_REGEX.find(heading) {
            violations.push(SlopViolation {
                kind: SlopViolationKind::HeadingEmoji,
                location: SlopLocation::Heading,
                matched_text: mat.as_str().to_string(),
                message: format!(
                    "Markdown heading '{}' contains an emoji ('{}'); zero emojis are allowed in headings.",
                    heading.trim(),
                    mat.as_str()
                ),
            });
        }
    }

    // 5. Body em-dash limit: <= 2 allowed across non-code/non-quote body prose
    let body_em_dashes = extracted.prose.chars().filter(|&c| c == '\u{2014}').count();
    if body_em_dashes > 2 {
        violations.push(SlopViolation {
            kind: SlopViolationKind::EmDashLimit,
            location: SlopLocation::Body,
            matched_text: "\u{2014}".to_string(),
            message: format!(
                "Article body contains {body_em_dashes} em-dashes outside code and quotes (maximum 2 allowed)."
            ),
        });
    }

    // 6. Scan non-code/non-quote body prose for banned words, banned phrases, and binary contrasts
    scan_text_for_banned_terms_and_contrasts(&extracted.prose, SlopLocation::Body, &mut violations);

    SlopLintReport {
        passed: violations.is_empty(),
        violations,
    }
}

pub fn build_slop_edit_prompt(draft: &str, voice_notes: &str) -> String {
    let banned_words_csv = HARD_BANNED_WORDS.join(", ");
    let banned_phrases_csv = HARD_BANNED_PHRASES
        .iter()
        .map(|p| format!("\"{p}\""))
        .collect::<Vec<_>>()
        .join(", ");
    let trimmed_voice = voice_notes.trim();
    let voice_block = if trimmed_voice.is_empty() {
        "Clear, direct, concrete technical prose with zero filler or marketing puffery."
    } else {
        trimmed_voice
    };

    format!(
        "You are executing the `slop_editor` (`StageRole::SlopEditor`) editorial pass.\n\n\
         ## Hard Preservation Rules (Do NOT Violate)\n\
         1. Preserve every verified factual claim, number, price, credit rate, benchmark, and product capability verbatim.\n\
         2. Preserve all GFM Markdown tables (`| ... |`), link URLs (`[anchor](url)`), image tags (`![alt](url)`), inline code backticks, fenced code blocks, and `>` direct blockquotes untouched.\n\
         3. Keep the heading hierarchy starting at `##` (H2) with zero skipped levels and zero duplicate headings.\n\n\
         ## Hard Slop-Removal Rules\n\
         1. Remove and rewrite every occurrence of these hard-banned words (outside code blocks and direct quotes): {banned_words_csv}.\n\
         2. Remove and rewrite every occurrence of these hard-banned phrases (outside code blocks and direct quotes): {banned_phrases_csv}.\n\
         3. Strip all emojis from Markdown headings (`##`, `###`, etc.).\n\
         4. Use 0 em-dashes (`\u{2014}`) in the title and meta description, and at most 2 em-dashes across the entire article body prose.\n\
         5. Eliminate binary-contrast rhetorical clichés such as \"This is not X. It's Y.\" and \"The question isn't X, it's Y.\"\n\n\
         ## Brand Voice & Editorial Notes\n\
         {voice_block}\n\n\
         ## Draft to Edit\n\
         <draft>\n\
         {draft}\n\
         </draft>\n\n\
         Return the edited draft with all slop violations removed while keeping every fact, table, link, quote, and code block intact."
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slop_linter_ignores_fenced_code_inline_code_and_blockquotes_but_flags_prose() {
        let clean_with_code = "## Setup\n\nRun `delve debug` in terminal:\n\n```bash\n# utilize robust harness \u{2014} test \u{2014} now \u{2014} ok\ndelve attach 123\n```\n\n> \"We leverage strict SLAs,\" their docs state.\n\nSend the request with a valid token.";
        let clean_rep = lint_slop(
            "API Key Setup Guide for Production",
            "Check your API key setup with curl, verify status codes, and handle rate limits cleanly in production.",
            clean_with_code,
        );
        assert!(
            clean_rep.passed,
            "expected clean_with_code to pass, got violations: {:?}",
            clean_rep.violations
        );
        assert!(clean_rep.violations.is_empty());

        let sloppy = "## \u{1F680} Overview\n\nIn today's world, this is not a toy. It's a paradigm shift that plays a vital role.";
        let rep = lint_slop(
            "Title \u{2014} With Dash",
            "Valid meta description length here...",
            sloppy,
        );
        assert!(!rep.passed);
        assert!(rep.violations.len() >= 4);
    }

    #[test]
    fn slop_linter_ignores_indented_code_blocks_and_link_destination_urls() {
        let body = "## Debugging Go Services\n\n    delve attach 9001 --utilize --robust\n\nRead the [Go Debugger Docs](https://github.com/go-delve/delve) before attaching.";
        let rep = lint_slop(
            "Debugging Go Services in Production",
            "Attach a debugger to a running Go binary, inspect goroutines, and capture stack traces safely.",
            body,
        );
        assert!(rep.passed, "unexpected violations: {:?}", rep.violations);
    }

    #[test]
    fn all_26_hard_banned_words_are_detected_across_title_meta_and_body() {
        assert_eq!(HARD_BANNED_WORDS.len(), 26);
        for word in HARD_BANNED_WORDS {
            let body = format!("## Section\n\nTeams often {word} when building pipelines.");
            let rep = lint_slop("Clean Title", "Clean meta description.", &body);
            assert!(
                !rep.passed
                    && rep
                        .violations
                        .iter()
                        .any(|v| v.kind == SlopViolationKind::BannedWord),
                "expected banned word '{word}' to be flagged in body, got: {:?}",
                rep.violations
            );
        }

        let title_rep = lint_slop(
            "Supercharge Your Webhook Throughput",
            "Clean meta.",
            "## Section\n\nClean body.",
        );
        assert!(
            title_rep
                .violations
                .iter()
                .any(|v| v.kind == SlopViolationKind::BannedWord && v.location == SlopLocation::Title)
        );

        let meta_rep = lint_slop(
            "Clean Title",
            "Utilizing batch retries reduces failures.",
            "## Section\n\nClean body.",
        );
        assert!(
            meta_rep.violations.iter().any(|v| v.kind == SlopViolationKind::BannedWord
                && v.location == SlopLocation::MetaDescription)
        );
    }

    #[test]
    fn all_18_hard_banned_phrases_are_detected_including_trailing_comma_phrases() {
        assert_eq!(HARD_BANNED_PHRASES.len(), 18);
        for phrase in HARD_BANNED_PHRASES {
            let body = format!("## Section\n\n{phrase} webhook retries need idempotency keys.");
            let rep = lint_slop("Clean Title", "Clean meta description.", &body);
            assert!(
                !rep.passed
                    && rep
                        .violations
                        .iter()
                        .any(|v| v.kind == SlopViolationKind::BannedPhrase),
                "expected banned phrase '{phrase}' to be flagged, got: {:?}",
                rep.violations
            );
        }
    }

    #[test]
    fn heading_emoji_check_flags_emojis_in_headings_only() {
        let with_emoji = "## Section One\n\n### \u{2728} Key Takeaways\n\nClean text.";
        let rep = lint_slop("Clean Title", "Clean meta.", with_emoji);
        assert!(!rep.passed);
        assert!(
            rep.violations
                .iter()
                .any(|v| v.kind == SlopViolationKind::HeadingEmoji
                    && v.location == SlopLocation::Heading)
        );

        let with_keycap_emoji = "## 1\u{FE0F}\u{20E3} Setup Steps\n\nClean text.";
        let keycap_rep = lint_slop("Clean Title", "Clean meta.", with_keycap_emoji);
        assert!(
            keycap_rep
                .violations
                .iter()
                .any(|v| v.kind == SlopViolationKind::HeadingEmoji
                    && v.location == SlopLocation::Heading)
        );
    }

    #[test]
    fn em_dash_rules_enforce_zero_in_title_meta_and_at_most_two_in_body() {
        // 2 em-dashes in body prose + 5 inside fenced code -> ALLOWED
        let two_in_body = "## Retries\n\nFirst retry \u{2014} fast; second retry \u{2014} backed off.\n\n```txt\n\u{2014} \u{2014} \u{2014} \u{2014} \u{2014}\n```";
        assert!(lint_slop("Clean Title", "Clean meta.", two_in_body).passed);

        // 3 em-dashes in body prose -> VIOLATION
        let three_in_body = "## Retries\n\nOne \u{2014} two \u{2014} three \u{2014} done.";
        let body_rep = lint_slop("Clean Title", "Clean meta.", three_in_body);
        assert!(
            body_rep
                .violations
                .iter()
                .any(|v| v.kind == SlopViolationKind::EmDashLimit && v.location == SlopLocation::Body)
        );

        // 1 em-dash in meta_description -> VIOLATION
        let meta_rep = lint_slop("Clean Title", "Meta \u{2014} dash", "## Retries\n\nClean.");
        assert!(
            meta_rep.violations.iter().any(|v| v.kind == SlopViolationKind::EmDashLimit
                && v.location == SlopLocation::MetaDescription)
        );
    }

    #[test]
    fn binary_contrast_patterns_are_flagged_in_prose_and_serialized_cleanly() {
        let contrast_a = "## Architecture\n\nThis is not a wrapper. It is a native SQLite engine.";
        let rep_a = lint_slop("Clean Title", "Clean meta.", contrast_a);
        assert!(
            rep_a
                .violations
                .iter()
                .any(|v| v.kind == SlopViolationKind::BinaryContrast)
        );

        let contrast_b =
            "## Caching\n\nThe question isn't whether to cache, it's how to invalidate.";
        let rep_b = lint_slop("Clean Title", "Clean meta.", contrast_b);
        assert!(
            rep_b
                .violations
                .iter()
                .any(|v| v.kind == SlopViolationKind::BinaryContrast)
        );

        let json = serde_json::to_string(&rep_b).expect("serialize SlopLintReport");
        let roundtrip: SlopLintReport =
            serde_json::from_str(&json).expect("deserialize SlopLintReport");
        assert_eq!(roundtrip, rep_b);
    }

    #[test]
    fn build_slop_edit_prompt_embeds_draft_voice_notes_and_preservation_rules() {
        let draft = "## Overview\n\n| Plan | Credits |\n|---|---|\n| Pro | 1000 |\n\n```bash\ncurl https://api.acmeapi.example\n```";
        let voice =
            "Direct, dry engineering voice. Prefer concrete HTTP verbs and latency numbers.";
        let prompt = build_slop_edit_prompt(draft, voice);

        assert!(prompt.contains(draft));
        assert!(prompt.contains(voice));
        assert!(prompt.contains("delve"));
        assert!(prompt.contains("in today's world"));
        assert!(prompt.to_lowercase().contains("table"));
        assert!(prompt.to_lowercase().contains("code"));
        assert!(prompt.to_lowercase().contains("fact"));
    }
}
