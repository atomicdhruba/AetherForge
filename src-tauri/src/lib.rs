mod attachments;
mod commands;

use std::sync::{Arc, Mutex, RwLock};

use tauri::{
    menu::{Menu, MenuItem},
    tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent},
    Emitter, Manager, RunEvent, WindowEvent,
};
use ucc_agent::AgentRuntime;
use ucc_core::{default_app_data_dir, GatewayMode, InterruptedRunInfo, UccStore};
use ucc_gateway::{BuiltinServerManager, GatewayClient};
use ucc_tools::ToolRuntime;

pub struct AppState {
    pub store: UccStore,
    pub gateway: RwLock<Arc<GatewayClient>>,
    pub builtin_server: Arc<BuiltinServerManager>,
    pub tools: Arc<ToolRuntime>,
    pub agent: Arc<AgentRuntime>,
    pub interrupted_runs: Mutex<Vec<InterruptedRunInfo>>,
}

impl AppState {
    fn init() -> Result<(Self, ucc_core::AppSettings), String> {
        if let Err(e) = ucc_core::migrate_legacy_app_data_dir() {
            tracing::warn!(error = %e, "Failed migrating legacy data dir");
        }
        let data_dir = default_app_data_dir();
        let db_path = data_dir.join("ucc.db");
        let store = UccStore::open(&db_path).map_err(|e| e.to_string())?;
        let settings = store
            .ensure_self_dependent_defaults()
            .map_err(|e| e.to_string())?;
        let gateway = Arc::new(
            GatewayClient::with_store(settings.gateway.clone(), store.clone())
                .map_err(|e| e.to_string())?,
        );
        let builtin_server = Arc::new(BuiltinServerManager::new());
        let tools = Arc::new(ToolRuntime::new());
        let agent = Arc::new(AgentRuntime::new(
            store.clone(),
            Arc::clone(&gateway),
            Arc::clone(&tools),
        ));
        Ok((
            Self {
                store,
                gateway: RwLock::new(gateway),
                builtin_server,
                tools,
                agent,
                interrupted_runs: Mutex::new(Vec::new()),
            },
            settings,
        ))
    }

    pub fn current_gateway(&self) -> Result<Arc<GatewayClient>, String> {
        self.gateway
            .read()
            .map(|g| Arc::clone(&g))
            .map_err(|_| "Gateway lock poisoned".to_string())
    }
}

fn show_main_window(app: &tauri::AppHandle) {
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.unminimize();
        let _ = window.show();
        let _ = window.set_focus();
    }
}

pub fn run() {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "info,ucc_core=debug,ucc_gateway=debug,ucc_agent=debug".into()),
        )
        .init();

    let (state, initial_settings) =
        AppState::init().expect("failed to initialize AetherForge state");
    let startup_gw = state.current_gateway().ok();
    let startup_store = state.store.clone();
    let startup_builtin_server = Arc::clone(&state.builtin_server);
    let startup_agent = Arc::clone(&state.agent);
    let startup_tools = Arc::clone(&state.tools);
    let exit_tools = Arc::clone(&state.tools);
    let exit_builtin_server = Arc::clone(&state.builtin_server);
    let exit_store = state.store.clone();
    let exit_gateway_cfg = initial_settings.gateway.clone();
    let startup_mcp_servers = state.store.list_mcp_servers().unwrap_or_default();

    let app = tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .manage(state)
        .on_window_event(|window, event| {
            if window.label() == "main" {
                if let WindowEvent::CloseRequested { api, .. } = event {
                    // Minimize to tray so running agent sessions & terminals stay alive.
                    api.prevent_close();
                    let _ = window.hide();
                }
            }
        })
        .setup(move |app| {
            let show_i =
                MenuItem::with_id(app, "show", "Open Dashboard / Show Window", true, None::<&str>)?;
            let hide_i = MenuItem::with_id(app, "hide", "Hide Window", true, None::<&str>)?;
            let quit_i = MenuItem::with_id(app, "quit", "Quit", true, None::<&str>)?;
            let menu = Menu::with_items(app, &[&show_i, &hide_i, &quit_i])?;

            let mut tray_builder = TrayIconBuilder::with_id("main-tray")
                .menu(&menu)
                .tooltip("AetherForge — Self-Contained AI Coding Workbench")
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
                .on_menu_event(|app, event| match event.id.as_ref() {
                    "show" => show_main_window(app),
                    "hide" => {
                        if let Some(window) = app.get_webview_window("main") {
                            let _ = window.hide();
                        }
                    }
                    "quit" => {
                        app.exit(0);
                    }
                    _ => {}
                });

            if let Some(icon) = app.default_window_icon() {
                tray_builder = tray_builder.icon(icon.clone());
            }
            let _tray = tray_builder.build(app)?;

            // Recover any runs left running/waiting_permission from an ungraceful exit.
            let state_ref = app.state::<AppState>();
            match state_ref.store.recover_interrupted_runs() {
                Ok(recovered) if !recovered.is_empty() => {
                    tracing::warn!(
                        count = recovered.len(),
                        "Recovered interrupted agent runs from previous session"
                    );
                    if let Ok(mut guard) = state_ref.interrupted_runs.lock() {
                        *guard = recovered.clone();
                    }
                    let _ = app.emit("agent://interrupted_runs", &recovered);
                }
                Ok(_) => {}
                Err(e) => tracing::warn!(
                    error = %e,
                    "Failed to recover interrupted runs on startup"
                ),
            }

            // First-run optional read-only vault import from existing FreeLLMAPI Desktop DB.
            let has_keys = !startup_store.list_vault_keys().unwrap_or_default().is_empty();
            let has_models = !startup_store.list_vault_models().unwrap_or_default().is_empty();
            if !has_keys && !has_models {
                let freellm_dir =
                    ucc_gateway::discovery::resolve_freellmapi_data_dir(&initial_settings.gateway);
                if freellm_dir.join("freeapi.db").exists() {
                    match ucc_gateway::import_freellmapi_vault(&startup_store, &freellm_dir) {
                        Ok(res) => tracing::info!(
                            keys_imported = res.keys_imported,
                            keys_skipped = res.keys_skipped,
                            models_imported = res.models_imported,
                            warnings = res.warnings.len(),
                            "Optional first-run vault import completed"
                        ),
                        Err(e) => tracing::warn!(
                            error = %e,
                            "Optional first-run vault import skipped"
                        ),
                    }
                }
            }

            // Always ensure built-in keyless providers, starter models, and local app key exist.
            match ucc_gateway::seed_builtin_defaults(&startup_store) {
                Ok(seeded) if seeded > 0 => tracing::info!(
                    seeded_items = seeded,
                    "Seeded built-in keyless providers and starter models"
                ),
                Ok(_) => {}
                Err(e) => tracing::warn!(
                    error = %e,
                    "Failed seeding built-in keyless defaults"
                ),
            }

            // Backfill monthly token budgets and limits (100% standalone, optional read-only freeapi.db enrichment).
            let freellm_dir =
                ucc_gateway::discovery::resolve_freellmapi_data_dir(&initial_settings.gateway);
            let opt_freellm_dir = freellm_dir.join("freeapi.db").exists().then_some(freellm_dir);
            match ucc_gateway::backfill_model_budgets(&startup_store, opt_freellm_dir.as_deref()) {
                Ok((models_updated, usage_synced)) if models_updated > 0 || usage_synced > 0 => {
                    tracing::info!(
                        models_updated,
                        usage_synced,
                        "Backfilled monthly token budgets and usage"
                    );
                }
                Ok(_) => {}
                Err(e) => tracing::warn!(
                    error = %e,
                    "Failed backfilling monthly model budgets"
                ),
            }

            // Start in-process loopback HTTP gateway when in BuiltIn mode.
            if initial_settings.gateway.mode == GatewayMode::BuiltIn
                && initial_settings.gateway.builtin_server_enabled
            {
                let srv = Arc::clone(&startup_builtin_server);
                let store = startup_store.clone();
                let gw_cfg = initial_settings.gateway.clone();
                let agent = Arc::clone(&startup_agent);
                tauri::async_runtime::spawn(async move {
                    match srv.start(store, gw_cfg).await {
                        Ok(st) => {
                            agent.set_builtin_server_url(Some(st.base_url.clone())).await;
                            tracing::info!(
                                base_url = %st.base_url,
                                active_keys = st.active_key_count,
                                enabled_models = st.enabled_model_count,
                                "Started built-in AetherForge loopback gateway"
                            );
                        }
                        Err(e) => tracing::warn!(
                            error = %e,
                            "Failed to start built-in AetherForge loopback gateway"
                        ),
                    }
                });
            } else if initial_settings.gateway.mode != GatewayMode::BuiltIn
                && initial_settings.gateway.auto_launch_freellmapi
            {
                // External FreeLLMAPI discovery / auto-launch only in external modes.
                if let Some(gw) = startup_gw.clone() {
                    tauri::async_runtime::spawn(async move {
                        match gw.ensure_freellmapi_running().await {
                            Ok(h) => tracing::info!(
                                reachable = h.reachable,
                                base_url = %h.base_url,
                                "Startup FreeLLMAPI check finished"
                            ),
                            Err(e) => tracing::warn!(
                                error = %e,
                                "Startup FreeLLMAPI auto-launch failed"
                            ),
                        }
                    });
                }
            }

            // Best-effort async auto-connect for persisted enabled MCP servers.
            for cfg in startup_mcp_servers.into_iter().filter(|c| c.enabled) {
                let tools = Arc::clone(&startup_tools);
                tauri::async_runtime::spawn(async move {
                    let id = cfg.id.clone();
                    match tools.mcp_connect(cfg).await {
                        Ok(status) => tracing::info!(
                            server_id = %id,
                            tools = status.tools.len(),
                            "Connected persisted MCP server"
                        ),
                        Err(e) => tracing::warn!(
                            server_id = %id,
                            error = %e,
                            "Failed to auto-connect persisted MCP server"
                        ),
                    }
                });
            }

            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            // Settings & Sessions (12)
            commands::get_app_settings,
            commands::save_app_settings,
            commands::list_sessions,
            commands::create_session,
            commands::get_session,
            commands::update_session,
            commands::delete_session,
            commands::fork_session,
            commands::list_turns,
            commands::get_todos,
            commands::get_session_context_info,
            commands::list_subagents,
            // Agent Control (5)
            commands::send_message,
            commands::cancel_run,
            commands::resolve_permission,
            commands::compact_session,
            commands::probe_claude_cli,
            // Permissions & Hooks (6)
            commands::list_permission_rules,
            commands::upsert_permission_rule,
            commands::delete_permission_rule,
            commands::list_hooks,
            commands::upsert_hook,
            commands::delete_hook,
            // Checkpoints, Diffs, Workspace & Git (15)
            commands::list_checkpoints,
            commands::get_checkpoint,
            commands::rollback_checkpoint,
            commands::get_file_diff,
            commands::list_workspace_files,
            commands::read_workspace_file,
            commands::write_workspace_file,
            commands::save_claude_md,
            commands::load_project_context,
            commands::get_git_status,
            commands::get_git_diff,
            commands::git_list_worktrees,
            commands::git_create_worktree,
            commands::git_stage,
            commands::git_commit,
            // FreeLLMAPI & FCC Gateway Control Center (26)
            commands::get_gateway_health,
            commands::get_gateway_status,
            commands::launch_freellmapi,
            commands::list_models,
            commands::get_provider_health,
            commands::get_quota_outlook,
            commands::get_routing_config,
            commands::set_routing_strategy,
            commands::get_anthropic_map,
            commands::set_anthropic_map,
            commands::get_compression_config,
            commands::set_compression_config,
            commands::get_compression_stats,
            commands::get_fusion_config,
            commands::set_fusion_config,
            commands::get_usage_summary,
            commands::get_cache_stats,
            commands::clear_gateway_cache,
            commands::get_gateway_mcp_status,
            commands::set_gateway_mcp_enabled,
            commands::list_client_profiles,
            commands::create_client_profile,
            commands::get_fcc_status,
            commands::sync_fcc_link,
            commands::sync_claude_code_settings,
            commands::web_search,
            // MCP Host (7)
            commands::list_mcp_servers,
            commands::upsert_mcp_server,
            commands::delete_mcp_server,
            commands::connect_mcp_server,
            commands::disconnect_mcp_server,
            commands::import_workspace_mcp_servers,
            commands::call_mcp_tool,
            // ConPTY Terminal (5)
            commands::pty_create,
            commands::pty_write,
            commands::pty_resize,
            commands::pty_list,
            commands::pty_kill,
            // Wave 2: FTS5 Search & Crash Recovery (3)
            commands::search_sessions,
            commands::list_interrupted_runs,
            commands::dismiss_interrupted_runs,
            // Wave 2: AST RepoMap & Live LSP Diagnostics (5)
            commands::build_repo_map,
            commands::find_symbols,
            commands::lsp_status,
            commands::lsp_notify_file_changed,
            commands::lsp_diagnostics,
            // Wave 2: Background Tasks (4)
            commands::bg_list,
            commands::bg_output,
            commands::bg_kill,
            commands::bg_start,
            // Wave 2: Worktree Merge & Remove (2)
            commands::git_merge_worktree,
            commands::git_remove_worktree,
            // Wave 2: Headless Browser / Visual Verification (2)
            commands::browser_action,
            commands::browser_status,
            // Wave 2: Semantic Codebase RAG (3)
            commands::semantic_index_workspace,
            commands::semantic_search_workspace,
            commands::semantic_index_status,
            // Wave 2: Managed FCC Sidecar, Analytics & Multimodal Generation (5)
            commands::launch_fcc,
            commands::stop_fcc,
            commands::gateway_analytics_summary,
            commands::gateway_generate_image,
            commands::gateway_generate_speech,
            // Wave 2: MCP Resources & Prompts (2)
            commands::mcp_read_resource,
            commands::mcp_get_prompt,
            // Wave B: Built-in FreeLLM Vault, App API Keys, Catalog & Server (16)
            commands::import_freellmapi_vault,
            commands::list_provider_catalog,
            commands::list_vault_keys,
            commands::upsert_vault_key,
            commands::delete_vault_key,
            commands::reveal_vault_key,
            commands::test_vault_key,
            commands::list_app_api_keys,
            commands::create_app_api_key,
            commands::revoke_app_api_key,
            commands::reveal_app_api_key,
            commands::list_vault_models,
            commands::toggle_vault_model,
            commands::builtin_server_status,
            commands::start_builtin_server,
            commands::stop_builtin_server,
            // Wave G: Monthly Provider Token Budget & Quota Backfill (2)
            commands::get_monthly_token_budget,
            commands::sync_monthly_budgets,
            // Wave L: Native Window Fullscreen Controls (2)
            commands::get_fullscreen,
            commands::toggle_fullscreen,
            // Wave N: Native Clipboard & File Attachments (2)
            commands::read_local_attachment_paths,
            commands::read_clipboard_attachments,
        ])
        .build(tauri::generate_context!())
        .expect("error while building AetherForge");

    app.run(move |_app_handle, event| {
        if let RunEvent::Exit = event {
            // Best-effort clean shutdown of built-in gateway & LSP child processes on exit.
            let tools = Arc::clone(&exit_tools);
            let srv = Arc::clone(&exit_builtin_server);
            let store = exit_store.clone();
            let gw_cfg = exit_gateway_cfg.clone();
            tauri::async_runtime::block_on(async move {
                let _ = srv.stop(Some(&store), &gw_cfg).await;
                tools.lsp_shutdown_all().await;
            });
        }
    });
}
