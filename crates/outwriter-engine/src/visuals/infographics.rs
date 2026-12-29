use serde::{Deserialize, Serialize};

use crate::EngineError;
use crate::visuals::design_system::BrandDesignTokens;
use crate::visuals::sanitize::{escape_xml_text, wrap_text_lines};
use crate::visuals::{RenderedVisual, render_svg_to_visual};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum InfographicKind {
    #[default]
    ComparisonBars,
    MetricTable,
    #[serde(alias = "flowchart", alias = "steps")]
    ProcessSteps,
    #[serde(alias = "pillars", alias = "hub")]
    ArchitectureHub,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct InfographicStep {
    #[serde(default)]
    pub title: String,
    #[serde(default, alias = "description", alias = "subtitle")]
    pub detail: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct InfographicMetric {
    pub label: String,
    pub value: f64,
    pub display_value: String,
    #[serde(default)]
    pub secondary_note: Option<String>,
    #[serde(default)]
    pub highlight: bool,
}

fn default_logical_width() -> u32 {
    800
}

fn default_logical_height() -> u32 {
    450
}

fn default_scale_2x() -> f32 {
    2.0
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct InfographicSpec {
    #[serde(default)]
    pub kind: InfographicKind,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub subtitle: Option<String>,
    #[serde(default)]
    pub brand_name: String,
    #[serde(default)]
    pub brand_color: String,
    #[serde(default)]
    pub unit_label: Option<String>,
    #[serde(default)]
    pub headers: Vec<String>,
    #[serde(default)]
    pub rows: Vec<Vec<String>>,
    #[serde(default)]
    pub metrics: Vec<InfographicMetric>,
    #[serde(default)]
    pub steps: Vec<InfographicStep>,
    #[serde(default)]
    pub dark_theme: Option<bool>,
    #[serde(default)]
    pub design_tokens: Option<BrandDesignTokens>,
    #[serde(default = "default_logical_width")]
    pub logical_width: u32,
    #[serde(default = "default_logical_height")]
    pub logical_height: u32,
    #[serde(default = "default_scale_2x")]
    pub scale: f32,
}

impl Default for InfographicSpec {
    fn default() -> Self {
        Self {
            kind: InfographicKind::ComparisonBars,
            title: String::new(),
            subtitle: None,
            brand_name: String::new(),
            brand_color: "#4a3fd6".to_string(),
            unit_label: None,
            headers: Vec::new(),
            rows: Vec::new(),
            metrics: Vec::new(),
            steps: Vec::new(),
            dark_theme: None,
            design_tokens: None,
            logical_width: 800,
            logical_height: 450,
            scale: 2.0,
        }
    }
}

impl InfographicSpec {
    pub fn comparison_bars(
        title: impl Into<String>,
        brand_name: impl Into<String>,
        brand_color: impl Into<String>,
        metrics: Vec<InfographicMetric>,
    ) -> Self {
        Self {
            kind: InfographicKind::ComparisonBars,
            title: title.into(),
            brand_name: brand_name.into(),
            brand_color: brand_color.into(),
            metrics,
            ..Self::default()
        }
    }

    pub fn metric_table(
        title: impl Into<String>,
        brand_name: impl Into<String>,
        brand_color: impl Into<String>,
        headers: Vec<String>,
        rows: Vec<Vec<String>>,
    ) -> Self {
        Self {
            kind: InfographicKind::MetricTable,
            title: title.into(),
            brand_name: brand_name.into(),
            brand_color: brand_color.into(),
            headers,
            rows,
            ..Self::default()
        }
    }
    pub fn process_steps(
        title: impl Into<String>,
        brand_name: impl Into<String>,
        brand_color: impl Into<String>,
        steps: Vec<InfographicStep>,
    ) -> Self {
        Self {
            kind: InfographicKind::ProcessSteps,
            title: title.into(),
            brand_name: brand_name.into(),
            brand_color: brand_color.into(),
            steps,
            ..Self::default()
        }
    }

    pub fn has_renderable_data(&self) -> bool {
        !self.metrics.is_empty() || !self.rows.is_empty() || !self.steps.is_empty()
    }
}

fn resolve_infographic_tokens(spec: &InfographicSpec) -> BrandDesignTokens {
    if let Some(ref tokens) = spec.design_tokens {
        return tokens.clone().sanitized(&spec.brand_color);
    }
    if spec.dark_theme.unwrap_or(false) {
        BrandDesignTokens::dark_for_brand(&spec.brand_color, None)
    } else {
        BrandDesignTokens::light_for_brand(&spec.brand_color)
    }
}

pub fn compose_infographic_svg(spec: &InfographicSpec) -> Result<String, EngineError> {
    let w = spec.logical_width.max(360);
    let h = spec.logical_height.max(240);
    let tokens = resolve_infographic_tokens(spec);
    let is_dark = tokens.is_dark();
    let brand_hex = tokens.primary_accent.clone();

    let title_line = wrap_text_lines(&spec.title, 58, 1)
        .into_iter()
        .next()
        .unwrap_or_default();
    let brand_badge = escape_xml_text(if spec.brand_name.trim().is_empty() {
        "Workflow"
    } else {
        spec.brand_name.trim()
    });

    let mut body = String::new();
    match spec.kind {
        InfographicKind::ComparisonBars => {
            compose_bars_body(spec, w, h, &brand_hex, is_dark, &mut body);
        }
        InfographicKind::MetricTable => {
            compose_table_body(spec, w, h, &brand_hex, is_dark, &mut body);
        }
        InfographicKind::ProcessSteps => {
            compose_process_steps_body(spec, w, h, &brand_hex, is_dark, &mut body);
        }
        InfographicKind::ArchitectureHub => {
            compose_architecture_hub_body(spec, w, h, &brand_hex, is_dark, &mut body);
        }
    }

    let sub_fill = &tokens.text_secondary;
    let subtitle_xml = if let Some(sub) = spec.subtitle.as_deref()
        && !sub.trim().is_empty()
    {
        let clean = wrap_text_lines(sub, 98, 1).into_iter().next().unwrap_or_default();
        format!(
            r##"<text x="44" y="86" font-family="Inter" font-size="13.5" fill="{sub_fill}">{}</text>"##,
            escape_xml_text(&clean)
        )
    } else {
        String::new()
    };

    let badge_x = w.saturating_sub(176);
    if is_dark {
        let canvas_bg = &tokens.canvas_bg;
        let surface_bg = &tokens.surface_bg;
        let grid_color = &tokens.grid_color;
        let border_color = &tokens.border_color;
        let verified_hex = &tokens.verified_accent;
        let text_primary = &tokens.text_primary;
        Ok(format!(
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="{w}" height="{h}" viewBox="0 0 {w} {h}">
  <defs>
    <pattern id="infoGrid" width="28" height="28" patternUnits="userSpaceOnUse">
      <path d="M 28 0 L 0 0 0 28" fill="none" stroke="{grid_color}" stroke-opacity="0.14" stroke-width="1"/>
    </pattern>
  </defs>
  <rect width="{w}" height="{h}" rx="20" fill="{canvas_bg}"/>
  <rect width="{w}" height="{h}" rx="20" fill="url(#infoGrid)"/>
  <rect x="12" y="12" width="{}" height="{}" rx="16" fill="{surface_bg}" fill-opacity="0.72" stroke="{border_color}" stroke-opacity="0.28" stroke-width="1.5"/>
  <rect x="44" y="34" width="6" height="28" rx="3" fill="{verified_hex}"/>
  <text x="60" y="56" font-family="Plus Jakarta Sans" font-weight="700" font-size="21" fill="{text_primary}">{}</text>
  <rect x="{badge_x}" y="33" width="132" height="30" rx="15" fill="{brand_hex}" fill-opacity="0.35" stroke="{border_color}" stroke-opacity="0.5" stroke-width="1"/>
  <text x="{}" y="53" font-family="JetBrains Mono" font-size="13" fill="{text_primary}">{brand_badge}</text>
  {subtitle_xml}
  {body}
</svg>"##,
            w - 24,
            h - 24,
            escape_xml_text(&title_line),
            badge_x + 22,
        ))
    } else {
        let canvas_bg = &tokens.canvas_bg;
        let surface_bg = &tokens.surface_bg;
        let dot_color = &tokens.grid_color;
        let text_primary = &tokens.text_primary;
        Ok(format!(
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="{w}" height="{h}" viewBox="0 0 {w} {h}">
  <defs>
    <pattern id="infoDots" width="24" height="24" patternUnits="userSpaceOnUse">
      <circle cx="2" cy="2" r="1" fill="{dot_color}" fill-opacity="0.55"/>
    </pattern>
  </defs>
  <rect width="{w}" height="{h}" rx="20" fill="{canvas_bg}"/>
  <rect width="{w}" height="{h}" rx="20" fill="url(#infoDots)"/>
  <rect x="12" y="12" width="{}" height="{}" rx="16" fill="{surface_bg}" stroke="#e2e8f0" stroke-width="1.5"/>
  <rect x="44" y="34" width="6" height="28" rx="3" fill="{brand_hex}"/>
  <text x="60" y="56" font-family="Plus Jakarta Sans" font-weight="700" font-size="21" fill="{text_primary}">{}</text>
  <rect x="{badge_x}" y="33" width="132" height="30" rx="15" fill="{brand_hex}" fill-opacity="0.12"/>
  <text x="{}" y="53" font-family="JetBrains Mono" font-size="13" fill="{brand_hex}">{brand_badge}</text>
  {subtitle_xml}
  {body}
</svg>"##,
            w - 24,
            h - 24,
            escape_xml_text(&title_line),
            badge_x + 18,
        ))
    }
}

fn compose_bars_body(
    spec: &InfographicSpec,
    w: u32,
    h: u32,
    brand_hex: &str,
    is_dark: bool,
    out: &mut String,
) {
    let items: Vec<&InfographicMetric> = spec.metrics.iter().take(7).collect();
    if items.is_empty() {
        return;
    }

    let max_val = items
        .iter()
        .map(|m| if m.value.is_finite() { m.value } else { 0.0 })
        .fold(0.0_f64, f64::max)
        .max(1.0);

    let has_notes = items
        .iter()
        .any(|m| m.secondary_note.as_deref().is_some_and(|s| !s.trim().is_empty()));
    let top_y = 108_i32;
    let bottom_pad = if has_notes { 32 } else { 22 };
    let avail_h = (h as i32 - top_y - bottom_pad).max(120);
    let slot_h = (avail_h / items.len() as i32).clamp(38, 78);
    let bar_h = if slot_h <= 52 { 23_i32 } else { 28_i32 };
    let label_dy = if bar_h <= 23 { 17_i32 } else { 21_i32 };
    let val_dy = if bar_h <= 23 { 16_i32 } else { 19_i32 };
    let note_dy = bar_h + 13;
    let bar_x = 240_i32;
    let max_bar_w = (w as i32 - bar_x - 156).max(120) as f64;
    let track_bg = if is_dark { "#272059" } else { "#f1f5f9" };

    for (idx, metric) in items.iter().enumerate() {
        let row_y = top_y + (idx as i32 * slot_h);
        let label = wrap_text_lines(&metric.label, 24, 1)
            .into_iter()
            .next()
            .unwrap_or_default();
        let ratio = (metric.value.max(0.0) / max_val).clamp(0.04, 1.0);
        let bar_w = (max_bar_w * ratio).round() as i32;
        let fill = if metric.highlight {
            if is_dark { "#6ee7b7" } else { brand_hex }
        } else if is_dark {
            "#bbb5ff"
        } else {
            "#94a3b8"
        };
        let label_color = if is_dark {
            if metric.highlight { "#fff8eb" } else { "#c4b5fd" }
        } else if metric.highlight {
            "#0f172a"
        } else {
            "#475569"
        };
        let val_color = if is_dark { "#fff8eb" } else { "#0f172a" };
        let note_color = if is_dark { "#a5b4fc" } else { "#64748b" };

        out.push_str(&format!(
            r#"<text x="44" y="{}" font-family="Inter" font-size="14.5" fill="{label_color}">{}</text>"#,
            row_y + label_dy,
            escape_xml_text(&label),
        ));
        out.push_str(&format!(
            r##"<rect x="{bar_x}" y="{row_y}" width="{}" height="{bar_h}" rx="7" fill="{track_bg}"/>"##,
            max_bar_w.round() as i32
        ));
        out.push_str(&format!(
            r#"<rect x="{bar_x}" y="{row_y}" width="{bar_w}" height="{bar_h}" rx="7" fill="{fill}"/>"#,
        ));

        let val_x = bar_x + bar_w + 12;
        out.push_str(&format!(
            r##"<text x="{val_x}" y="{}" font-family="JetBrains Mono" font-size="13.5" fill="{val_color}">{}</text>"##,
            row_y + val_dy,
            escape_xml_text(&metric.display_value),
        ));

        if let Some(note) = metric.secondary_note.as_deref()
            && !note.trim().is_empty()
        {
            out.push_str(&format!(
                r##"<text x="{bar_x}" y="{}" font-family="JetBrains Mono" font-size="10.5" fill="{note_color}">{}</text>"##,
                row_y + note_dy,
                escape_xml_text(note),
            ));
        }
    }
}

fn compose_table_body(
    spec: &InfographicSpec,
    w: u32,
    h: u32,
    brand_hex: &str,
    is_dark: bool,
    out: &mut String,
) {
    let col_count = spec
        .headers
        .len()
        .max(spec.rows.iter().map(Vec::len).max().unwrap_or(0))
        .max(1);
    let table_x = 44_i32;
    let table_w = (w as i32 - 88).max(260);
    let col_w = table_w / col_count as i32;
    let header_y = 108_i32;
    let header_h = 42_i32;

    out.push_str(&format!(
        r#"<rect x="{table_x}" y="{header_y}" width="{table_w}" height="{header_h}" rx="10" fill="{brand_hex}"/>"#
    ));

    let max_cell_chars = (((col_w - 20) / 7).max(10)) as usize;
    for (col_idx, hdr) in spec.headers.iter().take(col_count).enumerate() {
        let cell_x = table_x + (col_idx as i32 * col_w) + 16;
        let label = wrap_text_lines(hdr, max_cell_chars, 1)
            .into_iter()
            .next()
            .unwrap_or_default();
        out.push_str(&format!(
            r##"<text x="{cell_x}" y="{}" font-family="Plus Jakarta Sans" font-weight="700" font-size="13.5" fill="#ffffff">{}</text>"##,
            header_y + 26,
            escape_xml_text(&label),
        ));
    }

    let max_rows = ((h as i32 - (header_y + header_h + 36)).max(44) / 46).max(1) as usize;
    for (row_idx, row) in spec.rows.iter().take(max_rows).enumerate() {
        let ry = header_y + header_h + 8 + (row_idx as i32 * 46);
        let row_bg = if is_dark {
            if row_idx % 2 == 0 { "#251e54" } else { "#1f1947" }
        } else if row_idx % 2 == 0 {
            "#f8fafc"
        } else {
            "#f1f5f9"
        };
        let cell_fill = if is_dark { "#fff8eb" } else { "#1e293b" };
        out.push_str(&format!(
            r#"<rect x="{table_x}" y="{ry}" width="{table_w}" height="40" rx="8" fill="{row_bg}"/>"#
        ));

        for (col_idx, cell) in row.iter().take(col_count).enumerate() {
            let cell_x = table_x + (col_idx as i32 * col_w) + 16;
            let text = wrap_text_lines(cell, max_cell_chars, 1)
                .into_iter()
                .next()
                .unwrap_or_default();
            let font = if col_idx == 0 {
                "JetBrains Mono"
            } else {
                "Inter"
            };
            out.push_str(&format!(
                r##"<text x="{cell_x}" y="{}" font-family="{font}" font-size="13.5" fill="{cell_fill}">{}</text>"##,
                ry + 25,
                escape_xml_text(&text),
            ));
        }
    }
}

fn compose_process_steps_body(
    spec: &InfographicSpec,
    w: u32,
    h: u32,
    brand_hex: &str,
    is_dark: bool,
    out: &mut String,
) {
    let items: Vec<&InfographicStep> = spec.steps.iter().take(4).collect();
    if items.is_empty() {
        return;
    }
    let count = items.len() as i32;
    let pad_x = 40_i32;
    let gap = 22_i32;
    let total_avail = (w as i32 - pad_x * 2 - gap * (count - 1)).max(200);
    let card_w = total_avail / count;
    let card_y = 122_i32;
    let card_h = (h as i32 - card_y - 36).clamp(180, 290);

    let card_bg = if is_dark { "#241d53" } else { "#f3f4ff" };
    let card_stroke = if is_dark { "#bbb5ff" } else { "#c7d2fe" };
    let title_fill = if is_dark { "#fff8eb" } else { "#0f172a" };
    let detail_fill = if is_dark { "#c4b5fd" } else { "#475569" };
    let arrow_stroke = if is_dark { "#6ee7b7" } else { brand_hex };

    let title_chars = (((card_w - 28) / 8).max(14)) as usize;
    let detail_chars = (((card_w - 28) * 10 / 62).max(18)) as usize;

    for (idx, step) in items.iter().enumerate() {
        let cx = pad_x + idx as i32 * (card_w + gap);
        let center_x = cx + card_w / 2;
        let is_last = idx + 1 == items.len();
        let badge_fill = if is_dark && is_last {
            "#6ee7b7"
        } else {
            brand_hex
        };
        let badge_text_fill = if is_dark && is_last {
            "#151133"
        } else {
            "#ffffff"
        };

        out.push_str(&format!(
            r#"<rect x="{cx}" y="{card_y}" width="{card_w}" height="{card_h}" rx="16" fill="{card_bg}" stroke="{card_stroke}" stroke-opacity="0.55" stroke-width="1.5"/>"#
        ));
        out.push_str(&format!(
            r#"<circle cx="{center_x}" cy="{}" r="22" fill="{badge_fill}"/>"#,
            card_y + 38
        ));
        out.push_str(&format!(
            r#"<text x="{}" y="{}" font-family="Plus Jakarta Sans" font-weight="700" font-size="17" fill="{badge_text_fill}">{}</text>"#,
            center_x - 5,
            card_y + 44,
            idx + 1
        ));

        let trimmed_title = step.title.trim();
        let num_prefix = format!("{}. ", idx + 1);
        let clean_title = trimmed_title
            .strip_prefix(&num_prefix)
            .unwrap_or(trimmed_title);

        let t_lines = wrap_text_lines(clean_title, title_chars, 3);
        for (li, line) in t_lines.iter().enumerate() {
            out.push_str(&format!(
                r#"<text x="{}" y="{}" font-family="Plus Jakarta Sans" font-weight="700" font-size="15" fill="{title_fill}">{}</text>"#,
                cx + 16,
                card_y + 92 + (li as i32 * 20),
                escape_xml_text(line)
            ));
        }

        let d_start_y = card_y + 92 + (t_lines.len() as i32 * 20) + 12;
        let d_lines = wrap_text_lines(&step.detail, detail_chars, 6);
        for (li, line) in d_lines.iter().enumerate() {
            out.push_str(&format!(
                r#"<text x="{}" y="{}" font-family="Inter" font-size="12.5" fill="{detail_fill}">{}</text>"#,
                cx + 16,
                d_start_y + (li as i32 * 17),
                escape_xml_text(line)
            ));
        }

        if !is_last {
            let ax1 = cx + card_w + 3;
            let ax2 = cx + card_w + gap - 3;
            let ay = card_y + card_h / 2;
            out.push_str(&format!(
                r#"<line x1="{ax1}" y1="{ay}" x2="{ax2}" y2="{ay}" stroke="{arrow_stroke}" stroke-width="2.5" stroke-linecap="round"/>"#
            ));
            out.push_str(&format!(
                r#"<path d="M {} {} L {ax2} {ay} L {} {}" fill="none" stroke="{arrow_stroke}" stroke-width="2.5" stroke-linecap="round" stroke-linejoin="round"/>"#,
                ax2 - 6,
                ay - 6,
                ax2 - 6,
                ay + 6
            ));
        }
    }
}

fn compose_architecture_hub_body(
    spec: &InfographicSpec,
    w: u32,
    h: u32,
    brand_hex: &str,
    is_dark: bool,
    out: &mut String,
) {
    let items: Vec<&InfographicStep> = spec.steps.iter().take(4).collect();
    if items.is_empty() {
        return;
    }
    let center_x = w as i32 / 2;
    let center_y = (h as i32 + 88) / 2;
    let card_w = 248_i32;
    let card_h = 112_i32;

    let corners = [
        (44_i32, 118_i32),
        (w as i32 - 44 - card_w, 118_i32),
        (44_i32, h as i32 - 36 - card_h),
        (w as i32 - 44 - card_w, h as i32 - 36 - card_h),
    ];

    let card_bg = if is_dark { "#241d53" } else { "#f5f6ff" };
    let card_stroke = if is_dark { "#bbb5ff" } else { "#c7d2fe" };
    let title_fill = if is_dark { "#fff8eb" } else { "#0f172a" };
    let detail_fill = if is_dark { "#c4b5fd" } else { "#475569" };
    let wire_stroke = if is_dark { "#bbb5ff" } else { brand_hex };

    for (idx, step) in items.iter().enumerate() {
        let (cx, cy) = corners[idx];
        let anchor_x = if idx % 2 == 0 { cx + card_w } else { cx };
        let anchor_y = cy + card_h / 2;
        let mid_x = (anchor_x + center_x) / 2;

        out.push_str(&format!(
            r#"<path d="M {anchor_x} {anchor_y} C {mid_x} {anchor_y}, {mid_x} {center_y}, {center_x} {center_y}" fill="none" stroke="{wire_stroke}" stroke-opacity="0.7" stroke-width="2.5"/>"#
        ));
        out.push_str(&format!(
            r#"<rect x="{cx}" y="{cy}" width="{card_w}" height="{card_h}" rx="14" fill="{card_bg}" stroke="{card_stroke}" stroke-opacity="0.6" stroke-width="1.5"/>"#
        ));

        let t_line = wrap_text_lines(&step.title, 26, 1)
            .into_iter()
            .next()
            .unwrap_or_default();
        out.push_str(&format!(
            r#"<text x="{}" y="{}" font-family="Plus Jakarta Sans" font-weight="700" font-size="15" fill="{title_fill}">{}</text>"#,
            cx + 16,
            cy + 32,
            escape_xml_text(&t_line)
        ));

        let d_lines = wrap_text_lines(&step.detail, 32, 3);
        for (li, line) in d_lines.iter().enumerate() {
            out.push_str(&format!(
                r#"<text x="{}" y="{}" font-family="Inter" font-size="12.5" fill="{detail_fill}">{}</text>"#,
                cx + 16,
                cy + 56 + (li as i32 * 17),
                escape_xml_text(line)
            ));
        }
    }

    let hub_label = wrap_text_lines(
        if spec.brand_name.trim().is_empty() {
            "Core"
        } else {
            spec.brand_name.trim()
        },
        12,
        1,
    )
    .into_iter()
    .next()
    .unwrap_or_default();
    let hub_ring = if is_dark { "#6ee7b7" } else { "#c7d2fe" };
    out.push_str(&format!(
        r#"<circle cx="{center_x}" cy="{center_y}" r="62" fill="{brand_hex}" stroke="{hub_ring}" stroke-width="4"/>"#
    ));
    out.push_str(&format!(
        r##"<text x="{center_x}" y="{}" text-anchor="middle" font-family="Plus Jakarta Sans" font-weight="700" font-size="17" fill="#ffffff">{}</text>"##,
        center_y + 6,
        escape_xml_text(&hub_label)
    ));
}

pub fn render_infographic(spec: &InfographicSpec) -> Result<RenderedVisual, EngineError> {
    let svg = compose_infographic_svg(spec)?;
    let scale = if spec.scale.is_finite() && spec.scale > 0.0 {
        spec.scale
    } else {
        2.0
    };
    render_svg_to_visual(&svg, scale)
}

#[cfg(test)]
mod tests {
    use image::GenericImageView;

    use super::*;

    #[test]
    fn render_infographic_produces_2x_comparison_bars_and_metric_tables_in_png_and_webp() {
        let bar_spec = InfographicSpec::comparison_bars(
            "Verified Work Email Hit Rate (%) — B2B Sample <n=1,000>",
            "AcmeAPI",
            "#4a3fd6",
            vec![
                InfographicMetric {
                    label: "AcmeAPI Waterfall".into(),
                    value: 91.4,
                    display_value: "91.4%".into(),
                    secondary_note: Some("p95 < 420ms".into()),
                    highlight: true,
                },
                InfographicMetric {
                    label: "Single-Vendor A".into(),
                    value: 68.0,
                    display_value: "68.0%".into(),
                    secondary_note: Some("p95 890ms".into()),
                    highlight: false,
                },
                InfographicMetric {
                    label: "Single-Vendor B".into(),
                    value: 54.5,
                    display_value: "54.5%".into(),
                    secondary_note: None,
                    highlight: false,
                },
            ],
        );

        let bar_out = render_infographic(&bar_spec).unwrap();
        assert_eq!((bar_out.width, bar_out.height), (1600, 900));
        assert!(bar_out.png_bytes.len() > 2_000);
        assert!(bar_out.webp_bytes.len() > 2_000);
        let decoded_webp =
            image::load_from_memory_with_format(&bar_out.webp_bytes, image::ImageFormat::WebP)
                .unwrap();
        assert_eq!(decoded_webp.dimensions(), (1600, 900));

        let table_spec = InfographicSpec::metric_table(
            "Enrichment Endpoint Comparison & Credit Cost",
            "AcmeAPI",
            "#4a3fd6",
            vec![
                "Endpoint".into(),
                "Credits / Call".into(),
                "Median Latency".into(),
                "Webhook Async".into(),
            ],
            vec![
                vec![
                    "/v1/company/enrich".into(),
                    "1 credit".into(),
                    "185ms".into(),
                    "Yes".into(),
                ],
                vec![
                    "/v1/person/waterfall".into(),
                    "2 credits".into(),
                    "410ms".into(),
                    "Yes & Signed".into(),
                ],
            ],
        );

        let table_out = render_infographic(&table_spec).unwrap();
        assert_eq!((table_out.width, table_out.height), (1600, 900));
        let decoded_png =
            image::load_from_memory_with_format(&table_out.png_bytes, image::ImageFormat::Png)
                .unwrap();
        assert_eq!(decoded_png.dimensions(), (1600, 900));
    }

    #[test]
    fn render_infographic_produces_2x_process_steps_and_architecture_hub_in_dark_and_light_schemas()
    {
        let northstar_steps = InfographicSpec {
            kind: InfographicKind::ProcessSteps,
            title: "Northstar 4-Stage Waterfall Enrichment Table Execution".into(),
            subtitle: Some("Sequential BYOK provider cascade with zero credit waste".into()),
            brand_name: "Northstar".into(),
            brand_color: "#5646f5".into(),
            dark_theme: Some(true),
            design_tokens: Some(BrandDesignTokens::dark_for_brand("#5646f5", Some("#151133"))),
            metrics: Vec::new(),
            headers: Vec::new(),
            rows: Vec::new(),
            steps: vec![
                InfographicStep {
                    title: "Ingest ICP Accounts".into(),
                    detail: "Import CSV, webhook payload, or CRM list into typed columns.".into(),
                },
                InfographicStep {
                    title: "Gate Run Conditions".into(),
                    detail: "Skip rows missing domain or below ICP fit score threshold.".into(),
                },
                InfographicStep {
                    title: "Cascade Providers".into(),
                    detail: "Query Provider 1 -> Provider 2 until verified work email hits.".into(),
                },
                InfographicStep {
                    title: "Verify & Sync CRM".into(),
                    detail: "Run SMTP catch-all check and push clean payload to HubSpot.".into(),
                },
            ],
            unit_label: None,
            logical_width: 800,
            logical_height: 450,
            scale: 2.0,
        };
        let northstar_svg = compose_infographic_svg(&northstar_steps).unwrap();
        assert!(northstar_svg.contains("#151133"));
        assert!(northstar_svg.contains("#6ee7b7"));
        let northstar_out = render_infographic(&northstar_steps).unwrap();
        assert_eq!((northstar_out.width, northstar_out.height), (1600, 900));
        assert!(northstar_out.webp_bytes.len() > 2_000);

        let acmeapi_hub = InfographicSpec {
            kind: InfographicKind::ArchitectureHub,
            title: "AcmeAPI Unified REST & MCP Enrichment Architecture".into(),
            subtitle: Some("Single Bearer key across 65+ GTM intelligence endpoints".into()),
            brand_name: "AcmeAPI".into(),
            brand_color: "#4a3fd6".into(),
            dark_theme: Some(false),
            design_tokens: Some(BrandDesignTokens::light_for_brand("#4a3fd6")),
            metrics: Vec::new(),
            headers: Vec::new(),
            rows: Vec::new(),
            steps: vec![
                InfographicStep {
                    title: "People & Work Emails".into(),
                    detail: "40+ waterfall providers with 404 zero-credit release.".into(),
                },
                InfographicStep {
                    title: "Ad Library Intelligence".into(),
                    detail: "Meta, Google, and LinkedIn active ad creative payloads.".into(),
                },
                InfographicStep {
                    title: "Company & Tech Stack".into(),
                    detail: "Firmographics, funding rounds, and live DNS/tech signals.".into(),
                },
                InfographicStep {
                    title: "MCP Agent Server".into(),
                    detail: "Native tool definitions for Claude, Cursor, and GTM agents.".into(),
                },
            ],
            unit_label: None,
            logical_width: 800,
            logical_height: 450,
            scale: 2.0,
        };
        let acmeapi_svg = compose_infographic_svg(&acmeapi_hub).unwrap();
        assert!(acmeapi_svg.contains("#f8f9fe"));
        let acmeapi_out = render_infographic(&acmeapi_hub).unwrap();
        assert_eq!((acmeapi_out.width, acmeapi_out.height), (1600, 900));
        assert!(acmeapi_out.webp_bytes.len() > 2_000);
    }
}
