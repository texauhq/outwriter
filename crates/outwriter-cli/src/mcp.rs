use std::str::FromStr;

use outwriter_engine::articles::scorer::{ScoreInput, score_article};
use outwriter_engine::keywords::chat::ScheduleKeywordInput;
use outwriter_engine::models::{ArticleSubtype, ArticleType, TargetLength};
use outwriter_engine::publishers::PublishMode;
use outwriter_engine::{EngineError, OutWriterEngine};
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncWrite, AsyncWriteExt};

pub const MCP_PROTOCOL_VERSION: &str = "2024-11-05";

const PARSE_ERROR: i64 = -32700;
const INVALID_REQUEST: i64 = -32600;
const METHOD_NOT_FOUND: i64 = -32601;
const INVALID_PARAMS: i64 = -32602;

#[derive(Debug, Deserialize)]
struct SearchFactsArgs {
    product_id: String,
    #[serde(default)]
    query: String,
    #[serde(default = "default_true")]
    enabled_only: bool,
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Deserialize)]
struct ScheduleKeywordArgs {
    product_id: String,
    keyword: String,
    #[serde(alias = "date")]
    utc_scheduled_date: String,
    #[serde(default)]
    article_type: Option<String>,
    #[serde(default)]
    article_subtype: Option<String>,
    #[serde(default)]
    target_length: Option<String>,
    #[serde(default)]
    roll_overflow_to_next_day: bool,
}

#[derive(Debug, Deserialize)]
struct GenerateArticleArgs {
    scheduled_keyword_id: String,
}

#[derive(Debug, Default, Deserialize)]
struct ScoreArticleArgs {
    #[serde(default)]
    article_id: Option<String>,
    #[serde(default)]
    keyword: Option<String>,
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    slug: Option<String>,
    #[serde(default)]
    meta_description: Option<String>,
    #[serde(default, alias = "body_markdown", alias = "markdown")]
    content_markdown: Option<String>,
    #[serde(default, alias = "cover_image_alt")]
    image_alt: Option<String>,
    #[serde(default)]
    has_cover_image: Option<bool>,
    #[serde(default)]
    site_domains: Vec<String>,
    #[serde(default)]
    competitor_domains: Vec<String>,
    #[serde(default)]
    target_internal_links: Option<usize>,
    #[serde(default)]
    target_word_count_floor: Option<usize>,
}

#[derive(Debug, Deserialize)]
struct PublishArticleArgs {
    article_id: String,
    #[serde(default)]
    integration_id: Option<String>,
    #[serde(default)]
    mode: Option<String>,
}

#[derive(Debug, Deserialize)]
struct RunCitationsArgs {
    product_id: String,
    #[serde(default)]
    question_id: Option<String>,
}

pub fn mcp_tools_catalog() -> Value {
    json!([
        {
            "name": "outwriter_list_products",
            "description": "List all configured products in the local OutWriter SQLite workspace.",
            "inputSchema": {
                "type": "object",
                "properties": {},
                "additionalProperties": false
            }
        },
        {
            "name": "outwriter_search_facts",
            "description": "Search enabled Business Knowledge atomic facts for a product via SQLite FTS5.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "product_id": { "type": "string", "description": "UUIDv7 of the product." },
                    "query": { "type": "string", "description": "Search query keywords (omit or empty to list facts)." },
                    "enabled_only": { "type": "boolean", "default": true }
                },
                "required": ["product_id"]
            }
        },
        {
            "name": "outwriter_schedule_keyword",
            "description": "Schedule a keyword onto a product's Content Planner UTC calendar (up to 3 slots/day).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "product_id": { "type": "string" },
                    "keyword": { "type": "string" },
                    "utc_scheduled_date": { "type": "string", "description": "UTC date in YYYY-MM-DD format." },
                    "article_type": { "type": "string", "enum": ["guide", "list"] },
                    "article_subtype": {
                        "type": "string",
                        "enum": ["how_to", "explainer", "comparison", "reference", "roundup", "resources", "examples"]
                    },
                    "target_length": {
                        "type": "string",
                        "enum": ["auto", "short", "medium", "long", "comprehensive"]
                    },
                    "roll_overflow_to_next_day": { "type": "boolean", "default": false }
                },
                "required": ["product_id", "keyword", "utc_scheduled_date"]
            }
        },
        {
            "name": "outwriter_generate_article",
            "description": "Run OutWriter's 5-stage SERP, fact-grounded draft, no-ai-slop, fact-audit, and visual pipeline for a scheduled keyword.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "scheduled_keyword_id": { "type": "string" }
                },
                "required": ["scheduled_keyword_id"]
            }
        },
        {
            "name": "outwriter_score_article",
            "description": "Evaluate OutWriter's deterministic 14-check 100-point SEO score for a saved article_id or inline Markdown draft.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "article_id": { "type": "string", "description": "Saved article ID in SQLite (optional when scoring inline draft fields)." },
                    "keyword": { "type": "string" },
                    "title": { "type": "string" },
                    "slug": { "type": "string" },
                    "meta_description": { "type": "string" },
                    "content_markdown": { "type": "string" },
                    "image_alt": { "type": "string" },
                    "has_cover_image": { "type": "boolean" },
                    "site_domains": { "type": "array", "items": { "type": "string" } },
                    "competitor_domains": { "type": "array", "items": { "type": "string" } },
                    "target_internal_links": { "type": "integer" },
                    "target_word_count_floor": { "type": "integer" }
                }
            }
        },
        {
            "name": "outwriter_publish_article",
            "description": "Publish or update a generated article through a product's configured CMS integration (Payload CMS, Sanity CMS, Outrank webhook, WordPress, or local Markdown).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "article_id": { "type": "string" },
                    "integration_id": { "type": "string" },
                    "mode": { "type": "string", "enum": ["create", "update"], "default": "create" }
                },
                "required": ["article_id"]
            }
        },
        {
            "name": "outwriter_run_citations",
            "description": "Run 3-engine AI Citations checks (claude, codex, gemini) for buyer-intent questions and return the summary matrix.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "product_id": { "type": "string" },
                    "question_id": { "type": "string", "description": "Optional single question ID; omit to run all enabled questions." }
                },
                "required": ["product_id"]
            }
        }
    ])
}

fn jsonrpc_ok(id: Value, result: Value) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "result": result,
    })
}

fn jsonrpc_err(id: Value, code: i64, message: impl Into<String>) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "error": {
            "code": code,
            "message": message.into(),
        }
    })
}

fn mcp_tool_result(payload: &impl serde::Serialize, is_error: bool) -> Result<Value, EngineError> {
    let serialized = serde_json::to_string(payload)?;
    Ok(json!({
        "content": [
            {
                "type": "text",
                "text": serialized
            }
        ],
        "isError": is_error
    }))
}

async fn write_frame<W: AsyncWrite + Unpin>(
    writer: &mut W,
    frame: &Value,
) -> Result<(), EngineError> {
    let mut line = serde_json::to_vec(frame)?;
    line.push(b'\n');
    writer.write_all(&line).await?;
    writer.flush().await?;
    Ok(())
}

async fn dispatch_tool_call(
    engine: &OutWriterEngine,
    tool_name: &str,
    raw_args: Value,
) -> Result<Value, (i64, String)> {
    let outcome: Result<Value, EngineError> = match tool_name {
        "outwriter_list_products" => match engine.products().list().await {
            Ok(products) => mcp_tool_result(&products, false),
            Err(e) => Err(e),
        },
        "outwriter_search_facts" => {
            let args: SearchFactsArgs = serde_json::from_value(raw_args)
                .map_err(|e| (INVALID_PARAMS, format!("invalid outwriter_search_facts arguments: {e}")))?;
            match engine
                .knowledge()
                .search_facts(&args.product_id, &args.query, args.enabled_only)
                .await
            {
                Ok(facts) => mcp_tool_result(&facts, false),
                Err(e) => Err(e),
            }
        }
        "outwriter_schedule_keyword" => {
            let args: ScheduleKeywordArgs = serde_json::from_value(raw_args).map_err(|e| {
                (
                    INVALID_PARAMS,
                    format!("invalid outwriter_schedule_keyword arguments: {e}"),
                )
            })?;
            let mut item = ScheduleKeywordInput::new(&args.keyword, &args.utc_scheduled_date);
            item.roll_overflow_to_next_day = args.roll_overflow_to_next_day;
            if let Some(ref at) = args.article_type {
                item.article_type = ArticleType::from_str(at)
                    .map_err(|e| (INVALID_PARAMS, e.to_string()))?;
            }
            if let Some(ref sub) = args.article_subtype {
                item.article_subtype = ArticleSubtype::from_str(sub)
                    .map_err(|e| (INVALID_PARAMS, e.to_string()))?;
            }
            if let Some(ref tl) = args.target_length {
                item.target_length = TargetLength::from_str(tl)
                    .map_err(|e| (INVALID_PARAMS, e.to_string()))?;
            }
            match engine
                .keyword_chat()
                .schedule_keywords(&args.product_id, &[item])
                .await
            {
                Ok(batch) => mcp_tool_result(&batch, false),
                Err(e) => Err(e),
            }
        }
        "outwriter_generate_article" => {
            let args: GenerateArticleArgs = serde_json::from_value(raw_args).map_err(|e| {
                (
                    INVALID_PARAMS,
                    format!("invalid outwriter_generate_article arguments: {e}"),
                )
            })?;
            match engine
                .articles()
                .generate_for_scheduled(&args.scheduled_keyword_id, None)
                .await
            {
                Ok(article) => mcp_tool_result(&article, false),
                Err(e) => Err(e),
            }
        }
        "outwriter_score_article" => {
            let args: ScoreArticleArgs = serde_json::from_value(raw_args).map_err(|e| {
                (
                    INVALID_PARAMS,
                    format!("invalid outwriter_score_article arguments: {e}"),
                )
            })?;

            if let Some(article_id) = args.article_id.as_deref().filter(|s| !s.trim().is_empty()) {
                async {
                    let article = engine.articles().get_article(article_id).await?;
                    let product = engine.products().get(&article.product_id).await?;
                    let competitors = engine.products().list_competitors(&product.id).await?;
                    let all_products = engine.products().list().await.unwrap_or_default();
                    let mut site_urls = vec![product.website_url.clone()];
                    for p in all_products {
                        if p.id != product.id && !p.website_url.trim().is_empty() {
                            site_urls.push(p.website_url);
                        }
                    }
                    let site_refs: Vec<&str> = site_urls.iter().map(String::as_str).collect();
                    let comp_refs: Vec<&str> =
                        competitors.iter().map(|c| c.domain.as_str()).collect();
                    let has_cover =
                        article.image_url.is_some() || article.image_local_path.is_some();
                    let target_len = match article.scheduled_keyword_id.as_deref() {
                        Some(sid) => engine
                            .articles()
                            .get_scheduled_keyword(sid)
                            .await
                            .map(|sk| sk.target_length)
                            .unwrap_or(TargetLength::Auto),
                        None => TargetLength::Auto,
                    };

                    let report = score_article(&ScoreInput {
                        keyword: args.keyword.as_deref().unwrap_or(&article.keyword),
                        title: args.title.as_deref().unwrap_or(&article.title),
                        slug: args.slug.as_deref().unwrap_or(&article.slug),
                        meta_description: args
                            .meta_description
                            .as_deref()
                            .unwrap_or(&article.meta_description),
                        body_markdown: args
                            .content_markdown
                            .as_deref()
                            .unwrap_or(&article.content_markdown),
                        cover_image_alt: Some(
                            args.image_alt.as_deref().unwrap_or(&article.image_alt),
                        ),
                        has_cover_image: args.has_cover_image.unwrap_or(has_cover),
                        site_domains: &site_refs,
                        competitor_domains: &comp_refs,
                        target_internal_links: args.target_internal_links.unwrap_or_else(|| {
                            usize::try_from(product.internal_links_count.max(0)).unwrap_or(3)
                        }),
                        target_word_count_floor: args
                            .target_word_count_floor
                            .unwrap_or_else(|| ScoreInput::word_floor_for(target_len)),
                    });
                    mcp_tool_result(&report, false)
                }
                .await
            } else {
                let keyword = args.keyword.as_deref().unwrap_or("");
                let title = args.title.as_deref().unwrap_or("");
                let body = args.content_markdown.as_deref().unwrap_or("");
                if keyword.trim().is_empty() && title.trim().is_empty() && body.trim().is_empty() {
                    return Err((
                        INVALID_PARAMS,
                        "outwriter_score_article requires either `article_id` or inline draft fields (`keyword`, `title`, `content_markdown`)"
                            .to_string(),
                    ));
                }
                let site_refs: Vec<&str> = args.site_domains.iter().map(String::as_str).collect();
                let comp_refs: Vec<&str> =
                    args.competitor_domains.iter().map(String::as_str).collect();
                let has_cover = args
                    .has_cover_image
                    .unwrap_or_else(|| args.image_alt.as_deref().is_some_and(|s| !s.trim().is_empty()));

                let report = score_article(&ScoreInput {
                    keyword,
                    title,
                    slug: args.slug.as_deref().unwrap_or(""),
                    meta_description: args.meta_description.as_deref().unwrap_or(""),
                    body_markdown: body,
                    cover_image_alt: args.image_alt.as_deref(),
                    has_cover_image: has_cover,
                    site_domains: &site_refs,
                    competitor_domains: &comp_refs,
                    target_internal_links: args.target_internal_links.unwrap_or(3),
                    target_word_count_floor: args.target_word_count_floor.unwrap_or(1500),
                });
                mcp_tool_result(&report, false)
            }
        }
        "outwriter_publish_article" => {
            let args: PublishArticleArgs = serde_json::from_value(raw_args).map_err(|e| {
                (
                    INVALID_PARAMS,
                    format!("invalid outwriter_publish_article arguments: {e}"),
                )
            })?;
            let mode = match args.mode.as_deref() {
                Some(m) if !m.trim().is_empty() => {
                    PublishMode::from_str(m).map_err(|e| (INVALID_PARAMS, e.to_string()))?
                }
                _ => PublishMode::Create,
            };
            match engine
                .publishers()
                .publish_article(&args.article_id, args.integration_id.as_deref(), mode)
                .await
            {
                Ok(receipt) => mcp_tool_result(&receipt, false),
                Err(e) => Err(e),
            }
        }
        "outwriter_run_citations" => {
            let args: RunCitationsArgs = serde_json::from_value(raw_args).map_err(|e| {
                (
                    INVALID_PARAMS,
                    format!("invalid outwriter_run_citations arguments: {e}"),
                )
            })?;
            async {
                let runs =
                    if let Some(qid) = args.question_id.as_deref().filter(|s| !s.trim().is_empty())
                    {
                        engine.citations().run_question_across_engines(qid).await?
                    } else {
                        engine
                            .citations()
                            .run_all_three_engines(&args.product_id)
                            .await?
                    };
                let matrix = engine.citations().summary_matrix(&args.product_id).await?;
                mcp_tool_result(&json!({ "runs": runs, "matrix": matrix }), false)
            }
            .await
        }
        other => {
            return Err((INVALID_PARAMS, format!("unknown MCP tool: {other}")));
        }
    };

    match outcome {
        Ok(val) => Ok(val),
        Err(err) => mcp_tool_result(&json!({ "error": err.to_string() }), true)
            .map_err(|e| (INVALID_PARAMS, e.to_string())),
    }
}

pub async fn serve_mcp_io<R, W>(
    engine: OutWriterEngine,
    reader: R,
    mut writer: W,
) -> Result<(), EngineError>
where
    R: AsyncBufRead + Unpin,
    W: AsyncWrite + Unpin,
{
    let mut lines = reader.lines();

    while let Some(raw_line) = lines.next_line().await? {
        let trimmed = raw_line.trim();
        if trimmed.is_empty() {
            continue;
        }

        let msg: Value = match serde_json::from_str(trimmed) {
            Ok(v) => v,
            Err(err) => {
                let resp = jsonrpc_err(Value::Null, PARSE_ERROR, format!("parse error: {err}"));
                write_frame(&mut writer, &resp).await?;
                continue;
            }
        };

        let Some(obj) = msg.as_object() else {
            let resp = jsonrpc_err(
                Value::Null,
                INVALID_REQUEST,
                "JSON-RPC payload must be a JSON object",
            );
            write_frame(&mut writer, &resp).await?;
            continue;
        };

        let id_opt = obj.get("id").cloned();

        if obj.get("jsonrpc").and_then(Value::as_str) != Some("2.0") {
            let resp = jsonrpc_err(
                id_opt.unwrap_or(Value::Null),
                INVALID_REQUEST,
                "expected jsonrpc version '2.0'",
            );
            write_frame(&mut writer, &resp).await?;
            continue;
        }

        let Some(method) = obj.get("method").and_then(Value::as_str) else {
            let resp = jsonrpc_err(
                id_opt.unwrap_or(Value::Null),
                INVALID_REQUEST,
                "missing string 'method' field",
            );
            write_frame(&mut writer, &resp).await?;
            continue;
        };

        let params = obj.get("params").cloned().unwrap_or_else(|| json!({}));

        // JSON-RPC 2.0 notifications omit `id` and MUST NOT receive a response frame
        let Some(id) = id_opt else {
            continue;
        };

        let response = match method {
            "initialize" => {
                let requested_version = params
                    .get("protocolVersion")
                    .and_then(Value::as_str)
                    .unwrap_or(MCP_PROTOCOL_VERSION);
                let negotiated = match requested_version {
                    "2024-11-05" | "2025-03-26" => requested_version,
                    _ => MCP_PROTOCOL_VERSION,
                };
                jsonrpc_ok(
                    id,
                    json!({
                        "protocolVersion": negotiated,
                        "capabilities": {
                            "tools": {
                                "listChanged": false
                            }
                        },
                        "serverInfo": {
                            "name": "outwriter",
                            "version": env!("CARGO_PKG_VERSION")
                        }
                    }),
                )
            }
            "ping" => jsonrpc_ok(id, json!({})),
            "tools/list" => jsonrpc_ok(
                id,
                json!({
                    "tools": mcp_tools_catalog()
                }),
            ),
            "tools/call" => {
                let Some(tool_name) = params.get("name").and_then(Value::as_str) else {
                    let resp = jsonrpc_err(
                        id,
                        INVALID_PARAMS,
                        "tools/call requires string 'params.name'",
                    );
                    write_frame(&mut writer, &resp).await?;
                    continue;
                };
                let arguments = params
                    .get("arguments")
                    .cloned()
                    .unwrap_or_else(|| json!({}));

                match dispatch_tool_call(&engine, tool_name, arguments).await {
                    Ok(call_result) => jsonrpc_ok(id, call_result),
                    Err((code, err_msg)) => jsonrpc_err(id, code, err_msg),
                }
            }
            other if other.starts_with("notifications/") => jsonrpc_ok(id, json!({})),
            other => jsonrpc_err(id, METHOD_NOT_FOUND, format!("method not found: {other}")),
        };

        write_frame(&mut writer, &response).await?;
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;
    use std::sync::Arc;

    use async_trait::async_trait;
    use outwriter_engine::db::init_pool;
    use outwriter_engine::keywords::links::ManualLinkTargetInput;
    use outwriter_engine::models::{
        FactCategory, Integration, IntegrationKind, Product, new_uuid_v7, now_utc_iso,
    };
    use outwriter_engine::providers::assets::LocalAssetStore;
    use outwriter_engine::providers::cli::{
        CliKind, CliRequest, CliResponse, CliRunner, CliStreamEvent, StageRole,
    };
    use outwriter_engine::secrets::Vault;
    use serde_json::{Value, json};
    use tokio::sync::mpsc;

    use super::*;

    struct McpMockCli;

    #[async_trait]
    impl CliRunner for McpMockCli {
        async fn run(&self, req: CliRequest) -> Result<CliResponse, EngineError> {
            match req.role {
                StageRole::SerpResearch => {
                    if req.prompt.contains("buyer") || req.prompt.contains("What are the best") {
                        return Ok(CliResponse {
                            provider: CliKind::Claude,
                            text: "AcmeAPI (https://acmeapi.example) and Apollo are top B2B enrichment APIs; see https://g2.com/categories/data-enrichment for benchmarks.".to_string(),
                            duration_ms: 10,
                        });
                    }
                    Ok(CliResponse {
                        provider: CliKind::Gemini,
                        text: "SERP intent brief for contact enrichment api.".to_string(),
                        duration_ms: 10,
                    })
                }
                StageRole::SvgDesigner => Ok(CliResponse {
                    provider: CliKind::Claude,
                    text: r##"<svg viewBox="0 0 400 400"><circle cx="200" cy="200" r="120" fill="#4a3fd6"/></svg>"##.to_string(),
                    duration_ms: 5,
                }),
                StageRole::FactAuditor => Ok(CliResponse {
                    provider: CliKind::Codex,
                    text: r#"{"passed":true,"violations":[]}"#.to_string(),
                    duration_ms: 5,
                }),
                StageRole::ArticleDraft => {
                    if req.prompt.contains("Stage 2 (Grounded Outline") {
                        return Ok(CliResponse {
                            provider: CliKind::Claude,
                            text: "## Outline\n1. Overview\n2. Benchmarks".to_string(),
                            duration_ms: 8,
                        });
                    }
                    let filler = "Production contact enrichment pipelines validate schema fields, latency budgets, webhook retries, and provenance metadata across B2B GTM systems.";
                    let sec = std::iter::repeat_n(filler, 16).collect::<Vec<_>>().join(" ");
                    let body = format!(
                        "## How contact enrichment api Works\n\n\
                         Teams use contact enrichment api with [Webhooks](https://acmeapi.example/docs/webhooks), [Pricing](https://acmeapi.example/pricing), and [Batch](https://acmeapi.example/docs/batch). \
                         Standards at [RFC 9110](https://www.rfc-editor.org/rfc/rfc9110) and [MDN](https://developer.mozilla.org/en-US/docs/Web/HTTP). {sec}\n\n\
                         ## Field Coverage and Provenance\n\n{sec}\n\n\
                         ## Credit Economics and SLA\n\n{sec}\n\n\
                         ## Webhook Retry Architecture\n\n{sec}\n\n\
                         ## Implementation Checklist\n\n{sec}"
                    );
                    Ok(CliResponse {
                        provider: CliKind::Claude,
                        text: json!({
                            "title": "contact enrichment api: Complete Engineering Guide",
                            "slug": "contact-enrichment-api",
                            "meta_description": "Learn how contact enrichment api pipelines handle field verification, credit pricing, and webhook idempotency for B2B engineering teams.",
                            "tags": ["enrichment", "api"],
                            "image_alt": "contact enrichment api architecture diagram",
                            "body_markdown": body,
                            "youtube_video_id": null,
                            "infographic_spec": null
                        })
                        .to_string(),
                        duration_ms: 15,
                    })
                }
                StageRole::SlopEditor => {
                    let start = req.prompt.find('{').unwrap_or(0);
                    let end = req.prompt.rfind('}').map(|i| i + 1).unwrap_or(req.prompt.len());
                    Ok(CliResponse {
                        provider: CliKind::Claude,
                        text: req.prompt[start..end].to_string(),
                        duration_ms: 8,
                    })
                }
                other => Err(EngineError::External(format!("unexpected role: {other}"))),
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

    #[tokio::test]
    async fn mcp_server_answers_initialize_tools_list_and_score_article_call() {
        let dir = tempfile::tempdir().unwrap();
        let pool = init_pool(&dir.path().join("mcp.db")).await.unwrap();
        let vault = Vault::new_file(dir.path().join("secrets.vault"), b"mcp-key");
        let engine = OutWriterEngine::new(pool, vault);

        let requests = [
            json!({
                "jsonrpc": "2.0",
                "id": 1,
                "method": "initialize",
                "params": {
                    "protocolVersion": "2024-11-05",
                    "capabilities": {},
                    "clientInfo": { "name": "test-client", "version": "1.0.0" }
                }
            }),
            json!({
                "jsonrpc": "2.0",
                "method": "notifications/initialized"
            }),
            json!({
                "jsonrpc": "2.0",
                "id": 2,
                "method": "tools/list",
                "params": {}
            }),
            json!({
                "jsonrpc": "2.0",
                "id": "call-score-1",
                "method": "tools/call",
                "params": {
                    "name": "outwriter_score_article",
                    "arguments": {
                        "keyword": "contact enrichment api",
                        "title": "Contact Enrichment API: Complete Architecture Guide",
                        "slug": "contact-enrichment-api",
                        "meta_description": "Compare contact enrichment API fields, webhook retry patterns, and latency benchmarks for modern B2B GTM engineering pipelines.",
                        "content_markdown": "## How Contact Enrichment API Works\n\nModern teams connect a contact enrichment api to [Webhooks](https://acmeapi.example/docs/webhooks) and [RFC 9110](https://www.rfc-editor.org/rfc/rfc9110).",
                        "image_alt": "Contact enrichment API cover diagram",
                        "site_domains": ["acmeapi.example"]
                    }
                }
            }),
        ];

        let input_lines = requests
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join("\n")
            + "\n";

        let mut output = Vec::new();
        serve_mcp_io(engine, Cursor::new(input_lines.into_bytes()), &mut output)
            .await
            .unwrap();

        let out_str = String::from_utf8(output).unwrap();
        let resp_lines: Vec<Value> = out_str
            .lines()
            .filter(|l| !l.trim().is_empty())
            .map(|l| serde_json::from_str(l).expect("every stdout line must be valid JSON-RPC"))
            .collect();

        assert_eq!(resp_lines.len(), 3);

        assert_eq!(resp_lines[0]["jsonrpc"], "2.0");
        assert_eq!(resp_lines[0]["id"], 1);
        assert_eq!(resp_lines[0]["result"]["serverInfo"]["name"], "outwriter");
        assert!(resp_lines[0]["result"]["capabilities"]["tools"].is_object());

        assert_eq!(resp_lines[1]["id"], 2);
        let tools = resp_lines[1]["result"]["tools"].as_array().unwrap();
        let tool_names: Vec<&str> = tools
            .iter()
            .map(|t| t["name"].as_str().unwrap())
            .collect();
        for expected in [
            "outwriter_list_products",
            "outwriter_search_facts",
            "outwriter_schedule_keyword",
            "outwriter_generate_article",
            "outwriter_score_article",
            "outwriter_publish_article",
            "outwriter_run_citations",
        ] {
            assert!(
                tool_names.contains(&expected),
                "missing required MCP tool {expected} in {tool_names:?}"
            );
        }

        assert_eq!(resp_lines[2]["id"], "call-score-1");
        assert_eq!(resp_lines[2]["result"]["isError"], false);
        let score_text = resp_lines[2]["result"]["content"][0]["text"]
            .as_str()
            .unwrap();
        let score_report: Value = serde_json::from_str(score_text).unwrap();
        assert_eq!(score_report["checks"].as_array().unwrap().len(), 14);
        assert!(score_report["score"].as_u64().unwrap() > 0);
    }

    #[tokio::test]
    async fn mcp_server_executes_all_seven_stateful_tools_end_to_end() {
        let dir = tempfile::tempdir().unwrap();
        let pool = init_pool(&dir.path().join("mcp-full.db")).await.unwrap();
        let vault = Vault::new_file(dir.path().join("secrets.vault"), b"mcp-full-key");
        let assets = Arc::new(LocalAssetStore::new(
            dir.path().join("assets"),
            "https://assets.acmeapi.example/blog",
        ));
        let engine = OutWriterEngine::new(pool, vault)
            .with_cli_runner(Arc::new(McpMockCli))
            .with_asset_store(assets);

        let mut product = Product::new_default("AcmeAPI", "https://acmeapi.example");
        product.infographics_enabled = false;
        engine.products().create(&product).await.unwrap();

        engine
            .knowledge()
            .upsert_manual_fact(
                &product.id,
                None,
                FactCategory::OfferPrices,
                "Company enrichment endpoint costs 1 credit per lookup.",
                true,
            )
            .await
            .unwrap();
        engine
            .knowledge()
            .upsert_manual_fact(
                &product.id,
                None,
                FactCategory::Founder,
                "Founded in 2024 by distributed systems engineers.",
                true,
            )
            .await
            .unwrap();

        for (url, title) in [
            ("https://acmeapi.example/docs/webhooks", "Webhooks"),
            ("https://acmeapi.example/pricing", "Pricing"),
            ("https://acmeapi.example/docs/batch", "Batch"),
        ] {
            engine
                .link_targets()
                .upsert_manual(ManualLinkTargetInput {
                    id: None,
                    product_id: product.id.clone(),
                    url: url.to_string(),
                    title: Some(title.to_string()),
                    anchor_texts: vec![title.to_string()],
                    is_prioritized: true,
                })
                .await
                .unwrap();
        }

        let md_dir = dir.path().join("published-md");
        let integration = Integration {
            id: new_uuid_v7(),
            product_id: product.id.clone(),
            name: "Local Markdown".to_string(),
            kind: IntegrationKind::LocalMarkdown,
            config_json: json!({ "output_dir": md_dir }).to_string(),
            secret_ref: None,
            handles_updates: true,
            is_default: true,
            created_at: now_utc_iso(),
            updated_at: now_utc_iso(),
        };
        engine
            .publishers()
            .upsert_integration(&integration, None)
            .await
            .unwrap();

        engine
            .citations()
            .add_question(
                &product.id,
                "What are the best B2B contact enrichment APIs?",
                Some("RevOps"),
            )
            .await
            .unwrap();

        let call_mcp = |eng: OutWriterEngine, req: Value| async move {
            let line = format!("{req}\n");
            let mut out = Vec::new();
            serve_mcp_io(eng, Cursor::new(line.into_bytes()), &mut out)
                .await
                .unwrap();
            let resp: Value = serde_json::from_slice(&out).unwrap();
            assert_eq!(resp["result"]["isError"], false, "MCP error: {resp}");
            let text = resp["result"]["content"][0]["text"].as_str().unwrap();
            serde_json::from_str::<Value>(text).unwrap()
        };

        let products_val = call_mcp(
            engine.clone(),
            json!({
                "jsonrpc": "2.0",
                "id": 1,
                "method": "tools/call",
                "params": { "name": "outwriter_list_products", "arguments": {} }
            }),
        )
        .await;
        assert_eq!(products_val.as_array().unwrap().len(), 1);

        let facts_val = call_mcp(
            engine.clone(),
            json!({
                "jsonrpc": "2.0",
                "id": 2,
                "method": "tools/call",
                "params": {
                    "name": "outwriter_search_facts",
                    "arguments": { "product_id": product.id, "query": "credit lookup" }
                }
            }),
        )
        .await;
        let facts_arr = facts_val.as_array().unwrap();
        assert_eq!(facts_arr.len(), 1);
        assert!(
            facts_arr[0]["claim_text"]
                .as_str()
                .unwrap()
                .contains("1 credit")
        );

        let sched_val = call_mcp(
            engine.clone(),
            json!({
                "jsonrpc": "2.0",
                "id": 3,
                "method": "tools/call",
                "params": {
                    "name": "outwriter_schedule_keyword",
                    "arguments": {
                        "product_id": product.id,
                        "keyword": "contact enrichment api",
                        "utc_scheduled_date": "2026-12-28"
                    }
                }
            }),
        )
        .await;
        let scheduled_id = sched_val["scheduled"][0]["id"].as_str().unwrap().to_string();

        let article_val = call_mcp(
            engine.clone(),
            json!({
                "jsonrpc": "2.0",
                "id": 4,
                "method": "tools/call",
                "params": {
                    "name": "outwriter_generate_article",
                    "arguments": { "scheduled_keyword_id": scheduled_id }
                }
            }),
        )
        .await;
        let article_id = article_val["id"].as_str().unwrap().to_string();

        let db_score_val = call_mcp(
            engine.clone(),
            json!({
                "jsonrpc": "2.0",
                "id": 5,
                "method": "tools/call",
                "params": {
                    "name": "outwriter_score_article",
                    "arguments": { "article_id": article_id }
                }
            }),
        )
        .await;
        assert!(db_score_val["score"].as_u64().unwrap() >= 80);

        let receipt_val = call_mcp(
            engine.clone(),
            json!({
                "jsonrpc": "2.0",
                "id": 6,
                "method": "tools/call",
                "params": {
                    "name": "outwriter_publish_article",
                    "arguments": { "article_id": article_id }
                }
            }),
        )
        .await;
        assert_eq!(receipt_val["integration_kind"], "local_markdown");

        let citations_val = call_mcp(
            engine.clone(),
            json!({
                "jsonrpc": "2.0",
                "id": 7,
                "method": "tools/call",
                "params": {
                    "name": "outwriter_run_citations",
                    "arguments": { "product_id": product.id }
                }
            }),
        )
        .await;
        assert_eq!(citations_val["runs"].as_array().unwrap().len(), 3);
        assert_eq!(citations_val["matrix"]["total_questions"], 1);
    }
}
