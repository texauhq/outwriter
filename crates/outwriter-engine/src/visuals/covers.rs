use std::fmt;
use std::path::{Component, Path};
use std::str::FromStr;

use image::DynamicImage;
use image::imageops::FilterType;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::EngineError;
use crate::models::Product;
use crate::visuals::design_system::BrandDesignTokens;
use crate::visuals::sanitize::{
    SanitizedArtwork, escape_xml_text, normalize_hex_color, parse_hex_rgb, sanitize_artwork_svg,
    wrap_text_lines,
};
use crate::visuals::{
    RenderedVisual, encode_dynamic_image, render_svg_to_dynamic_image,
};

const COVER_LOGICAL_WIDTH: u32 = 1200;
const COVER_LOGICAL_HEIGHT: u32 = 630;
const COVER_SCALE_2X: f32 = 2.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum CoverStyle {
    #[default]
    Signature,
    EditorialCollage,
    #[serde(alias = "sketch")]
    SketchCover,
    Blueprint,
}

impl CoverStyle {
    pub const ALL: [CoverStyle; 4] = [
        CoverStyle::Signature,
        CoverStyle::EditorialCollage,
        CoverStyle::SketchCover,
        CoverStyle::Blueprint,
    ];

    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Signature => "signature",
            Self::EditorialCollage => "editorial_collage",
            Self::SketchCover => "sketch_cover",
            Self::Blueprint => "blueprint",
        }
    }
}

impl fmt::Display for CoverStyle {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for CoverStyle {
    type Err = EngineError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "signature" => Ok(Self::Signature),
            "editorial_collage" | "editorial-collage" | "collage" => Ok(Self::EditorialCollage),
            "sketch_cover" | "sketch-cover" | "sketch" => Ok(Self::SketchCover),
            "blueprint" => Ok(Self::Blueprint),
            other => Err(EngineError::Validation(format!(
                "invalid cover style: {other}"
            ))),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LogoFormat {
    Svg,
    Png,
    Webp,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BrandLogoAsset {
    pub format: LogoFormat,
    pub bytes: Vec<u8>,
    #[serde(default)]
    pub has_wordmark: bool,
    #[serde(default)]
    pub is_dark_variant: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CoverSpec {
    pub style: CoverStyle,
    pub title: String,
    pub brand_color: String,
    pub brand_name: String,
    pub artwork_svg: Option<String>,
    #[serde(default)]
    pub logo: Option<BrandLogoAsset>,
}

pub fn validate_svg_logo_bytes(bytes: &[u8]) -> Result<(), EngineError> {
    let raw_svg = std::str::from_utf8(bytes)
        .map_err(|e| EngineError::Validation(format!("SVG logo must be valid UTF-8: {e}")))?;
    let sanitized = sanitize_artwork_svg(raw_svg)?;
    if sanitized.inner_xml.trim().is_empty() {
        return Err(EngineError::Validation(
            "SVG logo contains no drawable vector shapes".to_string(),
        ));
    }
    let wrapped = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="{} {} {} {}">{}</svg>"#,
        sanitized.view_box[0],
        sanitized.view_box[1],
        sanitized.view_box[2],
        sanitized.view_box[3],
        sanitized.inner_xml
    );
    let _ = render_svg_to_dynamic_image(&wrapped, 1.0)?;
    Ok(())
}

pub fn load_product_brand_logo(
    assets_dir: &Path,
    product: &Product,
    is_dark_cover: bool,
) -> Option<BrandLogoAsset> {
    let (chosen_rel, is_dark_variant) = if is_dark_cover {
        if let Some(ref dark) = product.logo_dark_path
            && !dark.trim().is_empty()
        {
            (dark.trim(), true)
        } else if let Some(ref light) = product.logo_light_path
            && !light.trim().is_empty()
        {
            (light.trim(), false)
        } else {
            return None;
        }
    } else if let Some(ref light) = product.logo_light_path
        && !light.trim().is_empty()
    {
        (light.trim(), false)
    } else if let Some(ref dark) = product.logo_dark_path
        && !dark.trim().is_empty()
    {
        (dark.trim(), true)
    } else {
        return None;
    };

    let rel_path = Path::new(chosen_rel);
    if rel_path
        .components()
        .any(|c| matches!(c, Component::ParentDir))
    {
        return None;
    }
    let file_name = rel_path.file_name()?.to_str()?;
    let logos_dir = assets_dir.join("logos");
    let candidate = logos_dir.join(file_name);
    let bytes = std::fs::read(&candidate).ok()?;
    let ext = candidate
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())?;
    let format = match ext.as_str() {
        "svg" => LogoFormat::Svg,
        "png" => LogoFormat::Png,
        "webp" => LogoFormat::Webp,
        _ => return None,
    };

    Some(BrandLogoAsset {
        format,
        bytes,
        has_wordmark: product.logo_has_wordmark,
        is_dark_variant,
    })
}

pub fn rasterize_logo_to_dynamic_image(
    logo: &BrandLogoAsset,
    max_w: u32,
    max_h: u32,
) -> Result<DynamicImage, EngineError> {
    let raw_img = match logo.format {
        LogoFormat::Png | LogoFormat::Webp => image::load_from_memory(&logo.bytes).map_err(|e| {
            EngineError::Validation(format!("failed to decode raster logo: {e}"))
        })?,
        LogoFormat::Svg => {
            let raw_svg = std::str::from_utf8(&logo.bytes).map_err(|e| {
                EngineError::Validation(format!("SVG logo must be valid UTF-8: {e}"))
            })?;
            let sanitized = sanitize_artwork_svg(raw_svg)?;
            let vb_w = sanitized.view_box[2].max(1.0);
            let scale = ((max_w as f32) / vb_w).clamp(0.25, 8.0);
            let wrapped = format!(
                r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="{} {} {} {}">{}</svg>"#,
                sanitized.view_box[0],
                sanitized.view_box[1],
                sanitized.view_box[2],
                sanitized.view_box[3],
                sanitized.inner_xml
            );
            render_svg_to_dynamic_image(&wrapped, scale)?
        }
    };
    Ok(raw_img.resize(max_w.max(1), max_h.max(1), FilterType::Lanczos3))
}

pub fn compose_cover_svg(spec: &CoverSpec) -> Result<String, EngineError> {
    compose_cover_svg_with_tokens(spec, None)
}

pub fn compose_cover_svg_with_tokens(
    spec: &CoverSpec,
    design_tokens: Option<&BrandDesignTokens>,
) -> Result<String, EngineError> {
    let resolved_tokens = design_tokens.map(|t| t.clone().sanitized(&spec.brand_color));
    let brand_hex = resolved_tokens
        .as_ref()
        .map(|t| t.primary_accent.clone())
        .unwrap_or_else(|| normalize_hex_color(&spec.brand_color, "#4a3fd6"));
    let (br, bg, bb) = parse_hex_rgb(&brand_hex).unwrap_or((74, 63, 214));
    let tint_hex = resolved_tokens
        .as_ref()
        .filter(|t| !t.is_dark())
        .map(|t| t.surface_alt_bg.clone())
        .unwrap_or_else(|| mix_rgb_hex((br, bg, bb), (255, 255, 255), 0.78));
    let mid_hex = resolved_tokens
        .as_ref()
        .map(|t| t.secondary_accent.clone())
        .unwrap_or_else(|| mix_rgb_hex((br, bg, bb), (255, 255, 255), 0.35));
    let deep_hex = resolved_tokens
        .as_ref()
        .filter(|t| t.is_dark())
        .map(|t| t.canvas_bg.clone())
        .unwrap_or_else(|| mix_rgb_hex((br, bg, bb), (10, 15, 30), 0.72));

    let effective_style = spec.style;

    let artwork = match spec.artwork_svg.as_deref() {
        Some(raw) if !raw.trim().is_empty() => sanitize_artwork_svg(raw)?,
        _ => procedural_cover_artwork(
            effective_style,
            &spec.title,
            &brand_hex,
            &mid_hex,
            &tint_hex,
        ),
    };

    let brand_label = if spec.brand_name.trim().is_empty() {
        "OUTWRITER"
    } else {
        spec.brand_name.trim()
    };
    let brand_escaped = escape_xml_text(&truncate_chars(brand_label, 28));

    let is_dark_canvas = matches!(effective_style, CoverStyle::Signature | CoverStyle::Blueprint);
    let brand_header_svg = render_brand_header_svg(
        spec.logo.as_ref(),
        brand_label,
        &brand_escaped,
        &brand_hex,
        &mid_hex,
        resolved_tokens.as_ref(),
        is_dark_canvas,
    )?;

    let lines = wrap_text_lines(&spec.title, 24, 4);
    let (font_size, line_height) = match lines.len() {
        0..=2 => (50, 62),
        3 => (44, 56),
        _ => (39, 50),
    };

    let vb = format!(
        "{} {} {} {}",
        artwork.view_box[0], artwork.view_box[1], artwork.view_box[2], artwork.view_box[3]
    );

    let svg = match effective_style {
        CoverStyle::Signature => compose_signature_layout(
            &brand_hex,
            &mid_hex,
            &deep_hex,
            resolved_tokens.as_ref(),
            &brand_header_svg,
            &lines,
            font_size,
            line_height,
            &vb,
            &artwork.inner_xml,
        ),
        CoverStyle::EditorialCollage => compose_editorial_collage_layout(
            &brand_hex,
            &tint_hex,
            &mid_hex,
            resolved_tokens.as_ref(),
            &brand_header_svg,
            &lines,
            font_size,
            line_height,
            &vb,
            &artwork.inner_xml,
        ),
        CoverStyle::SketchCover => compose_sketch_layout(
            &brand_hex,
            &tint_hex,
            &brand_header_svg,
            &lines,
            font_size,
            line_height,
            &vb,
            &artwork.inner_xml,
        ),
        CoverStyle::Blueprint => compose_blueprint_layout(
            &brand_hex,
            &mid_hex,
            &brand_header_svg,
            &lines,
            font_size,
            line_height,
            &vb,
            &artwork.inner_xml,
        ),
    };

    Ok(svg)
}

pub fn render_cover_png_and_webp(spec: &CoverSpec) -> Result<RenderedVisual, EngineError> {
    render_cover_png_and_webp_with_tokens(spec, None)
}

pub fn render_cover_png_and_webp_with_tokens(
    spec: &CoverSpec,
    design_tokens: Option<&BrandDesignTokens>,
) -> Result<RenderedVisual, EngineError> {
    let svg = compose_cover_svg_with_tokens(spec, design_tokens)?;
    let mut canvas = render_svg_to_dynamic_image(&svg, COVER_SCALE_2X)?;

    if let Some(ref logo) = spec.logo
        && matches!(logo.format, LogoFormat::Png | LogoFormat::Webp)
        && let Ok(resized) = rasterize_logo_to_dynamic_image(
            logo,
            if logo.has_wordmark { 440 } else { 80 },
            80,
        )
    {
        let is_dark_canvas = matches!(spec.style, CoverStyle::Signature | CoverStyle::Blueprint);
        let needs_backing = is_dark_canvas && !logo.is_dark_variant;
        let x: i64 = if needs_backing { 172 } else { 152 };
        let y: i64 = 128 + ((80 - i64::from(resized.height())) / 2);
        image::imageops::overlay(&mut canvas, &resized, x, y);
    }

    encode_dynamic_image(canvas, svg)
}

fn mix_rgb_hex(a: (u8, u8, u8), b: (u8, u8, u8), weight_b: f32) -> String {
    let w = weight_b.clamp(0.0, 1.0);
    let inv = 1.0 - w;
    let r = ((a.0 as f32 * inv) + (b.0 as f32 * w)).round() as u8;
    let g = ((a.1 as f32 * inv) + (b.1 as f32 * w)).round() as u8;
    let bl = ((a.2 as f32 * inv) + (b.2 as f32 * w)).round() as u8;
    format!("#{r:02x}{g:02x}{bl:02x}")
}

fn truncate_chars(s: &str, max_chars: usize) -> String {
    let chars: Vec<char> = s.chars().collect();
    if chars.len() <= max_chars {
        s.to_string()
    } else {
        let mut out: String = chars[..max_chars.saturating_sub(1)].iter().collect();
        out.push('…');
        out
    }
}

fn render_title_elements(
    lines: &[String],
    x: i32,
    start_y: i32,
    line_height: i32,
    font_size: i32,
    fill: &str,
) -> String {
    let mut out = String::new();
    for (idx, line) in lines.iter().enumerate() {
        let y = start_y + (idx as i32 * line_height);
        out.push_str(&format!(
            r#"<text x="{x}" y="{y}" font-family="Plus Jakarta Sans" font-weight="700" font-size="{font_size}" fill="{fill}">{}</text>"#,
            escape_xml_text(line)
        ));
    }
    out
}

fn render_brand_header_svg(
    logo: Option<&BrandLogoAsset>,
    brand_label: &str,
    brand_escaped: &str,
    brand_hex: &str,
    mid_hex: &str,
    tokens: Option<&BrandDesignTokens>,
    is_dark_canvas: bool,
) -> Result<String, EngineError> {
    let pill_bg = if is_dark_canvas {
        format!(r#"fill="{brand_hex}" fill-opacity="0.28" stroke="{mid_hex}" stroke-width="1.5""#)
    } else {
        format!(r#"fill="{brand_hex}""#)
    };
    let pill_text = if is_dark_canvas {
        tokens
            .filter(|t| t.is_dark())
            .map(|t| t.text_primary.as_str())
            .unwrap_or("#fff8eb")
    } else {
        "#ffffff"
    };

    if let Some(asset) = logo {
        let needs_backing = is_dark_canvas && !asset.is_dark_variant;
        let slot_w = if asset.has_wordmark { 220 } else { 40 };
        let mut out = String::new();
        if needs_backing {
            let plate_w = slot_w + 20;
            out.push_str(&format!(
                r##"<rect x="76" y="58" width="{plate_w}" height="52" rx="12" fill="#ffffff" fill-opacity="0.95"/>"##
            ));
        }

        if asset.format == LogoFormat::Svg {
            let raw_svg = std::str::from_utf8(&asset.bytes).map_err(|e| {
                EngineError::Validation(format!("SVG logo must be valid UTF-8: {e}"))
            })?;
            let sanitized = sanitize_artwork_svg(raw_svg)?;
            let vb = format!(
                "{} {} {} {}",
                sanitized.view_box[0],
                sanitized.view_box[1],
                sanitized.view_box[2],
                sanitized.view_box[3]
            );
            let logo_x = if needs_backing { 86 } else { 76 };
            out.push_str(&format!(
                r#"<svg x="{logo_x}" y="64" width="{slot_w}" height="40" viewBox="{vb}" preserveAspectRatio="xMinYMid meet">{}</svg>"#,
                sanitized.inner_xml
            ));
        }

        if !asset.has_wordmark {
            let pill_x = if needs_backing { 148 } else { 128 };
            let text_x = pill_x + 18;
            out.push_str(&format!(
                r#"<rect x="{pill_x}" y="66" width="214" height="36" rx="18" {pill_bg}/><text x="{text_x}" y="89" font-family="JetBrains Mono" font-size="15" fill="{pill_text}">{brand_escaped}</text>"#
            ));
        }
        return Ok(out);
    }

    let initial = brand_label
        .chars()
        .find(|c| c.is_alphanumeric())
        .unwrap_or('O')
        .to_ascii_uppercase();
    Ok(format!(
        r##"<rect x="76" y="66" width="36" height="36" rx="10" fill="{brand_hex}" stroke="{mid_hex}" stroke-opacity="0.4" stroke-width="1.2"/><text x="94" y="91" text-anchor="middle" font-family="Plus Jakarta Sans" font-weight="700" font-size="18" fill="#ffffff">{initial}</text><rect x="124" y="66" width="214" height="36" rx="18" {pill_bg}/><text x="144" y="89" font-family="JetBrains Mono" font-size="15" fill="{pill_text}">{brand_escaped}</text>"##
    ))
}

#[allow(clippy::too_many_arguments)]
fn compose_signature_layout(
    brand_hex: &str,
    mid_hex: &str,
    deep_hex: &str,
    tokens: Option<&BrandDesignTokens>,
    brand_header_svg: &str,
    lines: &[String],
    font_size: i32,
    line_height: i32,
    art_vb: &str,
    art_inner: &str,
) -> String {
    let canvas_start = tokens
        .filter(|t| t.is_dark())
        .map(|t| t.canvas_bg.as_str())
        .unwrap_or("#130f2e");
    let card_surface = tokens
        .filter(|t| t.is_dark())
        .map(|t| t.surface_bg.as_str())
        .unwrap_or("#1b1544");
    let grid_stroke = tokens
        .filter(|t| t.is_dark())
        .map(|t| t.grid_color.as_str())
        .unwrap_or("#aaa0ff");
    let verified_hex = tokens
        .map(|t| t.verified_accent.as_str())
        .unwrap_or("#6ee7b7");
    let text_primary = tokens
        .filter(|t| t.is_dark())
        .map(|t| t.text_primary.as_str())
        .unwrap_or("#fff8eb");
    let text_secondary = tokens
        .filter(|t| t.is_dark())
        .map(|t| t.text_secondary.as_str())
        .unwrap_or("#c4b5fd");
    let footer_label = escape_xml_text(
        tokens
            .map(|t| t.badge_label.as_str())
            .filter(|s| !s.trim().is_empty())
            .unwrap_or("PRACTITIONER GUIDE  ·  VERIFIED WORKFLOW"),
    );

    let title_block =
        render_title_elements(lines, 76, 252, line_height, font_size, text_primary);
    format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="{COVER_LOGICAL_WIDTH}" height="{COVER_LOGICAL_HEIGHT}" viewBox="0 0 {COVER_LOGICAL_WIDTH} {COVER_LOGICAL_HEIGHT}">
  <defs>
    <linearGradient id="sigBg" x1="0%" y1="0%" x2="100%" y2="100%">
      <stop offset="0%" stop-color="{canvas_start}"/>
      <stop offset="55%" stop-color="{deep_hex}"/>
      <stop offset="100%" stop-color="{card_surface}"/>
    </linearGradient>
    <pattern id="sigGrid" width="32" height="32" patternUnits="userSpaceOnUse">
      <path d="M 32 0 L 0 0 0 32" fill="none" stroke="{grid_stroke}" stroke-opacity="0.14" stroke-width="1"/>
    </pattern>
    <radialGradient id="sigGlow" cx="78%" cy="48%" r="48%">
      <stop offset="0%" stop-color="{brand_hex}" stop-opacity="0.42"/>
      <stop offset="100%" stop-color="{brand_hex}" stop-opacity="0.0"/>
    </radialGradient>
    <clipPath id="sigTitleClip"><rect x="64" y="160" width="656" height="356"/></clipPath>
  </defs>
  <rect width="1200" height="630" fill="url(#sigBg)"/>
  <rect width="1200" height="630" fill="url(#sigGrid)"/>
  <rect width="1200" height="630" fill="url(#sigGlow)"/>
  {brand_header_svg}
  <path d="M 690 74 L 694 86 L 706 90 L 694 94 L 690 106 L 686 94 L 674 90 L 686 86 Z" fill="{text_primary}" fill-opacity="0.9"/>
  <path d="M 652 504 L 655 512 L 663 515 L 655 518 L 652 526 L 649 518 L 641 515 L 649 512 Z" fill="{mid_hex}" fill-opacity="0.8"/>
  <g clip-path="url(#sigTitleClip)">{title_block}</g>
  <line x1="76" y1="530" x2="664" y2="530" stroke="{mid_hex}" stroke-opacity="0.32" stroke-width="1.5"/>
  <circle cx="86" cy="558" r="5" fill="{verified_hex}"/>
  <text x="102" y="564" font-family="JetBrains Mono" font-size="15" fill="{text_secondary}">{footer_label}</text>
  <rect x="736" y="76" width="400" height="478" rx="26" fill="{card_surface}" fill-opacity="0.82" stroke="{mid_hex}" stroke-opacity="0.38" stroke-width="1.8"/>
  <svg x="758" y="98" width="356" height="434" viewBox="{art_vb}">{art_inner}</svg>
</svg>"##
    )
}

#[allow(clippy::too_many_arguments)]
fn compose_editorial_collage_layout(
    brand_hex: &str,
    tint_hex: &str,
    mid_hex: &str,
    tokens: Option<&BrandDesignTokens>,
    brand_header_svg: &str,
    lines: &[String],
    font_size: i32,
    line_height: i32,
    art_vb: &str,
    art_inner: &str,
) -> String {
    let canvas_bg = tokens
        .filter(|t| !t.is_dark())
        .map(|t| t.canvas_bg.as_str())
        .unwrap_or("#f8f9fe");
    let surface_bg = tokens
        .filter(|t| !t.is_dark())
        .map(|t| t.surface_bg.as_str())
        .unwrap_or("#ffffff");
    let dot_fill = tokens
        .filter(|t| !t.is_dark())
        .map(|t| t.grid_color.as_str())
        .unwrap_or("#cbd5e1");
    let text_primary = tokens
        .filter(|t| !t.is_dark())
        .map(|t| t.text_primary.as_str())
        .unwrap_or("#0f172a");
    let text_secondary = tokens
        .filter(|t| !t.is_dark())
        .map(|t| t.text_secondary.as_str())
        .unwrap_or("#475569");
    let footer_label = escape_xml_text(
        tokens
            .map(|t| t.badge_label.as_str())
            .filter(|s| !s.trim().is_empty())
            .unwrap_or("PRODUCTION REFERENCE  ·  VERIFIED ARCHITECTURE"),
    );

    let title_block =
        render_title_elements(lines, 78, 248, line_height, font_size, text_primary);
    format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="{COVER_LOGICAL_WIDTH}" height="{COVER_LOGICAL_HEIGHT}" viewBox="0 0 {COVER_LOGICAL_WIDTH} {COVER_LOGICAL_HEIGHT}">
  <defs>
    <pattern id="edDots" width="24" height="24" patternUnits="userSpaceOnUse">
      <circle cx="2" cy="2" r="1.1" fill="{dot_fill}" fill-opacity="0.65"/>
    </pattern>
    <clipPath id="edTitleClip"><rect x="64" y="156" width="648" height="356"/></clipPath>
  </defs>
  <rect width="1200" height="630" fill="{canvas_bg}"/>
  <rect width="1200" height="630" fill="url(#edDots)"/>
  <rect x="24" y="24" width="1152" height="582" rx="24" fill="none" stroke="#e2e8f0" stroke-width="2"/>
  <rect x="752" y="96" width="384" height="450" rx="24" fill="{tint_hex}" stroke="{mid_hex}" stroke-opacity="0.4" stroke-width="1.5"/>
  <rect x="734" y="78" width="384" height="450" rx="24" fill="{surface_bg}" stroke="{text_primary}" stroke-width="2.2"/>
  {brand_header_svg}
  <g clip-path="url(#edTitleClip)">{title_block}</g>
  <rect x="78" y="518" width="124" height="7" rx="3.5" fill="{brand_hex}"/>
  <rect x="212" y="518" width="58" height="7" rx="3.5" fill="{mid_hex}"/>
  <text x="78" y="558" font-family="JetBrains Mono" font-size="15" fill="{text_secondary}">{footer_label}</text>
  <svg x="756" y="100" width="340" height="406" viewBox="{art_vb}">{art_inner}</svg>
</svg>"##
    )
}

#[allow(clippy::too_many_arguments)]
fn compose_sketch_layout(
    brand_hex: &str,
    tint_hex: &str,
    brand_header_svg: &str,
    lines: &[String],
    font_size: i32,
    line_height: i32,
    art_vb: &str,
    art_inner: &str,
) -> String {
    let title_block = render_title_elements(lines, 82, 248, line_height, font_size, "#1e293b");
    format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="{COVER_LOGICAL_WIDTH}" height="{COVER_LOGICAL_HEIGHT}" viewBox="0 0 {COVER_LOGICAL_WIDTH} {COVER_LOGICAL_HEIGHT}">
  <defs>
    <pattern id="sketchDots" width="28" height="28" patternUnits="userSpaceOnUse">
      <circle cx="3" cy="3" r="1.3" fill="#cbd5e1"/>
    </pattern>
  </defs>
  <rect width="1200" height="630" fill="#ffffff"/>
  <rect width="1200" height="630" fill="url(#sketchDots)"/>
  <rect x="34" y="34" width="1132" height="562" rx="14" fill="none" stroke="#94a3b8" stroke-width="1.5" stroke-dasharray="10 7"/>
  {brand_header_svg}
  {title_block}
  <path d="M 82 528 Q 250 518 420 530" fill="none" stroke="{brand_hex}" stroke-width="3" stroke-linecap="round"/>
  <text x="82" y="562" font-family="JetBrains Mono" font-size="15" fill="#64748b">FIG 01. ARCHITECTURE SKETCH</text>
  <rect x="742" y="92" width="382" height="446" rx="16" fill="{tint_hex}" fill-opacity="0.42" stroke="{brand_hex}" stroke-width="2.2" stroke-dasharray="8 5"/>
  <svg x="766" y="116" width="334" height="398" viewBox="{art_vb}">{art_inner}</svg>
</svg>"##
    )
}

#[allow(clippy::too_many_arguments)]
fn compose_blueprint_layout(
    brand_hex: &str,
    mid_hex: &str,
    brand_header_svg: &str,
    lines: &[String],
    font_size: i32,
    line_height: i32,
    art_vb: &str,
    art_inner: &str,
) -> String {
    let title_block = render_title_elements(lines, 78, 252, line_height, font_size, "#f1f5f9");
    format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="{COVER_LOGICAL_WIDTH}" height="{COVER_LOGICAL_HEIGHT}" viewBox="0 0 {COVER_LOGICAL_WIDTH} {COVER_LOGICAL_HEIGHT}">
  <defs>
    <pattern id="bpMinor" width="30" height="30" patternUnits="userSpaceOnUse">
      <path d="M 30 0 L 0 0 0 30" fill="none" stroke="{brand_hex}" stroke-opacity="0.20" stroke-width="1"/>
    </pattern>
    <pattern id="bpMajor" width="150" height="150" patternUnits="userSpaceOnUse">
      <rect width="150" height="150" fill="url(#bpMinor)"/>
      <path d="M 150 0 L 0 0 0 150" fill="none" stroke="{mid_hex}" stroke-opacity="0.32" stroke-width="1.5"/>
    </pattern>
  </defs>
  <rect width="1200" height="630" fill="#071326"/>
  <rect width="1200" height="630" fill="url(#bpMajor)"/>
  <rect x="28" y="28" width="1144" height="574" fill="none" stroke="{mid_hex}" stroke-opacity="0.55" stroke-width="1.5"/>
  {brand_header_svg}
  <line x1="78" y1="118" x2="684" y2="118" stroke="{brand_hex}" stroke-width="2"/>
  {title_block}
  <text x="78" y="562" font-family="JetBrains Mono" font-size="14" fill="#94a3b8">SCALE 2:1  |  VIEWPORT 2400x1260  |  VERIFIED PIPELINE</text>
  <rect x="740" y="84" width="390" height="462" fill="#0b1d38" fill-opacity="0.84" stroke="{mid_hex}" stroke-width="1.8"/>
  <svg x="766" y="110" width="338" height="410" viewBox="{art_vb}">{art_inner}</svg>
</svg>"##
    )
}

fn procedural_cover_artwork(
    style: CoverStyle,
    seed_text: &str,
    brand_hex: &str,
    mid_hex: &str,
    tint_hex: &str,
) -> SanitizedArtwork {
    let digest = Sha256::digest(seed_text.as_bytes());
    let b0 = i32::from(digest[0]);
    let b1 = i32::from(digest[1]);
    let shift_a = (b0 % 22) - 11;
    let shift_b = (b1 % 22) - 11;

    let inner_xml = match style {
        CoverStyle::Signature | CoverStyle::Blueprint => {
            // Dark grid waterfall & table architecture cover
            let y1 = 44 + shift_a.abs();
            let y2 = 160 + shift_b;
            let y3 = 278;
            format!(
                r##"<path d="M 18 {} L 58 {}" stroke="#bbb5ff" stroke-width="6" stroke-linecap="round"/>
<path d="M 218 {} C 248 {}, 122 {}, 152 {}" fill="none" stroke="#bbb5ff" stroke-width="6" stroke-linecap="round"/>
<path d="M 308 {} C 334 {}, 186 {}, 212 {}" fill="none" stroke="#bbb5ff" stroke-width="6" stroke-linecap="round"/>
<rect x="52" y="{}" width="166" height="84" rx="14" fill="#0d0a22"/>
<rect x="52" y="{y1}" width="166" height="84" rx="14" fill="{brand_hex}" stroke="#130f2e" stroke-width="3"/>
<rect x="70" y="{}" width="72" height="10" rx="5" fill="#fff8eb" fill-opacity="0.9"/>
<rect x="70" y="{}" width="118" height="8" rx="4" fill="#c4b5fd" fill-opacity="0.75"/>
<circle cx="212" cy="{}" r="16" fill="#130f2e"/>
<line x1="205" y1="{}" x2="219" y2="{}" stroke="#bbb5ff" stroke-width="3" stroke-linecap="round"/>
<rect x="136" y="{}" width="172" height="84" rx="14" fill="#0d0a22"/>
<rect x="136" y="{y2}" width="172" height="84" rx="14" fill="#bbb5ff" stroke="#130f2e" stroke-width="3"/>
<rect x="154" y="{}" width="84" height="10" rx="5" fill="#130f2e" fill-opacity="0.85"/>
<rect x="154" y="{}" width="124" height="8" rx="4" fill="#2e2566" fill-opacity="0.65"/>
<circle cx="302" cy="{}" r="16" fill="#130f2e"/>
<line x1="295" y1="{}" x2="309" y2="{}" stroke="#bbb5ff" stroke-width="3" stroke-linecap="round"/>
<rect x="184" y="{}" width="176" height="86" rx="14" fill="#0d0a22"/>
<rect x="184" y="{y3}" width="176" height="86" rx="14" fill="#fff8eb" stroke="#130f2e" stroke-width="3"/>
<rect x="204" y="{}" width="92" height="10" rx="5" fill="#130f2e"/>
<rect x="204" y="{}" width="128" height="8" rx="4" fill="#5646f5" fill-opacity="0.75"/>
<circle cx="348" cy="{}" r="24" fill="#6ee7b7" stroke="#130f2e" stroke-width="3.5"/>
<path d="M 338 {} L 345 {} L 359 {}" fill="none" stroke="#130f2e" stroke-width="4" stroke-linecap="round" stroke-linejoin="round"/>
<path d="M 336 52 L 340 64 L 352 68 L 340 72 L 336 84 L 332 72 L 320 68 L 332 64 Z" fill="#fff8eb"/>
<path d="M 74 316 L 77 324 L 85 327 L 77 330 L 74 338 L 71 330 L 63 327 L 71 324 Z" fill="#bbb5ff"/>"##,
                y1 + 42,
                y1 + 42,
                y1 + 42,
                y1 + 42,
                y2 + 42,
                y2 + 42,
                y2 + 42,
                y2 + 42,
                y3 + 42,
                y3 + 42,
                y1 + 7,
                y1 + 26,
                y1 + 46,
                y1 + 74,
                y1 + 74,
                y1 + 74,
                y2 + 7,
                y2 + 26,
                y2 + 46,
                y2 + 74,
                y2 + 74,
                y2 + 74,
                y3 + 7,
                y3 + 26,
                y3 + 46,
                y3 + 72,
                y3 + 72,
                y3 + 79,
                y3 + 64,
            )
        }
        CoverStyle::EditorialCollage | CoverStyle::SketchCover => {
            // Light developer-docs grid architecture cover
            let p1_y = 148 + shift_a;
            let p2_y = 216 + shift_b;
            format!(
                r##"<rect x="34" y="32" width="332" height="74" rx="14" fill="{brand_hex}"/>
<circle cx="64" cy="69" r="12" fill="#ffffff" fill-opacity="0.22"/>
<rect x="88" y="54" width="136" height="10" rx="5" fill="#ffffff"/>
<rect x="88" y="72" width="194" height="8" rx="4" fill="{tint_hex}" fill-opacity="0.85"/>
<path d="M 200 106 L 200 {p1_y}" stroke="{brand_hex}" stroke-width="3"/>
<rect x="44" y="{p1_y}" width="144" height="54" rx="12" fill="{tint_hex}" stroke="{brand_hex}" stroke-width="2"/>
<rect x="62" y="{}" width="84" height="8" rx="4" fill="{brand_hex}"/>
<rect x="62" y="{}" width="106" height="7" rx="3.5" fill="#64748b" fill-opacity="0.55"/>
<rect x="212" y="{p1_y}" width="144" height="54" rx="12" fill="{tint_hex}" stroke="{mid_hex}" stroke-width="2"/>
<rect x="230" y="{}" width="88" height="8" rx="4" fill="{brand_hex}"/>
<rect x="230" y="{}" width="102" height="7" rx="3.5" fill="#64748b" fill-opacity="0.55"/>
<rect x="44" y="{p2_y}" width="312" height="56" rx="12" fill="#f8fafc" stroke="#cbd5e1" stroke-width="2"/>
<circle cx="72" cy="{}" r="9" fill="{mid_hex}"/>
<rect x="94" y="{}" width="188" height="9" rx="4.5" fill="#1e293b"/>
<path d="M 200 {} L 200 302" stroke="{brand_hex}" stroke-width="3"/>
<rect x="44" y="302" width="312" height="68" rx="14" fill="#ecfdf5" stroke="#10b981" stroke-width="2.5"/>
<circle cx="80" cy="336" r="18" fill="#10b981"/>
<path d="M 72 336 L 78 342 L 89 330" fill="none" stroke="#ffffff" stroke-width="3.2" stroke-linecap="round" stroke-linejoin="round"/>
<rect x="112" y="322" width="142" height="10" rx="5" fill="#064e3b"/>
<rect x="112" y="340" width="204" height="8" rx="4" fill="#047857" fill-opacity="0.7"/>"##,
                p1_y + 18,
                p1_y + 33,
                p1_y + 18,
                p1_y + 33,
                p2_y + 28,
                p2_y + 23,
                p2_y + 56,
            )
        }
    };

    SanitizedArtwork {
        view_box: [0.0, 0.0, 400.0, 400.0],
        inner_xml: format!(r#"<g id="procGrad">{inner_xml}</g>"#),
    }
}

#[cfg(test)]
mod tests {
    use image::GenericImageView;

    use super::*;

    #[test]
    fn cover_renderer_sanitizes_untrusted_svg_and_escapes_special_title_chars() {
        let untrusted_art = r##"<svg viewBox="0 0 400 400"><script>alert(1)</script><image href="http://169.254.169.254/latest"/><circle cx="200" cy="200" r="120" fill="#4a3fd6"/></svg>"##;
        let out = render_cover_png_and_webp(&CoverSpec {
            style: CoverStyle::Signature,
            title: "R&D <API> \"v2\": /api/v1/enrich_company_profile_waterfall_endpoint".into(),
            brand_color: "#4a3fd6".into(),
            brand_name: "AcmeAPI".into(),
            artwork_svg: Some(untrusted_art.into()),
            logo: None,
        })
        .unwrap();
        assert_eq!((out.width, out.height), (2400, 1260));
        assert!(out.webp_bytes.len() > 2_000);
        assert!(out.png_bytes.len() > 2_000);
        assert!(!out.svg.contains("<script"));
        assert!(!out.svg.contains("169.254.169.254"));
        assert!(!out.svg.contains("width=\"3.5\" height=\"28\""), "hardcoded waveform bars must be removed");
    }

    #[test]
    fn all_four_cover_styles_render_2400x1260_png_and_webp_with_distinct_non_background_text_glyphs() {
        for style in CoverStyle::ALL {
            let with_text = render_cover_png_and_webp(&CoverSpec {
                style,
                title: "Contact Enrichment API: Fields, Hit Rates & Webhooks".into(),
                brand_color: "#4a3fd6".into(),
                brand_name: "AcmeAPI".into(),
                artwork_svg: None,
                logo: None,
            })
            .unwrap_or_else(|e| panic!("failed rendering {style}: {e}"));

            let without_text = render_cover_png_and_webp(&CoverSpec {
                style,
                title: String::new(),
                brand_color: "#4a3fd6".into(),
                brand_name: "AcmeAPI".into(),
                artwork_svg: None,
                logo: None,
            })
            .unwrap_or_else(|e| panic!("failed rendering blank-title {style}: {e}"));

            assert_eq!((with_text.width, with_text.height), (2400, 1260));

            let png_img =
                image::load_from_memory_with_format(&with_text.png_bytes, image::ImageFormat::Png)
                    .expect("valid PNG bytes");
            let webp_img = image::load_from_memory_with_format(
                &with_text.webp_bytes,
                image::ImageFormat::WebP,
            )
            .expect("valid WebP bytes");
            assert_eq!(png_img.dimensions(), (2400, 1260));
            assert_eq!(webp_img.dimensions(), (2400, 1260));

            let blank_png = image::load_from_memory_with_format(
                &without_text.png_bytes,
                image::ImageFormat::Png,
            )
            .expect("valid blank PNG");

            let mut changed_glyph_pixels = 0_usize;
            for y in (260..1040).step_by(2) {
                for x in (100..1450).step_by(2) {
                    if png_img.get_pixel(x, y) != blank_png.get_pixel(x, y) {
                        changed_glyph_pixels += 1;
                    }
                }
            }
            assert!(
                changed_glyph_pixels > 500,
                "expected bundled font title glyphs to produce >500 distinct pixels for {style}, got {changed_glyph_pixels}"
            );
        }
    }

    #[test]
    fn uploaded_svg_and_raster_logos_composite_into_header_with_contrast_backing_when_needed() {
        // 1. SVG logo with untrusted <script> is sanitized, embedded, and gets light backing pill on dark Signature cover
        let svg_logo = BrandLogoAsset {
            format: LogoFormat::Svg,
            bytes: br##"<svg viewBox="0 0 64 64"><script>alert(1)</script><circle id="brandMark" cx="32" cy="32" r="26" fill="#0f172a"/></svg>"##.to_vec(),
            has_wordmark: true,
            is_dark_variant: false,
        };
        let svg_out = render_cover_png_and_webp(&CoverSpec {
            style: CoverStyle::Signature,
            title: "Custom SVG Logo Cover".into(),
            brand_color: "#4a3fd6".into(),
            brand_name: "RichAPI".into(),
            artwork_svg: None,
            logo: Some(svg_logo),
        })
        .unwrap();
        assert_eq!((svg_out.width, svg_out.height), (2400, 1260));
        assert!(svg_out.svg.contains("brandMark"));
        assert!(!svg_out.svg.contains("<script"));
        assert!(svg_out.svg.contains("fill=\"#ffffff\" fill-opacity=\"0.95\""));

        // 2. Raster PNG logo composites onto 2400x1260 buffer inside the top-left header slot
        let mut logo_rgba = image::RgbaImage::new(64, 64);
        for px in logo_rgba.pixels_mut() {
            *px = image::Rgba([255, 80, 30, 255]);
        }
        let mut png_bytes = Vec::new();
        DynamicImage::ImageRgba8(logo_rgba)
            .write_to(&mut std::io::Cursor::new(&mut png_bytes), image::ImageFormat::Png)
            .unwrap();

        let without_logo = render_cover_png_and_webp(&CoverSpec {
            style: CoverStyle::EditorialCollage,
            title: "Raster Logo Cover".into(),
            brand_color: "#4a3fd6".into(),
            brand_name: "TexAu".into(),
            artwork_svg: None,
            logo: None,
        })
        .unwrap();
        let with_png_logo = render_cover_png_and_webp(&CoverSpec {
            style: CoverStyle::EditorialCollage,
            title: "Raster Logo Cover".into(),
            brand_color: "#4a3fd6".into(),
            brand_name: "TexAu".into(),
            artwork_svg: None,
            logo: Some(BrandLogoAsset {
                format: LogoFormat::Png,
                bytes: png_bytes,
                has_wordmark: false,
                is_dark_variant: false,
            }),
        })
        .unwrap();

        let img_a = image::load_from_memory(&without_logo.png_bytes).unwrap();
        let img_b = image::load_from_memory(&with_png_logo.png_bytes).unwrap();
        let mut header_diff = 0_usize;
        for y in 128..216 {
            for x in 152..240 {
                if img_a.get_pixel(x, y) != img_b.get_pixel(x, y) {
                    header_diff += 1;
                }
            }
        }
        assert!(header_diff > 1000, "expected raster logo pixels in header slot, got {header_diff}");
    }
}
