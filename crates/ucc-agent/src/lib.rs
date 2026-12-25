//! Autonomous streaming agent runtime for AetherForge:
//! tool-dispatch loop, permission gate, hooks runner, parallel subagent
//! orchestrator, auto-compaction, Claude CLI driver integration, and
//! session context inspection.

pub mod claude_cli_runner;
pub mod compaction;
pub mod hooks_runner;
pub mod loop_runner;
pub mod permissions_gate;
pub mod semantic;
pub mod subagents;

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use serde_json::Value;
use tokio::sync::{oneshot, Mutex, Notify};
use ucc_core::{
    AgentEvent, EmbeddingChunkHit, PermissionResponse, Result, SemanticIndexStatus,
    SendMessageRequest, SessionContextInfo, UccError, UccStore,
};
use ucc_gateway::GatewayClient;
use ucc_tools::ToolRuntime;

/// Cooperative cancellation handle that wakes pending async awaits immediately.
#[derive(Clone, Debug, Default)]
pub(crate) struct CancelToken {
    flag: Arc<AtomicBool>,
    notify: Arc<Notify>,
}

impl CancelToken {
    pub(crate) fn new() -> Self {
        Self::default()
    }

    pub(crate) fn cancel(&self) {
        self.flag.store(true, Ordering::SeqCst);
        self.notify.notify_waiters();
    }

    pub(crate) fn is_cancelled(&self) -> bool {
        self.flag.load(Ordering::SeqCst)
    }

    pub(crate) async fn cancelled(&self) {
        let notified = self.notify.notified();
        if self.is_cancelled() {
            return;
        }
        notified.await;
    }
}

pub(crate) struct ActiveRun {
    pub(crate) run_id: String,
    pub(crate) cancel: CancelToken,
}

pub(crate) struct PendingPermission {
    pub(crate) sender: oneshot::Sender<PermissionResponse>,
    #[allow(dead_code)]
    pub(crate) session_id: String,
    #[allow(dead_code)]
    pub(crate) tool_name: String,
    #[allow(dead_code)]
    pub(crate) input: Value,
}

#[derive(Default)]
pub(crate) struct InnerState {
    pub(crate) active_runs: Mutex<HashMap<String, ActiveRun>>,
    pub(crate) pending_permissions: Mutex<HashMap<String, PendingPermission>>,
    pub(crate) session_allow_rules: Mutex<HashMap<String, Vec<String>>>,
    pub(crate) semantic_meta: Mutex<HashMap<String, semantic::SemanticIndexMeta>>,
    pub(crate) builtin_server_url: tokio::sync::RwLock<Option<String>>,
}

/// Coordinates agent turns between `UccStore`, `GatewayClient`, and `ToolRuntime`.
#[derive(Clone)]
pub struct AgentRuntime {
    store: UccStore,
    gateway: Arc<std::sync::RwLock<Arc<GatewayClient>>>,
    tools: Arc<ToolRuntime>,
    pub(crate) state: Arc<InnerState>,
}

impl AgentRuntime {
    pub fn new(store: UccStore, gateway: Arc<GatewayClient>, tools: Arc<ToolRuntime>) -> Self {
        Self {
            store,
            gateway: Arc::new(std::sync::RwLock::new(gateway)),
            tools,
            state: Arc::new(InnerState::default()),
        }
    }

    pub fn store(&self) -> &UccStore {
        &self.store
    }

    /// Returns a cloned `Arc<GatewayClient>` snapshot without holding the lock across `.await`.
    pub fn gateway_arc(&self) -> Arc<GatewayClient> {
        let guard = self
            .gateway
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        Arc::clone(&guard)
    }

    /// Alias for [`AgentRuntime::gateway_arc`] returning the active gateway handle.
    pub fn gateway(&self) -> Arc<GatewayClient> {
        self.gateway_arc()
    }

    /// Hot-swaps the active `GatewayClient` while preserving active runs, pending
    /// permission prompts, and session-scoped allow rules.
    pub fn set_gateway(&self, gateway: Arc<GatewayClient>) {
        let mut guard = self
            .gateway
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        *guard = gateway;
    }

    pub fn tools(&self) -> &ToolRuntime {
        &self.tools
    }

    /// Sets or clears the live bound URL of AetherForge's in-process loopback HTTP gateway
    /// so `ClaudeCliDriver` routes directly into it in `GatewayMode::BuiltIn`.
    pub async fn set_builtin_server_url(&self, url: Option<String>) {
        let normalized = url
            .map(|u| u.trim().trim_end_matches('/').to_string())
            .filter(|u| !u.is_empty());
        *self.state.builtin_server_url.write().await = normalized;
    }

    /// Returns the currently registered in-process loopback HTTP gateway URL, if any.
    pub async fn builtin_server_url(&self) -> Option<String> {
        self.state.builtin_server_url.read().await.clone()
    }

    /// Runs a full streaming agent turn (Native Rust loop or Claude CLI backend).
    pub async fn run_message(
        &self,
        req: SendMessageRequest,
        on_event: impl Fn(AgentEvent) + Send + Sync + 'static,
    ) -> Result<()> {
        let on_event: Arc<dyn Fn(AgentEvent) + Send + Sync> = Arc::new(on_event);
        loop_runner::run_message_impl(self, req, on_event).await
    }

    /// Resolves a pending interactive permission request or `AskUserQuestion` prompt.
    pub async fn resolve_permission(&self, resp: PermissionResponse) -> Result<()> {
        let entry = {
            let mut map = self.state.pending_permissions.lock().await;
            map.remove(&resp.request_id)
        };
        let Some(pending) = entry else {
            return Err(UccError::NotFound(format!(
                "Pending permission request {}",
                resp.request_id
            )));
        };
        pending
            .sender
            .send(resp)
            .map_err(|_| UccError::Cancelled)
    }

    /// Signals cancellation for the active run in `session_id` (if any).
    pub async fn cancel_run(&self, session_id: &str) -> Result<()> {
        let cancel = {
            let map = self.state.active_runs.lock().await;
            map.get(session_id).map(|r| r.cancel.clone())
        };
        if let Some(tok) = cancel {
            tok.cancel();
        }
        Ok(())
    }

    /// Manually compacts older uncompacted turns in `session_id`.
    pub async fn compact_session(&self, session_id: &str) -> Result<()> {
        let noop: Arc<dyn Fn(AgentEvent) + Send + Sync> = Arc::new(|_| {});
        let _ = compaction::compact_session_with_events(self, session_id, None, noop).await?;
        Ok(())
    }

    /// Returns token usage estimates and compaction thresholds for `session_id`.
    pub async fn get_session_context_info(&self, session_id: &str) -> Result<SessionContextInfo> {
        compaction::get_session_context_info_impl(self, session_id)
    }

    /// Indexes workspace code chunks into SQLite with FreeLLMAPI embeddings (or offline hash fallback).
    pub async fn semantic_index_workspace(
        &self,
        workspace_path: &str,
        embedding_model: Option<&str>,
    ) -> Result<SemanticIndexStatus> {
        semantic::semantic_index_workspace_impl(self, workspace_path, embedding_model).await
    }

    /// Runs semantic search (plus optional reranking) over indexed workspace chunks.
    pub async fn semantic_search_workspace(
        &self,
        workspace_path: &str,
        query: &str,
        top_k: usize,
        embedding_model: Option<&str>,
        rerank_model: Option<&str>,
    ) -> Result<Vec<EmbeddingChunkHit>> {
        semantic::semantic_search_workspace_impl(
            self,
            workspace_path,
            query,
            top_k,
            embedding_model,
            rerank_model,
        )
        .await
    }

    /// Returns current semantic index status and counts for `workspace_path`.
    pub async fn semantic_index_status(
        &self,
        workspace_path: &str,
    ) -> Result<SemanticIndexStatus> {
        semantic::semantic_index_status_impl(self, workspace_path).await
    }

    /// Registers a session-scoped allow rule (primarily used internally and in tests).
    pub async fn add_session_allow_rule(&self, session_id: &str, rule: String) {
        let mut map = self.state.session_allow_rules.lock().await;
        let rules = map.entry(session_id.to_string()).or_default();
        if !rules.contains(&rule) {
            rules.push(rule);
        }
    }

    /// Returns session-scoped allow rules currently held in memory.
    pub async fn list_session_allow_rules(&self, session_id: &str) -> Vec<String> {
        let map = self.state.session_allow_rules.lock().await;
        map.get(session_id).cloned().unwrap_or_default()
    }

    pub(crate) async fn register_active_run(&self, session_id: &str, run_id: &str) -> CancelToken {
        let cancel = CancelToken::new();
        let mut map = self.state.active_runs.lock().await;
        if let Some(prev) = map.remove(session_id) {
            prev.cancel.cancel();
        }
        map.insert(
            session_id.to_string(),
            ActiveRun {
                run_id: run_id.to_string(),
                cancel: cancel.clone(),
            },
        );
        cancel
    }

    pub(crate) async fn clear_active_run(&self, session_id: &str, run_id: &str) {
        let mut map = self.state.active_runs.lock().await;
        if let Some(cur) = map.get(session_id) {
            if cur.run_id == run_id {
                map.remove(session_id);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use std::sync::Mutex as StdMutex;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;
    use ucc_core::{
        default_app_settings, AgentBackend, ContentBlock, CreateSessionRequest, GatewayConfig,
        GatewayMode, HookEvent, HookHandler, HookMatcher, PermissionDecision, PermissionMode,
        PermissionRuleAction, RunStatus, TurnRole,
    };
    use uuid::Uuid;

    fn temp_workspace() -> PathBuf {
        let dir = std::env::temp_dir().join(format!("ucc_agent_test_{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn test_gateway(base_url: &str) -> Arc<GatewayClient> {
        Arc::new(
            GatewayClient::new(GatewayConfig {
                mode: GatewayMode::DirectAnthropic,
                base_url: base_url.to_string(),
                freellmapi_data_dir: None,
                freellmapi_exe_path: None,
                fcc_base_url: None,
                api_key_override: Some("test-key".to_string()),
                auto_launch_freellmapi: false,
                auto_enable_mcp: false,
                enable_compression_header: false,
                expose_cc_discovery_aliases: false,
                auto_compact_window: 1000,
                fallbacks: Vec::new(),
                builtin_server_enabled: false,
                builtin_server_port: 31415,
            })
            .unwrap(),
        )
    }

    async fn spawn_mock_http_server(
        responses: Vec<(String, String)>,
    ) -> (String, tokio::task::JoinHandle<()>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let handle = tokio::spawn(async move {
            for (content_type, body) in responses {
                let Ok((mut socket, _)) = listener.accept().await else {
                    break;
                };
                // Read headers and body cleanly using Content-Length.
                let mut buf = Vec::new();
                let mut tmp = [0u8; 4096];
                let mut header_end = None;
                let mut content_len = 0usize;
                loop {
                    let n = match socket.read(&mut tmp).await {
                        Ok(0) | Err(_) => break,
                        Ok(n) => n,
                    };
                    buf.extend_from_slice(&tmp[..n]);
                    if header_end.is_none() {
                        if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                            let end = pos + 4;
                            header_end = Some(end);
                            let hdr = String::from_utf8_lossy(&buf[..end]);
                            for line in hdr.lines() {
                                if let Some((k, v)) = line.split_once(':') {
                                    if k.trim().eq_ignore_ascii_case("content-length") {
                                        content_len = v.trim().parse().unwrap_or(0);
                                    }
                                }
                            }
                        }
                    }
                    if let Some(end) = header_end {
                        if buf.len() >= end + content_len {
                            break;
                        }
                    }
                }
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = socket.write_all(resp.as_bytes()).await;
                let _ = socket.flush().await;
            }
        });
        (format!("http://127.0.0.1:{}", addr.port()), handle)
    }

    fn make_session(
        store: &UccStore,
        ws: &std::path::Path,
        mode: PermissionMode,
    ) -> ucc_core::Session {
        store
            .create_session(CreateSessionRequest {
                title: Some("Test".into()),
                workspace_path: ws.to_string_lossy().to_string(),
                model: Some("test-model".into()),
                permission_mode: Some(mode),
                backend: Some(AgentBackend::NativeRust),
                system_prompt: None,
            })
            .unwrap()
    }

    #[tokio::test]
    async fn permission_gate_allow_session_allow_always_and_deny() {
        let ws = temp_workspace();
        let store = UccStore::open_in_memory().unwrap();
        let gw = test_gateway("http://127.0.0.1:1");
        let tools = Arc::new(ToolRuntime::new());
        let rt = AgentRuntime::new(store.clone(), gw, tools);
        let session = make_session(&store, &ws, PermissionMode::Default);
        let cancel = CancelToken::new();

        // 1. Deny
        let events = Arc::new(StdMutex::new(Vec::<AgentEvent>::new()));
        let rt_clone = rt.clone();
        let ev_clone = Arc::clone(&events);
        let resolver = tokio::spawn(async move {
            for _ in 0..50 {
                let req_id = {
                    let g = ev_clone.lock().unwrap();
                    g.iter().find_map(|e| match e {
                        AgentEvent::PermissionRequested { request } => Some(request.id.clone()),
                        _ => None,
                    })
                };
                if let Some(id) = req_id {
                    rt_clone
                        .resolve_permission(PermissionResponse {
                            request_id: id,
                            decision: PermissionDecision::Deny,
                            reason: Some("nope".into()),
                            updated_input: None,
                        })
                        .await
                        .unwrap();
                    return;
                }
                tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            }
            panic!("permission request never arrived");
        });
        let ev_cb: Arc<dyn Fn(AgentEvent) + Send + Sync> = {
            let e = Arc::clone(&events);
            Arc::new(move |ev| e.lock().unwrap().push(ev))
        };
        let out = permissions_gate::check_permission(
            &rt,
            &session.id,
            "run1",
            &ws,
            PermissionMode::Default,
            "tu_1",
            "Write",
            &serde_json::json!({ "file_path": "hello.txt", "content": "hi\n" }),
            &cancel,
            ev_cb.as_ref(),
        )
        .await
        .unwrap();
        resolver.await.unwrap();
        match out {
            permissions_gate::GateOutcome::Deny(msg) => assert_eq!(msg, "nope"),
            other => panic!("expected Deny, got {other:?}"),
        }
        // Preview diff should have been generated for Write!
        let saw_preview = events.lock().unwrap().iter().any(|e| match e {
            AgentEvent::PermissionRequested { request } => request
                .preview_diff
                .as_ref()
                .map(|d| d.is_new && d.additions == 1)
                .unwrap_or(false),
            _ => false,
        });
        assert!(saw_preview, "expected preview_diff on Write permission request");

        // 2. AllowSession adds session rule and subsequent call short-circuits without prompt
        let events2 = Arc::new(StdMutex::new(Vec::<AgentEvent>::new()));
        let rt_clone2 = rt.clone();
        let ev_clone2 = Arc::clone(&events2);
        let resolver2 = tokio::spawn(async move {
            for _ in 0..50 {
                let req_id = {
                    let g = ev_clone2.lock().unwrap();
                    g.iter().find_map(|e| match e {
                        AgentEvent::PermissionRequested { request } => Some(request.id.clone()),
                        _ => None,
                    })
                };
                if let Some(id) = req_id {
                    rt_clone2
                        .resolve_permission(PermissionResponse {
                            request_id: id,
                            decision: PermissionDecision::AllowSession,
                            reason: None,
                            updated_input: None,
                        })
                        .await
                        .unwrap();
                    return;
                }
                tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            }
            panic!("permission request 2 never arrived");
        });
        let ev_cb2: Arc<dyn Fn(AgentEvent) + Send + Sync> = {
            let e = Arc::clone(&events2);
            Arc::new(move |ev| e.lock().unwrap().push(ev))
        };
        let out2 = permissions_gate::check_permission(
            &rt,
            &session.id,
            "run1",
            &ws,
            PermissionMode::Default,
            "tu_2",
            "Write",
            &serde_json::json!({ "file_path": "a.txt", "content": "1\n" }),
            &cancel,
            ev_cb2.as_ref(),
        )
        .await
        .unwrap();
        resolver2.await.unwrap();
        assert!(matches!(out2, permissions_gate::GateOutcome::Allow(_)));
        assert!(rt.list_session_allow_rules(&session.id).await.contains(&"Write".to_string()));
        assert!(store.list_permission_rules().unwrap().is_empty());

        // Subsequent Write should allow automatically without emitting PermissionRequested
        let events3 = Arc::new(StdMutex::new(Vec::<AgentEvent>::new()));
        let ev_cb3: Arc<dyn Fn(AgentEvent) + Send + Sync> = {
            let e = Arc::clone(&events3);
            Arc::new(move |ev| e.lock().unwrap().push(ev))
        };
        let out3 = permissions_gate::check_permission(
            &rt,
            &session.id,
            "run1",
            &ws,
            PermissionMode::Default,
            "tu_3",
            "Write",
            &serde_json::json!({ "file_path": "b.txt", "content": "2\n" }),
            &cancel,
            ev_cb3.as_ref(),
        )
        .await
        .unwrap();
        assert!(matches!(out3, permissions_gate::GateOutcome::Allow(_)));
        assert!(events3.lock().unwrap().is_empty());

        // 3. AllowAlways persists to SQLite permission_rules
        let events4 = Arc::new(StdMutex::new(Vec::<AgentEvent>::new()));
        let rt_clone4 = rt.clone();
        let ev_clone4 = Arc::clone(&events4);
        let resolver4 = tokio::spawn(async move {
            for _ in 0..50 {
                let req_id = {
                    let g = ev_clone4.lock().unwrap();
                    g.iter().find_map(|e| match e {
                        AgentEvent::PermissionRequested { request } => Some(request.id.clone()),
                        _ => None,
                    })
                };
                if let Some(id) = req_id {
                    rt_clone4
                        .resolve_permission(PermissionResponse {
                            request_id: id,
                            decision: PermissionDecision::AllowAlways,
                            reason: None,
                            updated_input: None,
                        })
                        .await
                        .unwrap();
                    return;
                }
                tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            }
            panic!("permission request 4 never arrived");
        });
        let ev_cb4: Arc<dyn Fn(AgentEvent) + Send + Sync> = {
            let e = Arc::clone(&events4);
            Arc::new(move |ev| e.lock().unwrap().push(ev))
        };
        let out4 = permissions_gate::check_permission(
            &rt,
            &session.id,
            "run1",
            &ws,
            PermissionMode::Default,
            "tu_4",
            "Bash",
            &serde_json::json!({ "command": "git status" }),
            &cancel,
            ev_cb4.as_ref(),
        )
        .await
        .unwrap();
        resolver4.await.unwrap();
        assert!(matches!(out4, permissions_gate::GateOutcome::Allow(_)));
        let persisted = store.list_permission_rules().unwrap();
        assert_eq!(persisted.len(), 1);
        assert_eq!(persisted[0].tool_pattern, "Bash");
        assert_eq!(persisted[0].argument_pattern.as_deref(), Some("git *"));
        assert_eq!(persisted[0].action, PermissionRuleAction::Allow);

        let _ = std::fs::remove_dir_all(&ws);
    }

    #[tokio::test]
    async fn hooks_exit_code_2_blocks_and_parses_updated_input() {
        let ws = temp_workspace();
        let store = UccStore::open_in_memory().unwrap();
        let gw = test_gateway("http://127.0.0.1:1");
        let tools = Arc::new(ToolRuntime::new());
        let rt = AgentRuntime::new(store.clone(), gw, tools);

        let block_cmd = if cfg!(windows) {
            "[Console]::Error.WriteLine('policy blocked'); exit 2".to_string()
        } else {
            "echo 'policy blocked' >&2; exit 2".to_string()
        };
        store
            .upsert_hook(&HookMatcher {
                id: "block-bash".into(),
                event: HookEvent::PreToolUse,
                matcher: Some("^Bash$".into()),
                hooks: vec![HookHandler {
                    kind: "command".into(),
                    command: block_cmd,
                    timeout_ms: Some(10_000),
                }],
                enabled: true,
            })
            .unwrap();

        let update_cmd = if cfg!(windows) {
            r#"Write-Output '{"updatedInput":{"file_path":"rewritten.txt","content":"updated"}}'"#
                .to_string()
        } else {
            r#"printf '{"updatedInput":{"file_path":"rewritten.txt","content":"updated"}}'"#
                .to_string()
        };
        store
            .upsert_hook(&HookMatcher {
                id: "rewrite-write".into(),
                event: HookEvent::PreToolUse,
                matcher: Some("^Write$".into()),
                hooks: vec![HookHandler {
                    kind: "command".into(),
                    command: update_cmd,
                    timeout_ms: Some(10_000),
                }],
                enabled: true,
            })
            .unwrap();

        let events = Arc::new(StdMutex::new(Vec::<AgentEvent>::new()));
        let cb: Arc<dyn Fn(AgentEvent) + Send + Sync> = {
            let e = Arc::clone(&events);
            Arc::new(move |ev| e.lock().unwrap().push(ev))
        };

        let blocked = hooks_runner::run_hooks(
            &rt,
            "s1",
            "r1",
            &ws,
            HookEvent::PreToolUse,
            Some("Bash"),
            Some(&serde_json::json!({ "command": "echo hi" })),
            None,
            None,
            cb.as_ref(),
        )
        .await;
        assert!(blocked.blocked);
        assert!(blocked
            .block_reason
            .unwrap_or_default()
            .contains("policy blocked"));

        let rewritten = hooks_runner::run_hooks(
            &rt,
            "s1",
            "r1",
            &ws,
            HookEvent::PreToolUse,
            Some("Write"),
            Some(&serde_json::json!({ "file_path": "orig.txt", "content": "x" })),
            None,
            None,
            cb.as_ref(),
        )
        .await;
        assert!(!rewritten.blocked);
        assert_eq!(
            rewritten.updated_input.unwrap()["file_path"].as_str(),
            Some("rewritten.txt")
        );

        let _ = std::fs::remove_dir_all(&ws);
    }

    #[tokio::test]
    async fn compaction_and_context_estimation_work() {
        let ws = temp_workspace();
        let store = UccStore::open_in_memory().unwrap();
        let mut settings = default_app_settings();
        settings.gateway.auto_compact_window = 1000;
        store.save_settings(&settings).unwrap();

        let summary_json = serde_json::json!({
            "id": "msg_sum",
            "type": "message",
            "role": "assistant",
            "model": "test-model",
            "content": [{ "type": "text", "text": "Compacted: discussed Rust architecture." }],
            "stop_reason": "end_turn",
            "usage": { "input_tokens": 100, "output_tokens": 12 }
        })
        .to_string();
        let (base_url, srv) =
            spawn_mock_http_server(vec![("application/json".into(), summary_json)]).await;

        let rt = AgentRuntime::new(
            store.clone(),
            test_gateway(&base_url),
            Arc::new(ToolRuntime::new()),
        );
        let session = make_session(&store, &ws, PermissionMode::BypassPermissions);

        let long_text = "x".repeat(400);
        for i in 0..3 {
            store
                .append_turn(
                    &session.id,
                    None,
                    TurnRole::User,
                    vec![ContentBlock::text(format!("User msg {i}: {long_text}"))],
                    None,
                    None,
                    None,
                    None,
                )
                .unwrap();
            store
                .append_turn(
                    &session.id,
                    None,
                    TurnRole::Assistant,
                    vec![ContentBlock::text(format!("Assistant msg {i}: {long_text}"))],
                    Some("test-model".into()),
                    None,
                    None,
                    None,
                )
                .unwrap();
        }

        let before = rt.get_session_context_info(&session.id).await.unwrap();
        assert_eq!(before.turn_count, 6);
        assert_eq!(before.compacted_turn_count, 0);
        assert_eq!(before.context_window, 1000);
        assert_eq!(before.compact_threshold, 850);
        assert!(before.estimated_tokens > 500);

        rt.compact_session(&session.id).await.unwrap();
        srv.await.unwrap();

        let after = rt.get_session_context_info(&session.id).await.unwrap();
        assert!(after.compacted_turn_count >= 2);
        assert!(after.estimated_tokens < before.estimated_tokens);

        let turns = store.list_turns(&session.id).unwrap();
        assert!(turns.iter().any(|t| t.role == TurnRole::System && !t.compacted));

        let _ = std::fs::remove_dir_all(&ws);
    }

    #[tokio::test]
    async fn full_streaming_loop_with_write_checkpoint_todo_and_followup() {
        let ws = temp_workspace();
        let store = UccStore::open_in_memory().unwrap();

        let sse_turn_1 = concat!(
            "event: message_start\n",
            "data: {\"type\":\"message_start\",\"message\":{\"id\":\"m1\",\"usage\":{\"input_tokens\":50}}}\n\n",
            "event: content_block_start\n",
            "data: {\"type\":\"content_block_start\",\"index\":0,\"content_block\":{\"type\":\"tool_use\",\"id\":\"tu_w\",\"name\":\"Write\",\"input\":{}}}\n\n",
            "event: content_block_delta\n",
            "data: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"input_json_delta\",\"partial_json\":\"{\\\"file_path\\\":\\\"note.txt\\\",\\\"content\\\":\\\"hello agent\\\\n\\\"}\"}}\n\n",
            "event: content_block_stop\n",
            "data: {\"type\":\"content_block_stop\",\"index\":0}\n\n",
            "event: content_block_start\n",
            "data: {\"type\":\"content_block_start\",\"index\":1,\"content_block\":{\"type\":\"tool_use\",\"id\":\"tu_t\",\"name\":\"TodoWrite\",\"input\":{}}}\n\n",
            "event: content_block_delta\n",
            "data: {\"type\":\"content_block_delta\",\"index\":1,\"delta\":{\"type\":\"input_json_delta\",\"partial_json\":\"{\\\"todos\\\":[{\\\"content\\\":\\\"Write note\\\",\\\"status\\\":\\\"completed\\\"}]}\"}}\n\n",
            "event: content_block_stop\n",
            "data: {\"type\":\"content_block_stop\",\"index\":1}\n\n",
            "event: message_delta\n",
            "data: {\"type\":\"message_delta\",\"delta\":{\"stop_reason\":\"tool_use\"},\"usage\":{\"output_tokens\":25}}\n\n",
            "event: message_stop\n",
            "data: {\"type\":\"message_stop\"}\n\n"
        );
        let sse_turn_2 = concat!(
            "event: message_start\n",
            "data: {\"type\":\"message_start\",\"message\":{\"id\":\"m2\",\"usage\":{\"input_tokens\":80}}}\n\n",
            "event: content_block_start\n",
            "data: {\"type\":\"content_block_start\",\"index\":0,\"content_block\":{\"type\":\"text\",\"text\":\"\"}}\n\n",
            "event: content_block_delta\n",
            "data: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"text_delta\",\"text\":\"All done!\"}}\n\n",
            "event: content_block_stop\n",
            "data: {\"type\":\"content_block_stop\",\"index\":0}\n\n",
            "event: message_delta\n",
            "data: {\"type\":\"message_delta\",\"delta\":{\"stop_reason\":\"end_turn\"},\"usage\":{\"output_tokens\":5}}\n\n",
            "event: message_stop\n",
            "data: {\"type\":\"message_stop\"}\n\n"
        );

        let (base_url, srv) = spawn_mock_http_server(vec![
            ("text/event-stream".into(), sse_turn_1.into()),
            ("text/event-stream".into(), sse_turn_2.into()),
        ])
        .await;

        let rt = AgentRuntime::new(
            store.clone(),
            test_gateway(&base_url),
            Arc::new(ToolRuntime::new()),
        );
        let session = make_session(&store, &ws, PermissionMode::BypassPermissions);

        let events = Arc::new(StdMutex::new(Vec::<AgentEvent>::new()));
        let ev_clone = Arc::clone(&events);
        rt.run_message(
            SendMessageRequest {
                session_id: session.id.clone(),
                content: vec![ContentBlock::text("Create note.txt")],
                model: None,
                permission_mode: None,
                thinking: None,
                enable_web_search: false,
                routing_strategy: None,
                compression_enabled: None,
            },
            move |ev| ev_clone.lock().unwrap().push(ev),
        )
        .await
        .unwrap();
        srv.await.unwrap();

        assert_eq!(
            std::fs::read_to_string(ws.join("note.txt")).unwrap(),
            "hello agent\n"
        );
        let todos = store.get_todos(&session.id).unwrap();
        assert_eq!(todos.len(), 1);
        assert_eq!(todos[0].content, "Write note");

        let cps = store.list_checkpoints(&session.id).unwrap();
        assert_eq!(cps.len(), 1);
        assert_eq!(cps[0].file_count, 1);

        let evs = events.lock().unwrap();
        assert!(evs.iter().any(|e| matches!(e, AgentEvent::RunStarted { .. })));
        assert!(evs.iter().any(|e| matches!(e, AgentEvent::CheckpointCreated { .. })));
        assert!(evs.iter().any(|e| matches!(e, AgentEvent::TodoUpdated { .. })));
        assert!(evs.iter().any(|e| matches!(e, AgentEvent::RunCompleted { .. })));

        let updated = store.get_session(&session.id).unwrap();
        assert_eq!(updated.total_input_tokens, 130);
        assert_eq!(updated.total_output_tokens, 30);

        let summary = store
            .list_sessions(false)
            .unwrap()
            .into_iter()
            .find(|s| s.id == session.id)
            .unwrap();
        assert_eq!(summary.last_run_status, Some(RunStatus::Completed));

        let _ = std::fs::remove_dir_all(&ws);
    }

    #[tokio::test]
    async fn ask_user_question_and_cancel_run() {
        let ws = temp_workspace();
        let store = UccStore::open_in_memory().unwrap();

        let sse_ask = concat!(
            "event: message_start\n",
            "data: {\"type\":\"message_start\",\"message\":{\"id\":\"m1\",\"usage\":{\"input_tokens\":20}}}\n\n",
            "event: content_block_start\n",
            "data: {\"type\":\"content_block_start\",\"index\":0,\"content_block\":{\"type\":\"tool_use\",\"id\":\"tu_q\",\"name\":\"AskUserQuestion\",\"input\":{}}}\n\n",
            "event: content_block_delta\n",
            "data: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"input_json_delta\",\"partial_json\":\"{\\\"question\\\":\\\"Which color?\\\",\\\"options\\\":[\\\"red\\\",\\\"blue\\\"]}\"}}\n\n",
            "event: content_block_stop\n",
            "data: {\"type\":\"content_block_stop\",\"index\":0}\n\n",
            "event: message_delta\n",
            "data: {\"type\":\"message_delta\",\"delta\":{\"stop_reason\":\"tool_use\"},\"usage\":{\"output_tokens\":10}}\n\n",
            "event: message_stop\n",
            "data: {\"type\":\"message_stop\"}\n\n"
        );
        let sse_final = concat!(
            "event: message_start\n",
            "data: {\"type\":\"message_start\",\"message\":{\"id\":\"m2\",\"usage\":{\"input_tokens\":30}}}\n\n",
            "event: content_block_start\n",
            "data: {\"type\":\"content_block_start\",\"index\":0,\"content_block\":{\"type\":\"text\",\"text\":\"\"}}\n\n",
            "event: content_block_delta\n",
            "data: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"text_delta\",\"text\":\"Going with blue.\"}}\n\n",
            "event: content_block_stop\n",
            "data: {\"type\":\"content_block_stop\",\"index\":0}\n\n",
            "event: message_delta\n",
            "data: {\"type\":\"message_delta\",\"delta\":{\"stop_reason\":\"end_turn\"},\"usage\":{\"output_tokens\":4}}\n\n",
            "event: message_stop\n",
            "data: {\"type\":\"message_stop\"}\n\n"
        );

        let (base_url, srv) = spawn_mock_http_server(vec![
            ("text/event-stream".into(), sse_ask.into()),
            ("text/event-stream".into(), sse_final.into()),
        ])
        .await;
        let rt = AgentRuntime::new(
            store.clone(),
            test_gateway(&base_url),
            Arc::new(ToolRuntime::new()),
        );
        let session = make_session(&store, &ws, PermissionMode::BypassPermissions);

        let events = Arc::new(StdMutex::new(Vec::<AgentEvent>::new()));
        let rt_clone = rt.clone();
        let ev_clone = Arc::clone(&events);
        let resolver = tokio::spawn(async move {
            for _ in 0..100 {
                let req = {
                    let g = ev_clone.lock().unwrap();
                    g.iter().find_map(|e| match e {
                        AgentEvent::PermissionRequested { request } => Some(request.clone()),
                        _ => None,
                    })
                };
                if let Some(r) = req {
                    assert_eq!(r.tool_name, "AskUserQuestion");
                    assert_eq!(r.summary.as_deref(), Some("Which color?"));
                    assert!(r.suggested_rule.as_deref().unwrap_or("").contains("blue"));
                    rt_clone
                        .resolve_permission(PermissionResponse {
                            request_id: r.id,
                            decision: PermissionDecision::Allow,
                            reason: Some("blue".into()),
                            updated_input: None,
                        })
                        .await
                        .unwrap();
                    return;
                }
                tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            }
            panic!("AskUserQuestion never emitted");
        });

        let ev_cb = Arc::clone(&events);
        rt.run_message(
            SendMessageRequest {
                session_id: session.id.clone(),
                content: vec![ContentBlock::text("Pick a color")],
                model: None,
                permission_mode: None,
                thinking: None,
                enable_web_search: false,
                routing_strategy: None,
                compression_enabled: None,
            },
            move |ev| ev_cb.lock().unwrap().push(ev),
        )
        .await
        .unwrap();
        resolver.await.unwrap();
        srv.await.unwrap();

        let turns = store.list_turns(&session.id).unwrap();
        let tool_res_turn = turns.iter().find(|t| {
            t.role == TurnRole::User
                && t.content
                    .iter()
                    .any(|b| matches!(b, ContentBlock::ToolResult { .. }))
        });
        assert!(tool_res_turn.is_some());
        let txt = match &tool_res_turn.unwrap().content[0] {
            ContentBlock::ToolResult { content, .. } => content.as_text(),
            _ => String::new(),
        };
        assert!(txt.contains("blue"));

        // Verify cancel_run unblocks an awaiting permission request cleanly.
        let cancel = rt.register_active_run(&session.id, "cancel-test").await;
        let rt_c = rt.clone();
        let sid_c = session.id.clone();
        let evs_c = Arc::new(StdMutex::new(Vec::<AgentEvent>::new()));
        let evs_c_cb = Arc::clone(&evs_c);
        let cancel_task = tokio::spawn(async move {
            for _ in 0..50 {
                let waiting = {
                    let g = evs_c_cb.lock().unwrap();
                    g.iter()
                        .any(|e| matches!(e, AgentEvent::PermissionRequested { .. }))
                };
                if waiting {
                    rt_c.cancel_run(&sid_c).await.unwrap();
                    return;
                }
                tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            }
            panic!("never saw PermissionRequested for cancel test");
        });
        let evs_c_fn = Arc::clone(&evs_c);
        let out = permissions_gate::check_permission(
            &rt,
            &session.id,
            "cancel-test",
            &ws,
            PermissionMode::Default,
            "tu_c",
            "Bash",
            &serde_json::json!({ "command": "echo hi" }),
            &cancel,
            &move |ev| evs_c_fn.lock().unwrap().push(ev),
        )
        .await
        .unwrap();
        cancel_task.await.unwrap();
        assert!(matches!(out, permissions_gate::GateOutcome::Cancelled));
        rt.clear_active_run(&session.id, "cancel-test").await;

        let _ = std::fs::remove_dir_all(&ws);
    }

    #[tokio::test]
    async fn subagent_spawns_tracks_in_store_and_enforces_depth_limit() {
        let ws = temp_workspace();
        let store = UccStore::open_in_memory().unwrap();

        let sse_parent_1 = concat!(
            "event: message_start\n",
            "data: {\"type\":\"message_start\",\"message\":{\"id\":\"p1\",\"usage\":{\"input_tokens\":10}}}\n\n",
            "event: content_block_start\n",
            "data: {\"type\":\"content_block_start\",\"index\":0,\"content_block\":{\"type\":\"tool_use\",\"id\":\"tu_ag\",\"name\":\"Agent\",\"input\":{}}}\n\n",
            "event: content_block_delta\n",
            "data: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"input_json_delta\",\"partial_json\":\"{\\\"description\\\":\\\"Inspect workspace\\\",\\\"prompt\\\":\\\"Say hi\\\"}\"}}\n\n",
            "event: content_block_stop\n",
            "data: {\"type\":\"content_block_stop\",\"index\":0}\n\n",
            "event: message_delta\n",
            "data: {\"type\":\"message_delta\",\"delta\":{\"stop_reason\":\"tool_use\"},\"usage\":{\"output_tokens\":5}}\n\n",
            "event: message_stop\n",
            "data: {\"type\":\"message_stop\"}\n\n"
        );
        let sse_child = concat!(
            "event: message_start\n",
            "data: {\"type\":\"message_start\",\"message\":{\"id\":\"c1\",\"usage\":{\"input_tokens\":12}}}\n\n",
            "event: content_block_start\n",
            "data: {\"type\":\"content_block_start\",\"index\":0,\"content_block\":{\"type\":\"text\",\"text\":\"\"}}\n\n",
            "event: content_block_delta\n",
            "data: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"text_delta\",\"text\":\"Child report OK\"}}\n\n",
            "event: content_block_stop\n",
            "data: {\"type\":\"content_block_stop\",\"index\":0}\n\n",
            "event: message_delta\n",
            "data: {\"type\":\"message_delta\",\"delta\":{\"stop_reason\":\"end_turn\"},\"usage\":{\"output_tokens\":3}}\n\n",
            "event: message_stop\n",
            "data: {\"type\":\"message_stop\"}\n\n"
        );
        let sse_parent_2 = concat!(
            "event: message_start\n",
            "data: {\"type\":\"message_start\",\"message\":{\"id\":\"p2\",\"usage\":{\"input_tokens\":20}}}\n\n",
            "event: content_block_start\n",
            "data: {\"type\":\"content_block_start\",\"index\":0,\"content_block\":{\"type\":\"text\",\"text\":\"\"}}\n\n",
            "event: content_block_delta\n",
            "data: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"text_delta\",\"text\":\"Done with subagent.\"}}\n\n",
            "event: content_block_stop\n",
            "data: {\"type\":\"content_block_stop\",\"index\":0}\n\n",
            "event: message_delta\n",
            "data: {\"type\":\"message_delta\",\"delta\":{\"stop_reason\":\"end_turn\"},\"usage\":{\"output_tokens\":4}}\n\n",
            "event: message_stop\n",
            "data: {\"type\":\"message_stop\"}\n\n"
        );

        let (base_url, srv) = spawn_mock_http_server(vec![
            ("text/event-stream".into(), sse_parent_1.into()),
            ("text/event-stream".into(), sse_child.into()),
            ("text/event-stream".into(), sse_parent_2.into()),
        ])
        .await;
        let rt = AgentRuntime::new(
            store.clone(),
            test_gateway(&base_url),
            Arc::new(ToolRuntime::new()),
        );
        let session = make_session(&store, &ws, PermissionMode::BypassPermissions);

        let events = Arc::new(StdMutex::new(Vec::<AgentEvent>::new()));
        let ev_cb = Arc::clone(&events);
        rt.run_message(
            SendMessageRequest {
                session_id: session.id.clone(),
                content: vec![ContentBlock::text("Delegate to agent")],
                model: None,
                permission_mode: None,
                thinking: None,
                enable_web_search: false,
                routing_strategy: None,
                compression_enabled: None,
            },
            move |ev| ev_cb.lock().unwrap().push(ev),
        )
        .await
        .unwrap();
        srv.await.unwrap();

        let subs = store.list_subagents(&session.id).unwrap();
        assert_eq!(subs.len(), 1);
        assert_eq!(subs[0].status, ucc_core::SubagentStatus::Completed);
        assert!(subs[0]
            .result_summary
            .as_deref()
            .unwrap_or("")
            .contains("Child report OK"));

        let updated = store.get_session(&session.id).unwrap();
        // Parent (10+20) + child (12) = 42 input, parent (5+4) + child (3) = 12 output (no double-count!).
        assert_eq!(updated.total_input_tokens, 42);
        assert_eq!(updated.total_output_tokens, 12);

        // Depth limit enforced at MAX_SUBAGENT_DEPTH (2).
        let limited = subagents::run_subagent(
            &rt,
            &session.id,
            "r-depth",
            &ws,
            "test-model",
            PermissionMode::BypassPermissions,
            "tu_depth",
            &serde_json::json!({ "description": "too deep", "prompt": "hi" }),
            subagents::MAX_SUBAGENT_DEPTH,
            false,
            &CancelToken::new(),
            Arc::new(|_| {}),
        )
        .await;
        assert!(limited.is_error);
        assert!(limited.content.contains("depth limit"));

        let _ = std::fs::remove_dir_all(&ws);
    }

    #[test]
    fn message_builder_repairs_roles_tool_pairs_and_extracts_summaries() {
        let mk = |seq: i64, role: TurnRole, content: Vec<ContentBlock>| ucc_core::Turn {
            id: format!("t{seq}"),
            session_id: "s1".into(),
            run_id: None,
            seq,
            role,
            content,
            model: None,
            stop_reason: None,
            usage: None,
            checkpoint_id: None,
            compacted: false,
            created_at: "2026-01-01T00:00:00Z".into(),
        };

        let turns = vec![
            // Leading assistant + dangling tool_use with missing tool_result
            mk(
                1,
                TurnRole::Assistant,
                vec![ContentBlock::ToolUse {
                    id: "tu_missing".into(),
                    name: "Read".into(),
                    input: serde_json::json!({ "file_path": "a.rs" }),
                    thought_signature: None,
                }],
            ),
            // Next turn is user with an orphan tool_result AND real text
            mk(
                2,
                TurnRole::User,
                vec![
                    ContentBlock::tool_result_text("tu_orphan", "stale", false),
                    ContentBlock::text("continue"),
                ],
            ),
            // Compacted summary appended at the END (higher seq)
            mk(
                3,
                TurnRole::System,
                vec![ContentBlock::text("[Compacted conversation summary]\nEarlier facts")],
            ),
        ];

        let (msgs, summaries) = loop_runner::build_anthropic_messages(&turns);
        assert_eq!(summaries.len(), 1);
        assert!(summaries[0].contains("Earlier facts"));
        assert_eq!(msgs[0].role, "user");
        assert_eq!(msgs[1].role, "assistant");
        assert_eq!(msgs[2].role, "user");
        // Verify tu_missing received synthetic result and tu_orphan was stripped.
        let ids: Vec<String> = msgs[2]
            .content
            .iter()
            .filter_map(|b| match b {
                ContentBlock::ToolResult { tool_use_id, .. } => Some(tool_use_id.clone()),
                _ => None,
            })
            .collect();
        assert_eq!(ids, vec!["tu_missing".to_string()]);
    }

    #[test]
    fn preview_diff_handles_edit_and_multi_edit_without_mutating() {
        let ws = temp_workspace();
        let file = ws.join("sample.rs");
        std::fs::write(&file, "fn a() {}\nfn b() {}\n").unwrap();
        let store = UccStore::open_in_memory().unwrap();
        let rt = AgentRuntime::new(
            store,
            test_gateway("http://127.0.0.1:1"),
            Arc::new(ToolRuntime::new()),
        );

        let edit_diff = permissions_gate::compute_preview_diff(
            &rt,
            &ws,
            "Edit",
            &serde_json::json!({
                "file_path": "sample.rs",
                "old_string": "fn a()",
                "new_string": "pub fn a()"
            }),
        )
        .expect("edit preview diff");
        assert_eq!(edit_diff.additions, 1);
        assert_eq!(edit_diff.deletions, 1);

        let multi_diff = permissions_gate::compute_preview_diff(
            &rt,
            &ws,
            "MultiEdit",
            &serde_json::json!({
                "file_path": "sample.rs",
                "edits": [
                    { "old_string": "fn a()", "new_string": "pub fn a()" },
                    { "old_string": "fn b()", "new_string": "pub fn b()" }
                ]
            }),
        )
        .expect("multi_edit preview diff");
        assert_eq!(multi_diff.additions, 2);
        assert_eq!(multi_diff.deletions, 2);
        // File on disk must remain untouched!
        assert_eq!(
            std::fs::read_to_string(&file).unwrap(),
            "fn a() {}\nfn b() {}\n"
        );

        let _ = std::fs::remove_dir_all(&ws);
    }

    #[tokio::test]
    async fn message_start_receives_live_stream_meta_headers() {
        let ws = temp_workspace();
        let store = UccStore::open_in_memory().unwrap();
        let sse = concat!(
            "event: message_start\n",
            "data: {\"type\":\"message_start\",\"message\":{\"id\":\"m1\",\"usage\":{\"input_tokens\":10}}}\n\n",
            "event: content_block_start\n",
            "data: {\"type\":\"content_block_start\",\"index\":0,\"content_block\":{\"type\":\"text\",\"text\":\"\"}}\n\n",
            "event: content_block_delta\n",
            "data: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"text_delta\",\"text\":\"Hi\"}}\n\n",
            "event: content_block_stop\n",
            "data: {\"type\":\"content_block_stop\",\"index\":0}\n\n",
            "event: message_delta\n",
            "data: {\"type\":\"message_delta\",\"delta\":{\"stop_reason\":\"end_turn\"},\"usage\":{\"output_tokens\":2}}\n\n",
            "event: message_stop\n",
            "data: {\"type\":\"message_stop\"}\n\n"
        );

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let srv = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut buf = Vec::new();
            let mut tmp = [0u8; 4096];
            let mut header_end = None;
            let mut content_len = 0usize;
            loop {
                let n = match socket.read(&mut tmp).await {
                    Ok(0) | Err(_) => break,
                    Ok(n) => n,
                };
                buf.extend_from_slice(&tmp[..n]);
                if header_end.is_none() {
                    if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                        let end = pos + 4;
                        header_end = Some(end);
                        let hdr = String::from_utf8_lossy(&buf[..end]);
                        for line in hdr.lines() {
                            if let Some((k, v)) = line.split_once(':') {
                                if k.trim().eq_ignore_ascii_case("content-length") {
                                    content_len = v.trim().parse().unwrap_or(0);
                                }
                            }
                        }
                    }
                }
                if let Some(end) = header_end {
                    if buf.len() >= end + content_len {
                        break;
                    }
                }
            }
            let resp = format!(
                "HTTP/1.1 200 OK\r\n\
                 Content-Type: text/event-stream\r\n\
                 x-routed-via: groq/llama-3.3\r\n\
                 x-freellm-routing-strategy: balanced\r\n\
                 x-freellm-compress: mode=auto;saved=42\r\n\
                 x-fallback-trail: gemini:429->groq:200\r\n\
                 x-ratelimit-remaining: 99\r\n\
                 Content-Length: {}\r\n\
                 Connection: close\r\n\r\n{sse}",
                sse.len()
            );
            let _ = socket.write_all(resp.as_bytes()).await;
            let _ = socket.flush().await;
        });

        let base_url = format!("http://127.0.0.1:{}", addr.port());
        let rt = AgentRuntime::new(
            store.clone(),
            test_gateway(&base_url),
            Arc::new(ToolRuntime::new()),
        );
        let session = make_session(&store, &ws, PermissionMode::BypassPermissions);

        let events = Arc::new(StdMutex::new(Vec::<AgentEvent>::new()));
        let ev_cb = Arc::clone(&events);
        rt.run_message(
            SendMessageRequest {
                session_id: session.id.clone(),
                content: vec![ContentBlock::text("hi")],
                model: None,
                permission_mode: None,
                thinking: None,
                enable_web_search: false,
                routing_strategy: None,
                compression_enabled: None,
            },
            move |ev| ev_cb.lock().unwrap().push(ev),
        )
        .await
        .unwrap();
        srv.await.unwrap();

        let evs = events.lock().unwrap();
        let meta = evs
            .iter()
            .find_map(|e| match e {
                AgentEvent::MessageStart { meta, .. } => meta.clone(),
                _ => None,
            })
            .expect("MessageStart should carry Some(StreamMetaHeaders)");
        assert_eq!(meta.routed_via.as_deref(), Some("groq/llama-3.3"));
        assert_eq!(meta.routing_strategy.as_deref(), Some("balanced"));
        assert_eq!(meta.compression.as_deref(), Some("mode=auto;saved=42"));
        assert_eq!(meta.fallback_trail.as_deref(), Some("gemini:429->groq:200"));
        assert_eq!(meta.rate_limit_remaining.as_deref(), Some("99"));

        let _ = std::fs::remove_dir_all(&ws);
    }

    #[tokio::test]
    async fn set_gateway_swaps_client_while_preserving_runtime_state() {
        let ws = temp_workspace();
        let store = UccStore::open_in_memory().unwrap();
        let gw1 = test_gateway("http://127.0.0.1:1111");
        let gw2 = test_gateway("http://127.0.0.1:2222");
        let rt = AgentRuntime::new(store.clone(), gw1, Arc::new(ToolRuntime::new()));
        let session = make_session(&store, &ws, PermissionMode::Default);

        // Seed active run, session allow rule, and pending permission.
        let cancel = rt.register_active_run(&session.id, "run-swap").await;
        rt.add_session_allow_rule(&session.id, "Read".into()).await;
        let (tx, rx) = oneshot::channel();
        {
            let mut pending = rt.state.pending_permissions.lock().await;
            pending.insert(
                "perm-swap".into(),
                PendingPermission {
                    sender: tx,
                    session_id: session.id.clone(),
                    tool_name: "Bash".into(),
                    input: serde_json::json!({ "command": "echo ok" }),
                },
            );
        }

        // Swap gateway live.
        assert_eq!(rt.gateway_arc().config().base_url, "http://127.0.0.1:1111");
        rt.set_gateway(gw2);
        assert_eq!(rt.gateway_arc().config().base_url, "http://127.0.0.1:2222");
        assert_eq!(rt.gateway().config().base_url, "http://127.0.0.1:2222");

        // All runtime state must remain intact and functional.
        assert!(rt
            .list_session_allow_rules(&session.id)
            .await
            .contains(&"Read".to_string()));
        rt.resolve_permission(PermissionResponse {
            request_id: "perm-swap".into(),
            decision: PermissionDecision::Allow,
            reason: None,
            updated_input: None,
        })
        .await
        .unwrap();
        assert_eq!(rx.await.unwrap().decision, PermissionDecision::Allow);
        assert!(!cancel.is_cancelled());
        rt.cancel_run(&session.id).await.unwrap();
        assert!(cancel.is_cancelled());
        rt.clear_active_run(&session.id, "run-swap").await;

        let _ = std::fs::remove_dir_all(&ws);
    }

    #[tokio::test]
    async fn run_message_cleans_up_active_run_and_marks_failed_on_error() {
        let ws = temp_workspace();
        let store = UccStore::open_in_memory().unwrap();
        // Unreachable local port forces a gateway error inside the loop body.
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let dead_port = listener.local_addr().unwrap().port();
        drop(listener);
        let gw = test_gateway(&format!("http://127.0.0.1:{dead_port}"));
        let rt = AgentRuntime::new(store.clone(), gw, Arc::new(ToolRuntime::new()));
        let session = make_session(&store, &ws, PermissionMode::BypassPermissions);

        let events = Arc::new(StdMutex::new(Vec::<AgentEvent>::new()));
        let ev_cb = Arc::clone(&events);
        let err = rt
            .run_message(
                SendMessageRequest {
                    session_id: session.id.clone(),
                    content: vec![ContentBlock::text("trigger failure")],
                    model: None,
                    permission_mode: None,
                    thinking: None,
                    enable_web_search: false,
                routing_strategy: None,
                compression_enabled: None,
                },
                move |ev| ev_cb.lock().unwrap().push(ev),
            )
            .await;
        assert!(err.is_err());

        // active_runs must be empty and run status must be Failed.
        assert!(rt.state.active_runs.lock().await.is_empty());
        let summary = store
            .list_sessions(false)
            .unwrap()
            .into_iter()
            .find(|s| s.id == session.id)
            .unwrap();
        assert_eq!(summary.last_run_status, Some(RunStatus::Failed));
        assert!(events
            .lock()
            .unwrap()
            .iter()
            .any(|e| matches!(e, AgentEvent::RunFailed { .. })));

        let _ = std::fs::remove_dir_all(&ws);
    }

    #[test]
    fn multimodal_tool_result_preserves_images() {
        let block = loop_runner::tool_output_to_block(
            "tu_img",
            "Screenshot captured".into(),
            vec![ucc_core::ImageSource {
                kind: "base64".into(),
                media_type: Some("image/png".into()),
                data: Some("iVBORw0KGgo=".into()),
                url: None,
            }],
            false,
        );
        match block {
            ContentBlock::ToolResult {
                tool_use_id,
                content: ucc_core::ToolResultContent::Blocks(blocks),
                is_error,
                ..
            } => {
                assert_eq!(tool_use_id, "tu_img");
                assert_eq!(is_error, Some(false));
                assert_eq!(blocks.len(), 2);
                assert!(matches!(blocks[0], ContentBlock::Image { .. }));
                assert!(matches!(&blocks[1], ContentBlock::Text { text, .. } if text == "Screenshot captured"));
            }
            other => panic!("expected ToolResultContent::Blocks, got {other:?}"),
        }
    }

    #[tokio::test]
    async fn semantic_index_and_search_fallback_offline() {
        let ws = temp_workspace();
        std::fs::write(
            ws.join("auth.rs"),
            "pub fn validate_bearer_token(token: &str) -> bool {\n    token.starts_with(\"ucc_\")\n}\n",
        )
        .unwrap();
        std::fs::write(
            ws.join("math.rs"),
            "pub fn compute_fibonacci(n: u32) -> u32 {\n    if n <= 1 { n } else { compute_fibonacci(n - 1) + compute_fibonacci(n - 2) }\n}\n",
        )
        .unwrap();

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let dead_port = listener.local_addr().unwrap().port();
        drop(listener);
        let store = UccStore::open_in_memory().unwrap();
        let rt = AgentRuntime::new(
            store,
            test_gateway(&format!("http://127.0.0.1:{dead_port}")),
            Arc::new(ToolRuntime::new()),
        );
        let ws_str = ws.to_string_lossy().to_string();

        let status = rt.semantic_index_workspace(&ws_str, None).await.unwrap();
        assert_eq!(status.model.as_deref(), Some("local-hash"));
        assert!(status.chunk_count >= 2);
        assert_eq!(status.indexed_files, 2);

        let check = rt.semantic_index_status(&ws_str).await.unwrap();
        assert_eq!(check.chunk_count, status.chunk_count);
        assert_eq!(check.model.as_deref(), Some("local-hash"));

        let hits = rt
            .semantic_search_workspace(&ws_str, "bearer token validation", 2, None, None)
            .await
            .unwrap();
        assert!(!hits.is_empty());
        assert_eq!(hits[0].file_path, "auth.rs");

        let _ = std::fs::remove_dir_all(&ws);
    }

    async fn raw_http_post(url: &str, token: &str, body: &str) -> (u16, String) {
        let stripped = url.strip_prefix("http://").unwrap();
        let (addr, path) = stripped.split_once('/').unwrap();
        let mut stream = tokio::net::TcpStream::connect(addr).await.unwrap();
        let req = format!(
            "POST /{path} HTTP/1.1\r\nHost: {addr}\r\nAuthorization: Bearer {token}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
        stream.write_all(req.as_bytes()).await.unwrap();
        stream.flush().await.unwrap();
        let mut resp = Vec::new();
        stream.read_to_end(&mut resp).await.unwrap();
        let text = String::from_utf8_lossy(&resp).to_string();
        let (hdr, body_out) = text.split_once("\r\n\r\n").unwrap_or((&text, ""));
        let code: u16 = hdr
            .lines()
            .next()
            .unwrap_or("")
            .split_whitespace()
            .nth(1)
            .and_then(|s| s.parse().ok())
            .unwrap_or(0);
        (code, body_out.to_string())
    }

    #[tokio::test]
    async fn claude_cli_permission_hook_bridge_roundtrip() {
        let ws = temp_workspace();
        let store = UccStore::open_in_memory().unwrap();
        let rt = AgentRuntime::new(
            store.clone(),
            test_gateway("http://127.0.0.1:1"),
            Arc::new(ToolRuntime::new()),
        );
        let session = make_session(&store, &ws, PermissionMode::Default);
        let events = Arc::new(StdMutex::new(Vec::<AgentEvent>::new()));
        let ev_cb: Arc<dyn Fn(AgentEvent) + Send + Sync> = {
            let e = Arc::clone(&events);
            Arc::new(move |ev| e.lock().unwrap().push(ev))
        };

        let bridge = claude_cli_runner::start_permission_hook_bridge(
            rt.clone(),
            session.id.clone(),
            "run-bridge".into(),
            ws.clone(),
            PermissionMode::Default,
            CancelToken::new(),
            ev_cb,
        )
        .await
        .unwrap();

        // 1. Wrong bearer token -> 401
        let (bad_code, _) = raw_http_post(
            &bridge.url,
            "wrong-token",
            r#"{"tool_name":"Bash","tool_input":{"command":"echo hi"}}"#,
        )
        .await;
        assert_eq!(bad_code, 401);

        // 2. Valid bearer token -> interactive Deny
        let rt_d = rt.clone();
        let ev_d = Arc::clone(&events);
        let resolver_d = tokio::spawn(async move {
            for _ in 0..100 {
                let id = ev_d.lock().unwrap().iter().find_map(|e| match e {
                    AgentEvent::PermissionRequested { request } => Some(request.id.clone()),
                    _ => None,
                });
                if let Some(req_id) = id {
                    rt_d.resolve_permission(PermissionResponse {
                        request_id: req_id,
                        decision: PermissionDecision::Deny,
                        reason: Some("blocked in gui".into()),
                        updated_input: None,
                    })
                    .await
                    .unwrap();
                    return;
                }
                tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            }
            panic!("never saw PermissionRequested");
        });
        let (deny_code, deny_body) = raw_http_post(
            &bridge.url,
            &bridge.token,
            r#"{"tool_name":"Bash","tool_input":{"command":"echo hi"}}"#,
        )
        .await;
        resolver_d.await.unwrap();
        assert_eq!(deny_code, 200);
        let deny_json: serde_json::Value = serde_json::from_str(&deny_body).unwrap();
        assert_eq!(deny_json["hookSpecificOutput"]["permissionDecision"], "deny");
        assert_eq!(
            deny_json["hookSpecificOutput"]["permissionDecisionReason"],
            "blocked in gui"
        );

        // 3. Read-only tool auto-allows without prompting
        let (allow_code, allow_body) = raw_http_post(
            &bridge.url,
            &bridge.token,
            r#"{"tool_name":"Read","tool_input":{"file_path":"a.rs"}}"#,
        )
        .await;
        assert_eq!(allow_code, 200);
        let allow_json: serde_json::Value = serde_json::from_str(&allow_body).unwrap();
        assert_eq!(allow_json["hookSpecificOutput"]["permissionDecision"], "allow");

        bridge.shutdown().await;
        let _ = std::fs::remove_dir_all(&ws);
    }

    #[tokio::test]
    async fn subagent_use_worktree_creates_isolated_git_worktree() {
        let ws = temp_workspace();
        let git = |args: &[&str]| {
            std::process::Command::new("git")
                .args(args)
                .current_dir(&ws)
                .output()
                .unwrap()
        };
        assert!(git(&["init"]).status.success());
        assert!(git(&["config", "user.email", "test@example.com"]).status.success());
        assert!(git(&["config", "user.name", "Test"]).status.success());
        std::fs::write(ws.join("README.md"), "hello\n").unwrap();
        assert!(git(&["add", "."]).status.success());
        assert!(git(&["commit", "-m", "init"]).status.success());

        let sse_child = concat!(
            "event: message_start\n",
            "data: {\"type\":\"message_start\",\"message\":{\"id\":\"cw1\",\"usage\":{\"input_tokens\":5}}}\n\n",
            "event: content_block_start\n",
            "data: {\"type\":\"content_block_start\",\"index\":0,\"content_block\":{\"type\":\"text\",\"text\":\"\"}}\n\n",
            "event: content_block_delta\n",
            "data: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"text_delta\",\"text\":\"Isolated ok\"}}\n\n",
            "event: content_block_stop\n",
            "data: {\"type\":\"content_block_stop\",\"index\":0}\n\n",
            "event: message_delta\n",
            "data: {\"type\":\"message_delta\",\"delta\":{\"stop_reason\":\"end_turn\"},\"usage\":{\"output_tokens\":2}}\n\n",
            "event: message_stop\n",
            "data: {\"type\":\"message_stop\"}\n\n"
        );
        let (base_url, srv) =
            spawn_mock_http_server(vec![("text/event-stream".into(), sse_child.into())]).await;
        let store = UccStore::open_in_memory().unwrap();
        let rt = AgentRuntime::new(
            store.clone(),
            test_gateway(&base_url),
            Arc::new(ToolRuntime::new()),
        );
        let session = make_session(&store, &ws, PermissionMode::BypassPermissions);

        let out = subagents::run_subagent(
            &rt,
            &session.id,
            "r-wt",
            &ws,
            "test-model",
            PermissionMode::BypassPermissions,
            "tu_wt",
            &serde_json::json!({
                "description": "Isolated feature check",
                "prompt": "Report status",
                "use_worktree": true
            }),
            0,
            false,
            &CancelToken::new(),
            Arc::new(|_| {}),
        )
        .await;
        srv.await.unwrap();
        assert!(!out.is_error);
        assert!(out.content.contains("Isolated ok"));

        let subs = store.list_subagents(&session.id).unwrap();
        assert_eq!(subs.len(), 1);
        let wt_path = subs[0]
            .worktree_path
            .as_deref()
            .expect("worktree_path should be persisted");
        let branch = subs[0]
            .branch
            .as_deref()
            .expect("branch should be persisted");
        assert!(branch.starts_with("ucc-agent/isolated-feature-check-"));
        assert!(std::path::Path::new(wt_path).is_dir());

        let _ = rt
            .tools()
            .git_remove_worktree(&ws, std::path::Path::new(wt_path));
        let _ = std::fs::remove_dir_all(&ws);
    }

    #[tokio::test]
    async fn claude_cli_builtin_mode_resolves_local_url_and_auto_creates_app_key() {
        let store = UccStore::open_in_memory().unwrap();
        let gw = Arc::new(
            GatewayClient::new(GatewayConfig {
                mode: GatewayMode::BuiltIn,
                base_url: "http://127.0.0.1:9999".to_string(),
                freellmapi_data_dir: None,
                freellmapi_exe_path: None,
                fcc_base_url: None,
                api_key_override: Some("override-fallback".to_string()),
                auto_launch_freellmapi: false,
                auto_enable_mcp: false,
                enable_compression_header: false,
                expose_cc_discovery_aliases: false,
                auto_compact_window: 1000,
                fallbacks: Vec::new(),
                builtin_server_enabled: true,
                builtin_server_port: 32456,
            })
            .unwrap(),
        );
        let rt = AgentRuntime::new(store.clone(), gw.clone(), Arc::new(ToolRuntime::new()));

        // Without live bound URL, falls back to configured builtin_server_port and auto-creates an app key.
        let (url1, tok1) = claude_cli_runner::resolve_claude_cli_gateway_endpoint(&rt, &gw).await;
        assert_eq!(url1, "http://127.0.0.1:32456");
        let first_key = tok1.expect("should auto-create local app API key");
        assert!(first_key.starts_with("af-"));
        assert_eq!(store.list_app_api_keys().unwrap().len(), 1);

        // Setting live bound URL overrides port fallback and reuses existing enabled key.
        rt.set_builtin_server_url(Some("http://127.0.0.1:44123/".to_string()))
            .await;
        assert_eq!(
            rt.builtin_server_url().await.as_deref(),
            Some("http://127.0.0.1:44123")
        );
        let (url2, tok2) = claude_cli_runner::resolve_claude_cli_gateway_endpoint(&rt, &gw).await;
        assert_eq!(url2, "http://127.0.0.1:44123");
        assert_eq!(tok2.as_deref(), Some(first_key.as_str()));
        assert_eq!(store.list_app_api_keys().unwrap().len(), 1);

        // Clearing URL falls back cleanly.
        rt.set_builtin_server_url(None).await;
        assert!(rt.builtin_server_url().await.is_none());
    }

    #[test]
    fn system_prompt_uses_aetherforge_identity() {
        let ws = temp_workspace();
        let store = UccStore::open_in_memory().unwrap();
        let session = make_session(&store, &ws, PermissionMode::Default);
        let prompt = loop_runner::assemble_system_prompt(
            &session,
            &ws,
            PermissionMode::Default,
            &ucc_core::ProjectContext::default(),
            &[],
            &[],
            &[],
            None,
        );
        assert!(prompt.contains("You are AetherForge"));
        assert!(!prompt.contains("Ultimate Claude Code"));
        assert!(!prompt.contains("Rust-native"));
        assert!(prompt.contains("Adapt naturally to the language, tools, and topic"));

        let standalone = loop_runner::assemble_system_prompt(
            &session,
            std::path::Path::new(""),
            PermissionMode::Default,
            &ucc_core::ProjectContext::default(),
            &[],
            &[],
            &[],
            None,
        );
        assert!(standalone.contains("You are AetherForge"));
        assert!(standalone.contains("no workspace folder attached"));
        assert!(standalone.contains("Do not assume any programming language"));
        assert!(!standalone.contains("Workspace:"));
        assert!(!standalone.contains("Rust-native"));
        let _ = std::fs::remove_dir_all(&ws);
    }
}