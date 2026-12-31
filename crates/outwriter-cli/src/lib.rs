#![allow(clippy::double_must_use)]

pub mod mcp;

use std::path::{Path, PathBuf};
use std::str::FromStr;
use std::sync::Arc;
use std::time::Duration;

use clap::{ArgAction, Parser, Subcommand};
use outwriter_engine::articles::pipeline::SaveArticleEditsInput;
use outwriter_engine::articles::scorer::{ScoreInput, score_article};
use outwriter_engine::articles::slop::lint_slop;
use outwriter_engine::db::init_pool;
use outwriter_engine::db::products::ProductRepo;
use outwriter_engine::db::sync::{export_workspace, import_workspace};
use outwriter_engine::keywords::chat::{ScheduleKeywordInput, SendChatMessageInput};
use outwriter_engine::keywords::playbooks::{
    PlaybookId, all_playbooks, get_playbook, render_playbook_prompt,
};
use outwriter_engine::knowledge::facts::IngestSourceInput;
use outwriter_engine::models::{
    ArticleSubtype, ArticleType, FactCategory, GscAuthMode, GscConnection, Integration,
    IntegrationKind, KnowledgeSourceType, Product, TargetLength, VaultMode, WorkspaceBundle,
    new_uuid_v7, now_utc_iso,
};
use outwriter_engine::providers::assets::LocalAssetStore;
use outwriter_engine::providers::cli::LocalSubprocessRunner;
use outwriter_engine::publishers::PublishMode;
use outwriter_engine::secrets::Vault;
use outwriter_engine::visuals::{
    DesignSystemSyncResult, InfographicSpec, render_infographic, sync_product_design_md,
};
use outwriter_engine::{EngineError, OutWriterEngine};
use rand::RngCore;
use serde::Serialize;
use serde_json::json;

#[derive(Debug, Parser)]
#[command(
    name = "outwriter",
    version,
    about = "OutWriter local SEO & content automation CLI and MCP server"
)]
pub struct Cli {
    /// Override OutWriter data directory (holds outwriter.db, secrets.vault, assets/)
    #[arg(long, global = true, env = "OUTWRITER_DATA_DIR")]
    pub data_dir: Option<PathBuf>,

    /// Explicit path to SQLite database file (defaults to <data-dir>/outwriter.db)
    #[arg(long, global = true)]
    pub db: Option<PathBuf>,

    /// Emit machine-readable JSON output
    #[arg(long, global = true)]
    pub json: bool,

    #[command(subcommand)]
    pub command: Commands,
}

#[derive(Debug, Subcommand)]
pub enum Commands {
    /// Manage products and workspace export/import bundles
    Products {
        #[command(subcommand)]
        action: ProductsCommand,
    },
    /// Manage Business Knowledge sources and atomic facts
    Knowledge {
        #[command(subcommand)]
        action: KnowledgeCommand,
    },
    /// Content Planner calendar, backlog keywords, pSEO playbooks, and research chat
    Keywords {
        #[command(subcommand)]
        action: KeywordsCommand,
    },
    /// Generate, inspect, SEO-score, slop-lint, and publish articles
    Articles {
        #[command(subcommand)]
        action: ArticlesCommand,
    },
    /// Discover, rewrite, and push GSC Article Improvements
    Improvements {
        #[command(subcommand)]
        action: ImprovementsCommand,
    },
    /// Connect and sync Google Search Console 28-day search analytics (Service Account, OAuth 2.0, or optional Composio CLI)
    Gsc {
        #[command(subcommand)]
        action: GscCommand,
    },
    /// Manage buyer-intent questions and run 3-engine AI Citations checks
    Citations {
        #[command(subcommand)]
        action: CitationsCommand,
    },
    /// Configure CMS publishing integrations and test deliveries
    Integrations {
        #[command(subcommand)]
        action: IntegrationsCommand,
    },
    /// Diagnose local CLI providers (claude, codex, gemini) and optional local model server
    Doctor {
        /// Run live authenticated readiness probes against discovered CLIs
        #[arg(long)]
        probe: bool,

        /// Per-CLI probe timeout in milliseconds
        #[arg(long, default_value_t = 5000)]
        timeout_ms: u64,

        /// Optional OpenAI-compatible local model server URL (e.g. http://127.0.0.1:11434/v1)
        #[arg(long)]
        local_url: Option<String>,
    },
    /// Launch JSON-RPC 2.0 MCP server over stdio
    Mcp,
}

#[derive(Debug, Subcommand)]
pub enum ProductsCommand {
    List,
    Create {
        #[arg(long)]
        name: String,
        #[arg(long)]
        website_url: String,
        #[arg(long)]
        description: Option<String>,
        #[arg(long)]
        brand_color: Option<String>,
        #[arg(long)]
        auto_publish: bool,
    },
    Get {
        product_id: String,
    },
    Delete {
        product_id: String,
    },
    Export {
        product_id: String,
        #[arg(short, long)]
        output: Option<PathBuf>,
    },
    Import {
        file: PathBuf,
    },
    /// Crawl product website HTML/CSS and synthesize a brand DESIGN.md visual specification
    SyncDesign {
        product_id: String,
        #[arg(long)]
        deterministic_only: bool,
        #[arg(short, long)]
        output: Option<PathBuf>,
    },
}

#[derive(Debug, Subcommand)]
pub enum KnowledgeCommand {
    ListFacts {
        #[arg(long)]
        product_id: String,
        #[arg(long)]
        category: Option<String>,
        #[arg(long)]
        enabled_only: bool,
    },
    AddFact {
        #[arg(long)]
        product_id: String,
        #[arg(long)]
        category: String,
        #[arg(long)]
        claim: String,
        #[arg(long)]
        fact_id: Option<String>,
        #[arg(long)]
        disabled: bool,
    },
    ToggleFact {
        fact_id: String,
        #[arg(long, action = ArgAction::Set)]
        enabled: bool,
    },
    Ingest {
        #[arg(long)]
        product_id: String,
        #[arg(long)]
        source_type: String,
        #[arg(long)]
        url_or_path: Option<String>,
        #[arg(long)]
        text: Option<String>,
        #[arg(long)]
        title: Option<String>,
        #[arg(long)]
        force: bool,
    },
    RereadWebsite {
        #[arg(long)]
        product_id: String,
        #[arg(long)]
        force: bool,
    },
    Search {
        #[arg(long)]
        product_id: String,
        #[arg(long)]
        query: String,
        #[arg(long)]
        include_disabled: bool,
    },
}

#[derive(Debug, Subcommand)]
pub enum KeywordsCommand {
    Calendar {
        #[arg(long)]
        product_id: String,
        #[arg(long)]
        start_date: Option<String>,
        #[arg(long)]
        end_date: Option<String>,
    },
    Stored {
        #[arg(long)]
        product_id: String,
    },
    Schedule {
        #[arg(long)]
        product_id: String,
        #[arg(long)]
        keyword: String,
        #[arg(long)]
        date: String,
        #[arg(long, default_value = "guide")]
        article_type: String,
        #[arg(long, default_value = "how_to")]
        article_subtype: String,
        #[arg(long, default_value = "auto")]
        target_length: String,
        #[arg(long)]
        roll_overflow: bool,
    },
    Unschedule {
        scheduled_keyword_id: String,
    },
    Playbooks {
        #[arg(long)]
        playbook: Option<String>,
        #[arg(long)]
        product_id: Option<String>,
    },
    Chat {
        #[arg(long)]
        product_id: String,
        #[arg(long, default_value = "")]
        message: String,
        #[arg(long)]
        playbook: Option<String>,
        #[arg(long)]
        conversation_id: Option<String>,
    },
}

#[derive(Debug, Subcommand)]
pub enum ArticlesCommand {
    List {
        #[arg(long)]
        product_id: String,
    },
    Get {
        article_id: String,
    },
    Generate {
        scheduled_keyword_id: String,
    },
    Score {
        #[arg(long)]
        article_id: Option<String>,
        #[arg(long)]
        keyword: Option<String>,
        #[arg(long)]
        title: Option<String>,
        #[arg(long)]
        slug: Option<String>,
        #[arg(long)]
        meta_description: Option<String>,
        #[arg(long)]
        markdown: Option<String>,
        #[arg(long)]
        markdown_file: Option<PathBuf>,
        #[arg(long)]
        image_alt: Option<String>,
        #[arg(long = "site-domain")]
        site_domains: Vec<String>,
        #[arg(long = "competitor-domain")]
        competitor_domains: Vec<String>,
        #[arg(long)]
        target_internal_links: Option<usize>,
        #[arg(long)]
        word_floor: Option<usize>,
    },
    LintSlop {
        #[arg(long)]
        article_id: Option<String>,
        #[arg(long, default_value = "")]
        title: String,
        #[arg(long, default_value = "")]
        meta_description: String,
        #[arg(long)]
        markdown: Option<String>,
        #[arg(long)]
        markdown_file: Option<PathBuf>,
    },
    Publish {
        article_id: String,
        #[arg(long)]
        integration_id: Option<String>,
        #[arg(long, default_value = "create")]
        mode: String,
        /// Force publishing even if fact-audit or no-ai-slop quality checks failed
        #[arg(long)]
        force: bool,
    },
    SaveEdits {
        article_id: String,
        #[arg(long)]
        input_file: PathBuf,
    },
    RenderInfographic {
        #[arg(long)]
        spec_file: PathBuf,
        #[arg(long)]
        out: PathBuf,
    },
}

#[derive(Debug, Subcommand)]
pub enum ImprovementsCommand {
    Discover {
        #[arg(long)]
        product_id: String,
    },
    List {
        #[arg(long)]
        product_id: String,
    },
    Backfill {
        task_id: String,
    },
    Brief {
        task_id: String,
    },
    Rewrite {
        task_id: String,
    },
    Approve {
        task_id: String,
        #[arg(long)]
        integration_id: Option<String>,
    },
}

#[derive(Debug, Subcommand)]
pub enum GscCommand {
    Connect {
        #[arg(long)]
        product_id: String,
        #[arg(long)]
        property_url: String,
        #[arg(long, default_value = "service_account")]
        auth_mode: String,
        #[arg(long)]
        account_email: Option<String>,
        #[arg(long)]
        credentials_json: Option<String>,
    },
    Sync {
        #[arg(long)]
        product_id: String,
    },
}

#[derive(Debug, Subcommand)]
pub enum CitationsCommand {
    Questions {
        #[arg(long)]
        product_id: String,
    },
    AddQuestion {
        #[arg(long)]
        product_id: String,
        #[arg(long)]
        question: String,
        #[arg(long)]
        persona: Option<String>,
    },
    Run {
        #[arg(long)]
        product_id: String,
        #[arg(long)]
        question_id: Option<String>,
    },
    Matrix {
        #[arg(long)]
        product_id: String,
    },
}

#[derive(Debug, Subcommand)]
pub enum IntegrationsCommand {
    List {
        #[arg(long)]
        product_id: String,
    },
    Upsert {
        #[arg(long)]
        product_id: String,
        #[arg(long)]
        name: String,
        #[arg(long)]
        kind: String,
        #[arg(long)]
        config_json: String,
        #[arg(long)]
        id: Option<String>,
        #[arg(long)]
        secret: Option<String>,
        #[arg(long)]
        secret_ref: Option<String>,
        #[arg(long)]
        default: bool,
        #[arg(long)]
        no_updates: bool,
    },
    Delete {
        integration_id: String,
    },
    TestWebhook {
        integration_id: String,
    },
}

pub fn default_platform_data_dir() -> PathBuf {
    if cfg!(target_os = "macos") {
        if let Some(home) = std::env::var_os("HOME").map(PathBuf::from) {
            return home
                .join("Library")
                .join("Application Support")
                .join("com.outwriter.app");
        }
    } else if cfg!(target_os = "windows") {
        if let Some(local) = std::env::var_os("LOCALAPPDATA").map(PathBuf::from) {
            return local.join("OutWriter");
        }
        if let Some(profile) = std::env::var_os("USERPROFILE").map(PathBuf::from) {
            return profile.join("AppData").join("Local").join("OutWriter");
        }
    } else {
        if let Some(xdg) = std::env::var_os("XDG_DATA_HOME").map(PathBuf::from) {
            return xdg.join("outwriter");
        }
        if let Some(home) = std::env::var_os("HOME").map(PathBuf::from) {
            return home.join(".local").join("share").join("outwriter");
        }
    }

    std::env::temp_dir().join("outwriter")
}

pub fn resolve_data_and_db_paths(
    data_dir: Option<&Path>,
    db_override: Option<&Path>,
) -> (PathBuf, PathBuf) {
    match (data_dir, db_override) {
        (Some(dir), Some(db)) => (dir.to_path_buf(), db.to_path_buf()),
        (Some(dir), None) => (dir.to_path_buf(), dir.join("outwriter.db")),
        (None, Some(db)) => {
            let inferred_dir = db
                .parent()
                .filter(|p| !p.as_os_str().is_empty())
                .map(Path::to_path_buf)
                .unwrap_or_else(default_platform_data_dir);
            (inferred_dir, db.to_path_buf())
        }
        (None, None) => {
            let dir = default_platform_data_dir();
            let db = dir.join("outwriter.db");
            (dir, db)
        }
    }
}

fn load_or_init_vault_key(data_dir: &Path) -> Result<Vec<u8>, EngineError> {
    if let Ok(env_key) = std::env::var("OUTWRITER_VAULT_KEY")
        && !env_key.trim().is_empty()
    {
        return Ok(env_key.into_bytes());
    }

    std::fs::create_dir_all(data_dir)?;
    let key_path = data_dir.join("vault.key");
    if key_path.exists() {
        let bytes = std::fs::read(&key_path)?;
        if bytes.len() >= 16 {
            return Ok(bytes);
        }
    }

    let mut key = vec![0_u8; 32];
    rand::thread_rng().fill_bytes(&mut key);

    #[cfg(unix)]
    {
        use std::io::Write;
        use std::os::unix::fs::OpenOptionsExt;

        let mut file = std::fs::OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(true)
            .mode(0o600)
            .open(&key_path)?;
        file.write_all(&key)?;
        file.sync_all()?;
    }

    #[cfg(not(unix))]
    {
        std::fs::write(&key_path, &key)?;
    }

    Ok(key)
}

pub async fn open_engine(data_dir: &Path, db_path: &Path) -> Result<OutWriterEngine, EngineError> {
    let pool = init_pool(db_path).await?;
    let settings = ProductRepo::new(pool.clone())
        .get_machine_settings()
        .await?;
    let key_bytes = load_or_init_vault_key(data_dir)?;
    let vault_path = data_dir.join("secrets.vault");

    let vault = match settings.vault_mode {
        VaultMode::Keyring => {
            Vault::new_keyring_with_fallback("com.outwriter.app", &vault_path, &key_bytes)
        }
        VaultMode::EncryptedFile => Vault::new_file(&vault_path, &key_bytes),
    };

    let runner = LocalSubprocessRunner::from_machine_settings(&settings)?;
    let default_assets = LocalAssetStore::new(data_dir.join("assets"), "./assets");

    Ok(OutWriterEngine::new(pool, vault)
        .with_default_cli_runner(Arc::new(runner))
        .with_default_asset_store(Arc::new(default_assets))
        .with_assets_dir(data_dir.join("assets")))
}

fn format_output<T: Serialize>(
    value: &T,
    json_mode: bool,
    human_summary: impl FnOnce() -> String,
) -> Result<String, EngineError> {
    if json_mode {
        Ok(serde_json::to_string_pretty(value)?)
    } else {
        Ok(human_summary())
    }
}

async fn read_markdown_arg(
    inline: Option<String>,
    file: Option<PathBuf>,
) -> Result<String, EngineError> {
    if let Some(md) = inline {
        return Ok(md);
    }
    if let Some(path) = file {
        return Ok(tokio::fs::read_to_string(path).await?);
    }
    Ok(String::new())
}

pub async fn execute_cli_to_string(
    cli: Cli,
    engine_override: Option<OutWriterEngine>,
) -> Result<String, EngineError> {
    let json_mode = cli.json;
    let (data_dir, db_path) =
        resolve_data_and_db_paths(cli.data_dir.as_deref(), cli.db.as_deref());

    let get_engine = || async {
        match engine_override {
            Some(eng) => Ok(eng),
            None => open_engine(&data_dir, &db_path).await,
        }
    };

    match cli.command {
        Commands::Products { action } => {
            let engine = get_engine().await?;
            match action {
                ProductsCommand::List => {
                    let products = engine.products().list().await?;
                    format_output(&products, json_mode, || {
                        if products.is_empty() {
                            "No products configured.".to_string()
                        } else {
                            products
                                .iter()
                                .map(|p| format!("{} | {} | {}", p.id, p.name, p.website_url))
                                .collect::<Vec<_>>()
                                .join("\n")
                        }
                    })
                }
                ProductsCommand::Create {
                    name,
                    website_url,
                    description,
                    brand_color,
                    auto_publish,
                } => {
                    let mut product = Product::new_default(&name, &website_url);
                    if let Some(desc) = description {
                        product.description_md = desc;
                    }
                    if let Some(color) = brand_color {
                        product.brand_color = color;
                    }
                    product.auto_publish_enabled = auto_publish;
                    let created = engine.products().create(&product).await?;
                    format_output(&created, json_mode, || {
                        format!("Created product {} ({})", created.name, created.id)
                    })
                }
                ProductsCommand::Get { product_id } => {
                    let product = engine.products().get(&product_id).await?;
                    format_output(&product, json_mode, || {
                        format!("{} ({}) - {}", product.name, product.id, product.website_url)
                    })
                }
                ProductsCommand::Delete { product_id } => {
                    engine.products().delete(&product_id).await?;
                    let payload = json!({ "deleted": true, "product_id": product_id });
                    format_output(&payload, json_mode, || {
                        format!("Deleted product {product_id}")
                    })
                }
                ProductsCommand::Export { product_id, output } => {
                    let bundle = export_workspace(&engine.pool, &product_id).await?;
                    let serialized = serde_json::to_string_pretty(&bundle)?;
                    if let Some(path) = output {
                        if let Some(parent) = path.parent()
                            && !parent.as_os_str().is_empty()
                        {
                            std::fs::create_dir_all(parent)?;
                        }
                        tokio::fs::write(&path, &serialized).await?;
                        let payload = json!({
                            "exported": true,
                            "product_id": bundle.product.id,
                            "path": path,
                        });
                        format_output(&payload, json_mode, || {
                            format!("Exported workspace bundle to {}", path.display())
                        })
                    } else {
                        Ok(serialized)
                    }
                }
                ProductsCommand::Import { file } => {
                    let raw = tokio::fs::read_to_string(&file).await?;
                    let bundle: WorkspaceBundle = serde_json::from_str(&raw)?;
                    let stats = import_workspace(&engine.pool, &bundle).await?;
                    format_output(&stats, json_mode, || {
                        format!(
                            "Imported workspace {}: {} inserted, {} updated, {} skipped",
                            bundle.product.name,
                            stats.inserted,
                            stats.updated,
                            stats.skipped_older
                        )
                    })
                }
                ProductsCommand::SyncDesign {
                    product_id,
                    deterministic_only,
                    output,
                } => {
                    let mut product = engine.products().get(&product_id).await?;
                    let cli_opt = (!deterministic_only).then_some(&engine.cli_runner);
                    let (design_md, tokens) = sync_product_design_md(&product, cli_opt).await?;
                    product.design_md = design_md.clone();
                    product.design_tokens_json = serde_json::to_string(&tokens)?;
                    if product.brand_color.trim().is_empty()
                        || product.brand_color.trim() == "#4a3fd6"
                    {
                        product.brand_color = tokens.primary_accent.clone();
                    }
                    product.updated_at = now_utc_iso();
                    let saved_product = engine.products().upsert(&product).await?;

                    let target_path = match output {
                        Some(p) => p,
                        None => {
                            let slug: String = saved_product
                                .name
                                .to_ascii_lowercase()
                                .chars()
                                .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
                                .collect::<String>()
                                .trim_matches('-')
                                .to_string();
                            data_dir
                                .join("designs")
                                .join(if slug.is_empty() { &saved_product.id } else { &slug })
                                .join("DESIGN.md")
                        }
                    };
                    if let Some(parent) = target_path.parent() {
                        tokio::fs::create_dir_all(parent).await?;
                    }
                    tokio::fs::write(&target_path, &design_md).await?;

                    let res = DesignSystemSyncResult {
                        product: saved_product,
                        tokens,
                        design_md,
                        saved_file_path: Some(target_path.to_string_lossy().into_owned()),
                    };
                    format_output(&res, json_mode, || {
                        format!(
                            "Synced DESIGN.md ({} theme, primary {}) -> {}",
                            res.tokens.theme_mode,
                            res.tokens.primary_accent,
                            target_path.display()
                        )
                    })
                }
            }
        }
        Commands::Knowledge { action } => {
            let engine = get_engine().await?;
            match action {
                KnowledgeCommand::ListFacts {
                    product_id,
                    category,
                    enabled_only,
                } => {
                    let cat = category
                        .as_deref()
                        .map(FactCategory::from_str)
                        .transpose()?;
                    let facts = engine
                        .knowledge()
                        .list_facts(&product_id, cat, enabled_only)
                        .await?;
                    format_output(&facts, json_mode, || {
                        facts
                            .iter()
                            .map(|f| {
                                format!(
                                    "{} | [{}] (enabled={}) {}",
                                    f.id,
                                    f.category.as_str(),
                                    f.enabled,
                                    f.claim_text
                                )
                            })
                            .collect::<Vec<_>>()
                            .join("\n")
                    })
                }
                KnowledgeCommand::AddFact {
                    product_id,
                    category,
                    claim,
                    fact_id,
                    disabled,
                } => {
                    let cat = FactCategory::from_str(&category)?;
                    let fact = engine
                        .knowledge()
                        .upsert_manual_fact(
                            &product_id,
                            fact_id.as_deref(),
                            cat,
                            &claim,
                            !disabled,
                        )
                        .await?;
                    format_output(&fact, json_mode, || {
                        format!("Saved fact {} [{}]", fact.id, fact.category.as_str())
                    })
                }
                KnowledgeCommand::ToggleFact { fact_id, enabled } => {
                    let fact = engine.knowledge().toggle_fact(&fact_id, enabled).await?;
                    format_output(&fact, json_mode, || {
                        format!("Fact {} enabled={}", fact.id, fact.enabled)
                    })
                }
                KnowledgeCommand::Ingest {
                    product_id,
                    source_type,
                    url_or_path,
                    text,
                    title,
                    force,
                } => {
                    let st = KnowledgeSourceType::from_str(&source_type)?;
                    let summary = engine
                        .knowledge()
                        .ingest_source(IngestSourceInput {
                            id: None,
                            product_id,
                            source_type: st,
                            title,
                            url_or_path,
                            raw_text: text,
                            force,
                        })
                        .await?;
                    format_output(&summary, json_mode, || {
                        format!(
                            "Ingested source {}: +{} facts ({} superseded)",
                            summary.source.id, summary.facts_added, summary.facts_superseded
                        )
                    })
                }
                KnowledgeCommand::RereadWebsite { product_id, force } => {
                    let summary = engine
                        .knowledge()
                        .reread_website(&product_id, force)
                        .await?;
                    format_output(&summary, json_mode, || {
                        format!(
                            "Re-read website: {} discovered, {} ingested, +{} facts",
                            summary.pages_discovered, summary.pages_ingested, summary.facts_added
                        )
                    })
                }
                KnowledgeCommand::Search {
                    product_id,
                    query,
                    include_disabled,
                } => {
                    let facts = engine
                        .knowledge()
                        .search_facts(&product_id, &query, !include_disabled)
                        .await?;
                    format_output(&facts, json_mode, || {
                        facts
                            .iter()
                            .map(|f| {
                                format!("{} | [{}] {}", f.id, f.category.as_str(), f.claim_text)
                            })
                            .collect::<Vec<_>>()
                            .join("\n")
                    })
                }
            }
        }
        Commands::Keywords { action } => match action {
            KeywordsCommand::Playbooks {
                playbook,
                product_id,
            } => {
                if let Some(pb_raw) = playbook {
                    let pb_id = PlaybookId::from_str(&pb_raw)?;
                    let competitors = if let Some(pid) = product_id {
                        let engine = get_engine().await?;
                        engine
                            .products()
                            .list_competitors(&pid)
                            .await?
                            .into_iter()
                            .map(|c| c.name)
                            .collect::<Vec<_>>()
                    } else {
                        Vec::new()
                    };
                    let def = get_playbook(pb_id);
                    let rendered = render_playbook_prompt(pb_id, &competitors);
                    let payload = json!({
                        "id": def.id,
                        "title": def.title,
                        "description": def.description,
                        "prompt": rendered,
                    });
                    format_output(&payload, json_mode, || rendered)
                } else {
                    let all = all_playbooks();
                    format_output(&all, json_mode, || {
                        all.iter()
                            .map(|p| format!("{} | {} — {}", p.id.as_str(), p.title, p.description))
                            .collect::<Vec<_>>()
                            .join("\n")
                    })
                }
            }
            other => {
                let engine = get_engine().await?;
                match other {
                    KeywordsCommand::Calendar {
                        product_id,
                        start_date,
                        end_date,
                    } => {
                        let items = engine
                            .keyword_chat()
                            .list_scheduled_keywords(
                                &product_id,
                                start_date.as_deref(),
                                end_date.as_deref(),
                            )
                            .await?;
                        format_output(&items, json_mode, || {
                            items
                                .iter()
                                .map(|s| {
                                    format!(
                                        "{} | {} slot {} | [{}] {}",
                                        s.id,
                                        s.utc_scheduled_date,
                                        s.slot_index,
                                        s.status.as_str(),
                                        s.keyword
                                    )
                                })
                                .collect::<Vec<_>>()
                                .join("\n")
                        })
                    }
                    KeywordsCommand::Stored { product_id } => {
                        let items = engine
                            .keyword_chat()
                            .list_stored_keywords(&product_id)
                            .await?;
                        format_output(&items, json_mode, || {
                            items
                                .iter()
                                .map(|k| {
                                    format!(
                                        "{} | opp={} diff={} | {}",
                                        k.id, k.opportunity_score, k.difficulty, k.keyword
                                    )
                                })
                                .collect::<Vec<_>>()
                                .join("\n")
                        })
                    }
                    KeywordsCommand::Schedule {
                        product_id,
                        keyword,
                        date,
                        article_type,
                        article_subtype,
                        target_length,
                        roll_overflow,
                    } => {
                        let mut input = ScheduleKeywordInput::new(&keyword, &date);
                        input.article_type = ArticleType::from_str(&article_type)?;
                        input.article_subtype = ArticleSubtype::from_str(&article_subtype)?;
                        input.target_length = TargetLength::from_str(&target_length)?;
                        input.roll_overflow_to_next_day = roll_overflow;
                        let batch = engine
                            .keyword_chat()
                            .schedule_keywords(&product_id, &[input])
                            .await?;
                        format_output(&batch, json_mode, || {
                            format!(
                                "Scheduled {} keyword(s) ({} skipped)",
                                batch.scheduled.len(),
                                batch.skipped_count
                            )
                        })
                    }
                    KeywordsCommand::Unschedule {
                        scheduled_keyword_id,
                    } => {
                        let restored = engine
                            .keyword_chat()
                            .unschedule_keyword(&scheduled_keyword_id)
                            .await?;
                        format_output(&restored, json_mode, || {
                            format!("Unscheduled keyword '{}' back to storage", restored.keyword)
                        })
                    }
                    KeywordsCommand::Chat {
                        product_id,
                        message,
                        playbook,
                        conversation_id,
                    } => {
                        let playbook_id = playbook
                            .as_deref()
                            .map(PlaybookId::from_str)
                            .transpose()?;
                        let turn = engine
                            .keyword_chat()
                            .send_message(
                                SendChatMessageInput {
                                    product_id,
                                    conversation_id,
                                    playbook_id,
                                    user_message: message,
                                },
                                None,
                            )
                            .await?;
                        format_output(&turn, json_mode, || turn.assistant_message.content.clone())
                    }
                    KeywordsCommand::Playbooks { .. } => unreachable!(),
                }
            }
        },
        Commands::Articles { action } => match action {
            ArticlesCommand::Score {
                article_id: None,
                keyword,
                title,
                slug,
                meta_description,
                markdown,
                markdown_file,
                image_alt,
                site_domains,
                competitor_domains,
                target_internal_links,
                word_floor,
            } => {
                let body = read_markdown_arg(markdown, markdown_file).await?;
                let site_refs: Vec<&str> = site_domains.iter().map(String::as_str).collect();
                let comp_refs: Vec<&str> = competitor_domains.iter().map(String::as_str).collect();
                let has_cover = image_alt.as_deref().is_some_and(|s| !s.trim().is_empty());
                let report = score_article(&ScoreInput {
                    keyword: keyword.as_deref().unwrap_or(""),
                    title: title.as_deref().unwrap_or(""),
                    slug: slug.as_deref().unwrap_or(""),
                    meta_description: meta_description.as_deref().unwrap_or(""),
                    body_markdown: &body,
                    cover_image_alt: image_alt.as_deref(),
                    has_cover_image: has_cover,
                    site_domains: &site_refs,
                    competitor_domains: &comp_refs,
                    target_internal_links: target_internal_links.unwrap_or(3),
                    target_word_count_floor: word_floor.unwrap_or(1500),
                });
                format_output(&report, json_mode, || {
                    format!(
                        "SEO Score: {}/100 ({}) — {} words",
                        report.score, report.tier, report.word_count
                    )
                })
            }
            ArticlesCommand::LintSlop {
                article_id: None,
                title,
                meta_description,
                markdown,
                markdown_file,
            } => {
                let body = read_markdown_arg(markdown, markdown_file).await?;
                let report = lint_slop(&title, &meta_description, &body);
                format_output(&report, json_mode, || {
                    format!(
                        "Slop Linter: passed={} ({} violations)",
                        report.passed,
                        report.violations.len()
                    )
                })
            }
            ArticlesCommand::RenderInfographic { spec_file, out } => {
                let raw = tokio::fs::read_to_string(&spec_file).await?;
                let spec: InfographicSpec = serde_json::from_str(&raw)?;
                let rendered = render_infographic(&spec)?;
                if let Some(parent) = out.parent() {
                    tokio::fs::create_dir_all(parent).await?;
                }
                tokio::fs::write(&out, &rendered.webp_bytes).await?;
                let payload = json!({
                    "output_path": out,
                    "width": rendered.width,
                    "height": rendered.height,
                    "bytes": rendered.webp_bytes.len(),
                });
                format_output(&payload, json_mode, || {
                    format!(
                        "Rendered {}x{} WebP infographic ({} bytes) -> {}",
                        rendered.width,
                        rendered.height,
                        rendered.webp_bytes.len(),
                        out.display()
                    )
                })
            }
            other => {
                let engine = get_engine().await?;
                match other {
                    ArticlesCommand::List { product_id } => {
                        let list = engine.articles().list_articles(&product_id).await?;
                        format_output(&list, json_mode, || {
                            list.iter()
                                .map(|a| {
                                    format!(
                                        "{} | [{}] score={} | {} ({})",
                                        a.id,
                                        a.status.as_str(),
                                        a.seo_score,
                                        a.title,
                                        a.slug
                                    )
                                })
                                .collect::<Vec<_>>()
                                .join("\n")
                        })
                    }
                    ArticlesCommand::Get { article_id } => {
                        let article = engine.articles().get_article(&article_id).await?;
                        format_output(&article, json_mode, || {
                            format!(
                                "{} ({})\nStatus: {} | SEO Score: {}\n\n{}",
                                article.title,
                                article.slug,
                                article.status.as_str(),
                                article.seo_score,
                                article.content_markdown
                            )
                        })
                    }
                    ArticlesCommand::Generate {
                        scheduled_keyword_id,
                    } => {
                        let article = engine
                            .articles()
                            .generate_for_scheduled(&scheduled_keyword_id, None)
                            .await?;
                        format_output(&article, json_mode, || {
                            format!(
                                "Generated article {} ({}) — SEO score {}/100 [{}]",
                                article.id,
                                article.slug,
                                article.seo_score,
                                article.status.as_str()
                            )
                        })
                    }
                    ArticlesCommand::Score {
                        article_id: Some(aid),
                        keyword,
                        title,
                        slug,
                        meta_description,
                        markdown,
                        markdown_file,
                        image_alt,
                        site_domains,
                        competitor_domains,
                        target_internal_links,
                        word_floor,
                    } => {
                        let article = engine.articles().get_article(&aid).await?;
                        let product = engine.products().get(&article.product_id).await?;
                        let competitors =
                            engine.products().list_competitors(&product.id).await?;
                        let all_products = engine.products().list().await.unwrap_or_default();
                        let mut site_urls = vec![product.website_url.clone()];
                        for p in all_products {
                            if p.id != product.id && !p.website_url.trim().is_empty() {
                                site_urls.push(p.website_url);
                            }
                        }
                        site_urls.extend(site_domains);

                        let mut comp_urls: Vec<String> =
                            competitors.into_iter().map(|c| c.domain).collect();
                        comp_urls.extend(competitor_domains);

                        let site_refs: Vec<&str> = site_urls.iter().map(String::as_str).collect();
                        let comp_refs: Vec<&str> = comp_urls.iter().map(String::as_str).collect();
                        let has_cover = article.image_url.is_some()
                            || article.image_local_path.is_some()
                            || image_alt.as_deref().is_some_and(|s| !s.trim().is_empty());

                        let target_len = match article.scheduled_keyword_id.as_deref() {
                            Some(sid) => engine
                                .articles()
                                .get_scheduled_keyword(sid)
                                .await
                                .map(|sk| sk.target_length)
                                .unwrap_or(TargetLength::Auto),
                            None => TargetLength::Auto,
                        };
                        let body_override = if markdown.is_some() || markdown_file.is_some() {
                            Some(read_markdown_arg(markdown, markdown_file).await?)
                        } else {
                            None
                        };

                        let report = score_article(&ScoreInput {
                            keyword: keyword.as_deref().unwrap_or(&article.keyword),
                            title: title.as_deref().unwrap_or(&article.title),
                            slug: slug.as_deref().unwrap_or(&article.slug),
                            meta_description: meta_description
                                .as_deref()
                                .unwrap_or(&article.meta_description),
                            body_markdown: body_override
                                .as_deref()
                                .unwrap_or(&article.content_markdown),
                            cover_image_alt: Some(
                                image_alt.as_deref().unwrap_or(&article.image_alt),
                            ),
                            has_cover_image: has_cover,
                            site_domains: &site_refs,
                            competitor_domains: &comp_refs,
                            target_internal_links: target_internal_links.unwrap_or_else(|| {
                                usize::try_from(product.internal_links_count.max(0)).unwrap_or(3)
                            }),
                            target_word_count_floor: word_floor
                                .unwrap_or_else(|| ScoreInput::word_floor_for(target_len)),
                        });
                        format_output(&report, json_mode, || {
                            format!(
                                "SEO Score: {}/100 ({}) — {} words",
                                report.score, report.tier, report.word_count
                            )
                        })
                    }
                    ArticlesCommand::LintSlop {
                        article_id: Some(aid),
                        ..
                    } => {
                        let article = engine.articles().get_article(&aid).await?;
                        let report = lint_slop(
                            &article.title,
                            &article.meta_description,
                            &article.content_markdown,
                        );
                        format_output(&report, json_mode, || {
                            format!(
                                "Slop Linter: passed={} ({} violations)",
                                report.passed,
                                report.violations.len()
                            )
                        })
                    }
                    ArticlesCommand::Publish {
                        article_id,
                        integration_id,
                        mode,
                        force,
                    } => {
                        let publish_mode = PublishMode::from_str(&mode)?;
                        let receipt = engine
                            .publishers()
                            .publish_article_with_options(
                                &article_id,
                                integration_id.as_deref(),
                                publish_mode,
                                force,
                            )
                            .await?;
                        format_output(&receipt, json_mode, || {
                            format!(
                                "Published article {} via {} ({})",
                                article_id,
                                receipt.integration_kind.as_str(),
                                receipt.message
                            )
                        })
                    }
                    ArticlesCommand::SaveEdits {
                        article_id,
                        input_file,
                    } => {
                        let raw = tokio::fs::read_to_string(&input_file).await?;
                        let input: SaveArticleEditsInput = serde_json::from_str(&raw)?;
                        let updated = engine
                            .articles()
                            .save_article_edits(&article_id, input)
                            .await?;
                        format_output(&updated, json_mode, || {
                            format!(
                                "Saved article {} [{}] — SEO score {}/100 ({} words)",
                                updated.id,
                                updated.status.as_str(),
                                updated.seo_score,
                                updated.word_count
                            )
                        })
                    }
                    ArticlesCommand::RenderInfographic { .. } => unreachable!(),
                    ArticlesCommand::Score {
                        article_id: None, ..
                    }
                    | ArticlesCommand::LintSlop {
                        article_id: None, ..
                    } => unreachable!(),
                }
            }
        },
        Commands::Improvements { action } => {
            let engine = get_engine().await?;
            match action {
                ImprovementsCommand::Discover { product_id } => {
                    let tasks = engine.improvements().discover_candidates(&product_id).await?;
                    format_output(&tasks, json_mode, || {
                        format!("Discovered {} improvement task(s)", tasks.len())
                    })
                }
                ImprovementsCommand::List { product_id } => {
                    let tasks = engine.improvements().list_tasks(&product_id).await?;
                    format_output(&tasks, json_mode, || {
                        tasks
                            .iter()
                            .map(|t| {
                                format!(
                                    "{} | [{}] +{} clicks | {} ({})",
                                    t.id,
                                    t.status.as_str(),
                                    t.projected_clicks,
                                    t.slug,
                                    t.opportunity_type.as_str()
                                )
                            })
                            .collect::<Vec<_>>()
                            .join("\n")
                    })
                }
                ImprovementsCommand::Backfill { task_id } => {
                    let task = engine
                        .improvements()
                        .backfill_baseline_markdown(&task_id)
                        .await?;
                    format_output(&task, json_mode, || {
                        format!("Backfilled baseline markdown for {}", task.slug)
                    })
                }
                ImprovementsCommand::Brief { task_id } => {
                    let brief = engine.improvements().generate_brief(&task_id).await?;
                    format_output(&brief, json_mode, || {
                        format!(
                            "Generated RewriteBrief for '{}' ({})",
                            brief.target_keyword, brief.recommended_title
                        )
                    })
                }
                ImprovementsCommand::Rewrite { task_id } => {
                    let task = engine.improvements().execute_rewrite(&task_id).await?;
                    format_output(&task, json_mode, || {
                        format!(
                            "Rewrote improvement task {} -> status={}",
                            task.id,
                            task.status.as_str()
                        )
                    })
                }
                ImprovementsCommand::Approve {
                    task_id,
                    integration_id,
                } => {
                    let receipt = engine
                        .improvements()
                        .approve_and_push_update(&task_id, integration_id.as_deref())
                        .await?;
                    format_output(&receipt, json_mode, || {
                        format!(
                            "Approved & pushed update for task {task_id} ({})",
                            receipt.message
                        )
                    })
                }
            }
        }
        Commands::Gsc { action } => {
            let engine = get_engine().await?;
            match action {
                GscCommand::Connect {
                    product_id,
                    property_url,
                    auth_mode,
                    account_email,
                    credentials_json,
                } => {
                    let mode = GscAuthMode::from_str(&auth_mode)?;
                    let now = now_utc_iso();
                    let conn = GscConnection {
                        id: new_uuid_v7(),
                        product_id,
                        property_url,
                        auth_mode: mode,
                        account_email,
                        secret_ref: if mode == GscAuthMode::Composio {
                            "composio_cli".to_string()
                        } else {
                            String::new()
                        },
                        last_synced_at: None,
                        last_error: None,
                        created_at: now.clone(),
                        updated_at: now,
                    };
                    let saved = engine
                        .gsc()
                        .upsert_connection(&conn, credentials_json.as_deref())
                        .await?;
                    format_output(&saved, json_mode, || {
                        format!(
                            "Connected GSC property {} [{}]",
                            saved.property_url,
                            saved.auth_mode.as_str()
                        )
                    })
                }
                GscCommand::Sync { product_id } => {
                    let metrics = engine.gsc().sync_28d_metrics(&product_id).await?;
                    let summary = json!({
                        "pages_synced": metrics.len(),
                        "total_clicks": metrics.iter().map(|m| m.clicks).sum::<i64>(),
                        "total_impressions": metrics.iter().map(|m| m.impressions).sum::<i64>(),
                    });
                    format_output(&summary, json_mode, || {
                        format!("Synced {} GSC pages (28d)", metrics.len())
                    })
                }
            }
        }
        Commands::Citations { action } => {
            let engine = get_engine().await?;
            match action {
                CitationsCommand::Questions { product_id } => {
                    let questions = engine.citations().list_questions(&product_id).await?;
                    format_output(&questions, json_mode, || {
                        questions
                            .iter()
                            .map(|q| {
                                format!("{} | (enabled={}) {}", q.id, q.enabled, q.question)
                            })
                            .collect::<Vec<_>>()
                            .join("\n")
                    })
                }
                CitationsCommand::AddQuestion {
                    product_id,
                    question,
                    persona,
                } => {
                    let added = engine
                        .citations()
                        .add_question(&product_id, &question, persona.as_deref())
                        .await?;
                    format_output(&added, json_mode, || {
                        format!("Added citation question {} ({})", added.id, added.question)
                    })
                }
                CitationsCommand::Run {
                    product_id,
                    question_id,
                } => {
                    let runs = if let Some(qid) = question_id {
                        engine.citations().run_question_across_engines(&qid).await?
                    } else {
                        engine.citations().run_all_three_engines(&product_id).await?
                    };
                    format_output(&runs, json_mode, || {
                        format!("Completed {} AI citation run(s)", runs.len())
                    })
                }
                CitationsCommand::Matrix { product_id } => {
                    let matrix = engine.citations().summary_matrix(&product_id).await?;
                    format_output(&matrix, json_mode, || {
                        format!(
                            "Citation Matrix ({} questions, {} cited listicles)",
                            matrix.total_questions,
                            matrix.cited_listicles.len()
                        )
                    })
                }
            }
        }
        Commands::Integrations { action } => {
            let engine = get_engine().await?;
            match action {
                IntegrationsCommand::List { product_id } => {
                    let items = engine.publishers().list_integrations(&product_id).await?;
                    format_output(&items, json_mode, || {
                        items
                            .iter()
                            .map(|i| {
                                format!(
                                    "{} | {} [{}] default={}",
                                    i.id,
                                    i.name,
                                    i.kind.as_str(),
                                    i.is_default
                                )
                            })
                            .collect::<Vec<_>>()
                            .join("\n")
                    })
                }
                IntegrationsCommand::Upsert {
                    product_id,
                    name,
                    kind,
                    config_json,
                    id,
                    secret,
                    secret_ref,
                    default,
                    no_updates,
                } => {
                    let parsed_kind = IntegrationKind::from_str(&kind)?;
                    let now = now_utc_iso();
                    let integration = Integration {
                        id: id.unwrap_or_else(new_uuid_v7),
                        product_id,
                        name,
                        kind: parsed_kind,
                        config_json,
                        secret_ref,
                        handles_updates: !no_updates,
                        is_default: default,
                        created_at: now.clone(),
                        updated_at: now,
                    };
                    let saved = engine
                        .publishers()
                        .upsert_integration(&integration, secret.as_deref())
                        .await?;
                    format_output(&saved, json_mode, || {
                        format!(
                            "Saved integration {} ({}) [default={}]",
                            saved.name,
                            saved.id,
                            saved.is_default
                        )
                    })
                }
                IntegrationsCommand::Delete { integration_id } => {
                    engine
                        .publishers()
                        .delete_integration(&integration_id)
                        .await?;
                    let payload = json!({ "deleted": true, "integration_id": integration_id });
                    format_output(&payload, json_mode, || {
                        format!("Deleted integration {integration_id}")
                    })
                }
                IntegrationsCommand::TestWebhook { integration_id } => {
                    let receipt = engine
                        .publishers()
                        .test_webhook_delivery(&integration_id)
                        .await?;
                    format_output(&receipt, json_mode, || {
                        format!(
                            "Test delivery succeeded via {} ({})",
                            receipt.integration_kind.as_str(),
                            receipt.message
                        )
                    })
                }
            }
        }
        Commands::Doctor {
            probe,
            timeout_ms,
            local_url,
        } => {
            let engine = get_engine().await?;
            let settings = engine.products().get_machine_settings().await?;
            let runner = LocalSubprocessRunner::from_machine_settings(&settings)?;
            let results = runner
                .doctor()
                .with_probe_timeout(Duration::from_millis(timeout_ms.max(100)))
                .with_readiness_probe(probe)
                .diagnose()
                .await;
            let local_models = if let Some(ref url) = local_url {
                Some(outwriter_engine::providers::discover_local_models(url).await?)
            } else {
                None
            };
            if let Some(models) = local_models {
                let payload = json!({
                    "providers": results,
                    "local_models": models,
                });
                return format_output(&payload, json_mode, || {
                    let cli_lines = results
                        .iter()
                        .map(|h| {
                            format!(
                                "{}: available={} ready={} version={} path={}",
                                h.provider.as_str(),
                                h.available,
                                h.ready,
                                h.version.as_deref().unwrap_or("-"),
                                h.binary_path
                                    .as_ref()
                                    .map(|p| p.display().to_string())
                                    .unwrap_or_else(|| "-".to_string())
                            )
                        })
                        .collect::<Vec<_>>()
                        .join("\n");
                    format!(
                        "{cli_lines}\nlocal_models ({}): {}",
                        local_url.as_deref().unwrap_or(""),
                        if models.is_empty() {
                            "none".to_string()
                        } else {
                            models.join(", ")
                        }
                    )
                });
            }
            format_output(&results, json_mode, || {
                results
                    .iter()
                    .map(|h| {
                        format!(
                            "{}: available={} ready={} version={}",
                            h.provider,
                            h.available,
                            h.ready,
                            h.version.as_deref().unwrap_or("n/a")
                        )
                    })
                    .collect::<Vec<_>>()
                    .join("\n")
            })
        }
        Commands::Mcp => Err(EngineError::Validation(
            "Commands::Mcp runs interactively over stdio via run_from_env / serve_mcp_io"
                .to_string(),
        )),
    }
}

pub async fn run_from_env() -> Result<(), EngineError> {
    let cli = Cli::parse();
    if matches!(cli.command, Commands::Mcp) {
        let (data_dir, db_path) =
            resolve_data_and_db_paths(cli.data_dir.as_deref(), cli.db.as_deref());
        let engine = open_engine(&data_dir, &db_path).await?;
        let stdin = tokio::io::BufReader::new(tokio::io::stdin());
        let stdout = tokio::io::stdout();
        return mcp::serve_mcp_io(engine, stdin, stdout).await;
    }

    let rendered = execute_cli_to_string(cli, None).await?;
    if !rendered.is_empty() {
        println!("{rendered}");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use clap::Parser;
    use outwriter_engine::sqlx;
    use serde_json::Value;

    use super::*;

    #[tokio::test]
    async fn cli_subcommands_execute_end_to_end_with_json_output() {
        let dir = tempfile::tempdir().unwrap();
        let data_dir = dir.path().to_str().unwrap();

        // 1. Create product
        let created_out = execute_cli_to_string(
            Cli::try_parse_from([
                "outwriter",
                "--data-dir",
                data_dir,
                "--json",
                "products",
                "create",
                "--name",
                "AcmeAPI",
                "--website-url",
                "https://acmeapi.example",
            ])
            .unwrap(),
            None,
        )
        .await
        .unwrap();
        let product_val: Value = serde_json::from_str(&created_out).unwrap();
        let product_id = product_val["id"].as_str().unwrap().to_string();

        // 2. Add & search fact
        let fact_out = execute_cli_to_string(
            Cli::try_parse_from([
                "outwriter",
                "--data-dir",
                data_dir,
                "--json",
                "knowledge",
                "add-fact",
                "--product-id",
                &product_id,
                "--category",
                "offer_prices",
                "--claim",
                "Contact enrichment costs 1 credit per lookup.",
            ])
            .unwrap(),
            None,
        )
        .await
        .unwrap();
        let fact_val: Value = serde_json::from_str(&fact_out).unwrap();
        let fact_id = fact_val["id"].as_str().unwrap().to_string();

        let search_out = execute_cli_to_string(
            Cli::try_parse_from([
                "outwriter",
                "--data-dir",
                data_dir,
                "--json",
                "knowledge",
                "search",
                "--product-id",
                &product_id,
                "--query",
                "credit",
            ])
            .unwrap(),
            None,
        )
        .await
        .unwrap();
        let searched: Value = serde_json::from_str(&search_out).unwrap();
        assert_eq!(searched.as_array().unwrap().len(), 1);

        // Toggle fact off
        let toggled_out = execute_cli_to_string(
            Cli::try_parse_from([
                "outwriter",
                "--data-dir",
                data_dir,
                "--json",
                "knowledge",
                "toggle-fact",
                &fact_id,
                "--enabled",
                "false",
            ])
            .unwrap(),
            None,
        )
        .await
        .unwrap();
        let toggled_val: Value = serde_json::from_str(&toggled_out).unwrap();
        assert_eq!(toggled_val["enabled"], false);

        // 3. Keywords playbooks + schedule + calendar + unschedule
        let pb_out = execute_cli_to_string(
            Cli::try_parse_from([
                "outwriter",
                "--data-dir",
                data_dir,
                "--json",
                "keywords",
                "playbooks",
            ])
            .unwrap(),
            None,
        )
        .await
        .unwrap();
        let pbs: Value = serde_json::from_str(&pb_out).unwrap();
        assert_eq!(pbs.as_array().unwrap().len(), 7);

        let sched_out = execute_cli_to_string(
            Cli::try_parse_from([
                "outwriter",
                "--data-dir",
                data_dir,
                "--json",
                "keywords",
                "schedule",
                "--product-id",
                &product_id,
                "--keyword",
                "contact enrichment api",
                "--date",
                "2026-12-28",
            ])
            .unwrap(),
            None,
        )
        .await
        .unwrap();
        let sched_val: Value = serde_json::from_str(&sched_out).unwrap();
        let sched_id = sched_val["scheduled"][0]["id"].as_str().unwrap().to_string();

        // 4. Articles score + lint-slop
        let lint_out = execute_cli_to_string(
            Cli::try_parse_from([
                "outwriter",
                "--data-dir",
                data_dir,
                "--json",
                "articles",
                "lint-slop",
                "--title",
                "Clean Engineering Title",
                "--markdown",
                "## Section\n\nLet us delve into this paradigm shift.",
            ])
            .unwrap(),
            None,
        )
        .await
        .unwrap();
        let lint_val: Value = serde_json::from_str(&lint_out).unwrap();
        assert_eq!(lint_val["passed"], false);

        // 5. Integrations upsert + test-webhook (local_markdown) + list + delete
        let md_dir = dir.path().join("md-test-export");
        let int_out = execute_cli_to_string(
            Cli::try_parse_from([
                "outwriter",
                "--data-dir",
                data_dir,
                "--json",
                "integrations",
                "upsert",
                "--product-id",
                &product_id,
                "--name",
                "Local Docs Export",
                "--kind",
                "local_markdown",
                "--config-json",
                &serde_json::json!({ "output_dir": md_dir }).to_string(),
                "--default",
            ])
            .unwrap(),
            None,
        )
        .await
        .unwrap();
        let int_val: Value = serde_json::from_str(&int_out).unwrap();
        let int_id = int_val["id"].as_str().unwrap().to_string();

        let test_deliv_err = execute_cli_to_string(
            Cli::try_parse_from([
                "outwriter",
                "--data-dir",
                data_dir,
                "--json",
                "integrations",
                "test-webhook",
                &int_id,
            ])
            .unwrap(),
            None,
        )
        .await
        .unwrap_err();
        assert!(
            matches!(test_deliv_err, EngineError::Validation(ref msg) if msg.contains("outrank_webhook")),
            "test-webhook must reject non-webhook integration kinds: {test_deliv_err:?}"
        );

        // Verify `articles publish` enforces quality gates by default and allows `--force` override
        let eng_for_pub = open_engine(dir.path(), &dir.path().join("outwriter.db"))
            .await
            .unwrap();
        let gated_article_id = new_uuid_v7();
        let now_ts = now_utc_iso();
        sqlx::query(
            "INSERT INTO articles (
                id, product_id, keyword, title, slug, meta_description,
                content_markdown, content_html, fact_audit_json, slop_lint_json,
                status, created_at, updated_at
            ) VALUES (?, ?, 'enrichment', 'Clean Title', 'gated-cli-post', 'Clean meta.',
                '## Intro\n\nLet us delve into metrics.', '<h2>Intro</h2>',
                '{\"passed\":true,\"violations\":[]}', '{\"passed\":false,\"violations\":[]}',
                'draft', ?, ?)",
        )
        .bind(&gated_article_id)
        .bind(&product_id)
        .bind(&now_ts)
        .bind(&now_ts)
        .execute(&eng_for_pub.pool)
        .await
        .unwrap();

        let blocked_pub = execute_cli_to_string(
            Cli::try_parse_from([
                "outwriter",
                "--data-dir",
                data_dir,
                "--json",
                "articles",
                "publish",
                &gated_article_id,
            ])
            .unwrap(),
            None,
        )
        .await;
        assert!(
            matches!(blocked_pub, Err(EngineError::Validation(_))),
            "articles publish without --force must reject slop/fact violations"
        );

        let forced_pub_out = execute_cli_to_string(
            Cli::try_parse_from([
                "outwriter",
                "--data-dir",
                data_dir,
                "--json",
                "articles",
                "publish",
                "--force",
                &gated_article_id,
            ])
            .unwrap(),
            None,
        )
        .await
        .unwrap();
        let forced_pub_val: Value = serde_json::from_str(&forced_pub_out).unwrap();
        assert_eq!(forced_pub_val["integration_kind"], "local_markdown");

        // 6. Citations add-question + matrix
        execute_cli_to_string(
            Cli::try_parse_from([
                "outwriter",
                "--data-dir",
                data_dir,
                "--json",
                "citations",
                "add-question",
                "--product-id",
                &product_id,
                "--question",
                "Best contact enrichment API for RevOps?",
            ])
            .unwrap(),
            None,
        )
        .await
        .unwrap();

        let matrix_out = execute_cli_to_string(
            Cli::try_parse_from([
                "outwriter",
                "--data-dir",
                data_dir,
                "--json",
                "citations",
                "matrix",
                "--product-id",
                &product_id,
            ])
            .unwrap(),
            None,
        )
        .await
        .unwrap();
        let matrix_val: Value = serde_json::from_str(&matrix_out).unwrap();
        assert_eq!(matrix_val["total_questions"], 1);

        // 7. Export & Import into a fresh workspace directory (scheduler_enabled stays false!)
        let export_file = dir.path().join("acmeapi.outwriter.json");
        execute_cli_to_string(
            Cli::try_parse_from([
                "outwriter",
                "--data-dir",
                data_dir,
                "--json",
                "products",
                "export",
                &product_id,
                "--output",
                export_file.to_str().unwrap(),
            ])
            .unwrap(),
            None,
        )
        .await
        .unwrap();

        let dir2 = tempfile::tempdir().unwrap();
        let import_out = execute_cli_to_string(
            Cli::try_parse_from([
                "outwriter",
                "--data-dir",
                dir2.path().to_str().unwrap(),
                "--json",
                "products",
                "import",
                export_file.to_str().unwrap(),
            ])
            .unwrap(),
            None,
        )
        .await
        .unwrap();
        let import_val: Value = serde_json::from_str(&import_out).unwrap();
        assert!(import_val["inserted"].as_u64().unwrap() >= 2);

        let eng2 = open_engine(dir2.path(), &dir2.path().join("outwriter.db"))
            .await
            .unwrap();
        assert!(
            !eng2
                .products()
                .get_machine_settings()
                .await
                .unwrap()
                .scheduler_enabled
        );

        // Unschedule keyword in original workspace
        execute_cli_to_string(
            Cli::try_parse_from([
                "outwriter",
                "--data-dir",
                data_dir,
                "--json",
                "keywords",
                "unschedule",
                &sched_id,
            ])
            .unwrap(),
            None,
        )
        .await
        .unwrap();

        // 8. Doctor offline default check (with isolated empty cli_paths override so no external probes block)
        let eng1 = open_engine(dir.path(), &dir.path().join("outwriter.db"))
            .await
            .unwrap();
        let mut ms = eng1.products().get_machine_settings().await.unwrap();
        ms.cli_paths_json = r#"{"claude":"/nonexistent/claude","codex":"/nonexistent/codex","gemini":"/nonexistent/gemini"}"#.to_string();
        eng1.products().update_machine_settings(&ms).await.unwrap();

        let doctor_out = execute_cli_to_string(
            Cli::try_parse_from(["outwriter", "--data-dir", data_dir, "--json", "doctor"]).unwrap(),
            None,
        )
        .await
        .unwrap();
        let doctor_val: Value = serde_json::from_str(&doctor_out).unwrap();
        assert_eq!(doctor_val.as_array().unwrap().len(), 3);
    }

    #[tokio::test]
    async fn articles_score_by_article_id_matches_mcp_for_short_target_length_portfolio_links_and_cli_overrides()
    {
        use std::io::Cursor;

        let dir = tempfile::tempdir().unwrap();
        let data_dir = dir.path().to_str().unwrap();
        let engine = open_engine(dir.path(), &dir.path().join("outwriter.db"))
            .await
            .unwrap();

        // Create two portfolio products: AcmeAPI (internal_links_count = 2) and Northstar
        let mut acmeapi = Product::new_default("AcmeAPI", "https://acmeapi.example");
        acmeapi.internal_links_count = 2;
        engine.products().create(&acmeapi).await.unwrap();

        let northstar = Product::new_default("Northstar", "https://northstar.example");
        engine.products().create(&northstar).await.unwrap();

        // Schedule a Short (1,200-word floor) keyword
        let mut sched_in = ScheduleKeywordInput::new("contact enrichment api", "2026-12-28");
        sched_in.target_length = TargetLength::Short;
        let batch = engine
            .keyword_chat()
            .schedule_keywords(&acmeapi.id, &[sched_in])
            .await
            .unwrap();
        let sched_id = batch.scheduled[0].id.clone();

        // Build ~1,225-word article body (< 1500 default floor, >= 1200 Short floor) linking to BOTH acmeapi.example and portfolio northstar.example
        let filler = "Teams validate contact enrichment schema latency, webhook retries, and field provenance across B2B pipelines.";
        let sec = std::iter::repeat_n(filler, 17).collect::<Vec<_>>().join(" ");
        let body_md = format!(
            "## How contact enrichment api Works\n\n\
             Modern GTM stacks connect contact enrichment api via [AcmeAPI Pricing](https://acmeapi.example/pricing) and [Northstar Workflows](https://northstar.example/workflows). \
             Standards at [RFC 9110](https://www.rfc-editor.org/rfc/rfc9110) and [MDN HTTP](https://developer.mozilla.org/en-US/docs/Web/HTTP). {sec}\n\n\
             ## Field Coverage\n\n{sec}\n\n\
             ## Credit Pricing\n\n{sec}\n\n\
             ## Webhook Idempotency\n\n{sec}\n\n\
             ## Rollout Checklist\n\n{sec}"
        );

        let article_id = new_uuid_v7();
        let ts = now_utc_iso();
        sqlx::query(
            "INSERT INTO articles (
                id, product_id, scheduled_keyword_id, keyword, title, slug, meta_description,
                content_markdown, content_html, image_url, image_local_path, image_alt,
                tags_json, seo_score, seo_breakdown_json, fact_audit_json, slop_lint_json,
                word_count, status, created_at, updated_at
            ) VALUES (?, ?, ?, 'contact enrichment api', 'contact enrichment api: Complete Engineering Guide', 'contact-enrichment-api',
                'Compare contact enrichment api latency, credit pricing, and webhook retry patterns for modern B2B engineering pipelines.',
                ?, '<h2>How</h2>', 'https://assets.acmeapi.example/blog/cover.webp', NULL,
                'contact enrichment api cover diagram', '[]', 100, '{}', '{}', '{}', 1260, 'ready', ?, ?)",
        )
        .bind(&article_id)
        .bind(&acmeapi.id)
        .bind(&sched_id)
        .bind(&body_md)
        .bind(&ts)
        .bind(&ts)
        .execute(&engine.pool)
        .await
        .unwrap();

        // 1. CLI `articles score --article-id` must match MCP `outwriter_score_article` (12/12 wordCount for Short, 10/10 internalLinks including portfolio Northstar)
        let cli_score_out = execute_cli_to_string(
            Cli::try_parse_from([
                "outwriter",
                "--data-dir",
                data_dir,
                "--json",
                "articles",
                "score",
                "--article-id",
                &article_id,
            ])
            .unwrap(),
            Some(engine.clone()),
        )
        .await
        .unwrap();
        let cli_report: Value = serde_json::from_str(&cli_score_out).unwrap();

        let mcp_req = serde_json::json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "tools/call",
            "params": {
                "name": "outwriter_score_article",
                "arguments": { "article_id": article_id }
            }
        });
        let mut mcp_out = Vec::new();
        mcp::serve_mcp_io(
            engine.clone(),
            Cursor::new(format!("{mcp_req}\n").into_bytes()),
            &mut mcp_out,
        )
        .await
        .unwrap();
        let mcp_envelope: Value = serde_json::from_slice(&mcp_out).unwrap();
        let mcp_report: Value = serde_json::from_str(
            mcp_envelope["result"]["content"][0]["text"]
                .as_str()
                .unwrap(),
        )
        .unwrap();

        assert_eq!(cli_report, mcp_report);

        let find_pts = |rep: &Value, key: &str| -> u64 {
            rep["checks"]
                .as_array()
                .unwrap()
                .iter()
                .find(|c| c["key"] == key)
                .unwrap()["earned_points"]
                .as_u64()
                .unwrap()
        };
        assert_eq!(find_pts(&cli_report, "wordCount"), 12);
        assert_eq!(find_pts(&cli_report, "internalLinks"), 10);

        // 2. Explicit CLI overrides (`--word-floor 2200 --target-internal-links 5`) must override DB defaults
        let cli_override_out = execute_cli_to_string(
            Cli::try_parse_from([
                "outwriter",
                "--data-dir",
                data_dir,
                "--json",
                "articles",
                "score",
                "--article-id",
                &article_id,
                "--word-floor",
                "2200",
                "--target-internal-links",
                "5",
            ])
            .unwrap(),
            Some(engine),
        )
        .await
        .unwrap();
        let override_report: Value = serde_json::from_str(&cli_override_out).unwrap();
        assert!(find_pts(&override_report, "wordCount") < 12);
        assert!(find_pts(&override_report, "internalLinks") < 10);
    }
}
