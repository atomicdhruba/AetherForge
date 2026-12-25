//! Complete Tauri v2 IPC command surface mirroring `src/lib/ipc.ts` 1:1 (124 commands).

use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;

use serde::Serialize;
use tauri::{AppHandle, Emitter, State};
use ucc_core::{
    AgentEvent, AnthropicModelMap, AppApiKeyCreated, AppApiKeyInfo, AppSettings,
    AudioSpeechRequest, AudioSpeechResponse, BackgroundTaskInfo, BackgroundTaskOutput,
    BrowserActionRequest, BrowserActionResult, BrowserSessionInfo, BuiltinServerStatus,
    CacheStats, Checkpoint, CheckpointSummary, ClaudeCliInfo, ClientProfile, CompressionConfig,
    CompressionStats, CreateAppApiKeyRequest, CreateSessionRequest, EmbeddingChunkHit, FccStatus,
    FccSyncConfig, FccSyncResult, FileDiff, FileTreeEntry, ForkSessionRequest, FusionConfig,
    GatewayAnalyticsSummary, GatewayHealth, GatewayMcpStatus, GatewayMode, GatewayStatus,
    GitStatus, GitWorktree, HookMatcher, ImageGenRequest, ImageGenResponse,
    ImportFreeLlmVaultResult, InterruptedRunInfo, LspDiagnostic, LspServerStatus,
    McpConnectionState, McpPromptResult, McpResourceReadResult, McpServerConfig, McpServerStatus,
    McpToolCallRequest, McpToolCallResult, ModelInfo, MonthlyTokenBudgetSummary,
    PermissionResponse, PermissionRule,
    ProjectContext, ProviderCatalogEntry, ProviderHealth, PtyCreateRequest, PtyExitEvent,
    PtyOutputEvent, PtyResizeRequest, PtySessionInfo, PtyWriteRequest, QuotaOutlook,
    RepoMapSummary, RollbackResult, RoutingConfig, RoutingStrategy, SemanticIndexStatus,
    SendMessageRequest, Session, SessionContextInfo, SessionSearchHit, SessionSummary,
    SubagentInfo, SymbolInfo, TestVaultKeyResult, TodoItem, Turn, UpdateSessionRequest,
    UpsertVaultKeyRequest, UsageSummary, VaultKeyInfo, VaultModelInfo, WebSearchRequest,
    WebSearchResponse, WorktreeMergeResult,
};
use ucc_gateway::GatewayClient;

use crate::AppState;

// ============================================================================
// Settings & Sessions (12)
// ============================================================================

#[tauri::command]
pub fn get_app_settings(state: State<'_, AppState>) -> Result<AppSettings, String> {
    state.store.get_settings().map_err(Into::into)
}

#[tauri::command]
pub async fn save_app_settings(
    state: State<'_, AppState>,
    settings: AppSettings,
) -> Result<AppSettings, String> {
    state.store.save_settings(&settings).map_err(String::from)?;
    let new_gw = Arc::new(
        GatewayClient::with_store(settings.gateway.clone(), state.store.clone())
            .map_err(String::from)?,
    );
    state.agent.set_gateway(Arc::clone(&new_gw));
    if let Ok(mut guard) = state.gateway.write() {
        *guard = new_gw;
    }
    if settings.gateway.mode == GatewayMode::BuiltIn && settings.gateway.builtin_server_enabled {
        let st = state
            .builtin_server
            .start(state.store.clone(), settings.gateway.clone())
            .await
            .map_err(String::from)?;
        state.agent.set_builtin_server_url(Some(st.base_url)).await;
    } else {
        let _ = state
            .builtin_server
            .stop(Some(&state.store), &settings.gateway)
            .await;
        state.agent.set_builtin_server_url(None).await;
    }
    Ok(settings)
}

#[tauri::command]
pub fn list_sessions(
    state: State<'_, AppState>,
    include_archived: Option<bool>,
) -> Result<Vec<SessionSummary>, String> {
    state
        .store
        .list_sessions(include_archived.unwrap_or(false))
        .map_err(Into::into)
}

#[tauri::command]
pub fn create_session(
    state: State<'_, AppState>,
    req: CreateSessionRequest,
) -> Result<Session, String> {
    state.store.create_session(req).map_err(Into::into)
}

#[tauri::command]
pub fn get_session(state: State<'_, AppState>, id: String) -> Result<Session, String> {
    state.store.get_session(&id).map_err(Into::into)
}

#[tauri::command]
pub fn update_session(
    state: State<'_, AppState>,
    id: String,
    req: UpdateSessionRequest,
) -> Result<Session, String> {
    state.store.update_session(&id, req).map_err(Into::into)
}

#[tauri::command]
pub fn delete_session(state: State<'_, AppState>, id: String) -> Result<(), String> {
    state.store.delete_session(&id).map_err(Into::into)
}

#[tauri::command]
pub fn fork_session(
    state: State<'_, AppState>,
    req: ForkSessionRequest,
) -> Result<Session, String> {
    state.store.fork_session(req).map_err(Into::into)
}

#[tauri::command]
pub fn list_turns(state: State<'_, AppState>, session_id: String) -> Result<Vec<Turn>, String> {
    state.store.list_turns(&session_id).map_err(Into::into)
}

#[tauri::command]
pub fn get_todos(state: State<'_, AppState>, session_id: String) -> Result<Vec<TodoItem>, String> {
    state.store.get_todos(&session_id).map_err(Into::into)
}

#[tauri::command]
pub async fn get_session_context_info(
    state: State<'_, AppState>,
    session_id: String,
) -> Result<SessionContextInfo, String> {
    let agent = Arc::clone(&state.agent);
    agent
        .get_session_context_info(&session_id)
        .await
        .map_err(Into::into)
}

#[tauri::command]
pub fn list_subagents(
    state: State<'_, AppState>,
    session_id: String,
) -> Result<Vec<SubagentInfo>, String> {
    state.store.list_subagents(&session_id).map_err(Into::into)
}

// ============================================================================
// Agent Control (5)
// ============================================================================

#[tauri::command]
pub async fn send_message(
    app: AppHandle,
    state: State<'_, AppState>,
    req: SendMessageRequest,
) -> Result<String, String> {
    let session_id = req.session_id.clone();
    // Validate session exists synchronously so IPC returns immediately on bad IDs.
    let _ = state.store.get_session(&session_id).map_err(String::from)?;
    let agent = Arc::clone(&state.agent);
    let emit_app = app.clone();
    let sid_for_err = session_id.clone();

    tauri::async_runtime::spawn(async move {
        let on_event_app = emit_app.clone();
        let res = agent
            .run_message(req, move |ev| {
                let _ = on_event_app.emit("agent://event", &ev);
            })
            .await;
        if let Err(err) = res {
            tracing::warn!(session_id = %sid_for_err, error = %err, "Agent run ended with error");
            if !matches!(err, ucc_core::UccError::Cancelled) {
                let _ = emit_app.emit(
                    "agent://event",
                    &AgentEvent::Error {
                        session_id: sid_for_err,
                        run_id: None,
                        message: err.to_string(),
                    },
                );
            }
        }
    });

    Ok(session_id)
}

#[tauri::command]
pub async fn cancel_run(state: State<'_, AppState>, session_id: String) -> Result<(), String> {
    let agent = Arc::clone(&state.agent);
    agent.cancel_run(&session_id).await.map_err(Into::into)
}

#[tauri::command]
pub async fn resolve_permission(
    state: State<'_, AppState>,
    resp: PermissionResponse,
) -> Result<(), String> {
    let agent = Arc::clone(&state.agent);
    agent.resolve_permission(resp).await.map_err(Into::into)
}

#[tauri::command]
pub async fn compact_session(
    state: State<'_, AppState>,
    session_id: String,
) -> Result<(), String> {
    let agent = Arc::clone(&state.agent);
    agent.compact_session(&session_id).await.map_err(Into::into)
}

#[tauri::command]
pub fn probe_claude_cli(state: State<'_, AppState>) -> ClaudeCliInfo {
    state.tools.probe_claude_cli()
}

// ============================================================================
// Permissions & Hooks (6)
// ============================================================================

#[tauri::command]
pub fn list_permission_rules(state: State<'_, AppState>) -> Result<Vec<PermissionRule>, String> {
    state.store.list_permission_rules().map_err(Into::into)
}

#[tauri::command]
pub fn upsert_permission_rule(
    state: State<'_, AppState>,
    rule: PermissionRule,
) -> Result<PermissionRule, String> {
    state
        .store
        .upsert_permission_rule(&rule)
        .map_err(String::from)?;
    Ok(rule)
}

#[tauri::command]
pub fn delete_permission_rule(state: State<'_, AppState>, id: String) -> Result<(), String> {
    state.store.delete_permission_rule(&id).map_err(Into::into)
}

#[tauri::command]
pub fn list_hooks(state: State<'_, AppState>) -> Result<Vec<HookMatcher>, String> {
    state.store.list_hooks().map_err(Into::into)
}

#[tauri::command]
pub fn upsert_hook(
    state: State<'_, AppState>,
    matcher: HookMatcher,
) -> Result<HookMatcher, String> {
    state.store.upsert_hook(&matcher).map_err(String::from)?;
    Ok(matcher)
}

#[tauri::command]
pub fn delete_hook(state: State<'_, AppState>, id: String) -> Result<(), String> {
    state.store.delete_hook(&id).map_err(Into::into)
}

// ============================================================================
// Checkpoints, Diffs, Workspace & Git (14)
// ============================================================================

#[tauri::command]
pub fn list_checkpoints(
    state: State<'_, AppState>,
    session_id: String,
) -> Result<Vec<CheckpointSummary>, String> {
    state
        .store
        .list_checkpoints(&session_id)
        .map_err(Into::into)
}

#[tauri::command]
pub fn get_checkpoint(
    state: State<'_, AppState>,
    checkpoint_id: String,
) -> Result<Checkpoint, String> {
    state.store.get_checkpoint(&checkpoint_id).map_err(Into::into)
}

#[tauri::command]
pub fn rollback_checkpoint(
    state: State<'_, AppState>,
    session_id: String,
    checkpoint_id: String,
) -> Result<RollbackResult, String> {
    let session = state.store.get_session(&session_id).map_err(String::from)?;
    let workspace = session
        .worktree_path
        .as_deref()
        .filter(|s| !s.is_empty() && Path::new(s).is_dir())
        .unwrap_or(&session.workspace_path);
    state
        .tools
        .rollback_checkpoint(&state.store, Path::new(workspace), &checkpoint_id)
        .map_err(Into::into)
}

#[tauri::command]
pub fn get_file_diff(
    state: State<'_, AppState>,
    before: Option<String>,
    after: Option<String>,
    path: String,
) -> FileDiff {
    state
        .tools
        .compute_file_diff(&path, before.as_deref(), after.as_deref())
}

#[tauri::command]
pub fn list_workspace_files(
    state: State<'_, AppState>,
    workspace_path: String,
    max_depth: Option<usize>,
) -> Result<Vec<FileTreeEntry>, String> {
    state
        .tools
        .list_workspace_files(Path::new(&workspace_path), max_depth.unwrap_or(4))
        .map_err(Into::into)
}

#[tauri::command]
pub fn read_workspace_file(
    state: State<'_, AppState>,
    workspace_path: String,
    file_path: String,
) -> Result<String, String> {
    state
        .tools
        .read_workspace_file(Path::new(&workspace_path), &file_path)
        .map_err(Into::into)
}

#[tauri::command]
pub fn write_workspace_file(
    state: State<'_, AppState>,
    workspace_path: String,
    file_path: String,
    content: String,
) -> Result<(), String> {
    let _ = state
        .tools
        .write_workspace_file(Path::new(&workspace_path), &file_path, &content)
        .map_err(String::from)?;
    Ok(())
}

#[tauri::command]
pub fn save_claude_md(
    state: State<'_, AppState>,
    workspace_path: String,
    file_path: String,
    content: String,
) -> Result<(), String> {
    let _ = state
        .tools
        .save_claude_md(Path::new(&workspace_path), &file_path, &content)
        .map_err(String::from)?;
    Ok(())
}

#[tauri::command]
pub fn load_project_context(
    state: State<'_, AppState>,
    workspace_path: String,
) -> Result<ProjectContext, String> {
    state
        .tools
        .load_project_context(Path::new(&workspace_path))
        .map_err(Into::into)
}

#[tauri::command]
pub fn get_git_status(
    state: State<'_, AppState>,
    workspace_path: String,
) -> Result<GitStatus, String> {
    state
        .tools
        .git_status(Path::new(&workspace_path))
        .map_err(Into::into)
}

#[tauri::command]
pub fn get_git_diff(
    state: State<'_, AppState>,
    workspace_path: String,
    file_path: Option<String>,
    staged: Option<bool>,
) -> Result<String, String> {
    state
        .tools
        .git_diff(
            Path::new(&workspace_path),
            file_path.as_deref(),
            staged.unwrap_or(false),
        )
        .map_err(Into::into)
}

#[tauri::command]
pub fn git_list_worktrees(
    state: State<'_, AppState>,
    workspace_path: String,
) -> Result<Vec<GitWorktree>, String> {
    state
        .tools
        .git_list_worktrees(Path::new(&workspace_path))
        .map_err(Into::into)
}

#[tauri::command]
pub fn git_create_worktree(
    state: State<'_, AppState>,
    workspace_path: String,
    branch: String,
    target_dir: String,
) -> Result<GitWorktree, String> {
    state
        .tools
        .git_create_worktree(Path::new(&workspace_path), &branch, Path::new(&target_dir))
        .map_err(Into::into)
}

#[tauri::command]
pub fn git_stage(
    state: State<'_, AppState>,
    workspace_path: String,
    paths: Vec<String>,
) -> Result<(), String> {
    state
        .tools
        .git_stage(Path::new(&workspace_path), &paths)
        .map_err(Into::into)
}

#[tauri::command]
pub fn git_commit(
    state: State<'_, AppState>,
    workspace_path: String,
    message: String,
) -> Result<String, String> {
    state
        .tools
        .git_commit(Path::new(&workspace_path), &message)
        .map_err(Into::into)
}

// ============================================================================
// FreeLLMAPI & FCC Gateway Control Center (26)
// ============================================================================

#[tauri::command]
pub async fn get_gateway_health(state: State<'_, AppState>) -> Result<GatewayHealth, String> {
    let gw = state.current_gateway()?;
    gw.health().await.map_err(Into::into)
}

#[tauri::command]
pub async fn get_gateway_status(state: State<'_, AppState>) -> Result<GatewayStatus, String> {
    let gw = state.current_gateway()?;
    gw.gateway_status().await.map_err(Into::into)
}

#[tauri::command]
pub async fn launch_freellmapi(state: State<'_, AppState>) -> Result<GatewayHealth, String> {
    let gw = state.current_gateway()?;
    gw.ensure_freellmapi_running().await.map_err(Into::into)
}

#[tauri::command]
pub async fn list_models(state: State<'_, AppState>) -> Result<Vec<ModelInfo>, String> {
    let gw = state.current_gateway()?;
    gw.list_models().await.map_err(Into::into)
}

#[tauri::command]
pub async fn get_provider_health(state: State<'_, AppState>) -> Result<ProviderHealth, String> {
    let gw = state.current_gateway()?;
    gw.provider_health().await.map_err(Into::into)
}

#[tauri::command]
pub async fn get_quota_outlook(state: State<'_, AppState>) -> Result<QuotaOutlook, String> {
    let gw = state.current_gateway()?;
    gw.quota_outlook().await.map_err(Into::into)
}

#[tauri::command]
pub async fn get_routing_config(state: State<'_, AppState>) -> Result<RoutingConfig, String> {
    let gw = state.current_gateway()?;
    gw.routing_config().await.map_err(Into::into)
}

#[tauri::command]
pub async fn set_routing_strategy(
    state: State<'_, AppState>,
    strategy: RoutingStrategy,
) -> Result<RoutingConfig, String> {
    let gw = state.current_gateway()?;
    gw.set_routing_strategy(strategy).await.map_err(Into::into)
}

#[tauri::command]
pub async fn get_anthropic_map(state: State<'_, AppState>) -> Result<AnthropicModelMap, String> {
    let gw = state.current_gateway()?;
    gw.get_anthropic_map().await.map_err(Into::into)
}

#[tauri::command]
pub async fn set_anthropic_map(
    state: State<'_, AppState>,
    map: AnthropicModelMap,
) -> Result<AnthropicModelMap, String> {
    let gw = state.current_gateway()?;
    gw.set_anthropic_map(map).await.map_err(Into::into)
}

#[tauri::command]
pub async fn get_compression_config(
    state: State<'_, AppState>,
) -> Result<CompressionConfig, String> {
    let gw = state.current_gateway()?;
    gw.get_compression_config().await.map_err(Into::into)
}

#[tauri::command]
pub async fn set_compression_config(
    state: State<'_, AppState>,
    cfg: CompressionConfig,
) -> Result<CompressionConfig, String> {
    let gw = state.current_gateway()?;
    gw.set_compression_config(cfg).await.map_err(Into::into)
}

#[tauri::command]
pub async fn get_compression_stats(state: State<'_, AppState>) -> Result<CompressionStats, String> {
    let gw = state.current_gateway()?;
    gw.compression_stats().await.map_err(Into::into)
}

#[tauri::command]
pub async fn get_fusion_config(state: State<'_, AppState>) -> Result<FusionConfig, String> {
    let gw = state.current_gateway()?;
    gw.get_fusion_config().await.map_err(Into::into)
}

#[tauri::command]
pub async fn set_fusion_config(
    state: State<'_, AppState>,
    cfg: FusionConfig,
) -> Result<FusionConfig, String> {
    let gw = state.current_gateway()?;
    gw.set_fusion_config(cfg).await.map_err(Into::into)
}

#[tauri::command]
pub async fn get_usage_summary(state: State<'_, AppState>) -> Result<UsageSummary, String> {
    let gw = state.current_gateway()?;
    gw.usage_summary().await.map_err(Into::into)
}

#[tauri::command]
pub async fn get_cache_stats(state: State<'_, AppState>) -> Result<CacheStats, String> {
    let gw = state.current_gateway()?;
    gw.cache_stats().await.map_err(Into::into)
}

#[tauri::command]
pub async fn clear_gateway_cache(state: State<'_, AppState>) -> Result<(), String> {
    let gw = state.current_gateway()?;
    gw.clear_cache().await.map(|_| ()).map_err(Into::into)
}

#[tauri::command]
pub async fn get_gateway_mcp_status(state: State<'_, AppState>) -> Result<GatewayMcpStatus, String> {
    let gw = state.current_gateway()?;
    gw.mcp_status().await.map_err(Into::into)
}

#[tauri::command]
pub async fn set_gateway_mcp_enabled(
    state: State<'_, AppState>,
    enabled: bool,
) -> Result<GatewayMcpStatus, String> {
    let gw = state.current_gateway()?;
    gw.set_mcp_enabled(enabled).await.map_err(Into::into)
}

#[tauri::command]
pub async fn list_client_profiles(state: State<'_, AppState>) -> Result<Vec<ClientProfile>, String> {
    let gw = state.current_gateway()?;
    gw.list_client_profiles().await.map_err(Into::into)
}

#[tauri::command]
pub async fn create_client_profile(
    state: State<'_, AppState>,
    name: String,
    system_prompt: Option<String>,
) -> Result<ClientProfile, String> {
    let gw = state.current_gateway()?;
    gw.create_client_profile(&name, system_prompt.as_deref())
        .await
        .map_err(Into::into)
}

#[tauri::command]
pub async fn get_fcc_status(state: State<'_, AppState>) -> Result<FccStatus, String> {
    let gw = state.current_gateway()?;
    gw.fcc_status().await.map_err(Into::into)
}

#[tauri::command]
pub async fn sync_fcc_link(
    state: State<'_, AppState>,
    cfg: FccSyncConfig,
) -> Result<FccSyncResult, String> {
    let gw = state.current_gateway()?;
    gw.sync_fcc_link(cfg).await.map_err(Into::into)
}

#[tauri::command]
pub async fn sync_claude_code_settings(
    state: State<'_, AppState>,
    model: Option<String>,
) -> Result<FccSyncResult, String> {
    let gw = state.current_gateway()?;
    let path = gw
        .sync_claude_code_settings(model.as_deref())
        .await
        .map_err(String::from)?;
    Ok(FccSyncResult {
        success: true,
        message: format!("Synced Claude Code settings at {path}"),
        env_path: Some(path),
    })
}

#[tauri::command]
pub async fn web_search(
    state: State<'_, AppState>,
    req: WebSearchRequest,
) -> Result<WebSearchResponse, String> {
    let gw = state.current_gateway()?;
    gw.web_search(&req).await.map_err(Into::into)
}

// ============================================================================
// MCP Host (7)
// ============================================================================

#[tauri::command]
pub async fn list_mcp_servers(state: State<'_, AppState>) -> Result<Vec<McpServerStatus>, String> {
    let persisted = state.store.list_mcp_servers().map_err(String::from)?;
    let live_statuses = state.tools.mcp_statuses().await;
    let mut live_by_id: HashMap<String, McpServerStatus> = live_statuses
        .into_iter()
        .map(|s| (s.config.id.clone(), s))
        .collect();

    let mut out = Vec::with_capacity(persisted.len() + live_by_id.len());
    for cfg in persisted {
        if let Some(status) = live_by_id.remove(&cfg.id) {
            out.push(status);
        } else {
            out.push(McpServerStatus {
                config: cfg,
                state: McpConnectionState::Disconnected,
                tools: Vec::new(),
                resources: Vec::new(),
                prompts: Vec::new(),
                error: None,
            });
        }
    }
    // Include any runtime-connected servers not yet in SQLite.
    for (_id, status) in live_by_id {
        out.push(status);
    }
    Ok(out)
}

#[tauri::command]
pub async fn upsert_mcp_server(
    state: State<'_, AppState>,
    cfg: McpServerConfig,
) -> Result<McpServerStatus, String> {
    state.store.upsert_mcp_server(&cfg).map_err(String::from)?;
    let existing = state
        .tools
        .mcp_statuses()
        .await
        .into_iter()
        .find(|s| s.config.id == cfg.id);
    Ok(match existing {
        Some(mut status) => {
            status.config = cfg;
            status
        }
        None => McpServerStatus {
            config: cfg,
            state: McpConnectionState::Disconnected,
            tools: Vec::new(),
            resources: Vec::new(),
            prompts: Vec::new(),
            error: None,
        },
    })
}

#[tauri::command]
pub async fn delete_mcp_server(state: State<'_, AppState>, id: String) -> Result<(), String> {
    let _ = state.tools.mcp_disconnect(&id).await;
    state.store.delete_mcp_server(&id).map_err(Into::into)
}

#[tauri::command]
pub async fn connect_mcp_server(
    state: State<'_, AppState>,
    id: String,
) -> Result<McpServerStatus, String> {
    let cfg = state
        .store
        .list_mcp_servers()
        .map_err(String::from)?
        .into_iter()
        .find(|s| s.id == id)
        .ok_or_else(|| format!("MCP server '{id}' not found"))?;
    state.tools.mcp_connect(cfg).await.map_err(Into::into)
}

#[tauri::command]
pub async fn disconnect_mcp_server(
    state: State<'_, AppState>,
    id: String,
) -> Result<McpServerStatus, String> {
    let _ = state.tools.mcp_disconnect(&id).await;
    let cfg = state
        .store
        .list_mcp_servers()
        .map_err(String::from)?
        .into_iter()
        .find(|s| s.id == id)
        .ok_or_else(|| format!("MCP server '{id}' not found"))?;
    Ok(McpServerStatus {
        config: cfg,
        state: McpConnectionState::Disconnected,
        tools: Vec::new(),
        resources: Vec::new(),
        prompts: Vec::new(),
        error: None,
    })
}

#[tauri::command]
pub async fn import_workspace_mcp_servers(
    state: State<'_, AppState>,
    workspace_path: String,
) -> Result<Vec<McpServerStatus>, String> {
    let imported = state
        .tools
        .import_workspace_mcp_servers(Path::new(&workspace_path));
    for cfg in &imported {
        state.store.upsert_mcp_server(cfg).map_err(String::from)?;
    }
    list_mcp_servers(state).await
}

#[tauri::command]
pub async fn call_mcp_tool(
    state: State<'_, AppState>,
    req: McpToolCallRequest,
) -> Result<McpToolCallResult, String> {
    state.tools.mcp_call_tool(req).await.map_err(Into::into)
}

// ============================================================================
// ConPTY Terminal (5)
// ============================================================================

#[tauri::command]
pub fn pty_create(
    app: AppHandle,
    state: State<'_, AppState>,
    req: PtyCreateRequest,
) -> Result<PtySessionInfo, String> {
    let out_app = app.clone();
    let exit_app = app;
    let on_output = Arc::new(move |ev: PtyOutputEvent| {
        let _ = out_app.emit("pty://output", &ev);
    });
    let on_exit = Arc::new(move |ev: PtyExitEvent| {
        let _ = exit_app.emit("pty://exit", &ev);
    });
    state
        .tools
        .pty_create_with_events(req, on_output, on_exit)
        .map_err(Into::into)
}

#[tauri::command]
pub fn pty_write(state: State<'_, AppState>, req: PtyWriteRequest) -> Result<(), String> {
    state.tools.pty_write(req).map_err(Into::into)
}

#[tauri::command]
pub fn pty_resize(state: State<'_, AppState>, req: PtyResizeRequest) -> Result<(), String> {
    state.tools.pty_resize(req).map_err(Into::into)
}

#[tauri::command]
pub fn pty_list(state: State<'_, AppState>) -> Vec<PtySessionInfo> {
    state.tools.pty_list()
}

#[tauri::command]
pub fn pty_kill(state: State<'_, AppState>, id: String) -> Result<(), String> {
    state.tools.pty_kill(&id).map_err(Into::into)
}

// ============================================================================
// Wave 2: FTS5 Search & Crash Recovery (3)
// ============================================================================

#[tauri::command]
pub fn search_sessions(
    state: State<'_, AppState>,
    query: String,
    limit: Option<usize>,
) -> Result<Vec<SessionSearchHit>, String> {
    state
        .store
        .search_turns_fts(&query, limit.unwrap_or(50))
        .map_err(Into::into)
}

#[tauri::command]
pub fn list_interrupted_runs(state: State<'_, AppState>) -> Vec<InterruptedRunInfo> {
    state
        .interrupted_runs
        .lock()
        .map(|g| g.clone())
        .unwrap_or_default()
}

#[tauri::command]
pub fn dismiss_interrupted_runs(state: State<'_, AppState>) {
    if let Ok(mut guard) = state.interrupted_runs.lock() {
        guard.clear();
    }
}

// ============================================================================
// Wave 2: AST RepoMap & Live LSP Diagnostics (5)
// ============================================================================

#[tauri::command]
pub fn build_repo_map(
    state: State<'_, AppState>,
    workspace_path: String,
    max_files: Option<usize>,
    max_symbols: Option<usize>,
) -> Result<RepoMapSummary, String> {
    state
        .tools
        .build_repo_map(
            Path::new(&workspace_path),
            max_files.unwrap_or(100),
            max_symbols.unwrap_or(400),
        )
        .map_err(Into::into)
}

#[tauri::command]
pub fn find_symbols(
    state: State<'_, AppState>,
    workspace_path: String,
    query: String,
) -> Result<Vec<SymbolInfo>, String> {
    state
        .tools
        .find_symbols(Path::new(&workspace_path), &query)
        .map_err(Into::into)
}

#[tauri::command]
pub async fn lsp_status(
    state: State<'_, AppState>,
    workspace_path: String,
) -> Result<Vec<LspServerStatus>, String> {
    Ok(state.tools.lsp_status(Path::new(&workspace_path)).await)
}

#[tauri::command]
pub async fn lsp_notify_file_changed(
    state: State<'_, AppState>,
    workspace_path: String,
    file_path: String,
    content: String,
) -> Result<Vec<LspDiagnostic>, String> {
    state
        .tools
        .lsp_notify_file_changed(Path::new(&workspace_path), &file_path, &content)
        .await
        .map_err(Into::into)
}

#[tauri::command]
pub async fn lsp_diagnostics(
    state: State<'_, AppState>,
    workspace_path: String,
    file_path: Option<String>,
) -> Result<Vec<LspDiagnostic>, String> {
    Ok(state
        .tools
        .lsp_diagnostics(Path::new(&workspace_path), file_path.as_deref())
        .await)
}

// ============================================================================
// Wave 2: Background Tasks (4)
// ============================================================================

#[tauri::command]
pub fn bg_list(state: State<'_, AppState>, session_id: Option<String>) -> Vec<BackgroundTaskInfo> {
    state.tools.bg_list(session_id.as_deref())
}

#[tauri::command]
pub fn bg_output(
    state: State<'_, AppState>,
    task_id: String,
) -> Result<BackgroundTaskOutput, String> {
    state.tools.bg_output(&task_id).map_err(Into::into)
}

#[tauri::command]
pub fn bg_kill(state: State<'_, AppState>, task_id: String) -> Result<BackgroundTaskInfo, String> {
    state.tools.bg_kill(&task_id).map_err(Into::into)
}

#[tauri::command]
pub fn bg_start(
    app: AppHandle,
    state: State<'_, AppState>,
    session_id: String,
    workspace_path: String,
    command: String,
    shell: Option<String>,
) -> Result<BackgroundTaskInfo, String> {
    let sid_for_cb = session_id.clone();
    let on_update = Arc::new(move |task: BackgroundTaskInfo| {
        let _ = app.emit(
            "agent://event",
            &AgentEvent::BackgroundTaskUpdated {
                session_id: sid_for_cb.clone(),
                task,
            },
        );
    });
    state
        .tools
        .bg_start(
            session_id,
            Path::new(&workspace_path),
            command,
            shell,
            Some(on_update),
        )
        .map_err(Into::into)
}

// ============================================================================
// Wave 2: Worktree Merge & Remove (2)
// ============================================================================

#[tauri::command]
pub fn git_merge_worktree(
    state: State<'_, AppState>,
    workspace_path: String,
    branch: String,
    remove_worktree_path: Option<String>,
) -> Result<WorktreeMergeResult, String> {
    state
        .tools
        .git_merge_worktree(
            Path::new(&workspace_path),
            &branch,
            remove_worktree_path.as_deref().map(Path::new),
        )
        .map_err(Into::into)
}

#[tauri::command]
pub fn git_remove_worktree(
    state: State<'_, AppState>,
    workspace_path: String,
    worktree_path: String,
) -> Result<(), String> {
    state
        .tools
        .git_remove_worktree(Path::new(&workspace_path), Path::new(&worktree_path))
        .map_err(Into::into)
}

// ============================================================================
// Wave 2: Headless Browser / Visual Verification (2)
// ============================================================================

#[tauri::command]
pub async fn browser_action(
    state: State<'_, AppState>,
    req: BrowserActionRequest,
) -> Result<BrowserActionResult, String> {
    state.tools.browser_action(req).await.map_err(Into::into)
}

#[tauri::command]
pub async fn browser_status(state: State<'_, AppState>) -> Result<BrowserSessionInfo, String> {
    Ok(state.tools.browser_status().await)
}

// ============================================================================
// Wave 2: Semantic Codebase RAG (3)
// ============================================================================

#[tauri::command]
pub async fn semantic_index_workspace(
    state: State<'_, AppState>,
    workspace_path: String,
    embedding_model: Option<String>,
) -> Result<SemanticIndexStatus, String> {
    state
        .agent
        .semantic_index_workspace(&workspace_path, embedding_model.as_deref())
        .await
        .map_err(Into::into)
}

#[tauri::command]
pub async fn semantic_search_workspace(
    state: State<'_, AppState>,
    workspace_path: String,
    query: String,
    top_k: Option<usize>,
    embedding_model: Option<String>,
    rerank_model: Option<String>,
) -> Result<Vec<EmbeddingChunkHit>, String> {
    state
        .agent
        .semantic_search_workspace(
            &workspace_path,
            &query,
            top_k.unwrap_or(8),
            embedding_model.as_deref(),
            rerank_model.as_deref(),
        )
        .await
        .map_err(Into::into)
}

#[tauri::command]
pub async fn semantic_index_status(
    state: State<'_, AppState>,
    workspace_path: String,
) -> Result<SemanticIndexStatus, String> {
    state
        .agent
        .semantic_index_status(&workspace_path)
        .await
        .map_err(Into::into)
}

// ============================================================================
// Wave 2: Managed FCC Sidecar, Analytics & Multimodal Generation (5)
// ============================================================================

#[tauri::command]
pub async fn launch_fcc(state: State<'_, AppState>) -> Result<FccStatus, String> {
    let gw = state.current_gateway()?;
    gw.launch_fcc().await.map_err(Into::into)
}

#[tauri::command]
pub async fn stop_fcc(state: State<'_, AppState>) -> Result<FccStatus, String> {
    let gw = state.current_gateway()?;
    gw.stop_fcc().await.map_err(Into::into)
}

#[tauri::command]
pub async fn gateway_analytics_summary(
    state: State<'_, AppState>,
) -> Result<GatewayAnalyticsSummary, String> {
    let gw = state.current_gateway()?;
    gw.analytics_summary().await.map_err(Into::into)
}

#[tauri::command]
pub async fn gateway_generate_image(
    state: State<'_, AppState>,
    req: ImageGenRequest,
) -> Result<ImageGenResponse, String> {
    let gw = state.current_gateway()?;
    gw.generate_image(&req).await.map_err(Into::into)
}

#[tauri::command]
pub async fn gateway_generate_speech(
    state: State<'_, AppState>,
    req: AudioSpeechRequest,
) -> Result<AudioSpeechResponse, String> {
    let gw = state.current_gateway()?;
    gw.generate_speech(&req).await.map_err(Into::into)
}

// ============================================================================
// Wave 2: MCP Resources & Prompts (2)
// ============================================================================

#[tauri::command]
pub async fn mcp_read_resource(
    state: State<'_, AppState>,
    server_id: String,
    uri: String,
) -> Result<McpResourceReadResult, String> {
    state
        .tools
        .mcp_read_resource(&server_id, &uri)
        .await
        .map_err(Into::into)
}

#[tauri::command]
pub async fn mcp_get_prompt(
    state: State<'_, AppState>,
    server_id: String,
    name: String,
    arguments: Option<serde_json::Value>,
) -> Result<McpPromptResult, String> {
    state
        .tools
        .mcp_get_prompt(
            &server_id,
            &name,
            arguments.unwrap_or_else(|| serde_json::json!({})),
        )
        .await
        .map_err(Into::into)
}

// ============================================================================
// Wave B: Built-in FreeLLM Vault, App API Keys, Catalog & Server (16)
// ============================================================================

#[tauri::command]
pub fn import_freellmapi_vault(
    state: State<'_, AppState>,
    source_data_dir: Option<String>,
) -> Result<ImportFreeLlmVaultResult, String> {
    let settings = state.store.get_settings().map_err(String::from)?;
    let dir = source_data_dir
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| ucc_gateway::discovery::resolve_freellmapi_data_dir(&settings.gateway));
    ucc_gateway::import_freellmapi_vault(&state.store, &dir).map_err(Into::into)
}

#[tauri::command]
pub fn list_provider_catalog() -> Vec<ProviderCatalogEntry> {
    ucc_gateway::provider_catalog()
}

#[tauri::command]
pub fn list_vault_keys(state: State<'_, AppState>) -> Result<Vec<VaultKeyInfo>, String> {
    state.store.list_vault_keys().map_err(Into::into)
}

#[tauri::command]
pub fn upsert_vault_key(
    state: State<'_, AppState>,
    req: UpsertVaultKeyRequest,
) -> Result<VaultKeyInfo, String> {
    let saved = state.store.upsert_vault_key(req).map_err(String::from)?;
    if saved.enabled {
        let _ = ucc_gateway::seed_missing_provider_models(&state.store);
    }
    Ok(saved)
}

#[tauri::command]
pub fn delete_vault_key(state: State<'_, AppState>, id: String) -> Result<(), String> {
    state.store.delete_vault_key(&id).map_err(Into::into)
}

#[tauri::command]
pub fn reveal_vault_key(state: State<'_, AppState>, id: String) -> Result<String, String> {
    state.store.reveal_vault_key(&id).map_err(Into::into)
}

#[tauri::command]
pub async fn test_vault_key(
    state: State<'_, AppState>,
    id: String,
) -> Result<TestVaultKeyResult, String> {
    let info = state
        .store
        .list_vault_keys()
        .map_err(String::from)?
        .into_iter()
        .find(|k| k.id == id)
        .ok_or_else(|| format!("Vault key '{id}' not found"))?;
    let secret = state.store.reveal_vault_key(&id).map_err(String::from)?;
    let gw = state.current_gateway()?;
    ucc_gateway::test_vault_key(gw.http(), &info, &secret, Some(&state.store))
        .await
        .map_err(Into::into)
}

#[tauri::command]
pub fn list_app_api_keys(state: State<'_, AppState>) -> Result<Vec<AppApiKeyInfo>, String> {
    state.store.list_app_api_keys().map_err(Into::into)
}

#[tauri::command]
pub fn create_app_api_key(
    state: State<'_, AppState>,
    req: CreateAppApiKeyRequest,
) -> Result<AppApiKeyCreated, String> {
    state.store.create_app_api_key(&req.name).map_err(Into::into)
}

#[tauri::command]
pub fn revoke_app_api_key(state: State<'_, AppState>, id: String) -> Result<(), String> {
    state.store.revoke_app_api_key(&id).map_err(Into::into)
}

#[tauri::command]
pub fn reveal_app_api_key(state: State<'_, AppState>, id: String) -> Result<String, String> {
    state.store.reveal_app_api_key(&id).map_err(Into::into)
}

#[tauri::command]
pub fn list_vault_models(state: State<'_, AppState>) -> Result<Vec<VaultModelInfo>, String> {
    state.store.list_vault_models().map_err(Into::into)
}

#[tauri::command]
pub fn toggle_vault_model(
    state: State<'_, AppState>,
    id: String,
    enabled: bool,
) -> Result<(), String> {
    state.store.toggle_vault_model(&id, enabled).map_err(Into::into)
}

#[tauri::command]
pub async fn builtin_server_status(
    state: State<'_, AppState>,
) -> Result<BuiltinServerStatus, String> {
    let settings = state.store.get_settings().map_err(String::from)?;
    Ok(state
        .builtin_server
        .status(Some(&state.store), &settings.gateway)
        .await)
}

#[tauri::command]
pub async fn start_builtin_server(
    state: State<'_, AppState>,
) -> Result<BuiltinServerStatus, String> {
    let settings = state.store.get_settings().map_err(String::from)?;
    let st = state
        .builtin_server
        .start(state.store.clone(), settings.gateway)
        .await
        .map_err(String::from)?;
    state
        .agent
        .set_builtin_server_url(Some(st.base_url.clone()))
        .await;
    Ok(st)
}

#[tauri::command]
pub async fn stop_builtin_server(
    state: State<'_, AppState>,
) -> Result<BuiltinServerStatus, String> {
    let settings = state.store.get_settings().map_err(String::from)?;
    let st = state
        .builtin_server
        .stop(Some(&state.store), &settings.gateway)
        .await;
    state.agent.set_builtin_server_url(None).await;
    Ok(st)
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncMonthlyBudgetsResult {
    pub models_updated: usize,
    pub usage_rows_synced: usize,
    pub summary: MonthlyTokenBudgetSummary,
}

#[tauri::command]
pub async fn get_monthly_token_budget(
    state: State<'_, AppState>,
) -> Result<MonthlyTokenBudgetSummary, String> {
    let gw = state.current_gateway()?;
    gw.monthly_token_budget().await.map_err(Into::into)
}

#[tauri::command]
pub async fn sync_monthly_budgets(
    state: State<'_, AppState>,
) -> Result<SyncMonthlyBudgetsResult, String> {
    let settings = state.store.get_settings().map_err(String::from)?;
    let dir = ucc_gateway::discovery::resolve_freellmapi_data_dir(&settings.gateway);
    let opt_dir = dir.join("freeapi.db").exists().then_some(dir);
    let (models_updated, usage_rows_synced) =
        ucc_gateway::backfill_model_budgets(&state.store, opt_dir.as_deref())
            .map_err(String::from)?;
    let summary = state
        .current_gateway()?
        .monthly_token_budget()
        .await
        .map_err(String::from)?;
    Ok(SyncMonthlyBudgetsResult {
        models_updated,
        usage_rows_synced,
        summary,
    })
}

// ============================================================================
// Window State (2)
// ============================================================================

#[tauri::command]
pub fn get_fullscreen(window: tauri::Window) -> Result<bool, String> {
    window.is_fullscreen().map_err(|e| e.to_string())
}

#[tauri::command]
pub fn toggle_fullscreen(window: tauri::Window) -> Result<bool, String> {
    let next = !window.is_fullscreen().map_err(|e| e.to_string())?;
    window.set_fullscreen(next).map_err(|e| e.to_string())?;
    Ok(next)
}

// ============================================================================
// Native Clipboard & Drag-Drop Attachments (2)
// ============================================================================

#[tauri::command]
pub fn read_local_attachment_paths(
    paths: Vec<String>,
) -> Result<Vec<crate::attachments::LocalAttachmentPayload>, String> {
    crate::attachments::read_local_attachment_paths_impl(&paths)
}

#[tauri::command]
pub fn read_clipboard_attachments(
) -> Result<Vec<crate::attachments::LocalAttachmentPayload>, String> {
    crate::attachments::read_clipboard_attachments_impl()
}
