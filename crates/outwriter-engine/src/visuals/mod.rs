pub mod covers;
pub mod design_system;
pub mod infographics;
pub mod sanitize;

use std::io::Cursor;
use std::sync::{Arc, OnceLock};

use image::{DynamicImage, ImageFormat, RgbaImage};
use resvg::{tiny_skia, usvg};
use serde::{Deserialize, Serialize};

use crate::EngineError;

pub use covers::{
    CoverSpec, CoverStyle, compose_cover_svg, compose_cover_svg_with_tokens,
    render_cover_png_and_webp, render_cover_png_and_webp_with_tokens,
};
pub use design_system::{
    BrandDesignTokens, DesignSystemSyncResult, ExtractedWebDesignSignals,
    build_tokens_from_signals, crawl_website_design_signals, extract_signals_from_html_and_css,
    generate_design_md_and_tokens, parse_tokens_from_design_md, render_deterministic_design_md,
    sync_product_design_md,
};
pub use infographics::{
    InfographicKind, InfographicMetric, InfographicSpec, InfographicStep, compose_infographic_svg,
    render_infographic,
};
pub use sanitize::{
    SanitizedArtwork, escape_xml_attr, escape_xml_text, normalize_hex_color, sanitize_artwork_svg,
    wrap_text_lines,
};

const FONT_PLUS_JAKARTA_SANS_BOLD: &[u8] =
    include_bytes!("../../assets/fonts/PlusJakartaSans-Bold.ttf");
const FONT_INTER_REGULAR: &[u8] = include_bytes!("../../assets/fonts/Inter-Regular.ttf");
const FONT_JETBRAINS_MONO_REGULAR: &[u8] =
    include_bytes!("../../assets/fonts/JetBrainsMono-Regular.ttf");

static BUNDLED_FONTDB: OnceLock<Arc<usvg::fontdb::Database>> = OnceLock::new();

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RenderedVisual {
    pub width: u32,
    pub height: u32,
    pub svg: String,
    pub png_bytes: Vec<u8>,
    pub webp_bytes: Vec<u8>,
}

/// Loads ONLY bundled SIL Open Font License TTF bytes into `usvg::fontdb::Database`.
/// System fonts are intentionally never loaded so macOS and Windows produce identical glyphs.
pub fn bundled_fontdb() -> Arc<usvg::fontdb::Database> {
    BUNDLED_FONTDB
        .get_or_init(|| {
            let mut db = usvg::fontdb::Database::new();
            db.load_font_data(FONT_PLUS_JAKARTA_SANS_BOLD.to_vec());
            db.load_font_data(FONT_INTER_REGULAR.to_vec());
            db.load_font_data(FONT_JETBRAINS_MONO_REGULAR.to_vec());
            db.set_sans_serif_family("Inter");
            db.set_serif_family("Inter");
            db.set_monospace_family("JetBrains Mono");
            db.set_cursive_family("Inter");
            db.set_fantasy_family("Plus Jakarta Sans");
            Arc::new(db)
        })
        .clone()
}

pub fn render_svg_to_visual(svg: &str, scale: f32) -> Result<RenderedVisual, EngineError> {
    if !scale.is_finite() || scale <= 0.0 || scale > 8.0 {
        return Err(EngineError::Validation(format!(
            "invalid SVG raster scale: {scale}"
        )));
    }

    let opts = usvg::Options {
        fontdb: bundled_fontdb(),
        ..usvg::Options::default()
    };

    let tree = usvg::Tree::from_str(svg, &opts)
        .map_err(|e| EngineError::Validation(format!("failed to parse SVG into usvg tree: {e}")))?;

    let width = ((tree.size().width() * scale).round() as u32).max(1);
    let height = ((tree.size().height() * scale).round() as u32).max(1);

    let mut pixmap = tiny_skia::Pixmap::new(width, height).ok_or_else(|| {
        EngineError::Validation(format!(
            "failed to allocate {width}x{height} raster pixmap"
        ))
    })?;

    resvg::render(
        &tree,
        tiny_skia::Transform::from_scale(scale, scale),
        &mut pixmap.as_mut(),
    );

    let mut straight_rgba = Vec::with_capacity((width as usize) * (height as usize) * 4);
    for px in pixmap.pixels() {
        let c = px.demultiply();
        straight_rgba.extend_from_slice(&[c.red(), c.green(), c.blue(), c.alpha()]);
    }

    let rgba_img = RgbaImage::from_raw(width, height, straight_rgba).ok_or_else(|| {
        EngineError::Validation("failed to construct RGBA image buffer".to_string())
    })?;
    let dyn_img = DynamicImage::ImageRgba8(rgba_img);
    encode_dynamic_image(dyn_img, svg.to_string())
}

pub(crate) fn decode_and_transcode_visual(raw_bytes: &[u8]) -> Result<RenderedVisual, EngineError> {
    let dyn_img = image::load_from_memory(raw_bytes).map_err(|e| {
        EngineError::External(format!("failed to decode external image payload: {e}"))
    })?;
    encode_dynamic_image(dyn_img, String::new())
}

fn encode_dynamic_image(
    dyn_img: DynamicImage,
    svg: String,
) -> Result<RenderedVisual, EngineError> {
    let width = dyn_img.width();
    let height = dyn_img.height();

    let mut png_bytes = Vec::new();
    dyn_img
        .write_to(&mut Cursor::new(&mut png_bytes), ImageFormat::Png)
        .map_err(|e| EngineError::Validation(format!("PNG encode error: {e}")))?;

    let mut webp_bytes = Vec::new();
    dyn_img
        .write_to(&mut Cursor::new(&mut webp_bytes), ImageFormat::WebP)
        .map_err(|e| EngineError::Validation(format!("WebP encode error: {e}")))?;

    Ok(RenderedVisual {
        width,
        height,
        svg,
        png_bytes,
        webp_bytes,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bundled_fontdb_loads_only_embedded_ofl_fonts_with_at_least_three_faces() {
        let db = bundled_fontdb();
        let face_count = db.faces().count();
        assert!(
            face_count >= 3,
            "expected at least 3 bundled font faces, got {face_count}"
        );

        let families: Vec<String> = db
            .faces()
            .flat_map(|face| face.families.iter().map(|(name, _)| name.clone()))
            .collect();
        assert!(
            families.iter().any(|f| f.contains("Plus Jakarta Sans")),
            "missing Plus Jakarta Sans in {families:?}"
        );
        assert!(
            families.iter().any(|f| f == "Inter"),
            "missing Inter in {families:?}"
        );
        assert!(
            families.iter().any(|f| f.contains("JetBrains Mono")),
            "missing JetBrains Mono in {families:?}"
        );
    }
}
