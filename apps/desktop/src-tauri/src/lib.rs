#![allow(clippy::double_must_use)]

pub mod commands;
pub mod path_install;

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use outwriter_engine::db::init_pool;
use outwriter_engine::db::products::ProductRepo;
use outwriter_engine::models::{MachineSettings, VaultMode};
use outwriter_engine::providers::assets::LocalAssetStore;
use outwriter_engine::providers::cli::LocalSubprocessRunner;
use outwriter_engine::scheduler::DEFAULT_SCHEDULER_INTERVAL;
use outwriter_engine::secrets::Vault;
use outwriter_engine::{EngineError, OutWriterEngine};
use rand::RngCore;
use tauri::image::Image;
use tauri::menu::{Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Emitter, Manager, WindowEvent};
use tokio::sync::watch;

use crate::commands::{DesktopController, EVENT_SCHEDULER_TICK};

pub const TRAY_ID: &str = "outwriter-tray";
pub const MENU_ID_OPEN: &str = "open_outwriter";
pub const MENU_ID_TOGGLE_SCHEDULER: &str = "toggle_scheduler";
pub const MENU_ID_QUIT: &str = "quit_outwriter";

pub struct AppState {
    controller: DesktopController,
    shutdown_tx: Mutex<Option<watch::Sender<bool>>>,
    tray_available: AtomicBool,
}

impl AppState {
    pub fn new(controller: DesktopController, shutdown_tx: watch::Sender<bool>) -> Self {
        Self {
            controller,
            shutdown_tx: Mutex::new(Some(shutdown_tx)),
            tray_available: AtomicBool::new(false),
        }
    }

    pub fn controller(&self) -> &DesktopController {
        &self.controller
    }

    pub fn set_tray_available(&self, available: bool) {
        self.tray_available.store(available, Ordering::Relaxed);
    }

    pub fn is_tray_available(&self) -> bool {
        self.tray_available.load(Ordering::Relaxed)
    }

    pub fn signal_shutdown(&self) {
        if let Ok(mut guard) = self.shutdown_tx.lock()
            && let Some(tx) = guard.take()
        {
            let _ = tx.send(true);
        }
    }
}

pub fn default_platform_data_dir() -> PathBuf {
    if let Some(override_dir) = std::env::var_os("OUTWRITER_DATA_DIR")
        .map(PathBuf::from)
        .filter(|p| !p.as_os_str().is_empty())
    {
        return override_dir;
    }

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

pub fn resolve_desktop_data_and_db_paths(data_dir_override: Option<&Path>) -> (PathBuf, PathBuf) {
    let dir = data_dir_override
        .map(Path::to_path_buf)
        .unwrap_or_else(default_platform_data_dir);
    let db = dir.join("outwriter.db");
    (dir, db)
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

pub fn build_desktop_vault(
    settings: &MachineSettings,
    data_dir: &Path,
) -> Result<Vault, EngineError> {
    let key_bytes = load_or_init_vault_key(data_dir)?;
    let vault_path = data_dir.join("secrets.vault");
    Ok(match settings.vault_mode {
        VaultMode::Keyring => {
            Vault::new_keyring_with_fallback("com.outwriter.app", &vault_path, &key_bytes)
        }
        VaultMode::EncryptedFile => Vault::new_file(&vault_path, &key_bytes),
    })
}

pub async fn open_desktop_controller(
    data_dir_override: Option<&Path>,
) -> Result<DesktopController, EngineError> {
    let (data_dir, db_path) = resolve_desktop_data_and_db_paths(data_dir_override);
    let pool = init_pool(&db_path).await?;
    let settings = ProductRepo::new(pool.clone())
        .get_machine_settings()
        .await?;
    let vault = build_desktop_vault(&settings, &data_dir)?;

    let runner = LocalSubprocessRunner::from_machine_settings(&settings)?;
    let default_assets = LocalAssetStore::new(data_dir.join("assets"), "./assets");

    let engine = OutWriterEngine::new(pool, vault)
        .with_default_cli_runner(Arc::new(runner))
        .with_default_asset_store(Arc::new(default_assets))
        .with_assets_dir(data_dir.join("assets"));

    Ok(DesktopController::new(
        engine,
        data_dir,
        settings.scheduler_enabled,
    ))
}

pub fn should_prevent_close_to_tray_with_availability(
    scheduler_enabled: bool,
    tray_available: bool,
) -> bool {
    scheduler_enabled && tray_available
}

pub fn should_prevent_close_to_tray(scheduler_enabled: bool) -> bool {
    should_prevent_close_to_tray_with_availability(scheduler_enabled, true)
}

fn show_main_window(app: &AppHandle) {
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.unminimize();
        let _ = window.show();
        let _ = window.set_focus();
    }
}

fn setup_system_tray(app: &AppHandle) -> tauri::Result<()> {
    let open_item = MenuItem::with_id(app, MENU_ID_OPEN, "Open OutWriter", true, None::<&str>)?;
    let toggle_scheduler_item = MenuItem::with_id(
        app,
        MENU_ID_TOGGLE_SCHEDULER,
        "Toggle Background Scheduler",
        true,
        None::<&str>,
    )?;
    let separator = PredefinedMenuItem::separator(app)?;
    let quit_item = MenuItem::with_id(app, MENU_ID_QUIT, "Quit OutWriter", true, None::<&str>)?;

    let menu = Menu::with_items(
        app,
        &[&open_item, &toggle_scheduler_item, &separator, &quit_item],
    )?;

    let tray_icon = match app.default_window_icon().cloned() {
        Some(icon) => icon,
        None => Image::from_bytes(include_bytes!("../icons/32x32.png"))?,
    };

    TrayIconBuilder::with_id(TRAY_ID)
        .icon(tray_icon)
        .tooltip("OutWriter")
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(|app_handle, event| match event.id().as_ref() {
            MENU_ID_OPEN => {
                show_main_window(app_handle);
            }
            MENU_ID_TOGGLE_SCHEDULER => {
                let handle = app_handle.clone();
                tauri::async_runtime::spawn(async move {
                    if let Some(state) = handle.try_state::<AppState>()
                        && let Ok(updated) =
                            state.controller().toggle_background_scheduler().await
                    {
                        let _ = handle.emit("machine-settings:updated", &updated);
                    }
                });
            }
            MENU_ID_QUIT => {
                if let Some(state) = app_handle.try_state::<AppState>() {
                    state.signal_shutdown();
                }
                app_handle.exit(0);
            }
            _ => {}
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                show_main_window(tray.app_handle());
            }
        })
        .build(app)?;

    Ok(())
}

pub fn run() {
    match tauri::Builder::default()
        .plugin(tauri_plugin_updater::Builder::new().build())
        .setup(|app| {
            let controller = tauri::async_runtime::block_on(open_desktop_controller(None))
                .map_err(|e| std::io::Error::other(format!("OutWriter engine init failed: {e}")))?;

            let (shutdown_tx, shutdown_rx) = watch::channel(false);

            // Forward background & manual scheduler ticks to frontend window listeners
            // and keep close-to-tray `scheduler_enabled` cache synced with external CLI updates.
            let mut tick_rx = controller.engine().scheduler().subscribe();
            let app_for_events = app.handle().clone();
            let controller_for_ticks = controller.clone();
            tauri::async_runtime::spawn(async move {
                while let Ok(summary) = tick_rx.recv().await {
                    controller_for_ticks.set_scheduler_enabled_cached(summary.scheduler_enabled);
                    let _ = app_for_events.emit(EVENT_SCHEDULER_TICK, &summary);
                }
            });

            // Start 60-second background scheduler loop (with interrupted job crash recovery)
            let scheduler = controller.engine().scheduler();
            tauri::async_runtime::spawn(async move {
                let handle =
                    scheduler.spawn_background_loop(DEFAULT_SCHEDULER_INTERVAL, shutdown_rx);
                let _ = handle.await;
            });

            app.manage(AppState::new(controller, shutdown_tx));
            match setup_system_tray(app.handle()) {
                Ok(()) => {
                    app.state::<AppState>().set_tray_available(true);
                }
                Err(err) => {
                    #[cfg(target_os = "linux")]
                    eprintln!(
                        "warning: system tray unavailable on this Linux desktop environment ({err}); continuing without tray icon"
                    );
                    #[cfg(not(target_os = "linux"))]
                    return Err(err.into());
                }
            }

            Ok(())
        })
        .on_window_event(|window, event| {
            if window.label() == "main"
                && let WindowEvent::CloseRequested { api, .. } = event
                && let Some(state) = window.try_state::<AppState>()
                && should_prevent_close_to_tray_with_availability(
                    state.controller().is_scheduler_enabled(),
                    state.is_tray_available(),
                )
            {
                api.prevent_close();
                let _ = window.hide();
            }
        })
        .invoke_handler(tauri::generate_handler![
            commands::list_products,
            commands::upsert_product,
            commands::delete_product,
            commands::export_product_bundle,
            commands::import_product_bundle,
            commands::get_provider_health,
            commands::get_machine_settings,
            commands::update_machine_settings,
            commands::list_competitors,
            commands::upsert_competitor,
            commands::delete_competitor,
            commands::list_target_audiences,
            commands::upsert_target_audience,
            commands::delete_target_audience,
            commands::list_knowledge_sources,
            commands::delete_knowledge_source,
            commands::list_facts,
            commands::upsert_fact,
            commands::delete_fact,
            commands::ingest_knowledge_source,
            commands::reread_website,
            commands::toggle_fact,
            commands::list_calendar,
            commands::list_stored_keywords,
            commands::schedule_keywords,
            commands::move_scheduled_keyword,
            commands::unschedule_keyword,
            commands::update_scheduled_keyword_answers,
            commands::list_playbooks,
            commands::list_chat_conversations,
            commands::get_chat_messages,
            commands::send_keyword_chat,
            commands::sync_link_targets,
            commands::list_link_targets,
            commands::upsert_link_target,
            commands::toggle_link_target_priority,
            commands::delete_link_target,
            commands::generate_article_now,
            commands::list_articles,
            commands::get_article,
            commands::list_article_revisions,
            commands::save_article_edits,
            commands::score_article_live,
            commands::lint_slop_live,
            commands::regenerate_cover,
            commands::publish_article,
            commands::reaudit_article_facts,
            commands::transition_article_status,
            commands::upload_product_logo,
            commands::delete_product_logo,
            commands::set_keyword_human_review_hold,
            commands::get_scalable_pages_overview,
            commands::update_scalable_hub_config,
            commands::quick_add_scalable_pages,
            commands::verify_cms_schema,
            commands::create_manual_improvement_task,
            commands::get_gsc_connection,
            commands::upsert_gsc_connection,
            commands::delete_gsc_connection,
            commands::list_gsc_metrics,
            commands::sync_gsc,
            commands::discover_improvements,
            commands::list_improvements,
            commands::backfill_improvement_baseline,
            commands::update_improvement_baseline,
            commands::update_improvement_brief,
            commands::schedule_improvement,
            commands::generate_improvement_brief,
            commands::execute_improvement,
            commands::approve_improvement,
            commands::prepare_citation_questions,
            commands::add_citation_question,
            commands::toggle_citation_question,
            commands::delete_citation_question,
            commands::list_citations,
            commands::run_citations_now,
            commands::list_integrations,
            commands::upsert_integration,
            commands::delete_integration,
            commands::test_integration_webhook,
            commands::install_cli_to_path,
            commands::save_s3_credentials,
            commands::run_scheduler_tick_now,
            commands::read_local_asset_data_url,
            commands::sync_product_design_system,
            commands::discover_local_models,
            commands::check_for_app_update,
            commands::install_app_update,
        ])
        .build(tauri::generate_context!())
    {
        Ok(app) => {
            app.run(|app_handle, event| {
                #[cfg(target_os = "macos")]
                if let tauri::RunEvent::Reopen {
                    has_visible_windows: false,
                    ..
                } = event
                {
                    show_main_window(app_handle);
                }
                #[cfg(not(target_os = "macos"))]
                let _ = (app_handle, event);
            });
        }
        Err(err) => {
            eprintln!("error while building OutWriter Tauri desktop application: {err}");
            std::process::exit(1);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn default_data_dir_and_open_desktop_controller_share_cli_storage_layout_and_tray_close_policy()
    {
        let dir = default_platform_data_dir();
        assert!(
            !dir.as_os_str().is_empty(),
            "default_platform_data_dir must return a non-empty platform path"
        );
        if cfg!(target_os = "macos") && std::env::var_os("OUTWRITER_DATA_DIR").is_none() {
            assert!(
                dir.to_string_lossy().ends_with("com.outwriter.app"),
                "macOS data dir must end with com.outwriter.app, got {}",
                dir.display()
            );
        }
        if cfg!(target_os = "linux") && std::env::var_os("OUTWRITER_DATA_DIR").is_none() {
            assert!(
                dir.to_string_lossy().ends_with("outwriter"),
                "Linux data dir must end with outwriter, got {}",
                dir.display()
            );
        }

        let tmp = tempfile::tempdir().unwrap();
        let (resolved_dir, resolved_db) = resolve_desktop_data_and_db_paths(Some(tmp.path()));
        assert_eq!(resolved_dir, tmp.path());
        assert_eq!(resolved_db, tmp.path().join("outwriter.db"));

        let controller = open_desktop_controller(Some(tmp.path())).await.unwrap();
        assert!(tmp.path().join("outwriter.db").exists());
        assert!(tmp.path().join("vault.key").exists());
        assert!(!controller.is_scheduler_enabled());
        assert!(!should_prevent_close_to_tray(
            controller.is_scheduler_enabled()
        ));

        controller.toggle_background_scheduler().await.unwrap();
        assert!(controller.is_scheduler_enabled());
        assert!(should_prevent_close_to_tray(
            controller.is_scheduler_enabled()
        ));
        assert!(should_prevent_close_to_tray_with_availability(true, true));
        assert!(!should_prevent_close_to_tray_with_availability(true, false));
        assert!(!should_prevent_close_to_tray_with_availability(false, true));
        assert!(!should_prevent_close_to_tray_with_availability(false, false));
    }
}
