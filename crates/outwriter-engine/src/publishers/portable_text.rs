use std::collections::HashMap;

use pulldown_cmark::{CodeBlockKind, Event, HeadingLevel, Options, Parser, Tag, TagEnd};
use serde_json::{Value, json};
use url::Url;

/// Configuration for converting Markdown into Sanity Portable Text blocks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PortableTextOptions {
    /// Sanity schema `_type` for inline image blocks (default: `"image"`).
    pub image_block_type: String,
    /// Optional Sanity schema `_type` for fenced/indented code blocks (e.g. `"code"` or `"codeBlock"`).
    /// When `None`, code blocks are emitted as standard Portable Text `block` nodes with `"code"` marks.
    pub code_block_type: Option<String>,
    /// Optional Sanity schema `_type` for GFM tables (e.g. `"table"`).
    /// When `None`, tables are emitted as bullet list Portable Text `block` nodes.
    pub table_block_type: Option<String>,
}

impl Default for PortableTextOptions {
    fn default() -> Self {
        Self {
            image_block_type: "image".to_string(),
            code_block_type: None,
            table_block_type: None,
        }
    }
}

#[derive(Debug, Clone)]
struct PendingSpan {
    text: String,
    marks: Vec<String>,
}

#[derive(Debug, Clone)]
struct PendingBlock {
    style: String,
    list_item: Option<&'static str>,
    level: Option<usize>,
    children: Vec<PendingSpan>,
    mark_defs: Vec<Value>,
}

impl PendingBlock {
    fn new(style: impl Into<String>, list_item: Option<&'static str>, level: Option<usize>) -> Self {
        Self {
            style: style.into(),
            list_item,
            level,
            children: Vec::new(),
            mark_defs: Vec::new(),
        }
    }

    fn push_span(&mut self, text: String, marks: Vec<String>) {
        if text.is_empty() {
            return;
        }
        if let Some(last) = self.children.last_mut()
            && last.marks == marks
        {
            last.text.push_str(&text);
            return;
        }
        self.children.push(PendingSpan { text, marks });
    }

    fn has_meaningful_content(&self) -> bool {
        self.children.iter().any(|s| !s.text.trim().is_empty())
    }
}

fn next_key(counter: &mut usize, prefix: &str) -> String {
    *counter += 1;
    format!("{prefix}{:04}", *counter)
}

fn is_allowed_link_url(raw: &str) -> bool {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return false;
    }
    let Ok(parsed) = Url::parse(trimmed) else {
        return false;
    };
    matches!(parsed.scheme(), "http" | "https" | "mailto")
}

fn heading_style(level: HeadingLevel) -> &'static str {
    match level {
        HeadingLevel::H1 => "h1",
        HeadingLevel::H2 => "h2",
        HeadingLevel::H3 => "h3",
        HeadingLevel::H4 => "h4",
        HeadingLevel::H5 => "h5",
        HeadingLevel::H6 => "h6",
    }
}

fn flush_block(
    blocks: &mut Vec<Value>,
    current_block: &mut Option<PendingBlock>,
    key_counter: &mut usize,
) {
    let Some(pending) = current_block.take() else {
        return;
    };
    if !pending.has_meaningful_content() {
        return;
    }

    let children: Vec<Value> = pending
        .children
        .into_iter()
        .map(|span| {
            json!({
                "_key": next_key(key_counter, "s"),
                "_type": "span",
                "text": span.text,
                "marks": span.marks,
            })
        })
        .collect();

    let mut block = json!({
        "_key": next_key(key_counter, "b"),
        "_type": "block",
        "style": pending.style,
        "markDefs": pending.mark_defs,
        "children": children,
    });

    if let (Some(list_item), Some(level)) = (pending.list_item, pending.level) {
        block["listItem"] = Value::String(list_item.to_string());
        block["level"] = json!(level);
    }

    blocks.push(block);
}

fn ensure_block<'a>(
    current_block: &'a mut Option<PendingBlock>,
    blockquote_depth: usize,
    list_stack: &[&'static str],
) -> &'a mut PendingBlock {
    if current_block.is_none() {
        let style = if blockquote_depth > 0 {
            "blockquote"
        } else {
            "normal"
        };
        let list_item = list_stack.last().copied();
        let level = if list_item.is_some() {
            Some(list_stack.len())
        } else {
            None
        };
        *current_block = Some(PendingBlock::new(style, list_item, level));
    }
    // Safe because we just initialized `current_block` if it was `None`
    match current_block.as_mut() {
        Some(b) => b,
        None => unreachable!(),
    }
}

fn current_marks(
    active_decorators: &[&'static str],
    link_stack: &[Option<String>],
    extra_code: bool,
) -> Vec<String> {
    let mut marks = Vec::with_capacity(active_decorators.len() + link_stack.len() + 1);
    for dec in active_decorators {
        if !marks.iter().any(|m| m == dec) {
            marks.push((*dec).to_string());
        }
    }
    if extra_code && !marks.iter().any(|m| m == "code") {
        marks.push("code".to_string());
    }
    for link_key in link_stack.iter().flatten() {
        if !marks.iter().any(|m| m == link_key) {
            marks.push(link_key.clone());
        }
    }
    marks
}

/// Converts GFM Markdown into Sanity Portable Text JSON blocks.
///
/// Uploaded inline images whose URLs/refs appear in `image_asset_ids` are emitted as top-level
/// image blocks (`_type: options.image_block_type`) referencing the Sanity asset `_id`.
pub fn markdown_to_portable_text(
    markdown: &str,
    image_asset_ids: &HashMap<String, String>,
    options: &PortableTextOptions,
) -> Vec<Value> {
    let md_opts = Options::ENABLE_TABLES
        | Options::ENABLE_STRIKETHROUGH
        | Options::ENABLE_TASKLISTS
        | Options::ENABLE_HEADING_ATTRIBUTES;
    let parser = Parser::new_ext(markdown, md_opts);

    let mut blocks: Vec<Value> = Vec::new();
    let mut current_block: Option<PendingBlock> = None;
    let mut key_counter: usize = 0;

    let mut blockquote_depth: usize = 0;
    let mut list_stack: Vec<&'static str> = Vec::new();
    let mut active_decorators: Vec<&'static str> = Vec::new();
    let mut link_stack: Vec<Option<String>> = Vec::new();

    // Code block state
    let mut in_code_block = false;
    let mut code_lang = String::new();
    let mut code_buf = String::new();

    // Inline image state: (dest_url, accumulated_alt_text)
    let mut pending_image: Option<(String, String)> = None;

    // GFM table state
    let mut in_table = false;
    let mut in_table_head = false;
    let mut table_headers: Vec<String> = Vec::new();
    let mut table_rows: Vec<Vec<String>> = Vec::new();
    let mut current_row: Vec<String> = Vec::new();
    let mut current_cell = String::new();

    for event in parser {
        match event {
            Event::Start(tag) => match tag {
                Tag::Paragraph => {
                    if pending_image.is_some() || in_table || in_code_block {
                        continue;
                    }
                    let reuse_empty_list_item = current_block
                        .as_ref()
                        .is_some_and(|b| b.list_item.is_some() && b.children.is_empty());
                    if !reuse_empty_list_item {
                        flush_block(&mut blocks, &mut current_block, &mut key_counter);
                        let style = if blockquote_depth > 0 {
                            "blockquote"
                        } else {
                            "normal"
                        };
                        let list_item = list_stack.last().copied();
                        let level = if list_item.is_some() {
                            Some(list_stack.len())
                        } else {
                            None
                        };
                        current_block = Some(PendingBlock::new(style, list_item, level));
                    }
                }
                Tag::Heading { level, .. } => {
                    flush_block(&mut blocks, &mut current_block, &mut key_counter);
                    current_block = Some(PendingBlock::new(heading_style(level), None, None));
                }
                Tag::BlockQuote(_) => {
                    flush_block(&mut blocks, &mut current_block, &mut key_counter);
                    blockquote_depth += 1;
                }
                Tag::List(start_num) => {
                    flush_block(&mut blocks, &mut current_block, &mut key_counter);
                    let list_kind = if start_num.is_some() {
                        "number"
                    } else {
                        "bullet"
                    };
                    list_stack.push(list_kind);
                }
                Tag::Item => {
                    flush_block(&mut blocks, &mut current_block, &mut key_counter);
                    let list_item = list_stack.last().copied();
                    let level = if list_item.is_some() {
                        Some(list_stack.len())
                    } else {
                        None
                    };
                    current_block = Some(PendingBlock::new("normal", list_item, level));
                }
                Tag::Strong => active_decorators.push("strong"),
                Tag::Emphasis => active_decorators.push("em"),
                Tag::Strikethrough => active_decorators.push("strike-through"),
                Tag::Link { dest_url, .. } => {
                    if pending_image.is_some() || in_table || in_code_block {
                        link_stack.push(None);
                        continue;
                    }
                    let url_str = dest_url.trim();
                    if is_allowed_link_url(url_str) {
                        let block = ensure_block(&mut current_block, blockquote_depth, &list_stack);
                        let link_key = next_key(&mut key_counter, "m");
                        block.mark_defs.push(json!({
                            "_key": link_key,
                            "_type": "link",
                            "href": url_str,
                        }));
                        link_stack.push(Some(link_key));
                    } else {
                        link_stack.push(None);
                    }
                }
                Tag::CodeBlock(kind) => {
                    flush_block(&mut blocks, &mut current_block, &mut key_counter);
                    in_code_block = true;
                    code_lang = match kind {
                        CodeBlockKind::Fenced(lang) => {
                            lang.split_whitespace().next().unwrap_or("").to_string()
                        }
                        CodeBlockKind::Indented => String::new(),
                    };
                    code_buf.clear();
                }
                Tag::Image { dest_url, .. } => {
                    pending_image = Some((dest_url.to_string(), String::new()));
                }
                Tag::Table(_) => {
                    flush_block(&mut blocks, &mut current_block, &mut key_counter);
                    in_table = true;
                    in_table_head = false;
                    table_headers.clear();
                    table_rows.clear();
                    current_row.clear();
                    current_cell.clear();
                }
                Tag::TableHead => {
                    in_table_head = true;
                    current_row.clear();
                }
                Tag::TableRow => {
                    current_row.clear();
                }
                Tag::TableCell => {
                    current_cell.clear();
                }
                _ => {}
            },
            Event::End(tag_end) => match tag_end {
                TagEnd::Paragraph => {
                    if pending_image.is_some() || in_table || in_code_block {
                        continue;
                    }
                    flush_block(&mut blocks, &mut current_block, &mut key_counter);
                }
                TagEnd::Heading(_) => {
                    flush_block(&mut blocks, &mut current_block, &mut key_counter);
                }
                TagEnd::BlockQuote(_) => {
                    flush_block(&mut blocks, &mut current_block, &mut key_counter);
                    blockquote_depth = blockquote_depth.saturating_sub(1);
                }
                TagEnd::List(_) => {
                    flush_block(&mut blocks, &mut current_block, &mut key_counter);
                    list_stack.pop();
                }
                TagEnd::Item => {
                    flush_block(&mut blocks, &mut current_block, &mut key_counter);
                }
                TagEnd::Strong => {
                    if let Some(pos) = active_decorators.iter().rposition(|d| *d == "strong") {
                        active_decorators.remove(pos);
                    }
                }
                TagEnd::Emphasis => {
                    if let Some(pos) = active_decorators.iter().rposition(|d| *d == "em") {
                        active_decorators.remove(pos);
                    }
                }
                TagEnd::Strikethrough => {
                    if let Some(pos) = active_decorators
                        .iter()
                        .rposition(|d| *d == "strike-through")
                    {
                        active_decorators.remove(pos);
                    }
                }
                TagEnd::Link => {
                    link_stack.pop();
                }
                TagEnd::CodeBlock => {
                    in_code_block = false;
                    let code_text = code_buf.trim_end_matches('\n').to_string();
                    if !code_text.is_empty() {
                        if let Some(ref code_type) = options.code_block_type {
                            let language = if code_lang.trim().is_empty() {
                                "text".to_string()
                            } else {
                                code_lang.trim().to_string()
                            };
                            blocks.push(json!({
                                "_key": next_key(&mut key_counter, "c"),
                                "_type": code_type,
                                "language": language,
                                "code": code_text,
                            }));
                        } else {
                            blocks.push(json!({
                                "_key": next_key(&mut key_counter, "b"),
                                "_type": "block",
                                "style": "normal",
                                "markDefs": [],
                                "children": [
                                    {
                                        "_key": next_key(&mut key_counter, "s"),
                                        "_type": "span",
                                        "text": code_text,
                                        "marks": ["code"],
                                    }
                                ],
                            }));
                        }
                    }
                    code_buf.clear();
                    code_lang.clear();
                }
                TagEnd::Image => {
                    if let Some((dest_url, alt_text)) = pending_image.take() {
                        let trimmed_url = dest_url.trim();
                        let trimmed_alt = alt_text.trim();
                        if let Some(asset_id) = image_asset_ids.get(trimmed_url) {
                            flush_block(&mut blocks, &mut current_block, &mut key_counter);
                            let image_type = if options.image_block_type.trim().is_empty() {
                                "image"
                            } else {
                                options.image_block_type.trim()
                            };
                            let mut img_block = json!({
                                "_key": next_key(&mut key_counter, "i"),
                                "_type": image_type,
                                "asset": {
                                    "_type": "reference",
                                    "_ref": asset_id,
                                }
                            });
                            if !trimmed_alt.is_empty() {
                                img_block["alt"] = Value::String(trimmed_alt.to_string());
                            }
                            blocks.push(img_block);
                        } else if is_allowed_link_url(trimmed_url) {
                            let block =
                                ensure_block(&mut current_block, blockquote_depth, &list_stack);
                            let link_key = next_key(&mut key_counter, "m");
                            block.mark_defs.push(json!({
                                "_key": link_key,
                                "_type": "link",
                                "href": trimmed_url,
                            }));
                            let label = if trimmed_alt.is_empty() {
                                trimmed_url.to_string()
                            } else {
                                trimmed_alt.to_string()
                            };
                            let marks =
                                current_marks(&active_decorators, &[Some(link_key)], false);
                            block.push_span(label, marks);
                        } else if !trimmed_alt.is_empty() {
                            let block =
                                ensure_block(&mut current_block, blockquote_depth, &list_stack);
                            let marks = current_marks(&active_decorators, &link_stack, false);
                            block.push_span(trimmed_alt.to_string(), marks);
                        }
                    }
                }
                TagEnd::TableCell => {
                    current_row.push(current_cell.trim().to_string());
                    current_cell.clear();
                }
                TagEnd::TableHead => {
                    in_table_head = false;
                    table_headers = std::mem::take(&mut current_row);
                }
                TagEnd::TableRow => {
                    if !in_table_head && !current_row.is_empty() {
                        table_rows.push(std::mem::take(&mut current_row));
                    }
                }
                TagEnd::Table => {
                    in_table = false;
                    if let Some(ref table_type) = options.table_block_type {
                        let mut rows_json: Vec<Value> = Vec::new();
                        if !table_headers.is_empty() {
                            rows_json.push(json!({
                                "_key": next_key(&mut key_counter, "r"),
                                "_type": "tableRow",
                                "cells": table_headers,
                            }));
                        }
                        for row in table_rows.drain(..) {
                            rows_json.push(json!({
                                "_key": next_key(&mut key_counter, "r"),
                                "_type": "tableRow",
                                "cells": row,
                            }));
                        }
                        if !rows_json.is_empty() {
                            blocks.push(json!({
                                "_key": next_key(&mut key_counter, "t"),
                                "_type": table_type,
                                "rows": rows_json,
                            }));
                        }
                    } else if !table_rows.is_empty() {
                        for row in table_rows.drain(..) {
                            let mut pb = PendingBlock::new("normal", Some("bullet"), Some(1));
                            if table_headers.len() == row.len() && !table_headers.is_empty() {
                                for (idx, (hdr, cell)) in
                                    table_headers.iter().zip(row.iter()).enumerate()
                                {
                                    if idx > 0 {
                                        pb.push_span("; ".to_string(), Vec::new());
                                    }
                                    pb.push_span(format!("{hdr}: "), vec!["strong".to_string()]);
                                    pb.push_span(cell.clone(), Vec::new());
                                }
                            } else {
                                pb.push_span(row.join(" | "), Vec::new());
                            }
                            let mut opt = Some(pb);
                            flush_block(&mut blocks, &mut opt, &mut key_counter);
                        }
                    } else if !table_headers.is_empty() {
                        let mut pb = PendingBlock::new("normal", Some("bullet"), Some(1));
                        pb.push_span(table_headers.join(" | "), Vec::new());
                        let mut opt = Some(pb);
                        flush_block(&mut blocks, &mut opt, &mut key_counter);
                    }
                    table_headers.clear();
                }
                _ => {}
            },
            Event::Text(text) => {
                if let Some((_, ref mut alt)) = pending_image {
                    alt.push_str(&text);
                } else if in_table {
                    current_cell.push_str(&text);
                } else if in_code_block {
                    code_buf.push_str(&text);
                } else {
                    let block = ensure_block(&mut current_block, blockquote_depth, &list_stack);
                    let marks = current_marks(&active_decorators, &link_stack, false);
                    block.push_span(text.to_string(), marks);
                }
            }
            Event::Code(text) => {
                if let Some((_, ref mut alt)) = pending_image {
                    alt.push_str(&text);
                } else if in_table {
                    current_cell.push_str(&text);
                } else if in_code_block {
                    code_buf.push_str(&text);
                } else {
                    let block = ensure_block(&mut current_block, blockquote_depth, &list_stack);
                    let marks = current_marks(&active_decorators, &link_stack, true);
                    block.push_span(text.to_string(), marks);
                }
            }
            Event::SoftBreak => {
                if let Some((_, ref mut alt)) = pending_image {
                    alt.push(' ');
                } else if in_table {
                    current_cell.push(' ');
                } else if in_code_block {
                    code_buf.push('\n');
                } else if let Some(ref mut block) = current_block {
                    let marks = current_marks(&active_decorators, &link_stack, false);
                    block.push_span(" ".to_string(), marks);
                }
            }
            Event::HardBreak => {
                if let Some((_, ref mut alt)) = pending_image {
                    alt.push(' ');
                } else if in_table {
                    current_cell.push(' ');
                } else if in_code_block {
                    code_buf.push('\n');
                } else {
                    let block = ensure_block(&mut current_block, blockquote_depth, &list_stack);
                    let marks = current_marks(&active_decorators, &link_stack, false);
                    block.push_span("\n".to_string(), marks);
                }
            }
            Event::TaskListMarker(checked) => {
                let block = ensure_block(&mut current_block, blockquote_depth, &list_stack);
                let marker = if checked { "[x] " } else { "[ ] " };
                block.push_span(marker.to_string(), Vec::new());
            }
            _ => {}
        }
    }

    flush_block(&mut blocks, &mut current_block, &mut key_counter);
    blocks
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::*;

    fn collect_all_keys(val: &Value, keys: &mut Vec<String>) {
        match val {
            Value::Object(map) => {
                if let Some(Value::String(k)) = map.get("_key") {
                    keys.push(k.clone());
                }
                for v in map.values() {
                    collect_all_keys(v, keys);
                }
            }
            Value::Array(arr) => {
                for v in arr {
                    collect_all_keys(v, keys);
                }
            }
            _ => {}
        }
    }

    #[test]
    fn converts_headings_paragraphs_marks_links_lists_and_blockquotes() {
        let md = "\
## API Overview

Use **bold *italic***, ~~legacy~~, and `GET /v1/contact` with [our docs](https://docs.example.com/api) or [blocked](javascript:alert(1)).

> Always verify rate limits first.

- First bullet
  - Nested bullet
- [x] Done task
- [ ] Pending task

1. Step one
2. Step two
";

        let blocks = markdown_to_portable_text(
            md,
            &HashMap::new(),
            &PortableTextOptions::default(),
        );

        assert_eq!(blocks[0]["_type"], "block");
        assert_eq!(blocks[0]["style"], "h2");
        assert_eq!(blocks[0]["children"][0]["text"], "API Overview");

        // Paragraph with marks & link
        let p = &blocks[1];
        assert_eq!(p["style"], "normal");
        let mark_defs = p["markDefs"].as_array().unwrap();
        assert_eq!(mark_defs.len(), 1, "javascript: link must be blocked");
        assert_eq!(mark_defs[0]["_type"], "link");
        assert_eq!(mark_defs[0]["href"], "https://docs.example.com/api");
        let link_key = mark_defs[0]["_key"].as_str().unwrap();

        let spans = p["children"].as_array().unwrap();
        assert!(spans.iter().any(|s| {
            s["text"] == "italic"
                && s["marks"]
                    .as_array()
                    .unwrap()
                    .contains(&Value::String("strong".into()))
                && s["marks"]
                    .as_array()
                    .unwrap()
                    .contains(&Value::String("em".into()))
        }));
        assert!(spans.iter().any(|s| {
            s["text"] == "legacy"
                && s["marks"]
                    .as_array()
                    .unwrap()
                    .contains(&Value::String("strike-through".into()))
        }));
        assert!(spans.iter().any(|s| {
            s["text"] == "GET /v1/contact"
                && s["marks"]
                    .as_array()
                    .unwrap()
                    .contains(&Value::String("code".into()))
        }));
        assert!(spans.iter().any(|s| {
            s["text"] == "our docs"
                && s["marks"]
                    .as_array()
                    .unwrap()
                    .contains(&Value::String(link_key.to_string()))
        }));

        // Blockquote
        assert_eq!(blocks[2]["style"], "blockquote");
        assert_eq!(
            blocks[2]["children"][0]["text"],
            "Always verify rate limits first."
        );

        // Nested bullet list & task list
        assert_eq!(blocks[3]["listItem"], "bullet");
        assert_eq!(blocks[3]["level"], 1);
        assert_eq!(blocks[4]["listItem"], "bullet");
        assert_eq!(blocks[4]["level"], 2);
        assert_eq!(blocks[5]["children"][0]["text"], "[x] Done task");
        assert_eq!(blocks[6]["children"][0]["text"], "[ ] Pending task");

        // Ordered list
        assert_eq!(blocks[7]["listItem"], "number");
        assert_eq!(blocks[7]["level"], 1);
        assert_eq!(blocks[8]["listItem"], "number");

        // Every _key is unique
        let mut all_keys = Vec::new();
        collect_all_keys(&Value::Array(blocks), &mut all_keys);
        let unique: HashSet<&String> = all_keys.iter().collect();
        assert_eq!(all_keys.len(), unique.len());
    }

    #[test]
    fn emits_uploaded_inline_images_and_degrades_external_images_safely() {
        let md = "\
Before image.

![Architecture diagram](https://cdn.sanity.io/images/proj123/production/diag.webp)

![External image](https://other.example.com/pic.png)

After image.
";
        let mut asset_ids = HashMap::new();
        asset_ids.insert(
            "https://cdn.sanity.io/images/proj123/production/diag.webp".to_string(),
            "image-diag-1600x900-webp".to_string(),
        );

        let default_blocks =
            markdown_to_portable_text(md, &asset_ids, &PortableTextOptions::default());
        assert_eq!(default_blocks[1]["_type"], "image");
        assert_eq!(default_blocks[1]["alt"], "Architecture diagram");
        assert_eq!(
            default_blocks[1]["asset"]["_ref"],
            "image-diag-1600x900-webp"
        );
        // External image without Sanity asset_id degrades to link block instead of broken _ref
        assert_eq!(default_blocks[2]["_type"], "block");
        assert_eq!(
            default_blocks[2]["markDefs"][0]["href"],
            "https://other.example.com/pic.png"
        );

        // Custom figure block type
        let figure_opts = PortableTextOptions {
            image_block_type: "figure".to_string(),
            ..Default::default()
        };
        let figure_blocks = markdown_to_portable_text(md, &asset_ids, &figure_opts);
        assert_eq!(figure_blocks[1]["_type"], "figure");
        assert_eq!(
            figure_blocks[1]["asset"]["_ref"],
            "image-diag-1600x900-webp"
        );
    }

    #[test]
    fn handles_code_blocks_and_gfm_tables_in_default_and_plugin_modes() {
        let md = "\
```json
{\"ok\": true}
```

| Endpoint | Credits |
| --- | --- |
| Lookup | 1 |
| Verify | 2 |
";

        // Default mode: standard Portable Text blocks only (zero plugin dependencies)
        let default_blocks =
            markdown_to_portable_text(md, &HashMap::new(), &PortableTextOptions::default());
        assert_eq!(default_blocks[0]["_type"], "block");
        assert_eq!(default_blocks[0]["children"][0]["marks"][0], "code");
        assert_eq!(default_blocks[1]["_type"], "block");
        assert_eq!(default_blocks[1]["listItem"], "bullet");
        assert_eq!(default_blocks[1]["children"][0]["text"], "Endpoint: ");
        assert_eq!(default_blocks[1]["children"][1]["text"], "Lookup; ");
        assert_eq!(default_blocks[1]["children"][2]["text"], "Credits: ");
        assert_eq!(default_blocks[1]["children"][3]["text"], "1");

        // Plugin mode: custom codeBlock + table
        let plugin_opts = PortableTextOptions {
            image_block_type: "figure".to_string(),
            code_block_type: Some("codeBlock".to_string()),
            table_block_type: Some("table".to_string()),
        };
        let plugin_blocks = markdown_to_portable_text(md, &HashMap::new(), &plugin_opts);
        assert_eq!(plugin_blocks[0]["_type"], "codeBlock");
        assert_eq!(plugin_blocks[0]["language"], "json");
        assert_eq!(plugin_blocks[0]["code"], "{\"ok\": true}");

        assert_eq!(plugin_blocks[1]["_type"], "table");
        let rows = plugin_blocks[1]["rows"].as_array().unwrap();
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[0]["_type"], "tableRow");
        assert_eq!(rows[0]["cells"], json!(["Endpoint", "Credits"]));
        assert_eq!(rows[1]["cells"], json!(["Lookup", "1"]));
        assert_eq!(rows[2]["cells"], json!(["Verify", "2"]));

        let mut all_keys = Vec::new();
        collect_all_keys(&Value::Array(plugin_blocks), &mut all_keys);
        let unique: HashSet<&String> = all_keys.iter().collect();
        assert_eq!(all_keys.len(), unique.len());
    }
}
