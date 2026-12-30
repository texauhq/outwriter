#![allow(clippy::double_must_use)]

use std::process::Stdio;
use std::sync::Arc;

use async_trait::async_trait;
use clap::Parser;
use outwriter_cli::{Cli, execute_cli_to_string};
use outwriter_engine::db::init_pool;
use outwriter_engine::keywords::links::ManualLinkTargetInput;
use outwriter_engine::models::{Product, now_utc_iso};
use outwriter_engine::providers::assets::LocalAssetStore;
use outwriter_engine::providers::cli::{
    CliKind, CliRequest, CliResponse, CliRunner, CliStreamEvent, StageRole,
};
use outwriter_engine::secrets::Vault;
use outwriter_engine::sqlx;
use outwriter_engine::{EngineError, OutWriterEngine};
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::Command;
use tokio::sync::mpsc;

struct FullCliMockRunner;

#[async_trait]
impl CliRunner for FullCliMockRunner {
    async fn run(&self, req: CliRequest) -> Result<CliResponse, EngineError> {
        match req.role {
            StageRole::FactExtraction => Ok(CliResponse {
                provider: CliKind::Codex,
                text: json!([
                    {
                        "category": "offer_prices",
                        "claim_text": "Batch enrichment costs 1 credit per verified record."
                    }
                ])
                .to_string(),
                duration_ms: 8,
            }),
            StageRole::KeywordChat => Ok(CliResponse {
                provider: CliKind::Claude,
                text: "Here are strong alternatives keywords.\n```outwriter-tool\n{\"tool\":\"discover_keywords\",\"keywords\":[{\"keyword\":\"apollo alternatives\",\"article_type\":\"list\",\"article_subtype\":\"roundup\"}]}\n```".to_string(),
                duration_ms: 10,
            }),
            StageRole::SerpResearch => Ok(CliResponse {
                provider: CliKind::Gemini,
                text: "AcmeAPI (https://acmeapi.example) is cited alongside https://g2.com/categories/enrichment.".to_string(),
                duration_ms: 8,
            }),
            StageRole::SvgDesigner => Ok(CliResponse {
                provider: CliKind::Claude,
                text: r##"<svg viewBox="0 0 400 400"><circle cx="200" cy="200" r="100" fill="#4a3fd6"/></svg>"##.to_string(),
                duration_ms: 5,
            }),
            StageRole::FactAuditor => Ok(CliResponse {
                provider: CliKind::Codex,
                text: r#"{"passed":true,"violations":[]}"#.to_string(),
                duration_ms: 5,
            }),
            StageRole::ArticleDraft => {
                if req.prompt.contains("RewriteBrief") {
                    return Ok(CliResponse {
                        provider: CliKind::Claude,
                        text: json!({
                            "target_keyword": "waterfall enrichment",
                            "secondary_queries": ["b2b enrichment"],
                            "diagnosis": "Low CTR title; add credit table.",
                            "recommended_title": "Waterfall Enrichment: Latency and Credit Guide",
                            "recommended_meta_description": "Compare waterfall enrichment credit pricing, schema fields, and webhook retry patterns for B2B engineering stacks.",
                            "sections_to_add_or_expand": ["Credit table"],
                            "sections_to_tighten_or_remove": [],
                            "fact_grounding_notes": ["1 credit per verified record"],
                            "cta_and_internal_link_plan": "Link to /pricing"
                        })
                        .to_string(),
                        duration_ms: 10,
                    });
                }
                if req.prompt.contains("rewriting an existing blog post") {
                    return Ok(CliResponse {
                        provider: CliKind::Claude,
                        text: json!({
                            "title": "Waterfall Enrichment: Latency and Credit Guide",
                            "meta_description": "Compare waterfall enrichment credit pricing, schema fields, and webhook retry patterns for B2B engineering stacks.",
                            "content_markdown": "## Waterfall Enrichment Architecture\n\nBatch enrichment costs 1 credit per verified record."
                        })
                        .to_string(),
                        duration_ms: 10,
                    });
                }
                if req.prompt.contains("Stage 2 (Grounded Outline") {
                    return Ok(CliResponse {
                        provider: CliKind::Claude,
                        text: "## Outline\n1. Overview\n2. Credits".to_string(),
                        duration_ms: 6,
                    });
                }

                let filler = "Engineering teams benchmark enrichment latency, schema validation, webhook retries, and credit predictability across production B2B pipelines.";
                let sec = std::iter::repeat_n(filler, 17).collect::<Vec<_>>().join(" ");
                let body = format!(
                    "## How contact enrichment api Works\n\n\
                     Teams integrate contact enrichment api using [Webhooks](https://acmeapi.example/docs/webhooks), [Pricing](https://acmeapi.example/pricing), and [Batch](https://acmeapi.example/docs/batch). \
                     Protocol references include [RFC 9110](https://www.rfc-editor.org/rfc/rfc9110) and [MDN HTTP](https://developer.mozilla.org/en-US/docs/Web/HTTP). {sec}\n\n\
                     ## Schema Determinism\n\n{sec}\n\n\
                     ## Credit Economics\n\n{sec}\n\n\
                     ## Webhook Retries\n\n{sec}\n\n\
                     ## Production Rollout\n\n{sec}"
                );
                Ok(CliResponse {
                    provider: CliKind::Claude,
                    text: json!({
                        "title": "contact enrichment api: Architecture and Benchmarks",
                        "slug": "contact-enrichment-api",
                        "meta_description": "Compare contact enrichment api latency, schema determinism, credit costs, and webhook retry architecture for modern B2B GTM teams.",
                        "tags": ["api", "enrichment"],
                        "image_alt": "contact enrichment api architecture diagram",
                        "body_markdown": body,
                        "youtube_video_id": null,
                        "infographic_spec": null
                    })
                    .to_string(),
                    duration_ms: 12,
                })
            }
            StageRole::SlopEditor => {
                let start = req.prompt.find('{').unwrap_or(0);
                let end = req.prompt.rfind('}').map(|i| i + 1).unwrap_or(req.prompt.len());
                Ok(CliResponse {
                    provider: CliKind::Claude,
                    text: req.prompt[start..end].to_string(),
                    duration_ms: 6,
                })
            }
        }
    }

    async fn stream(
        &self,
        req: CliRequest,
        tx: mpsc::Sender<CliStreamEvent>,
    ) -> Result<CliResponse, EngineError> {
        let resp = self.run(req).await?;
        let _ = tx.send(CliStreamEvent::Token(resp.text.clone())).await;
        let _ = tx.send(CliStreamEvent::Done(resp.clone())).await;
        Ok(resp)
    }
}

#[tokio::test]
async fn compiled_outwriter_binary_serves_clean_jsonrpc_mcp_over_stdio_pipes() {
    let dir = tempfile::tempdir().unwrap();
    let bin = env!("CARGO_BIN_EXE_outwriter");

    // First create a product via the real CLI binary
    let create_status = Command::new(bin)
        .args([
            "--data-dir",
            dir.path().to_str().unwrap(),
            "--json",
            "products",
            "create",
            "--name",
            "Northstar",
            "--website-url",
            "https://northstar.example",
        ])
        .output()
        .await
        .unwrap();
    assert!(create_status.status.success());
    let created_prod: Value = serde_json::from_slice(&create_status.stdout).unwrap();
    assert_eq!(created_prod["name"], "Northstar");

    // Spawn `outwriter mcp` over real child stdin/stdout pipes
    let mut child = Command::new(bin)
        .args(["--data-dir", dir.path().to_str().unwrap(), "mcp"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();

    let mut stdin = child.stdin.take().unwrap();
    let stdout = child.stdout.take().unwrap();
    let mut lines = BufReader::new(stdout).lines();

    // 1. initialize + notification + ping + tools/call(outwriter_list_products) + unknown method
    let frames = [
        json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2024-11-05"}}).to_string(),
        json!({"jsonrpc":"2.0","method":"notifications/initialized"}).to_string(),
        json!({"jsonrpc":"2.0","id":2,"method":"ping"}).to_string(),
        json!({"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"outwriter_list_products","arguments":{}}}).to_string(),
        json!({"jsonrpc":"2.0","id":4,"method":"unknown/method"}).to_string(),
        "not-valid-json".to_string(),
    ];

    for frame in frames {
        stdin.write_all(frame.as_bytes()).await.unwrap();
        stdin.write_all(b"\n").await.unwrap();
    }
    stdin.flush().await.unwrap();
    drop(stdin);

    let mut responses = Vec::new();
    while let Some(line) = lines.next_line().await.unwrap() {
        responses.push(serde_json::from_str::<Value>(&line).expect("strict JSON-RPC stdout line"));
    }

    let status = child.wait().await.unwrap();
    assert!(status.success());

    // 5 responses (notification produced 0 lines!)
    assert_eq!(responses.len(), 5);
    assert_eq!(responses[0]["id"], 1);
    assert_eq!(responses[0]["result"]["serverInfo"]["name"], "outwriter");
    assert_eq!(responses[1]["id"], 2);
    assert_eq!(responses[1]["result"], json!({}));

    assert_eq!(responses[2]["id"], 3);
    let listed: Value =
        serde_json::from_str(responses[2]["result"]["content"][0]["text"].as_str().unwrap())
            .unwrap();
    assert_eq!(listed[0]["name"], "Northstar");

    assert_eq!(responses[3]["id"], 4);
    assert_eq!(responses[3]["error"]["code"], -32601);

    assert_eq!(responses[4]["error"]["code"], -32700);
}

#[tokio::test]
async fn cli_pipeline_subcommands_cover_ingest_chat_articles_improvements_citations_and_doctor_probe()
{
    let dir = tempfile::tempdir().unwrap();
    let data_dir = dir.path().to_str().unwrap();
    let pool = init_pool(&dir.path().join("outwriter.db")).await.unwrap();
    let vault = Vault::new_file(dir.path().join("secrets.vault"), b"cli-int-key");
    let assets = Arc::new(LocalAssetStore::new(
        dir.path().join("assets"),
        "https://assets.acmeapi.example/blog",
    ));
    let engine = OutWriterEngine::new(pool.clone(), vault)
        .with_cli_runner(Arc::new(FullCliMockRunner))
        .with_asset_store(assets);

    let mut product = Product::new_default("AcmeAPI", "https://acmeapi.example");
    product.infographics_enabled = false;
    engine.products().create(&product).await.unwrap();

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

    let run_cmd = |args: &[&str]| {
        let eng = engine.clone();
        let argv: Vec<String> = args.iter().map(|s| (*s).to_string()).collect();
        async move {
            let cli = Cli::try_parse_from(argv).unwrap();
            let out = execute_cli_to_string(cli, Some(eng)).await.unwrap();
            serde_json::from_str::<Value>(&out).unwrap()
        }
    };

    // 1. knowledge ingest (pasted_text)
    let ingest_val = run_cmd(&[
        "outwriter",
        "--data-dir",
        data_dir,
        "--json",
        "knowledge",
        "ingest",
        "--product-id",
        &product.id,
        "--source-type",
        "pasted_text",
        "--title",
        "Pricing Sheet",
        "--text",
        "Batch enrichment costs 1 credit per verified record.",
    ])
    .await;
    assert_eq!(ingest_val["facts_added"], 1);

    // 2. keywords chat + stored
    let chat_val = run_cmd(&[
        "outwriter",
        "--data-dir",
        data_dir,
        "--json",
        "keywords",
        "chat",
        "--product-id",
        &product.id,
        "--playbook",
        "alternatives",
    ])
    .await;
    assert_eq!(chat_val["discovered_keywords"].as_array().unwrap().len(), 1);

    let stored_val = run_cmd(&[
        "outwriter",
        "--data-dir",
        data_dir,
        "--json",
        "keywords",
        "stored",
        "--product-id",
        &product.id,
    ])
    .await;
    assert_eq!(stored_val.as_array().unwrap().len(), 1);

    // 3. keywords schedule -> articles generate -> articles score --article-id -> articles publish
    let sched_val = run_cmd(&[
        "outwriter",
        "--data-dir",
        data_dir,
        "--json",
        "keywords",
        "schedule",
        "--product-id",
        &product.id,
        "--keyword",
        "contact enrichment api",
        "--date",
        "2026-12-28",
    ])
    .await;
    let sched_id = sched_val["scheduled"][0]["id"].as_str().unwrap();

    let gen_val = run_cmd(&[
        "outwriter",
        "--data-dir",
        data_dir,
        "--json",
        "articles",
        "generate",
        sched_id,
    ])
    .await;
    let article_id = gen_val["id"].as_str().unwrap();

    let score_val = run_cmd(&[
        "outwriter",
        "--data-dir",
        data_dir,
        "--json",
        "articles",
        "score",
        "--article-id",
        article_id,
    ])
    .await;
    assert!(score_val["score"].as_u64().unwrap() >= 80);

    let md_dir = dir.path().join("published");
    run_cmd(&[
        "outwriter",
        "--data-dir",
        data_dir,
        "--json",
        "integrations",
        "upsert",
        "--product-id",
        &product.id,
        "--name",
        "Local MD",
        "--kind",
        "local_markdown",
        "--config-json",
        &json!({ "output_dir": md_dir }).to_string(),
        "--default",
    ])
    .await;

    let pub_val = run_cmd(&[
        "outwriter",
        "--data-dir",
        data_dir,
        "--json",
        "articles",
        "publish",
        article_id,
    ])
    .await;
    assert_eq!(pub_val["integration_kind"], "local_markdown");

    // 4. improvements discover -> brief -> rewrite -> approve (against local_markdown!)
    sqlx::query(
        "INSERT INTO gsc_page_metrics (
            product_id, page_url, clicks, impressions, ctr, avg_position, top_queries_json, synced_at
        ) VALUES (?, 'https://acmeapi.example/blog/contact-enrichment-api', 10, 2000, 0.005, 6.2, '[]', ?)",
    )
    .bind(&product.id)
    .bind(now_utc_iso())
    .execute(&pool)
    .await
    .unwrap();

    let disc_val = run_cmd(&[
        "outwriter",
        "--data-dir",
        data_dir,
        "--json",
        "improvements",
        "discover",
        "--product-id",
        &product.id,
    ])
    .await;
    let task_id = disc_val[0]["id"].as_str().unwrap();

    let brief_val = run_cmd(&[
        "outwriter",
        "--data-dir",
        data_dir,
        "--json",
        "improvements",
        "brief",
        task_id,
    ])
    .await;
    assert_eq!(brief_val["target_keyword"], "waterfall enrichment");

    let rew_val = run_cmd(&[
        "outwriter",
        "--data-dir",
        data_dir,
        "--json",
        "improvements",
        "rewrite",
        task_id,
    ])
    .await;
    assert_eq!(rew_val["status"], "awaiting_review");

    let app_val = run_cmd(&[
        "outwriter",
        "--data-dir",
        data_dir,
        "--json",
        "improvements",
        "approve",
        task_id,
    ])
    .await;
    assert_eq!(app_val["mode"], "update");

    // 5. citations add-question + run
    run_cmd(&[
        "outwriter",
        "--data-dir",
        data_dir,
        "--json",
        "citations",
        "add-question",
        "--product-id",
        &product.id,
        "--question",
        "What are the best contact enrichment APIs?",
    ])
    .await;

    let cit_runs = run_cmd(&[
        "outwriter",
        "--data-dir",
        data_dir,
        "--json",
        "citations",
        "run",
        "--product-id",
        &product.id,
    ])
    .await;
    assert_eq!(cit_runs.as_array().unwrap().len(), 3);

    // 6. doctor --probe (with nonexistent isolated paths so --probe flag is exercised fast offline)
    let mut ms = engine.products().get_machine_settings().await.unwrap();
    ms.cli_paths_json = r#"{"claude":"/nonexistent/claude","codex":"/nonexistent/codex","gemini":"/nonexistent/gemini"}"#.to_string();
    engine.products().update_machine_settings(&ms).await.unwrap();

    let doc_probe = run_cmd(&[
        "outwriter",
        "--data-dir",
        data_dir,
        "--json",
        "doctor",
        "--probe",
        "--timeout-ms",
        "250",
    ])
    .await;
    assert_eq!(doc_probe.as_array().unwrap().len(), 3);
}
