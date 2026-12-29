use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use regex::Regex;
use scraper::{Html, Selector};
use serde::{Deserialize, Serialize};

use crate::EngineError;
use crate::models::Product;
use crate::providers::cli::{CliRequest, CliRunner, StageRole};
use crate::visuals::sanitize::{normalize_hex_color, parse_hex_rgb};

const MAX_HTML_BYTES: usize = 1_500_000;
const MAX_CSS_BYTES: usize = 600_000;
const MAX_STYLESHEETS: usize = 3;

fn default_theme_mode() -> String {
    "light".to_string()
}
fn default_canvas_bg() -> String {
    "#f8f9fe".to_string()
}
fn default_surface_bg() -> String {
    "#ffffff".to_string()
}
fn default_surface_alt_bg() -> String {
    "#f3f4ff".to_string()
}
fn default_border_color() -> String {
    "#cbd5e1".to_string()
}
fn default_grid_pattern() -> String {
    "dots".to_string()
}
fn default_grid_color() -> String {
    "#cbd5e1".to_string()
}
fn default_primary_accent() -> String {
    "#4a3fd6".to_string()
}
fn default_secondary_accent() -> String {
    "#818cf8".to_string()
}
fn default_verified_accent() -> String {
    "#10b981".to_string()
}
fn default_text_primary() -> String {
    "#0f172a".to_string()
}
fn default_text_secondary() -> String {
    "#475569".to_string()
}
fn default_heading_font() -> String {
    "Plus Jakarta Sans".to_string()
}
fn default_body_font() -> String {
    "Inter".to_string()
}
fn default_mono_font() -> String {
    "JetBrains Mono".to_string()
}
fn default_badge_label() -> String {
    "PRACTITIONER GUIDE".to_string()
}
fn default_illustration_rules() -> String {
    "Layered rounded UI cards (rx=16), architectural node-and-connector flows, status pills, and verification badges. Never draw generic stock clip-art, lightbulbs, handshakes, or stick figures.".to_string()
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BrandDesignTokens {
    #[serde(default = "default_theme_mode")]
    pub theme_mode: String,
    #[serde(default = "default_canvas_bg")]
    pub canvas_bg: String,
    #[serde(default = "default_surface_bg")]
    pub surface_bg: String,
    #[serde(default = "default_surface_alt_bg")]
    pub surface_alt_bg: String,
    #[serde(default = "default_border_color")]
    pub border_color: String,
    #[serde(default = "default_grid_pattern")]
    pub grid_pattern: String,
    #[serde(default = "default_grid_color")]
    pub grid_color: String,
    #[serde(default = "default_primary_accent")]
    pub primary_accent: String,
    #[serde(default = "default_secondary_accent")]
    pub secondary_accent: String,
    #[serde(default = "default_verified_accent")]
    pub verified_accent: String,
    #[serde(default = "default_text_primary")]
    pub text_primary: String,
    #[serde(default = "default_text_secondary")]
    pub text_secondary: String,
    #[serde(default = "default_heading_font")]
    pub heading_font: String,
    #[serde(default = "default_body_font")]
    pub body_font: String,
    #[serde(default = "default_mono_font")]
    pub mono_font: String,
    #[serde(default = "default_badge_label")]
    pub badge_label: String,
    #[serde(default = "default_illustration_rules")]
    pub illustration_rules: String,
}

impl Default for BrandDesignTokens {
    fn default() -> Self {
        Self::light_for_brand("#4a3fd6")
    }
}

impl BrandDesignTokens {
    pub fn light_for_brand(brand_color: &str) -> Self {
        let primary = normalize_hex_color(brand_color, "#4a3fd6");
        let (r, g, b) = parse_hex_rgb(&primary).unwrap_or((74, 63, 214));
        let secondary = mix_hex((r, g, b), (255, 255, 255), 0.35);
        let alt_surface = mix_hex((r, g, b), (255, 255, 255), 0.90);
        let border = mix_hex((r, g, b), (203, 213, 225), 0.65);
        Self {
            theme_mode: "light".to_string(),
            canvas_bg: "#f8f9fe".to_string(),
            surface_bg: "#ffffff".to_string(),
            surface_alt_bg: alt_surface,
            border_color: border,
            grid_pattern: "dots".to_string(),
            grid_color: "#cbd5e1".to_string(),
            primary_accent: primary,
            secondary_accent: secondary,
            verified_accent: "#10b981".to_string(),
            text_primary: "#0f172a".to_string(),
            text_secondary: "#475569".to_string(),
            heading_font: default_heading_font(),
            body_font: default_body_font(),
            mono_font: default_mono_font(),
            badge_label: "// TECHNICAL GUIDE".to_string(),
            illustration_rules: default_illustration_rules(),
        }
    }

    pub fn dark_for_brand(brand_color: &str, canvas_override: Option<&str>) -> Self {
        let primary = normalize_hex_color(brand_color, "#5646f5");
        let (r, g, b) = parse_hex_rgb(&primary).unwrap_or((86, 70, 245));
        let default_dark_canvas = mix_hex((r, g, b), (14, 12, 34), 0.80);
        let canvas = canvas_override
            .map(|c| normalize_hex_color(c, &default_dark_canvas))
            .unwrap_or(default_dark_canvas);
        let (cr, cg, cb) = parse_hex_rgb(&canvas).unwrap_or((21, 17, 51));
        let surface = mix_hex((cr, cg, cb), (255, 255, 255), 0.06);
        let surface_alt = mix_hex((cr, cg, cb), (r, g, b), 0.16);
        let secondary = mix_hex((r, g, b), (255, 255, 255), 0.52);
        Self {
            theme_mode: "dark".to_string(),
            canvas_bg: canvas,
            surface_bg: surface,
            surface_alt_bg: surface_alt,
            border_color: secondary.clone(),
            grid_pattern: "grid".to_string(),
            grid_color: secondary.clone(),
            primary_accent: primary,
            secondary_accent: secondary,
            verified_accent: "#6ee7b7".to_string(),
            text_primary: "#fff8eb".to_string(),
            text_secondary: "#c4b5fd".to_string(),
            heading_font: default_heading_font(),
            body_font: default_body_font(),
            mono_font: default_mono_font(),
            badge_label: "PRACTITIONER GUIDE".to_string(),
            illustration_rules: default_illustration_rules(),
        }
    }

    pub fn is_dark(&self) -> bool {
        if self.theme_mode.trim().eq_ignore_ascii_case("dark") {
            return true;
        }
        if let Some(rgb) = parse_hex_rgb(&self.canvas_bg) {
            return relative_luminance(rgb) < 0.35;
        }
        false
    }

    pub fn sanitized(mut self, fallback_brand_color: &str) -> Self {
        let is_dark = self.theme_mode.trim().eq_ignore_ascii_case("dark")
            || parse_hex_rgb(&self.canvas_bg).is_some_and(|rgb| relative_luminance(rgb) < 0.35);
        let defaults = if is_dark {
            Self::dark_for_brand(fallback_brand_color, None)
        } else {
            Self::light_for_brand(fallback_brand_color)
        };

        self.theme_mode = if is_dark {
            "dark".to_string()
        } else {
            "light".to_string()
        };
        self.canvas_bg = normalize_hex_color(&self.canvas_bg, &defaults.canvas_bg);
        self.surface_bg = normalize_hex_color(&self.surface_bg, &defaults.surface_bg);
        self.surface_alt_bg = normalize_hex_color(&self.surface_alt_bg, &defaults.surface_alt_bg);
        self.border_color = normalize_hex_color(&self.border_color, &defaults.border_color);
        self.grid_pattern = match self.grid_pattern.trim().to_ascii_lowercase().as_str() {
            "grid" => "grid".to_string(),
            "none" => "none".to_string(),
            _ => "dots".to_string(),
        };
        self.grid_color = normalize_hex_color(&self.grid_color, &defaults.grid_color);
        self.primary_accent = normalize_hex_color(&self.primary_accent, &defaults.primary_accent);
        self.secondary_accent =
            normalize_hex_color(&self.secondary_accent, &defaults.secondary_accent);
        self.verified_accent =
            normalize_hex_color(&self.verified_accent, &defaults.verified_accent);
        self.text_primary = normalize_hex_color(&self.text_primary, &defaults.text_primary);
        self.text_secondary = normalize_hex_color(&self.text_secondary, &defaults.text_secondary);
        if self.heading_font.trim().is_empty() {
            self.heading_font = defaults.heading_font;
        }
        if self.body_font.trim().is_empty() {
            self.body_font = defaults.body_font;
        }
        if self.mono_font.trim().is_empty() {
            self.mono_font = defaults.mono_font;
        }
        if self.badge_label.trim().is_empty() {
            self.badge_label = defaults.badge_label;
        }
        if self.illustration_rules.trim().is_empty() {
            self.illustration_rules = defaults.illustration_rules;
        }
        self
    }

    pub fn from_product(product: &Product) -> Option<Self> {
        let raw = product.design_tokens_json.trim();
        if !raw.is_empty()
            && raw != "{}"
            && let Ok(parsed) = serde_json::from_str::<Self>(raw)
        {
            return Some(parsed.sanitized(&product.brand_color));
        }
        if !product.design_md.trim().is_empty()
            && let Some(parsed) = parse_tokens_from_design_md(&product.design_md)
        {
            return Some(parsed.sanitized(&product.brand_color));
        }
        None
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExtractedWebDesignSignals {
    pub page_title: String,
    pub theme_color_meta: Option<String>,
    pub detected_dark_mode: bool,
    pub css_variables: Vec<(String, String)>,
    pub top_hex_colors: Vec<String>,
    pub font_families: Vec<String>,
    pub has_grid_or_dot_background: bool,
    pub inline_svg_count: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DesignSystemSyncResult {
    pub product: Product,
    pub tokens: BrandDesignTokens,
    pub design_md: String,
    pub saved_file_path: Option<String>,
}

fn mix_hex(a: (u8, u8, u8), b: (u8, u8, u8), weight_b: f32) -> String {
    let w = weight_b.clamp(0.0, 1.0);
    let inv = 1.0 - w;
    let r = ((a.0 as f32 * inv) + (b.0 as f32 * w)).round() as u8;
    let g = ((a.1 as f32 * inv) + (b.1 as f32 * w)).round() as u8;
    let bl = ((a.2 as f32 * inv) + (b.2 as f32 * w)).round() as u8;
    format!("#{r:02x}{g:02x}{bl:02x}")
}

fn relative_luminance((r, g, b): (u8, u8, u8)) -> f32 {
    let lin = |c: u8| {
        let s = c as f32 / 255.0;
        if s <= 0.03928 {
            s / 12.92
        } else {
            ((s + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * lin(r) + 0.7152 * lin(g) + 0.0722 * lin(b)
}

fn color_saturation((r, g, b): (u8, u8, u8)) -> f32 {
    let rf = r as f32 / 255.0;
    let gf = g as f32 / 255.0;
    let bf = b as f32 / 255.0;
    let max = rf.max(gf).max(bf);
    let min = rf.min(gf).min(bf);
    if max <= f32::EPSILON {
        0.0
    } else {
        (max - min) / max
    }
}

pub fn extract_signals_from_html_and_css(
    html_source: &str,
    stylesheets: &[String],
) -> ExtractedWebDesignSignals {
    let doc = Html::parse_document(html_source);

    let page_title = Selector::parse("title")
        .ok()
        .and_then(|sel| doc.select(&sel).next())
        .map(|el| el.text().collect::<String>().trim().to_string())
        .unwrap_or_default();

    let theme_color_meta = Selector::parse(r#"meta[name="theme-color"]"#)
        .ok()
        .and_then(|sel| doc.select(&sel).next())
        .and_then(|el| el.value().attr("content"))
        .and_then(|c| parse_hex_rgb(c).map(|(r, g, b)| format!("#{r:02x}{g:02x}{b:02x}")));

    let inline_svg_count = Selector::parse("svg")
        .ok()
        .map(|sel| doc.select(&sel).count())
        .unwrap_or(0);

    let mut combined_css = String::new();
    if let Ok(style_sel) = Selector::parse("style") {
        for el in doc.select(&style_sel) {
            combined_css.push_str(&el.text().collect::<String>());
            combined_css.push('\n');
        }
    }
    for sheet in stylesheets {
        combined_css.push_str(sheet);
        combined_css.push('\n');
    }

    let mut css_vars = Vec::new();
    let mut seen_vars = std::collections::HashSet::new();
    if let Ok(var_re) = Regex::new(r"(--[a-zA-Z0-9_-]{2,36})\s*:\s*([^;}{]{1,64})") {
        for cap in var_re.captures_iter(&combined_css) {
            let name = cap[1].trim().to_string();
            let val = cap[2].trim().to_string();
            if (val.contains('#') || val.contains("rgb") || val.contains("hsl") || name.contains("font"))
                && seen_vars.insert(name.clone())
                && css_vars.len() < 32
            {
                css_vars.push((name, val));
            }
        }
    }

    let mut color_counts: HashMap<String, usize> = HashMap::new();
    if let Ok(hex_re) = Regex::new(r"#([0-9a-fA-F]{6}|[0-9a-fA-F]{3})\b") {
        for source in [html_source, combined_css.as_str()] {
            for cap in hex_re.captures_iter(source) {
                let raw = &cap[0];
                if let Some((r, g, b)) = parse_hex_rgb(raw) {
                    let norm = format!("#{r:02x}{g:02x}{b:02x}");
                    *color_counts.entry(norm).or_insert(0) += 1;
                }
            }
        }
    }

    let mut ranked_colors: Vec<(String, usize)> = color_counts.into_iter().collect();
    ranked_colors.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    let top_hex_colors: Vec<String> = ranked_colors.into_iter().take(20).map(|(c, _)| c).collect();

    let mut fonts = Vec::new();
    let mut seen_fonts = std::collections::HashSet::new();
    if let Ok(font_re) = Regex::new(r#"font-family\s*:\s*([^;}{]{2,80})"#) {
        for cap in font_re.captures_iter(&combined_css) {
            if let Some(first) = cap[1].split(',').next() {
                let cleaned = first.trim().trim_matches('"').trim_matches('\'').trim();
                if !cleaned.is_empty()
                    && !cleaned.starts_with("var(")
                    && !matches!(
                        cleaned.to_ascii_lowercase().as_str(),
                        "inherit" | "sans-serif" | "serif" | "monospace" | "system-ui"
                    )
                    && seen_fonts.insert(cleaned.to_ascii_lowercase())
                    && fonts.len() < 6
                {
                    fonts.push(cleaned.to_string());
                }
            }
        }
    }

    let lower_html = html_source.to_ascii_lowercase();
    let lower_css = combined_css.to_ascii_lowercase();
    let root_color_scheme_dark = Regex::new(r"(?s)(:root|html)\s*\{[^}]*color-scheme\s*:\s*dark\b")
        .ok()
        .is_some_and(|re| re.is_match(&lower_css));
    let html_tag_dark = lower_html.contains(r#"class="dark""#)
        || lower_html.contains(r#"class="dark "#)
        || lower_html.contains(r#" dark""#)
        || lower_html.contains("data-theme=\"dark\"")
        || root_color_scheme_dark;

    let bg_var_dark = css_vars.iter().any(|(k, v)| {
        let kl = k.to_ascii_lowercase();
        matches!(
            kl.as_str(),
            "--background" | "--bg" | "--canvas" | "--page-bg" | "--body-bg"
        ) && parse_hex_rgb(v).is_some_and(|rgb| relative_luminance(rgb) < 0.25)
    });

    let meta_dark = theme_color_meta
        .as_deref()
        .and_then(parse_hex_rgb)
        .is_some_and(|rgb| relative_luminance(rgb) < 0.22);

    let detected_dark_mode = html_tag_dark || bg_var_dark || meta_dark;
    let has_grid_or_dot_background = lower_css.contains("radial-gradient")
        || lower_css.contains("background-size")
        || lower_html.contains("<pattern");

    ExtractedWebDesignSignals {
        page_title,
        theme_color_meta,
        detected_dark_mode,
        css_variables: css_vars,
        top_hex_colors,
        font_families: fonts,
        has_grid_or_dot_background,
        inline_svg_count,
    }
}

pub fn build_tokens_from_signals(
    product: &Product,
    signals: &ExtractedWebDesignSignals,
) -> BrandDesignTokens {
    // Pick most frequent vibrant saturated color if product still uses generic default, otherwise honor explicit brand_color
    let highest_sat_color = signals
        .top_hex_colors
        .iter()
        .filter_map(|hex| parse_hex_rgb(hex).map(|rgb| (hex, rgb)))
        .find(|(_, rgb)| {
            let lum = relative_luminance(*rgb);
            color_saturation(*rgb) >= 0.42 && (0.06..=0.72).contains(&lum)
        })
        .map(|(hex, _)| hex.clone());

    let primary = if !product.brand_color.trim().is_empty()
        && product.brand_color.trim() != "#4a3fd6"
    {
        normalize_hex_color(&product.brand_color, "#4a3fd6")
    } else {
        highest_sat_color.unwrap_or_else(|| normalize_hex_color(&product.brand_color, "#4a3fd6"))
    };

    let dark_canvas_candidate = signals
        .css_variables
        .iter()
        .find_map(|(k, v)| {
            let kl = k.to_ascii_lowercase();
            if kl.contains("background") || kl.contains("canvas") || kl == "--bg" {
                parse_hex_rgb(v)
                    .filter(|rgb| relative_luminance(*rgb) < 0.22)
                    .map(|(r, g, b)| format!("#{r:02x}{g:02x}{b:02x}"))
            } else {
                None
            }
        })
        .or_else(|| {
            signals
                .theme_color_meta
                .as_deref()
                .filter(|hex| parse_hex_rgb(hex).is_some_and(|rgb| relative_luminance(rgb) < 0.22))
                .map(ToString::to_string)
        })
        .or_else(|| {
            signals
                .top_hex_colors
                .iter()
                .find(|hex| {
                    parse_hex_rgb(hex).is_some_and(|rgb| {
                        let lum = relative_luminance(rgb);
                        (0.008..0.14).contains(&lum) && color_saturation(rgb) >= 0.25
                    })
                })
                .cloned()
        });

    let mut tokens = if signals.detected_dark_mode {
        BrandDesignTokens::dark_for_brand(&primary, dark_canvas_candidate.as_deref())
    } else {
        BrandDesignTokens::light_for_brand(&primary)
    };

    if !signals.has_grid_or_dot_background && !signals.detected_dark_mode {
        tokens.grid_pattern = "dots".to_string();
    }
    tokens.sanitized(&primary)
}

pub fn render_deterministic_design_md(
    product: &Product,
    tokens: &BrandDesignTokens,
    signals: &ExtractedWebDesignSignals,
) -> String {
    let detected_fonts = if signals.font_families.is_empty() {
        format!(
            "{} (headings), {} (body), {} (code/metrics)",
            tokens.heading_font, tokens.body_font, tokens.mono_font
        )
    } else {
        format!(
            "Site CSS fonts detected: {} (rendered via bundled OFL {}, {}, {})",
            signals.font_families.join(", "),
            tokens.heading_font,
            tokens.body_font,
            tokens.mono_font
        )
    };

    let tokens_pretty = serde_json::to_string_pretty(tokens).unwrap_or_else(|_| "{}".to_string());

    format!(
        "# {name} Brand Visual & Illustration Design System (`DESIGN.md`)\n\n\
         Source website: `{url}`\n\n\
         ## 1. Visual Theme & Canvas\n\
         - **Mode**: `{mode}`\n\
         - **Canvas Background**: `{canvas}` with `{pattern}` texture (`{grid_color}`)\n\
         - **Primary Card Surface**: `{surface}` (alternate elevated card: `{surface_alt}`)\n\
         - **Card Border / Wire Stroke**: `{border}`\n\n\
         ## 2. Color Tokens\n\
         - **Primary Brand Accent**: `{primary}`\n\
         - **Secondary / Supporting Accent**: `{secondary}`\n\
         - **Verified / Positive Outcome Accent**: `{verified}`\n\
         - **Headline & Primary Ink**: `{text_primary}`\n\
         - **Body & Muted Caption Ink**: `{text_secondary}`\n\n\
         ## 3. Typography & Hierarchy\n\
         - {fonts}\n\
         - Cover headlines wrap cleanly at 2–4 lines with generous left margin and high contrast (`{text_primary}` on `{canvas}`/`{surface}`).\n\
         - Badge / Eyebrow label: `{badge}`.\n\n\
         ## 4. Blog Covers (2400x1260 WebP)\n\
         - Left column carries the brand mark, `{badge}` pill, and crisp headline.\n\
         - Right-hand `400x400` vector panel depicts a **topic-specific product or systems diagram** built from rounded UI cards (`rx=\"16\"`), data rows, routing connectors, and `{verified}` verification nodes.\n\n\
         ## 5. Inline Diagrams, Flowcharts & Data Charts (1600x900 WebP)\n\
         - Every long-form article includes **2 inline 16:9 explanatory visuals** rendered in the `{mode}` `{canvas}`/`{surface}` palette:\n\
           1. A **`process_steps`** (numbered 3–4 stage workflow) or **`architecture_hub`** (central hub + 4 capability nodes) diagram explaining how the system works.\n\
           2. A **`comparison_bars`** or **`metric_table`** chart visualizing concrete benchmarks, costs, latency, or limits from the article.\n\n\
         ## 6. Illustration Rules & Anti-Patterns\n\
         - {rules}\n\
         - Ensure every stroke and card fill maintains strong contrast against `{canvas}` and `{surface}`.\n\n\
         ## 7. Machine-Readable Design Tokens\n\
         ```json\n\
         {tokens_pretty}\n\
         ```\n",
        name = product.name,
        url = product.website_url,
        mode = tokens.theme_mode,
        canvas = tokens.canvas_bg,
        pattern = tokens.grid_pattern,
        grid_color = tokens.grid_color,
        surface = tokens.surface_bg,
        surface_alt = tokens.surface_alt_bg,
        border = tokens.border_color,
        primary = tokens.primary_accent,
        secondary = tokens.secondary_accent,
        verified = tokens.verified_accent,
        text_primary = tokens.text_primary,
        text_secondary = tokens.text_secondary,
        fonts = detected_fonts,
        badge = tokens.badge_label,
        rules = tokens.illustration_rules,
    )
}

pub fn parse_tokens_from_design_md(design_md: &str) -> Option<BrandDesignTokens> {
    let fence_re = Regex::new(r"(?s)```json\s*(\{.*?\})\s*```").ok()?;
    for cap in fence_re.captures_iter(design_md) {
        if let Ok(parsed) = serde_json::from_str::<BrandDesignTokens>(&cap[1]) {
            return Some(parsed);
        }
    }
    None
}

async fn fetch_bounded_text(
    client: &reqwest::Client,
    url: &str,
    max_bytes: usize,
) -> Result<String, EngineError> {
    let mut resp = client
        .get(url)
        .header(
            reqwest::header::USER_AGENT,
            "Mozilla/5.0 (compatible; OutWriterDesignExtractor/1.0)",
        )
        .timeout(Duration::from_secs(15))
        .send()
        .await
        .map_err(|e| EngineError::External(format!("failed fetching {url}: {e}")))?;

    let status = resp.status();
    if !status.is_success() {
        return Err(EngineError::External(format!(
            "HTTP {status} when fetching {url}"
        )));
    }

    let mut buf = Vec::new();
    while let Some(chunk) = resp
        .chunk()
        .await
        .map_err(|e| EngineError::External(format!("stream read error on {url}: {e}")))?
    {
        let remaining = max_bytes.saturating_sub(buf.len());
        if remaining == 0 {
            break;
        }
        buf.extend_from_slice(&chunk[..chunk.len().min(remaining)]);
    }

    Ok(String::from_utf8_lossy(&buf).into_owned())
}

pub async fn crawl_website_design_signals(
    client: &reqwest::Client,
    website_url: &str,
) -> Result<ExtractedWebDesignSignals, EngineError> {
    let base = url::Url::parse(website_url.trim())
        .map_err(|e| EngineError::Validation(format!("invalid product website_url: {e}")))?;
    if !matches!(base.scheme(), "http" | "https") || base.host().is_none() {
        return Err(EngineError::Validation(format!(
            "website_url must use http:// or https://: {website_url}"
        )));
    }

    let html = fetch_bounded_text(client, base.as_str(), MAX_HTML_BYTES).await?;
    let stylesheet_urls: Vec<String> = {
        let doc = Html::parse_document(&html);
        let mut urls = Vec::new();
        if let Ok(link_sel) = Selector::parse(r#"link[rel="stylesheet"]"#) {
            for el in doc.select(&link_sel) {
                if let Some(href) = el.value().attr("href")
                    && let Ok(resolved) = base.join(href.trim())
                    && matches!(resolved.scheme(), "http" | "https")
                {
                    urls.push(resolved.to_string());
                    if urls.len() >= MAX_STYLESHEETS {
                        break;
                    }
                }
            }
        }
        urls
    };

    let mut sheets = Vec::new();
    for css_url in stylesheet_urls {
        if let Ok(css_text) = fetch_bounded_text(client, &css_url, MAX_CSS_BYTES).await {
            sheets.push(css_text);
        }
    }

    Ok(extract_signals_from_html_and_css(&html, &sheets))
}

pub async fn sync_product_design_md(
    product: &Product,
    cli_runner: Option<&Arc<dyn CliRunner>>,
) -> Result<(String, BrandDesignTokens), EngineError> {
    let client = reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(20))
        .build()
        .map_err(|e| EngineError::External(format!("failed building HTTP client: {e}")))?;
    generate_design_md_and_tokens(product, &client, cli_runner).await
}

pub async fn generate_design_md_and_tokens(
    product: &Product,
    client: &reqwest::Client,
    cli_runner: Option<&Arc<dyn CliRunner>>,
) -> Result<(String, BrandDesignTokens), EngineError> {
    let signals = crawl_website_design_signals(client, &product.website_url).await?;
    let baseline_tokens = build_tokens_from_signals(product, &signals);
    let fallback_md = render_deterministic_design_md(product, &baseline_tokens, &signals);

    let Some(runner) = cli_runner else {
        return Ok((fallback_md, baseline_tokens));
    };

    let signals_json = serde_json::to_string_pretty(&signals).unwrap_or_default();
    let baseline_json = serde_json::to_string_pretty(&baseline_tokens).unwrap_or_default();

    let prompt = format!(
        "You are a Principal Brand & Design Systems Engineer creating a `DESIGN.md` visual specification for `{}` (`{}`).\n\
         AI agents and deterministic SVG renderers will read this `DESIGN.md` to generate blog cover images (2400x1260), inline workflow/architecture diagrams (1600x900), and benchmark charts that match the live website's exact visual identity.\n\n\
         Product description:\n{}\n\n\
         Configured brand color: `{}`\n\
         Crawled live HTML & CSS signals:\n```json\n{}\n```\n\n\
         Baseline extracted tokens:\n```json\n{}\n```\n\n\
         INSTRUCTIONS:\n\
         1. Produce a clear, authoritative Markdown document (`# {} Brand Design System (DESIGN.md)`) covering:\n\
            - `## 1. Visual Theme & Canvas` (dark vs light surface hierarchy, background grid/dots texture)\n\
            - `## 2. Color Tokens` (exact 6-digit `#rrggbb` hex values for canvas, card surfaces, borders, primary accent, secondary accent, verified/positive accent, primary text, secondary text)\n\
            - `## 3. Typography & Label Conventions`\n\
            - `## 4. Blog Covers (2400x1260)` (how right-hand vector architecture diagrams should look for this product)\n\
            - `## 5. Inline Diagrams & Data Charts (1600x900)` (rules for `process_steps`, `architecture_hub`, `comparison_bars`, and `metric_table`)\n\
            - `## 6. Anti-Patterns` (forbid stock clip-art, lightbulbs, handshakes, low-contrast strokes, and generic filler)\n\
            - `## 7. Machine-Readable Design Tokens`: end the document with a SINGLE ```json ... ``` block matching the exact `BrandDesignTokens` schema keys (`theme_mode`, `canvas_bg`, `surface_bg`, `surface_alt_bg`, `border_color`, `grid_pattern`, `grid_color`, `primary_accent`, `secondary_accent`, `verified_accent`, `text_primary`, `text_secondary`, `heading_font`, `body_font`, `mono_font`, `badge_label`, `illustration_rules`).\n\
         2. Return ONLY the `DESIGN.md` markdown content (no preamble, no em dashes).",
        product.name,
        product.website_url,
        product.description_md,
        product.brand_color,
        signals_json,
        baseline_json,
        product.name
    );

    if let Ok(resp) = runner
        .run(CliRequest {
            role: StageRole::SvgDesigner,
            prompt,
            allow_web_search: false,
            timeout: Duration::from_secs(90),
        })
        .await
    {
        let md = resp.text.trim();
        if !md.is_empty()
            && let Some(parsed) = parse_tokens_from_design_md(md)
        {
            let clean_tokens = parsed.sanitized(&baseline_tokens.primary_accent);
            return Ok((md.to_string(), clean_tokens));
        }
    }

    Ok((fallback_md, baseline_tokens))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extract_signals_detects_dark_and_light_websites_and_roundtrips_design_md_tokens() {
        let dark_html = r##"
            <!doctype html>
            <html class="dark">
              <head>
                <title>Midnight GTM Tables</title>
                <meta name="theme-color" content="#151133" />
                <style>
                  :root {
                    --background: #151133;
                    --primary: #5646f5;
                    --accent-mint: #6ee7b7;
                  }
                  body { font-family: "Plus Jakarta Sans", sans-serif; background-color: #151133; color: #fff8eb; }
                </style>
              </head>
              <body><svg viewBox="0 0 24 24"><rect width="24" height="24" fill="#5646f5"/></svg></body>
            </html>
        "##;
        let dark_signals = extract_signals_from_html_and_css(dark_html, &[]);
        assert!(dark_signals.detected_dark_mode);
        assert_eq!(dark_signals.inline_svg_count, 1);

        let mut dark_prod = Product::new_default("AcmeDark", "https://acmedark.example");
        dark_prod.brand_color = "#5646f5".to_string();
        let dark_tokens = build_tokens_from_signals(&dark_prod, &dark_signals);
        assert!(dark_tokens.is_dark());
        assert_eq!(dark_tokens.canvas_bg, "#151133");
        assert_eq!(dark_tokens.primary_accent, "#5646f5");

        let md = render_deterministic_design_md(&dark_prod, &dark_tokens, &dark_signals);
        let parsed = parse_tokens_from_design_md(&md).expect("must parse fenced JSON tokens");
        assert_eq!(parsed, dark_tokens);

        let light_html = r##"
            <!doctype html>
            <html>
              <head>
                <title>Clean API Docs</title>
                <style>
                  :root { --bg: #f8f9fe; --brand: #0ea5e9; }
                  .dark { color-scheme: dark; --bg: #0f172a; }
                  body { background: #ffffff; color: #0f172a; font-family: 'Inter', sans-serif; }
                </style>
              </head>
              <body></body>
            </html>
        "##;
        let light_signals = extract_signals_from_html_and_css(light_html, &[]);
        assert!(!light_signals.detected_dark_mode);
        let light_prod = Product::new_default("AcmeLight", "https://acmelight.example");
        let light_tokens = build_tokens_from_signals(&light_prod, &light_signals);
        assert!(!light_tokens.is_dark());
        assert_eq!(light_tokens.theme_mode, "light");
    }
}
