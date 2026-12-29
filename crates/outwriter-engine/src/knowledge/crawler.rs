use std::collections::HashSet;

use scraper::{ElementRef, Html, Node, Selector};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use url::Url;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExtractedPage {
    pub title: String,
    pub markdown: String,
    pub content_hash: String,
}

pub fn normalize_markdown(text: &str) -> String {
    let unified = text.replace("\r\n", "\n").replace('\r', "\n");
    let mut lines_out: Vec<&str> = Vec::new();
    let mut blank_run = 0_usize;
    let mut in_fence = false;

    for raw_line in unified.lines() {
        let line = raw_line.trim_end_matches([' ', '\t']);
        let trimmed_start = line.trim_start();
        if trimmed_start.starts_with("```") {
            in_fence = !in_fence;
            blank_run = 0;
            lines_out.push(line);
            continue;
        }

        if !in_fence && line.is_empty() {
            blank_run += 1;
            if blank_run <= 1 {
                lines_out.push("");
            }
        } else {
            blank_run = 0;
            lines_out.push(line);
        }
    }

    lines_out.join("\n").trim().to_string()
}

pub fn sha256_hex(text: &str) -> String {
    let normalized = normalize_markdown(text);
    let digest = Sha256::digest(normalized.as_bytes());
    let mut out = String::with_capacity(64);
    for byte in digest {
        use std::fmt::Write;
        let _ = write!(&mut out, "{byte:02x}");
    }
    out
}

pub fn extract_article_markdown(html: &str, base_url: &str) -> ExtractedPage {
    let doc = Html::parse_document(html);
    let base = Url::parse(base_url).ok();

    let title = extract_page_title(&doc);

    let article_sel = Selector::parse("article").expect("valid selector");
    let main_sel = Selector::parse("main").expect("valid selector");
    let body_sel = Selector::parse("body").expect("valid selector");

    let articles: Vec<ElementRef<'_>> = doc
        .select(&article_sel)
        .filter(|el| !has_ignored_ancestor(*el))
        .collect();
    let mains: Vec<ElementRef<'_>> = doc
        .select(&main_sel)
        .filter(|el| !has_ignored_ancestor(*el))
        .collect();

    let mut blocks = Vec::new();
    if articles.len() == 1 {
        let ctx = RenderCtx {
            base: base.as_ref(),
            in_article: true,
            list_depth: 0,
        };
        collect_container_blocks(articles[0], &ctx, &mut blocks);
    } else if let Some(main_el) = mains.first() {
        let ctx = RenderCtx {
            base: base.as_ref(),
            in_article: false,
            list_depth: 0,
        };
        collect_container_blocks(*main_el, &ctx, &mut blocks);
    } else if !articles.is_empty() {
        for art in &articles {
            if has_ancestor_tag(*art, "article") {
                continue;
            }
            let ctx = RenderCtx {
                base: base.as_ref(),
                in_article: true,
                list_depth: 0,
            };
            collect_container_blocks(*art, &ctx, &mut blocks);
        }
    } else if let Some(body_el) = doc.select(&body_sel).next() {
        let ctx = RenderCtx {
            base: base.as_ref(),
            in_article: false,
            list_depth: 0,
        };
        collect_container_blocks(body_el, &ctx, &mut blocks);
    } else {
        let ctx = RenderCtx {
            base: base.as_ref(),
            in_article: false,
            list_depth: 0,
        };
        collect_container_blocks(doc.root_element(), &ctx, &mut blocks);
    }

    let raw_md = blocks.join("\n\n");
    let markdown = normalize_markdown(&raw_md);
    let content_hash = sha256_hex(&markdown);

    ExtractedPage {
        title,
        markdown,
        content_hash,
    }
}

pub fn extract_social_cover_image_url(html: &str, base_url: &str) -> Option<String> {
    let doc = Html::parse_document(html);
    let base = Url::parse(base_url).ok();
    let sel = Selector::parse(
        r#"meta[property="og:image"], meta[property="og:image:url"], meta[property="og:image:secure_url"], meta[name="twitter:image"], meta[property="twitter:image"]"#,
    )
    .ok()?;

    for el in doc.select(&sel) {
        let Some(raw) = el.value().attr("content").map(str::trim).filter(|s| !s.is_empty()) else {
            continue;
        };
        let resolved = if let Ok(abs) = Url::parse(raw) {
            Some(abs.to_string())
        } else {
            base.as_ref()
                .and_then(|b| b.join(raw).ok())
                .map(|u| u.to_string())
        };
        if let Some(candidate) = resolved
            && crate::providers::assets::validate_public_https_url(&candidate).is_ok()
        {
            return Some(candidate);
        }
    }
    None
}

fn extract_page_title(doc: &Html) -> String {
    if let Ok(sel) = Selector::parse("title") {
        for el in doc.select(&sel) {
            let text = collapse_inline_whitespace(&el.text().collect::<String>());
            let trimmed = text.trim();
            if !trimmed.is_empty() {
                return trimmed.to_string();
            }
        }
    }

    if let Ok(sel) = Selector::parse(r#"meta[property="og:title"], meta[name="twitter:title"]"#) {
        for el in doc.select(&sel) {
            if let Some(content) = el.value().attr("content") {
                let trimmed = collapse_inline_whitespace(content).trim().to_string();
                if !trimmed.is_empty() {
                    return trimmed;
                }
            }
        }
    }

    if let Ok(sel) = Selector::parse("h1") {
        for el in doc.select(&sel) {
            if has_ignored_ancestor(el) {
                continue;
            }
            let text = collapse_inline_whitespace(&el.text().collect::<String>());
            let trimmed = text.trim();
            if !trimmed.is_empty() {
                return trimmed.to_string();
            }
        }
    }

    String::new()
}

fn is_always_ignored_tag(tag: &str) -> bool {
    matches!(
        tag,
        "nav" | "footer" | "script" | "style" | "noscript" | "svg" | "aside" | "template"
    )
}

fn has_ancestor_tag(el: ElementRef<'_>, target: &str) -> bool {
    let mut parent = el.parent();
    while let Some(node) = parent {
        if let Some(p_el) = ElementRef::wrap(node)
            && p_el.value().name().eq_ignore_ascii_case(target)
        {
            return true;
        }
        parent = node.parent();
    }
    false
}

fn has_ignored_ancestor(el: ElementRef<'_>) -> bool {
    let mut seen_article = el.value().name().eq_ignore_ascii_case("article");
    let mut parent = el.parent();
    while let Some(node) = parent {
        if let Some(p_el) = ElementRef::wrap(node) {
            let tag = p_el.value().name().to_ascii_lowercase();
            if is_always_ignored_tag(&tag) {
                return true;
            }
            if tag == "header" && !seen_article {
                return true;
            }
            if tag == "article" {
                seen_article = true;
            }
        }
        parent = node.parent();
    }
    false
}

#[derive(Clone, Copy)]
struct RenderCtx<'a> {
    base: Option<&'a Url>,
    in_article: bool,
    list_depth: usize,
}

fn is_block_tag(tag: &str) -> bool {
    matches!(
        tag,
        "address"
            | "article"
            | "aside"
            | "blockquote"
            | "body"
            | "details"
            | "div"
            | "dl"
            | "dt"
            | "dd"
            | "fieldset"
            | "figcaption"
            | "figure"
            | "footer"
            | "form"
            | "h1"
            | "h2"
            | "h3"
            | "h4"
            | "h5"
            | "h6"
            | "header"
            | "hr"
            | "html"
            | "li"
            | "main"
            | "nav"
            | "noscript"
            | "ol"
            | "p"
            | "pre"
            | "script"
            | "section"
            | "style"
            | "summary"
            | "svg"
            | "table"
            | "template"
            | "ul"
    )
}

fn flush_inline_buf(buf: &mut String, blocks: &mut Vec<String>) {
    if buf.is_empty() {
        return;
    }
    let cleaned = tidy_inline_block(buf);
    buf.clear();
    if !cleaned.is_empty() {
        blocks.push(cleaned);
    }
}

fn tidy_inline_block(s: &str) -> String {
    s.lines()
        .map(|line| collapse_spaces_only(line).trim().to_string())
        .collect::<Vec<_>>()
        .join("\n")
        .trim()
        .to_string()
}

fn collapse_inline_whitespace(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut prev_ws = false;
    for ch in s.chars() {
        if ch.is_ascii_whitespace() {
            if !prev_ws {
                out.push(' ');
                prev_ws = true;
            }
        } else {
            out.push(ch);
            prev_ws = false;
        }
    }
    out
}

fn collapse_spaces_only(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut prev_space = false;
    for ch in s.chars() {
        if ch == ' ' || ch == '\t' {
            if !prev_space {
                out.push(' ');
                prev_space = true;
            }
        } else {
            out.push(ch);
            prev_space = false;
        }
    }
    out
}

fn collect_container_blocks(el: ElementRef<'_>, ctx: &RenderCtx<'_>, blocks: &mut Vec<String>) {
    let mut inline_buf = String::new();

    for child in el.children() {
        match child.value() {
            Node::Text(text) => {
                let collapsed = collapse_inline_whitespace(text);
                if !collapsed.is_empty() {
                    inline_buf.push_str(&collapsed);
                }
            }
            Node::Element(_) => {
                if let Some(child_el) = ElementRef::wrap(child) {
                    let tag = child_el.value().name().to_ascii_lowercase();
                    if is_always_ignored_tag(&tag) || (tag == "header" && !ctx.in_article) {
                        continue;
                    }
                    if is_block_tag(&tag) {
                        flush_inline_buf(&mut inline_buf, blocks);
                        render_block_element(child_el, &tag, ctx, blocks);
                    } else {
                        render_inline_element(child_el, ctx, &mut inline_buf);
                    }
                }
            }
            _ => {}
        }
    }

    flush_inline_buf(&mut inline_buf, blocks);
}

fn render_block_element(
    el: ElementRef<'_>,
    tag: &str,
    ctx: &RenderCtx<'_>,
    blocks: &mut Vec<String>,
) {
    if is_always_ignored_tag(tag) || (tag == "header" && !ctx.in_article) {
        return;
    }

    match tag {
        "article" => {
            let mut next_ctx = *ctx;
            next_ctx.in_article = true;
            collect_container_blocks(el, &next_ctx, blocks);
        }
        "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
            let level = tag[1..].parse::<usize>().unwrap_or(1).clamp(1, 6);
            let raw = render_inline_children(el, ctx);
            let single_line = collapse_inline_whitespace(&raw).trim().to_string();
            if !single_line.is_empty() {
                blocks.push(format!("{} {}", "#".repeat(level), single_line));
            }
        }
        "p" => {
            let raw = render_inline_children(el, ctx);
            let cleaned = tidy_inline_block(&raw);
            if !cleaned.is_empty() {
                blocks.push(cleaned);
            }
        }
        "pre" => {
            if let Some(code_block) = render_pre_code_block(el) {
                blocks.push(code_block);
            }
        }
        "blockquote" => {
            let mut inner_blocks = Vec::new();
            collect_container_blocks(el, ctx, &mut inner_blocks);
            let joined = inner_blocks.join("\n\n");
            let trimmed = joined.trim();
            if !trimmed.is_empty() {
                let quoted = trimmed
                    .lines()
                    .map(|line| {
                        if line.trim().is_empty() {
                            ">".to_string()
                        } else {
                            format!("> {line}")
                        }
                    })
                    .collect::<Vec<_>>()
                    .join("\n");
                blocks.push(quoted);
            }
        }
        "ul" => {
            if let Some(list_md) = render_list(el, false, ctx) {
                blocks.push(list_md);
            }
        }
        "ol" => {
            if let Some(list_md) = render_list(el, true, ctx) {
                blocks.push(list_md);
            }
        }
        "table" => {
            if let Some(table_md) = render_gfm_table(el, ctx) {
                blocks.push(table_md);
            }
        }
        "hr" => {
            blocks.push("---".to_string());
        }
        "dt" => {
            let raw = render_inline_children(el, ctx);
            let term = tidy_inline_block(&raw);
            if !term.is_empty() {
                blocks.push(format!("**{term}**"));
            }
        }
        "dd" => {
            collect_container_blocks(el, ctx, blocks);
        }
        _ => {
            collect_container_blocks(el, ctx, blocks);
        }
    }
}

fn render_inline_children(el: ElementRef<'_>, ctx: &RenderCtx<'_>) -> String {
    let mut out = String::new();
    append_inline_children(el, ctx, &mut out);
    out
}

fn append_inline_children(el: ElementRef<'_>, ctx: &RenderCtx<'_>, out: &mut String) {
    for child in el.children() {
        match child.value() {
            Node::Text(text) => {
                let collapsed = collapse_inline_whitespace(text);
                if !collapsed.is_empty() {
                    out.push_str(&collapsed);
                }
            }
            Node::Element(_) => {
                if let Some(child_el) = ElementRef::wrap(child) {
                    render_inline_element(child_el, ctx, out);
                }
            }
            _ => {}
        }
    }
}

fn wrap_inline_marker(raw: &str, marker: &str, out: &mut String) {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        if !raw.is_empty() {
            out.push(' ');
        }
        return;
    }
    if raw.starts_with(char::is_whitespace) {
        out.push(' ');
    }
    out.push_str(marker);
    out.push_str(trimmed);
    out.push_str(marker);
    if raw.ends_with(char::is_whitespace) {
        out.push(' ');
    }
}

fn render_inline_element(el: ElementRef<'_>, ctx: &RenderCtx<'_>, out: &mut String) {
    let tag = el.value().name().to_ascii_lowercase();
    if is_always_ignored_tag(&tag) || (tag == "header" && !ctx.in_article) {
        return;
    }

    match tag.as_str() {
        "br" => out.push('\n'),
        "strong" | "b" => {
            let inner = render_inline_children(el, ctx);
            wrap_inline_marker(&inner, "**", out);
        }
        "em" | "i" => {
            let inner = render_inline_children(el, ctx);
            wrap_inline_marker(&inner, "*", out);
        }
        "del" | "s" | "strike" => {
            let inner = render_inline_children(el, ctx);
            wrap_inline_marker(&inner, "~~", out);
        }
        "code" => {
            let raw_code: String = el.text().collect();
            let cleaned = collapse_inline_whitespace(&raw_code).trim().to_string();
            if !cleaned.is_empty() {
                if cleaned.contains('`') {
                    out.push_str("`` ");
                    out.push_str(&cleaned);
                    out.push_str(" ``");
                } else {
                    out.push('`');
                    out.push_str(&cleaned);
                    out.push('`');
                }
            }
        }
        "a" => {
            let inner = render_inline_children(el, ctx);
            let leading_ws = inner.starts_with(char::is_whitespace);
            let trailing_ws = inner.ends_with(char::is_whitespace);
            let label = collapse_inline_whitespace(&inner).trim().to_string();
            let href = el.value().attr("href").map(str::trim).unwrap_or("");

            if let Some(resolved) = resolve_link_href(href, ctx.base) {
                let text = if label.is_empty() {
                    el.value()
                        .attr("title")
                        .or_else(|| el.value().attr("aria-label"))
                        .map(|s| s.trim().to_string())
                        .filter(|s| !s.is_empty())
                        .unwrap_or_else(|| resolved.clone())
                } else {
                    label
                };
                if leading_ws {
                    out.push(' ');
                }
                let safe_url = resolved.replace('(', "%28").replace(')', "%29");
                out.push('[');
                out.push_str(&text);
                out.push_str("](");
                out.push_str(&safe_url);
                out.push(')');
                if trailing_ws {
                    out.push(' ');
                }
            } else if !label.is_empty() {
                if leading_ws {
                    out.push(' ');
                }
                out.push_str(&label);
                if trailing_ws {
                    out.push(' ');
                }
            }
        }
        "img" => {
            let src = el.value().attr("src").map(str::trim).unwrap_or("");
            if !src.is_empty()
                && !src.to_ascii_lowercase().starts_with("data:")
                && let Some(resolved) = resolve_link_href(src, ctx.base)
            {
                let alt = el
                    .value()
                    .attr("alt")
                    .map(|a| collapse_inline_whitespace(a).trim().to_string())
                    .unwrap_or_default();
                let safe_url = resolved.replace('(', "%28").replace(')', "%29");
                out.push_str("![");
                out.push_str(&alt);
                out.push_str("](");
                out.push_str(&safe_url);
                out.push(')');
            }
        }
        _ => {
            append_inline_children(el, ctx, out);
        }
    }
}

fn resolve_link_href(href: &str, base: Option<&Url>) -> Option<String> {
    if href.is_empty() || href.starts_with('#') {
        return None;
    }
    let lower = href.to_ascii_lowercase();
    if lower.starts_with("javascript:")
        || lower.starts_with("vbscript:")
        || lower.starts_with("data:")
    {
        return None;
    }
    if let Ok(abs) = Url::parse(href) {
        return Some(abs.to_string());
    }
    if let Some(base_url) = base
        && let Ok(joined) = base_url.join(href)
    {
        return Some(joined.to_string());
    }
    Some(href.to_string())
}

fn detect_code_language(el: ElementRef<'_>) -> String {
    if let Some(lang) = extract_lang_from_class(el.value().attr("class")) {
        return lang;
    }
    for child in el.children() {
        if let Some(child_el) = ElementRef::wrap(child)
            && child_el.value().name().eq_ignore_ascii_case("code")
            && let Some(lang) = extract_lang_from_class(child_el.value().attr("class"))
        {
            return lang;
        }
    }
    String::new()
}

fn extract_lang_from_class(class_attr: Option<&str>) -> Option<String> {
    let classes = class_attr?;
    for token in classes.split_whitespace() {
        let stripped = token
            .strip_prefix("language-")
            .or_else(|| token.strip_prefix("lang-"));
        if let Some(raw_lang) = stripped {
            let clean: String = raw_lang
                .chars()
                .take_while(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '+'))
                .collect();
            if !clean.is_empty() {
                return Some(clean);
            }
        }
    }
    None
}

fn render_pre_code_block(el: ElementRef<'_>) -> Option<String> {
    let lang = detect_code_language(el);
    let raw: String = el.text().collect();
    let unified = raw.replace("\r\n", "\n").replace('\r', "\n");
    let trimmed = unified.trim_start_matches('\n').trim_end();
    if trimmed.is_empty() {
        return None;
    }

    let mut max_ticks = 0_usize;
    let mut cur_ticks = 0_usize;
    for ch in trimmed.chars() {
        if ch == '`' {
            cur_ticks += 1;
            max_ticks = max_ticks.max(cur_ticks);
        } else {
            cur_ticks = 0;
        }
    }
    let fence = "`".repeat(max_ticks.max(2) + 1);
    Some(format!("{fence}{lang}\n{trimmed}\n{fence}"))
}

fn render_list(el: ElementRef<'_>, ordered: bool, ctx: &RenderCtx<'_>) -> Option<String> {
    let start_idx = if ordered {
        el.value()
            .attr("start")
            .and_then(|s| s.parse::<usize>().ok())
            .unwrap_or(1)
    } else {
        1
    };

    let mut items_out = Vec::new();
    let mut idx = start_idx;
    let indent = "  ".repeat(ctx.list_depth);

    for child in el.children() {
        let Some(li_el) = ElementRef::wrap(child) else {
            continue;
        };
        if !li_el.value().name().eq_ignore_ascii_case("li") {
            continue;
        }

        let marker = if ordered {
            let m = format!("{idx}. ");
            idx += 1;
            m
        } else {
            "- ".to_string()
        };

        let mut text_parts: Vec<String> = Vec::new();
        let mut nested_lists: Vec<String> = Vec::new();
        let mut inline_buf = String::new();

        let mut nested_ctx = *ctx;
        nested_ctx.list_depth = ctx.list_depth + 1;

        for li_child in li_el.children() {
            match li_child.value() {
                Node::Text(t) => {
                    let collapsed = collapse_inline_whitespace(t);
                    if !collapsed.is_empty() {
                        inline_buf.push_str(&collapsed);
                    }
                }
                Node::Element(_) => {
                    if let Some(sub_el) = ElementRef::wrap(li_child) {
                        let sub_tag = sub_el.value().name().to_ascii_lowercase();
                        if is_always_ignored_tag(&sub_tag)
                            || (sub_tag == "header" && !ctx.in_article)
                        {
                            continue;
                        }
                        if sub_tag == "ul" || sub_tag == "ol" {
                            flush_inline_buf(&mut inline_buf, &mut text_parts);
                            if let Some(sub_list) = render_list(sub_el, sub_tag == "ol", &nested_ctx)
                            {
                                nested_lists.push(sub_list);
                            }
                        } else if is_block_tag(&sub_tag) {
                            flush_inline_buf(&mut inline_buf, &mut text_parts);
                            render_block_element(sub_el, &sub_tag, ctx, &mut text_parts);
                        } else {
                            render_inline_element(sub_el, ctx, &mut inline_buf);
                        }
                    }
                }
                _ => {}
            }
        }
        flush_inline_buf(&mut inline_buf, &mut text_parts);

        let body = text_parts.join(" ");
        let body_single = collapse_spaces_only(&body.replace('\n', " "))
            .trim()
            .to_string();

        if body_single.is_empty() && nested_lists.is_empty() {
            continue;
        }

        let mut line = format!("{indent}{marker}{body_single}");
        for nested in nested_lists {
            line.push('\n');
            line.push_str(&nested);
        }
        items_out.push(line);
    }

    if items_out.is_empty() {
        None
    } else {
        Some(items_out.join("\n"))
    }
}

fn collect_table_rows<'a>(container: ElementRef<'a>, rows: &mut Vec<ElementRef<'a>>) {
    for child in container.children() {
        let Some(child_el) = ElementRef::wrap(child) else {
            continue;
        };
        let tag = child_el.value().name().to_ascii_lowercase();
        match tag.as_str() {
            "tr" => rows.push(child_el),
            "thead" | "tbody" | "tfoot" => collect_table_rows(child_el, rows),
            _ => {}
        }
    }
}

fn render_gfm_table(table_el: ElementRef<'_>, ctx: &RenderCtx<'_>) -> Option<String> {
    let mut tr_elements = Vec::new();
    collect_table_rows(table_el, &mut tr_elements);
    if tr_elements.is_empty() {
        return None;
    }

    let mut matrix: Vec<Vec<String>> = Vec::new();
    let mut col_count = 0_usize;

    for tr in tr_elements {
        let mut row_cells = Vec::new();
        for cell_node in tr.children() {
            let Some(cell_el) = ElementRef::wrap(cell_node) else {
                continue;
            };
            let cell_tag = cell_el.value().name();
            if !cell_tag.eq_ignore_ascii_case("th") && !cell_tag.eq_ignore_ascii_case("td") {
                continue;
            }
            let raw = render_inline_children(cell_el, ctx);
            let cell_text = raw
                .lines()
                .map(|l| collapse_spaces_only(l).trim().to_string())
                .filter(|l| !l.is_empty())
                .collect::<Vec<_>>()
                .join("<br>")
                .replace('|', r"\|");
            row_cells.push(cell_text);
        }
        if !row_cells.is_empty() {
            col_count = col_count.max(row_cells.len());
            matrix.push(row_cells);
        }
    }

    if matrix.is_empty() || col_count == 0 {
        return None;
    }

    for row in &mut matrix {
        while row.len() < col_count {
            row.push(String::new());
        }
    }

    let mut lines = Vec::with_capacity(matrix.len() + 1);
    lines.push(format_gfm_row(&matrix[0]));
    let sep_cells = vec!["---".to_string(); col_count];
    lines.push(format_gfm_row(&sep_cells));
    for row in matrix.iter().skip(1) {
        lines.push(format_gfm_row(row));
    }

    Some(lines.join("\n"))
}

fn format_gfm_row(cells: &[String]) -> String {
    format!("| {} |", cells.join(" | "))
}

fn unescape_xml_entities(input: &str) -> String {
    input
        .replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&#38;", "&")
        .replace("&#x26;", "&")
}

pub fn parse_sitemap_urls(xml: &str) -> Vec<String> {
    let mut urls = Vec::new();
    let mut seen = HashSet::new();
    let mut cursor = 0_usize;
    let bytes = xml.as_bytes();
    let mut media_depth = 0_usize;

    while cursor < bytes.len() {
        let Some(rel_lt) = xml[cursor..].find('<') else {
            break;
        };
        let tag_start = cursor + rel_lt;
        if xml[tag_start..].starts_with("<!--") {
            if let Some(end_comment) = xml[tag_start + 4..].find("-->") {
                cursor = tag_start + 4 + end_comment + 3;
                continue;
            }
            break;
        }
        if xml[tag_start..].starts_with("<![CDATA[") {
            if let Some(end_cdata) = xml[tag_start + 9..].find("]]>") {
                cursor = tag_start + 9 + end_cdata + 3;
                continue;
            }
            break;
        }

        let Some(rel_gt) = xml[tag_start + 1..].find('>') else {
            break;
        };
        let tag_end = tag_start + 1 + rel_gt;
        let raw_tag = xml[tag_start + 1..tag_end].trim();
        cursor = tag_end + 1;

        if raw_tag.starts_with('?') || raw_tag.starts_with('!') {
            continue;
        }

        let is_closing = raw_tag.starts_with('/');
        let is_self_closing = raw_tag.ends_with('/');
        let clean_tag = raw_tag.trim_start_matches('/').trim_end_matches('/').trim();
        let tag_name = clean_tag
            .split_whitespace()
            .next()
            .unwrap_or("")
            .to_ascii_lowercase();

        let is_media_container = tag_name.starts_with("image:")
            || tag_name.starts_with("video:")
            || tag_name.starts_with("news:");

        if is_media_container {
            if is_closing {
                media_depth = media_depth.saturating_sub(1);
            } else if !is_self_closing {
                media_depth += 1;
            }
            continue;
        }

        if !is_closing
            && !is_self_closing
            && media_depth == 0
            && (tag_name == "loc" || tag_name == "sitemap:loc")
        {
            let close_needle = format!("</{tag_name}>");
            // Case-insensitive search for closing tag
            let rest_lower = xml[cursor..].to_ascii_lowercase();
            let Some(rel_close) = rest_lower.find(&close_needle) else {
                break;
            };
            let raw_inner = xml[cursor..cursor + rel_close].trim();
            cursor += rel_close + close_needle.len();

            let stripped_cdata = raw_inner
                .strip_prefix("<![CDATA[")
                .and_then(|s| s.strip_suffix("]]>"))
                .unwrap_or(raw_inner)
                .trim();

            let unescaped = unescape_xml_entities(stripped_cdata).trim().to_string();
            if let Ok(parsed) = Url::parse(&unescaped)
                && matches!(parsed.scheme(), "http" | "https")
                && seen.insert(unescaped.clone())
            {
                urls.push(unescaped);
            }
        }
    }

    urls
}

pub fn extract_same_host_links(html: &str, base_url: &str) -> Vec<String> {
    let Ok(base) = Url::parse(base_url) else {
        return Vec::new();
    };
    let Some(base_host) = base.host_str() else {
        return Vec::new();
    };

    let doc = Html::parse_document(html);
    let Ok(a_sel) = Selector::parse("a[href]") else {
        return Vec::new();
    };

    let ignored_exts = [
        ".png", ".jpg", ".jpeg", ".webp", ".gif", ".svg", ".ico", ".pdf", ".zip", ".gz", ".css",
        ".js", ".mjs", ".woff", ".woff2", ".ttf", ".mp4", ".mp3", ".xml", ".json",
    ];

    let mut out = Vec::new();
    let mut seen = HashSet::new();

    for a in doc.select(&a_sel) {
        let Some(href) = a.value().attr("href") else {
            continue;
        };
        let Some(resolved_str) = resolve_link_href(href.trim(), Some(&base)) else {
            continue;
        };
        let Ok(mut url) = Url::parse(&resolved_str) else {
            continue;
        };
        if !matches!(url.scheme(), "http" | "https") {
            continue;
        }
        if !url
            .host_str()
            .is_some_and(|h| h.eq_ignore_ascii_case(base_host))
        {
            continue;
        }
        url.set_fragment(None);
        let lower_path = url.path().to_ascii_lowercase();
        if ignored_exts.iter().any(|ext| lower_path.ends_with(ext)) {
            continue;
        }
        let normalized = normalize_url_string(&url);
        if seen.insert(normalized.clone()) {
            out.push(normalized);
        }
    }

    out
}

pub(crate) fn normalize_url_string(url: &Url) -> String {
    let mut clean = url.clone();
    clean.set_fragment(None);
    let s = clean.to_string();
    if clean.path() != "/" && clean.query().is_none() && s.ends_with('/') {
        s.trim_end_matches('/').to_string()
    } else {
        s
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn html_to_markdown_preserves_gfm_tables_headings_and_code_blocks() {
        let html = r#"<html>
          <head><title>AcmeAPI Pricing &amp; Docs</title></head>
          <body>
            <header class="site-header"><a href="/">Top Chrome Header</a></header>
            <nav>Ignore nav</nav>
            <aside>Sidebar promo</aside>
            <article>
              <header><h1>API Pricing</h1></header>
              <p>Read the <a href="/docs/rate-limits">rate limits guide</a> and use <code>Bearer</code> auth.</p>
              <blockquote><p>Zero monthly minimums on pay-as-you-go tiers.</p></blockquote>
              <ul>
                <li>Company lookup</li>
                <li>Waterfall email finder</li>
              </ul>
              <table>
                <tr><th>Endpoint</th><th>Credits</th></tr>
                <tr><td>Company</td><td>1</td></tr>
                <tr><td>Waterfall | Email</td><td>2</td></tr>
              </table>
              <pre><code class="language-bash">curl https://api.acmeapi.example/v1/company</code></pre>
            </article>
            <footer>Ignore footer copyright</footer>
            <script>window.TRACK = true;</script>
            <style>.hidden { display: none; }</style>
          </body>
        </html>"#;

        let page = extract_article_markdown(html, "https://acmeapi.example/pricing");
        assert_eq!(page.title, "AcmeAPI Pricing & Docs");
        assert!(!page.markdown.contains("Ignore nav"));
        assert!(!page.markdown.contains("Top Chrome Header"));
        assert!(!page.markdown.contains("Sidebar promo"));
        assert!(!page.markdown.contains("Ignore footer"));
        assert!(!page.markdown.contains("window.TRACK"));
        assert!(page.markdown.contains("# API Pricing"));
        assert!(
            page.markdown
                .contains("[rate limits guide](https://acmeapi.example/docs/rate-limits)")
        );
        assert!(page.markdown.contains("`Bearer`"));
        assert!(
            page.markdown
                .contains("> Zero monthly minimums on pay-as-you-go tiers.")
        );
        assert!(page.markdown.contains("- Company lookup"));
        assert!(page.markdown.contains("| Endpoint | Credits |"));
        assert!(page.markdown.contains("| --- | --- |"));
        assert!(page.markdown.contains("| Company | 1 |"));
        assert!(page.markdown.contains(r"| Waterfall \| Email | 2 |"));
        assert!(
            page.markdown
                .contains("```bash\ncurl https://api.acmeapi.example/v1/company\n```")
        );
        assert_eq!(page.content_hash.len(), 64);
        assert!(
            page.content_hash
                .chars()
                .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
        );
    }

    #[test]
    fn extract_article_markdown_prefers_main_fallback_and_keeps_stable_hash_across_chrome_changes()
    {
        let html_v1 = r#"<html><body>
            <nav>Menu v1</nav>
            <main>
              <h2>Service Coverage</h2>
              <div>US and EU datasets</div>
              <div>99.95% uptime SLA</div>
              <ol><li>Send domain</li><li>Receive JSON</li></ol>
            </main>
            <footer>Footer v1</footer>
        </body></html>"#;

        let html_v2 = r#"<html><body>
            <nav>Menu v2 with new nav links</nav>
            <main>
              <h2>Service Coverage</h2>
              <div>US and EU datasets</div>
              <div>99.95% uptime SLA</div>
              <ol><li>Send domain</li><li>Receive JSON</li></ol>
            </main>
            <footer>Footer v2 2027</footer>
        </body></html>"#;

        let p1 = extract_article_markdown(html_v1, "https://acmeapi.example/about");
        let p2 = extract_article_markdown(html_v2, "https://acmeapi.example/about");

        assert_eq!(p1.markdown, p2.markdown);
        assert_eq!(p1.content_hash, p2.content_hash);
        assert!(p1.markdown.contains("## Service Coverage"));
        assert!(p1.markdown.contains("US and EU datasets\n\n99.95% uptime SLA"));
        assert!(p1.markdown.contains("1. Send domain"));
        assert!(p1.markdown.contains("2. Receive JSON"));
    }

    #[test]
    fn parse_sitemap_urls_handles_urlset_sitemapindex_entities_cdata_and_ignores_image_locs() {
        let urlset_xml = r#"<?xml version="1.0" encoding="UTF-8"?>
        <urlset xmlns="http://www.sitemaps.org/schemas/sitemap/0.9"
                xmlns:image="http://www.google.com/schemas/sitemap-image/1.1">
          <url>
            <loc> https://acmeapi.example/pricing </loc>
            <image:image>
              <image:loc>https://acmeapi.example/assets/pricing-hero.webp</image:loc>
            </image:image>
          </url>
          <url>
            <loc><![CDATA[https://acmeapi.example/docs?tab=company&amp;v=2]]></loc>
          </url>
          <url>
            <loc>https://acmeapi.example/pricing</loc>
          </url>
          <url>
            <loc>ftp://acmeapi.example/ignored</loc>
          </url>
        </urlset>"#;

        let urls = parse_sitemap_urls(urlset_xml);
        assert_eq!(
            urls,
            vec![
                "https://acmeapi.example/pricing".to_string(),
                "https://acmeapi.example/docs?tab=company&v=2".to_string(),
            ]
        );

        let index_xml = r#"<?xml version="1.0" encoding="UTF-8"?>
        <sitemapindex xmlns="http://www.sitemaps.org/schemas/sitemap/0.9">
          <sitemap><sitemap:loc>https://acmeapi.example/sitemap-pages.xml</sitemap:loc></sitemap>
          <sitemap><loc>https://acmeapi.example/sitemap-blog.xml</loc></sitemap>
        </sitemapindex>"#;

        let index_urls = parse_sitemap_urls(index_xml);
        assert_eq!(
            index_urls,
            vec![
                "https://acmeapi.example/sitemap-pages.xml".to_string(),
                "https://acmeapi.example/sitemap-blog.xml".to_string(),
            ]
        );
    }
}
