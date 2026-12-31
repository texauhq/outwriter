use std::collections::BTreeSet;

use roxmltree::{Document, Node};

use crate::EngineError;

const XLINK_NS: &str = "http://www.w3.org/1999/xlink";

#[derive(Debug, Clone, PartialEq)]
pub struct SanitizedArtwork {
    pub view_box: [f32; 4],
    pub inner_xml: String,
}

fn is_valid_xml_char(ch: char) -> bool {
    matches!(
        ch,
        '\u{0009}'
            | '\u{000A}'
            | '\u{000D}'
            | '\u{0020}'..='\u{D7FF}'
            | '\u{E000}'..='\u{FFFD}'
            | '\u{10000}'..='\u{10FFFF}'
    )
}

pub fn escape_xml_text(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars().filter(|c| is_valid_xml_char(*c)) {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            other => out.push(other),
        }
    }
    out
}

pub fn escape_xml_attr(input: &str) -> String {
    escape_xml_text(input)
}

pub fn normalize_hex_color(color: &str, fallback: &str) -> String {
    if let Some(rgb) = parse_hex_rgb(color) {
        format!("#{:02x}{:02x}{:02x}", rgb.0, rgb.1, rgb.2)
    } else if let Some(rgb) = parse_hex_rgb(fallback) {
        format!("#{:02x}{:02x}{:02x}", rgb.0, rgb.1, rgb.2)
    } else {
        "#4a3fd6".to_string()
    }
}

pub(crate) fn parse_hex_rgb(color: &str) -> Option<(u8, u8, u8)> {
    let hex = color.trim().strip_prefix('#')?;
    match hex.len() {
        3 => {
            if !hex.chars().all(|c| c.is_ascii_hexdigit()) {
                return None;
            }
            let r = u8::from_str_radix(&hex[0..1], 16).ok()? * 17;
            let g = u8::from_str_radix(&hex[1..2], 16).ok()? * 17;
            let b = u8::from_str_radix(&hex[2..3], 16).ok()? * 17;
            Some((r, g, b))
        }
        6 => {
            if !hex.chars().all(|c| c.is_ascii_hexdigit()) {
                return None;
            }
            let r = u8::from_str_radix(&hex[0..2], 16).ok()?;
            let g = u8::from_str_radix(&hex[2..4], 16).ok()?;
            let b = u8::from_str_radix(&hex[4..6], 16).ok()?;
            Some((r, g, b))
        }
        _ => None,
    }
}

pub fn wrap_text_lines(text: &str, max_chars_per_line: usize, max_lines: usize) -> Vec<String> {
    let limit = max_chars_per_line.max(4);
    let line_cap = max_lines.max(1);

    let normalized: String = text
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    if normalized.is_empty() {
        return Vec::new();
    }

    let mut chunks = Vec::new();
    for word in normalized.split(' ') {
        split_oversized_token(word, limit, &mut chunks);
    }

    let mut lines: Vec<String> = Vec::new();
    for chunk in chunks {
        let chunk_len = chunk.chars().count();
        if let Some(last) = lines.last_mut() {
            let last_len = last.chars().count();
            if last_len + 1 + chunk_len <= limit {
                last.push(' ');
                last.push_str(&chunk);
                continue;
            }
        }
        lines.push(chunk);
    }

    if lines.len() > line_cap {
        lines.truncate(line_cap);
        if let Some(last) = lines.last_mut() {
            let chars: Vec<char> = last.chars().collect();
            let keep = chars.len().min(limit.saturating_sub(3));
            let mut truncated: String = chars[..keep].iter().collect();
            truncated = truncated.trim_end().to_string();
            truncated.push_str("...");
            *last = truncated;
        }
    }

    lines
}

fn split_oversized_token(token: &str, max_chars: usize, out: &mut Vec<String>) {
    let mut remaining = token;
    while remaining.chars().count() > max_chars {
        let char_indices: Vec<(usize, char)> = remaining.char_indices().collect();
        let window_end_byte = char_indices
            .get(max_chars)
            .map(|(b, _)| *b)
            .unwrap_or(remaining.len());
        let window = &remaining[..window_end_byte];

        let window_chars = &char_indices[..max_chars.min(char_indices.len())];

        // Prefer breaking right after `/`, `_`, `-`, `.`, or `:` in the back half of the window.
        let min_break_chars = max_chars / 3;
        let mut split_byte = None;
        for (char_pos, &(byte_idx, ch)) in window_chars.iter().enumerate().rev() {
            if char_pos >= min_break_chars && matches!(ch, '/' | '_' | '-' | '.' | ':') {
                let after = byte_idx + ch.len_utf8();
                if after < window.len() || remaining.len() > window.len() {
                    split_byte = Some(after);
                    break;
                }
            }
        }

        let cut = split_byte.unwrap_or(window_end_byte);
        out.push(remaining[..cut].to_string());
        remaining = &remaining[cut..];
    }

    if !remaining.is_empty() {
        out.push(remaining.to_string());
    }
}

pub fn extract_svg_block(raw: &str) -> Option<&str> {
    let lower = raw.to_ascii_lowercase();
    let start = lower.find("<svg")?;
    let end_open = lower[start..].rfind("</svg>")?;
    Some(&raw[start..start + end_open + "</svg>".len()])
}

pub fn sanitize_artwork_svg(raw_svg: &str) -> Result<SanitizedArtwork, EngineError> {
    let candidate = extract_svg_block(raw_svg).unwrap_or(raw_svg.trim());
    if candidate.is_empty() {
        return Err(EngineError::Validation(
            "artwork SVG string is empty".to_string(),
        ));
    }

    let doc = Document::parse(candidate).map_err(|e| {
        EngineError::Validation(format!("untrusted artwork SVG failed XML parse: {e}"))
    })?;

    let root = doc.root_element();
    if !root.tag_name().name().eq_ignore_ascii_case("svg") {
        return Err(EngineError::Validation(format!(
            "expected root <svg> element, got <{}>",
            root.tag_name().name()
        )));
    }

    let view_box = parse_svg_view_box(root);
    let mut inner_xml = String::new();
    for child in root.children() {
        serialize_sanitized_node(child, &mut inner_xml);
    }

    Ok(SanitizedArtwork {
        view_box,
        inner_xml,
    })
}

fn parse_svg_view_box(root: Node<'_, '_>) -> [f32; 4] {
    if let Some(vb) = root
        .attributes()
        .find(|a| a.name().eq_ignore_ascii_case("viewBox"))
    {
        let nums: Vec<f32> = vb
            .value()
            .split(|c: char| c.is_whitespace() || c == ',')
            .filter(|s| !s.is_empty())
            .filter_map(|s| s.parse::<f32>().ok())
            .collect();
        if nums.len() == 4
            && nums.iter().all(|v| v.is_finite())
            && nums[2] > 0.0
            && nums[3] > 0.0
        {
            return [nums[0], nums[1], nums[2], nums[3]];
        }
    }

    let w = root
        .attribute("width")
        .and_then(parse_positive_dimension)
        .unwrap_or(400.0);
    let h = root
        .attribute("height")
        .and_then(parse_positive_dimension)
        .unwrap_or(400.0);
    [0.0, 0.0, w, h]
}

fn parse_positive_dimension(val: &str) -> Option<f32> {
    let trimmed = val.trim().trim_end_matches("px").trim();
    let n = trimmed.parse::<f32>().ok()?;
    if n.is_finite() && n > 0.0 {
        Some(n)
    } else {
        None
    }
}

fn canonical_allowed_tag(raw_tag: &str) -> Option<&'static str> {
    match raw_tag.to_ascii_lowercase().as_str() {
        // Explicit dangerous elements stripped along with their entire subtree:
        // script, foreignobject, iframe, embed, object, image, style, link, meta, audio, video
        "svg" => Some("svg"),
        "g" | "a" => Some("g"),
        "defs" => Some("defs"),
        "symbol" => Some("symbol"),
        "use" => Some("use"),
        "path" => Some("path"),
        "rect" => Some("rect"),
        "circle" => Some("circle"),
        "ellipse" => Some("ellipse"),
        "line" => Some("line"),
        "polyline" => Some("polyline"),
        "polygon" => Some("polygon"),
        "text" => Some("text"),
        "tspan" => Some("tspan"),
        "lineargradient" => Some("linearGradient"),
        "radialgradient" => Some("radialGradient"),
        "stop" => Some("stop"),
        "clippath" => Some("clipPath"),
        "mask" => Some("mask"),
        "pattern" => Some("pattern"),
        "marker" => Some("marker"),
        "filter" => Some("filter"),
        "fegaussianblur" => Some("feGaussianBlur"),
        "feoffset" => Some("feOffset"),
        "feblend" => Some("feBlend"),
        "fecolormatrix" => Some("feColorMatrix"),
        "femerge" => Some("feMerge"),
        "femergenode" => Some("feMergeNode"),
        "fedropshadow" => Some("feDropShadow"),
        "feflood" => Some("feFlood"),
        "fecomposite" => Some("feComposite"),
        _ => None,
    }
}

fn is_safe_local_fragment_ref(value: &str) -> bool {
    let trimmed = value.trim();
    let Some(fragment) = trimmed.strip_prefix('#') else {
        return false;
    };
    !fragment.is_empty()
        && fragment
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'))
}

fn contains_unsafe_url_or_script_token(value: &str) -> bool {
    let compact: String = value
        .chars()
        .filter(|c| !c.is_control() && !c.is_whitespace())
        .collect::<String>()
        .to_ascii_lowercase();

    for forbidden in [
        "javascript:",
        "vbscript:",
        "data:text/html",
        "data:image/svg",
        "file://",
        "http://",
        "https://",
        "@import",
        "expression(",
        "-moz-binding",
    ] {
        if compact.contains(forbidden) {
            return true;
        }
    }

    // Inspect any `url(...)` references: allow ONLY `url(#localId)`
    let mut search_slice = compact.as_str();
    while let Some(idx) = search_slice.find("url(") {
        let after = &search_slice[idx + 4..];
        let inner = after
            .split(')')
            .next()
            .unwrap_or("")
            .trim_matches(|c| c == '"' || c == '\'');
        if !is_safe_local_fragment_ref(inner) {
            return true;
        }
        search_slice = after;
    }

    false
}

fn sanitize_style_attr(raw_style: &str) -> Option<String> {
    let mut kept = Vec::new();
    for decl in raw_style.split(';') {
        let trimmed = decl.trim();
        if trimmed.is_empty() {
            continue;
        }
        if contains_unsafe_url_or_script_token(trimmed) || trimmed.contains("//") {
            continue;
        }
        kept.push(trimmed);
    }
    if kept.is_empty() {
        None
    } else {
        Some(kept.join("; "))
    }
}

fn serialize_sanitized_node(node: Node<'_, '_>, out: &mut String) {
    if !node.is_element() {
        return;
    }

    let Some(tag) = canonical_allowed_tag(node.tag_name().name()) else {
        return;
    };

    out.push('<');
    out.push_str(tag);

    let mut emitted_attrs = BTreeSet::new();
    for attr in node.attributes() {
        let name = attr.name();
        let lower = name.to_ascii_lowercase();
        let val = attr.value();

        if let Some(ns) = attr.namespace() {
            // `roxmltree` strips prefixes from `attr.name()`. Only keep `xlink:href`
            // (normalized to local `#id` `href`); drop all other namespaced attributes
            // (`inkscape:*`, `xml:*`, custom `foo:*`) to avoid invalid or duplicate attributes.
            if ns == XLINK_NS
                && lower == "href"
                && is_safe_local_fragment_ref(val)
                && emitted_attrs.insert("href".to_string())
            {
                out.push_str(" href=\"");
                out.push_str(&escape_xml_attr(val.trim()));
                out.push('"');
            }
            continue;
        }

        if lower == "xmlns" || lower.starts_with("on") {
            continue;
        }

        if matches!(
            lower.as_str(),
            "href" | "src" | "data" | "action" | "formaction"
        ) {
            if lower == "href"
                && is_safe_local_fragment_ref(val)
                && emitted_attrs.insert("href".to_string())
            {
                out.push_str(" href=\"");
                out.push_str(&escape_xml_attr(val.trim()));
                out.push('"');
            }
            continue;
        }

        if lower == "style" {
            if let Some(clean_style) = sanitize_style_attr(val)
                && emitted_attrs.insert("style".to_string())
            {
                out.push_str(" style=\"");
                out.push_str(&escape_xml_attr(&clean_style));
                out.push('"');
            }
            continue;
        }

        if contains_unsafe_url_or_script_token(val) || val.trim().starts_with("//") {
            continue;
        }

        if !name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))
        {
            continue;
        }

        if !emitted_attrs.insert(name.to_string()) {
            continue;
        }

        out.push(' ');
        out.push_str(name);
        out.push_str("=\"");
        out.push_str(&escape_xml_attr(val));
        out.push('"');
    }

    let allow_text = matches!(tag, "text" | "tspan");
    let has_children = node.children().any(|c| {
        c.is_element() || (allow_text && c.is_text() && c.text().is_some_and(|t| !t.is_empty()))
    });

    if !has_children {
        out.push_str("/>");
    } else {
        out.push('>');
        for child in node.children() {
            if child.is_element() {
                serialize_sanitized_node(child, out);
            } else if allow_text
                && child.is_text()
                && let Some(t) = child.text()
            {
                out.push_str(&escape_xml_text(t));
            }
        }
        out.push_str("</");
        out.push_str(tag);
        out.push('>');
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitizer_strips_scripts_foreign_objects_iframes_events_and_external_hrefs_preserving_local_defs() {
        let untrusted = r##"
        <svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" viewBox="0 0 320 280">
            <script type="text/javascript">fetch('http://169.254.169.254/latest')</script>
            <foreignObject width="100" height="100"><iframe src="https://evil.example"></iframe></foreignObject>
            <embed src="https://evil.example/a.swf"/>
            <object data="file:///etc/passwd"></object>
            <defs>
                <linearGradient id="brandGrad" x1="0%" y1="0%" x2="100%" y2="100%">
                    <stop offset="0%" stop-color="#4a3fd6"/>
                    <stop offset="100%" stop-color="#22c55e"/>
                </linearGradient>
                <circle id="dot" cx="20" cy="20" r="8"/>
            </defs>
            <image href="http://169.254.169.254/latest/meta-data" width="50" height="50"/>
            <image xlink:href="//evil.example/pixel.png" width="50" height="50"/>
            <a href="javascript:alert(1)"><rect x="10" y="10" width="90" height="60" rx="8" fill="url(#brandGrad)" onclick="alert(1)" onload="evil()"/></a>
            <rect x="20" y="20" width="40" height="40" fill="url(https://evil.example/paint.svg#p)" style="background: url(http://evil.example/bg.png); opacity: 0.85"/>
            <use href="#dot" x="100" y="120" fill="#4a3fd6"/>
        </svg>
        "##;

        let clean = sanitize_artwork_svg(untrusted).expect("should sanitize valid XML SVG");
        assert_eq!(clean.view_box, [0.0, 0.0, 320.0, 280.0]);
        assert!(!clean.inner_xml.contains("<script"));
        assert!(!clean.inner_xml.contains("foreignObject"));
        assert!(!clean.inner_xml.contains("<iframe"));
        assert!(!clean.inner_xml.contains("<embed"));
        assert!(!clean.inner_xml.contains("<object"));
        assert!(!clean.inner_xml.contains("169.254.169.254"));
        assert!(!clean.inner_xml.contains("evil.example"));
        assert!(!clean.inner_xml.contains("file://"));
        assert!(!clean.inner_xml.contains("javascript:"));
        assert!(!clean.inner_xml.contains("onclick"));
        assert!(!clean.inner_xml.contains("onload"));
        assert!(clean.inner_xml.contains("linearGradient"));
        assert!(clean.inner_xml.contains("url(#brandGrad)"));
        assert!(clean.inner_xml.contains(r##"href="#dot""##));
    }

    #[test]
    fn line_wrapper_splits_long_unbroken_identifiers_and_clamps_max_lines() {
        let title =
            "R&D <API> \"v2\": /api/v1/enrich_company_profile_waterfall_endpoint_with_extra_segments_for_gtm";
        let lines = wrap_text_lines(title, 24, 4);
        assert!(lines.len() >= 2 && lines.len() <= 4);
        for line in &lines {
            assert!(
                line.chars().count() <= 24,
                "line exceeded max_chars_per_line (24): {line:?} ({} chars)",
                line.chars().count()
            );
        }
    }

    #[test]
    fn xml_escaping_handles_ampersands_angles_quotes_and_control_chars() {
        let raw = "R&D <API> \"v2\" 'beta'\u{0000}\u{0007}";
        assert_eq!(
            escape_xml_attr(raw),
            "R&amp;D &lt;API&gt; &quot;v2&quot; &apos;beta&apos;"
        );
        assert_eq!(
            escape_xml_text(raw),
            "R&amp;D &lt;API&gt; &quot;v2&quot; &apos;beta&apos;"
        );
        assert_eq!(normalize_hex_color("#4A3FD6", "#000000"), "#4a3fd6");
        assert_eq!(
            normalize_hex_color("\" onload=\"alert(1)", "#4a3fd6"),
            "#4a3fd6"
        );
    }

    #[test]
    fn sanitizer_drops_non_xlink_namespaced_attributes_avoiding_duplicate_local_names_and_keeps_local_xlink_href() {
        let namespaced_svg = r##"
        <svg xmlns="http://www.w3.org/2000/svg"
             xmlns:xlink="http://www.w3.org/1999/xlink"
             xmlns:inkscape="http://www.inkscape.org/namespaces/inkscape"
             xmlns:foo="http://example.com/foo"
             viewBox="0 0 400 400">
            <defs>
                <circle id="nodeDot" foo:id="collidingDefId" cx="40" cy="40" r="24" fill="#4a3fd6"/>
            </defs>
            <g id="mainLayer" foo:id="collidingGroupId" inkscape:label="Layer 1" xml:space="preserve">
                <use xlink:href="#nodeDot" foo:href="#wrongTarget" xlink:title="ignoredTitle" x="120" y="140"/>
                <use xlink:href="https://evil.example/remote.svg#x" x="10" y="10"/>
            </g>
        </svg>
        "##;

        let clean = sanitize_artwork_svg(namespaced_svg).expect("should sanitize namespaced SVG");
        assert!(clean.inner_xml.contains(r#"id="mainLayer""#));
        assert!(!clean.inner_xml.contains("collidingDefId"));
        assert!(!clean.inner_xml.contains("collidingGroupId"));
        assert!(!clean.inner_xml.contains("Layer 1"));
        assert!(!clean.inner_xml.contains("label="));
        assert!(!clean.inner_xml.contains("space="));
        assert!(!clean.inner_xml.contains("wrongTarget"));
        assert!(!clean.inner_xml.contains("ignoredTitle"));
        assert!(!clean.inner_xml.contains("evil.example"));
        assert!(clean.inner_xml.contains(r##"href="#nodeDot""##));

        // Must also parse and rasterize cleanly through `usvg` / `resvg` without duplicate-attribute errors
        let rendered = crate::visuals::render_cover_png_and_webp(&crate::visuals::CoverSpec {
            style: crate::visuals::CoverStyle::Signature,
            title: "Namespaced SVG Test".into(),
            brand_color: "#4a3fd6".into(),
            brand_name: "AcmeAPI".into(),
            artwork_svg: Some(namespaced_svg.into()),
            logo: None,
        })
        .expect("sanitized namespaced SVG must render cleanly in resvg");
        assert_eq!((rendered.width, rendered.height), (2400, 1260));
    }
}
