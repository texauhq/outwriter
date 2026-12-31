#![allow(clippy::double_must_use)]

pub mod sqlx {
    pub use sqlx_core::error::Error;
    pub use sqlx_core::migrate;
    pub use sqlx_core::query::query;
    pub use sqlx_core::query_as::query_as;
    pub use sqlx_core::query_scalar::query_scalar;
    pub use sqlx_core::row::Row;
    pub use sqlx_core::transaction::Transaction;
    pub use sqlx_sqlite::{self as sqlite, Sqlite, SqlitePool};
}

pub mod articles;
pub mod citations;
pub mod db;
pub mod gsc;
pub mod keywords;
pub mod knowledge;
pub mod models;
pub mod providers;
pub mod publishers;
pub mod scalable;
pub mod scheduler;
pub mod secrets;
pub mod visuals;

use std::sync::Arc;

use crate::sqlx::SqlitePool;
use thiserror::Error;
use tokio::sync::broadcast;

use crate::articles::pipeline::ArticlePipeline;
use crate::citations::CitationService;
use crate::db::products::ProductRepo;
use crate::gsc::client::GscClient;
use crate::gsc::improvements::ImprovementService;
use crate::keywords::chat::KeywordChatService;
use crate::keywords::links::LinkTargetService;
use crate::keywords::serp::{KeywordMetricsProvider, SerpAndGscMetricsProvider};
use crate::knowledge::facts::KnowledgeService;
use crate::providers::assets::{AssetStore, LocalAssetStore};
use crate::providers::cli::{CliRunner, LocalSubprocessRunner, ReloadableCliRunner};
use crate::providers::images::{DeterministicSvgProvider, ImageProvider};
use crate::publishers::PublisherService;
use crate::scheduler::{SchedulerService, TickSummary};
use crate::secrets::Vault;

#[derive(Debug, Error)]
pub enum EngineError {
    #[error("database error: {0}")]
    Database(#[from] sqlx::Error),

    #[error("migration error: {0}")]
    Migration(#[from] sqlx::migrate::MigrateError),

    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),

    #[error("JSON serialization error: {0}")]
    Json(#[from] serde_json::Error),

    #[error("secrets vault error: {0}")]
    Vault(String),

    #[error("entity not found: {0}")]
    NotFound(String),

    #[error("validation error: {0}")]
    Validation(String),

    #[error("conflict: {0}")]
    Conflict(String),

    #[error("external error: {0}")]
    External(String),
}

#[derive(Clone)]
pub struct OutWriterEngine {
    pub pool: SqlitePool,
    pub vault: Arc<Vault>,
    pub cli_runner: Arc<dyn CliRunner>,
    reloadable_cli: Arc<ReloadableCliRunner>,
    cli_runner_overridden: bool,
    pub keyword_metrics: Arc<dyn KeywordMetricsProvider>,
    pub image_provider: Arc<dyn ImageProvider>,
    pub asset_store: Arc<dyn AssetStore>,
    asset_store_overridden: bool,
    pub assets_dir: Option<std::path::PathBuf>,
    scheduler_events: broadcast::Sender<TickSummary>,
    scheduler_lock: Arc<tokio::sync::Mutex<()>>,
}

impl OutWriterEngine {
    pub fn new(pool: SqlitePool, vault: Vault) -> Self {
        let initial_cli: Arc<dyn CliRunner> = Arc::new(LocalSubprocessRunner::default());
        let reloadable_cli = Arc::new(ReloadableCliRunner::new(initial_cli));
        let cli_runner: Arc<dyn CliRunner> = reloadable_cli.clone();
        let keyword_metrics: Arc<dyn KeywordMetricsProvider> =
            Arc::new(SerpAndGscMetricsProvider::new(pool.clone()));
        let image_provider: Arc<dyn ImageProvider> =
            Arc::new(DeterministicSvgProvider::with_cli_runner(cli_runner.clone()));
        let asset_store: Arc<dyn AssetStore> = Arc::new(LocalAssetStore::new(
            std::env::temp_dir().join("outwriter-assets"),
            "./assets",
        ));
        let (scheduler_events, _) = broadcast::channel(64);
        Self {
            pool,
            vault: Arc::new(vault),
            cli_runner,
            reloadable_cli,
            cli_runner_overridden: false,
            keyword_metrics,
            image_provider,
            asset_store,
            asset_store_overridden: false,
            assets_dir: None,
            scheduler_events,
            scheduler_lock: Arc::new(tokio::sync::Mutex::new(())),
        }
    }

    pub fn with_cli_runner(mut self, cli_runner: Arc<dyn CliRunner>) -> Self {
        self.reloadable_cli.replace(cli_runner);
        self.cli_runner_overridden = true;
        if self.image_provider.provider_id() == "deterministic_svg" {
            self.image_provider =
                Arc::new(DeterministicSvgProvider::with_cli_runner(self.cli_runner.clone()));
        }
        self
    }

    pub fn with_default_cli_runner(mut self, cli_runner: Arc<dyn CliRunner>) -> Self {
        self.reloadable_cli.replace(cli_runner);
        if self.image_provider.provider_id() == "deterministic_svg" {
            self.image_provider =
                Arc::new(DeterministicSvgProvider::with_cli_runner(self.cli_runner.clone()));
        }
        self
    }

    pub fn is_cli_runner_overridden(&self) -> bool {
        self.cli_runner_overridden
    }

    /// Live-reloads both the shared `CliRunner` and `Vault` in place so background scheduler tasks
    /// and all engine services immediately observe updated CLI paths, concurrency limits, and vault mode.
    pub fn reload_runtime(&self, cli_runner: Arc<dyn CliRunner>, vault: Vault) {
        self.reloadable_cli.replace(cli_runner);
        self.vault.replace(vault);
    }

    pub fn reload_vault(&self, vault: Vault) {
        self.vault.replace(vault);
    }

    pub fn with_keyword_metrics(
        mut self,
        keyword_metrics: Arc<dyn KeywordMetricsProvider>,
    ) -> Self {
        self.keyword_metrics = keyword_metrics;
        self
    }

    pub fn with_image_provider(mut self, image_provider: Arc<dyn ImageProvider>) -> Self {
        self.image_provider = image_provider;
        self
    }

    pub fn with_asset_store(mut self, asset_store: Arc<dyn AssetStore>) -> Self {
        self.asset_store = asset_store;
        self.asset_store_overridden = true;
        self
    }

    pub fn with_default_asset_store(mut self, asset_store: Arc<dyn AssetStore>) -> Self {
        self.asset_store = asset_store;
        self
    }

    pub fn with_assets_dir(mut self, assets_dir: std::path::PathBuf) -> Self {
        self.assets_dir = Some(assets_dir);
        self
    }

    pub fn articles(&self) -> ArticlePipeline {
        ArticlePipeline::new(
            self.pool.clone(),
            self.vault.clone(),
            self.cli_runner.clone(),
            self.image_provider.clone(),
            self.asset_store.clone(),
            self.asset_store_overridden,
        )
        .with_assets_dir(self.assets_dir.clone())
    }

    pub fn products(&self) -> ProductRepo {
        ProductRepo::new(self.pool.clone())
    }

    pub fn knowledge(&self) -> KnowledgeService {
        KnowledgeService::new(self.pool.clone(), self.cli_runner.clone())
    }

    pub fn link_targets(&self) -> LinkTargetService {
        LinkTargetService::new(self.pool.clone(), self.cli_runner.clone())
    }

    pub fn keyword_chat(&self) -> KeywordChatService {
        KeywordChatService::new(
            self.pool.clone(),
            self.cli_runner.clone(),
            self.keyword_metrics.clone(),
        )
    }

    pub fn publishers(&self) -> PublisherService {
        PublisherService::new(self.pool.clone(), self.vault.clone())
    }

    pub fn gsc(&self) -> GscClient {
        GscClient::new(self.pool.clone(), self.vault.clone())
    }

    pub fn improvements(&self) -> ImprovementService {
        ImprovementService::new(
            self.pool.clone(),
            self.vault.clone(),
            self.cli_runner.clone(),
        )
    }

    pub fn citations(&self) -> CitationService {
        CitationService::new(self.pool.clone(), self.cli_runner.clone())
    }

    pub fn scalable(&self) -> crate::scalable::ScalablePagesService {
        crate::scalable::ScalablePagesService::new(
            self.pool.clone(),
            self.cli_runner.clone(),
            self.keyword_metrics.clone(),
        )
    }

    pub fn scheduler(&self) -> SchedulerService {
        SchedulerService::new(
            self.clone(),
            self.scheduler_events.clone(),
            self.scheduler_lock.clone(),
        )
    }
}
