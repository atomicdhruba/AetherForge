//! Claude Code CLI backend adapter (`AgentBackend::ClaudeCli`) with an ephemeral
//! loopback HTTP `PreToolUse` permission bridge for interactive GUI approvals.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex as StdMutex};

use chrono::Utc;
use serde_json::{json, Value};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::sync::oneshot;
use ucc_core::{
    AgentEvent, ContentBlock, GatewayMode, PermissionMode, RunStatus, SendMessageRequest,
    SubagentEvent, SubagentInfo, SubagentStatus, TurnRole, UccError, UpdateSessionRequest,
};
use ucc_gateway::{discovery::resolve_inference_base_url, GatewayClient};
use ucc_tools::{ClaudeCliDriver, ClaudeCliTurnConfig};
use uuid::Uuid;

use crate::{
    permissions_gate::{self, GateOutcome},
    AgentRuntime, CancelToken,
};

pub(crate) struct PermissionBridgeHandle {
    pub(crate) url: String,
    pub(crate) token: String,
    shutdown: Option<oneshot::Sender<()>>,
    task: Option<tokio::task::JoinHandle<()>>,
}

impl PermissionBridgeHandle {
    pub(crate) async fn shutdown(mut self) {
        if let Some(tx) = self.shutdown.take() {
            let _ = tx.send(());
        }
        if let Some(task) = self.task.take() {
            let _ = tokio::time::timeout(std::time::Duration::from_secs(2), task).await;
        }
    }
}

/// Spawns a loopback-only HTTP server handling Claude CLI `PreToolUse` hook POSTs
/// protected by a per-turn bearer token.
#[allow(clippy::too_many_arguments)]
pub(crate) async fn start_permission_hook_bridge(
    runtime: AgentRuntime,
    session_id: String,
    run_id: String,
    workspace: PathBuf,
    permission_mode: PermissionMode,
    cancel: CancelToken,
    on_event: Arc<dyn Fn(AgentEvent) + Send + Sync>,
) -> ucc_core::Result<PermissionBridgeHandle> {
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let port = listener.local_addr()?.port();
    let token = Uuid::new_v4().to_string();
    let url = format!("http://127.0.0.1:{port}/pre-tool-use");
    let (shutdown_tx, mut shutdown_rx) = oneshot::channel::<()>();

    let expected_token = token.clone();
    let task = tokio::spawn(async move {
        loop {
            tokio::select! {
                _ = &mut shutdown_rx => break,
                accepted = listener.accept() => {
                    let Ok((mut socket, _)) = accepted else {
                        break;
                    };
                    let rt = runtime.clone();
                    let sid = session_id.clone();
                    let rid = run_id.clone();
                    let ws = workspace.clone();
                    let c = cancel.clone();
                    let ev = Arc::clone(&on_event);
                    let tok = expected_token.clone();
                    tokio::spawn(async move {
                        let _ = handle_hook_connection(
                            &mut socket,
                            &tok,
                            &rt,
                            &sid,
                            &rid,
                            &ws,
                            permission_mode,
                            &c,
                            ev.as_ref(),
                        )
                        .await;
                    });
                }
            }
        }
    });

    Ok(PermissionBridgeHandle {
        url,
        token,
        shutdown: Some(shutdown_tx),
        task: Some(task),
    })
}

#[allow(clippy::too_many_arguments)]
async fn handle_hook_connection(
    socket: &mut tokio::net::TcpStream,
    expected_token: &str,
    runtime: &AgentRuntime,
    session_id: &str,
    run_id: &str,
    workspace: &std::path::Path,
    permission_mode: PermissionMode,
    cancel: &CancelToken,
    on_event: &(dyn Fn(AgentEvent) + Send + Sync),
) -> std::io::Result<()> {
    let mut buf = Vec::new();
    let mut tmp = [0u8; 4096];
    let mut header_end: Option<usize> = None;
    let mut content_len: usize = 0;

    loop {
        let n = socket.read(&mut tmp).await?;
        if n == 0 {
            break;
        }
        buf.extend_from_slice(&tmp[..n]);
        if buf.len() > 2 * 1024 * 1024 {
            return write_http_json(socket, 413, &json!({ "error": "Payload too large" })).await;
        }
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

    let Some(end) = header_end else {
        return write_http_json(socket, 400, &json!({ "error": "Malformed HTTP request" })).await;
    };
    let header_str = String::from_utf8_lossy(&buf[..end]);
    let auth_ok = header_str.lines().any(|line| {
        if let Some((k, v)) = line.split_once(':') {
            if k.trim().eq_ignore_ascii_case("authorization") {
                return v.trim() == format!("Bearer {expected_token}");
            }
        }
        false
    });
    if !auth_ok {
        return write_http_json(socket, 401, &json!({ "error": "Unauthorized" })).await;
    }

    let body_bytes = &buf[end..(end + content_len).min(buf.len())];
    let payload: Value = match serde_json::from_slice(body_bytes) {
        Ok(v) => v,
        Err(err) => {
            return write_http_json(
                socket,
                400,
                &json!({ "error": format!("Invalid JSON body: {err}") }),
            )
            .await;
        }
    };

    let tool_name = payload
        .get("tool_name")
        .or_else(|| payload.get("toolName"))
        .and_then(Value::as_str)
        .unwrap_or("unknown");
    let tool_input = payload
        .get("tool_input")
        .or_else(|| payload.get("toolInput"))
        .cloned()
        .unwrap_or_else(|| json!({}));
    let tool_use_id = payload
        .get("tool_use_id")
        .or_else(|| payload.get("toolUseId"))
        .and_then(Value::as_str)
        .map(ToOwned::to_owned)
        .unwrap_or_else(|| Uuid::new_v4().to_string());

    let gate = permissions_gate::check_permission(
        runtime,
        session_id,
        run_id,
        workspace,
        permission_mode,
        &tool_use_id,
        tool_name,
        &tool_input,
        cancel,
        on_event,
    )
    .await;

    let response_json = match gate {
        Ok(GateOutcome::Allow(updated)) => {
            let mut hso = json!({
                "hookEventName": "PreToolUse",
                "permissionDecision": "allow",
            });
            if updated != tool_input {
                hso["updatedInput"] = updated;
            }
            json!({ "hookSpecificOutput": hso })
        }
        Ok(GateOutcome::Deny(reason)) => json!({
            "hookSpecificOutput": {
                "hookEventName": "PreToolUse",
                "permissionDecision": "deny",
                "permissionDecisionReason": reason,
            }
        }),
        Ok(GateOutcome::Cancelled) => json!({
            "hookSpecificOutput": {
                "hookEventName": "PreToolUse",
                "permissionDecision": "deny",
                "permissionDecisionReason": "Cancelled by user.",
            }
        }),
        Err(err) => json!({
            "hookSpecificOutput": {
                "hookEventName": "PreToolUse",
                "permissionDecision": "deny",
                "permissionDecisionReason": err.to_string(),
            }
        }),
    };

    write_http_json(socket, 200, &response_json).await
}

async fn write_http_json(
    socket: &mut tokio::net::TcpStream,
    status: u16,
    body: &Value,
) -> std::io::Result<()> {
    let reason = match status {
        200 => "OK",
        400 => "Bad Request",
        401 => "Unauthorized",
        413 => "Payload Too Large",
        _ => "Error",
    };
    let text = serde_json::to_string(body).unwrap_or_else(|_| "{}".to_string());
    let raw = format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{text}",
        text.len()
    );
    socket.write_all(raw.as_bytes()).await?;
    socket.flush().await
}

/// Resolves the `(base_url, auth_token)` passed to `ClaudeCliDriver`.
/// In `GatewayMode::BuiltIn`, connects straight to AetherForge's in-process loopback server
/// using an enabled local app API key (auto-creating one if none exists) without leaking secrets.
pub(crate) async fn resolve_claude_cli_gateway_endpoint(
    runtime: &AgentRuntime,
    gateway: &GatewayClient,
) -> (String, Option<String>) {
    let cfg = gateway.config();
    if cfg.mode == GatewayMode::BuiltIn {
        let base_url = runtime
            .builtin_server_url()
            .await
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| format!("http://127.0.0.1:{}", cfg.builtin_server_port));

        let mut token: Option<String> = None;
        if let Ok(keys) = runtime.store().list_app_api_keys() {
            if let Some(enabled) = keys.into_iter().find(|k| k.enabled) {
                if let Ok(raw) = runtime.store().reveal_app_api_key(&enabled.id) {
                    if !raw.trim().is_empty() {
                        token = Some(raw);
                    }
                }
            }
        }
        if token.is_none() {
            if let Ok(created) = runtime.store().create_app_api_key("Claude CLI Internal") {
                if !created.raw_key.trim().is_empty() {
                    token = Some(created.raw_key);
                }
            }
        }
        if token.is_none() {
            token = cfg
                .api_key_override
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToOwned::to_owned);
        }
        return (base_url, token);
    }

    let base_url = resolve_inference_base_url(cfg);
    let auth_token = gateway.resolve_api_key().await.ok().flatten();
    (base_url, auth_token)
}
/// Executes one turn via the installed `claude` CLI binary in `stream-json` mode.
pub async fn run_claude_cli_turn(
    runtime: &AgentRuntime,
    req: SendMessageRequest,
    on_event: Arc<dyn Fn(AgentEvent) + Send + Sync>,
) -> ucc_core::Result<()> {
    let session = runtime.store().get_session(&req.session_id)?;
    let probe = runtime.tools().probe_claude_cli();
    if !probe.found {
        let msg = "Claude Code CLI ('claude') is not installed or not found on PATH. Install Claude Code CLI or switch this session's backend to 'native_rust' to use the built-in agent runtime.".to_string();
        on_event(AgentEvent::Error {
            session_id: session.id.clone(),
            run_id: None,
            message: msg.clone(),
        });
        return Err(UccError::NotFound(msg));
    }

    let raw_ws = session
        .worktree_path
        .as_deref()
        .filter(|s| !s.is_empty() && PathBuf::from(s).is_dir())
        .unwrap_or(&session.workspace_path);
    let workspace = if raw_ws.trim().is_empty() {
        std::env::temp_dir()
    } else {
        PathBuf::from(raw_ws)
    };
    let model = req.model.clone().unwrap_or_else(|| session.model.clone());
    let effective_mode = req.permission_mode.unwrap_or(session.permission_mode);
    let prompt = req
        .content
        .iter()
        .filter_map(|b| match b {
            ContentBlock::Text { text, .. } => Some(text.as_str()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("\n");

    let run = runtime.store().create_run(&session.id, &model)?;
    let cancel = runtime.register_active_run(&session.id, &run.id).await;
    on_event(AgentEvent::RunStarted {
        session_id: session.id.clone(),
        run_id: run.id.clone(),
        model: model.clone(),
    });

    if let Err(err) = runtime.store().append_turn(
        &session.id,
        Some(&run.id),
        TurnRole::User,
        req.content.clone(),
        None,
        None,
        None,
        None,
    ) {
        let msg = err.to_string();
        let _ = runtime
            .store()
            .finish_run(&run.id, RunStatus::Failed, Some(&msg), 0, 0, 0);
        runtime.clear_active_run(&session.id, &run.id).await;
        on_event(AgentEvent::RunFailed {
            session_id: session.id,
            run_id: run.id,
            error: msg,
        });
        return Err(err);
    }

    let gateway = runtime.gateway_arc();
    let (base_url, auth_token) = resolve_claude_cli_gateway_endpoint(runtime, &gateway).await;

    let bridge = if effective_mode != PermissionMode::BypassPermissions {
        match start_permission_hook_bridge(
            runtime.clone(),
            session.id.clone(),
            run.id.clone(),
            workspace.clone(),
            effective_mode,
            cancel.clone(),
            Arc::clone(&on_event),
        )
        .await
        {
            Ok(b) => Some(b),
            Err(err) => {
                tracing::warn!(error = %err, "Failed starting Claude CLI permission hook bridge");
                None
            }
        }
    } else {
        None
    };

    let cfg = ClaudeCliTurnConfig {
        workspace,
        session_id: session.id.clone(),
        run_id: run.id.clone(),
        prompt,
        model: if model.trim().is_empty() {
            None
        } else {
            Some(model.clone())
        },
        resume_session_id: session.claude_cli_session_id.clone(),
        fork_session: false,
        base_url,
        auth_token,
        dangerously_skip_permissions: effective_mode == PermissionMode::BypassPermissions,
        allowed_dirs: Vec::new(),
        permission_hook_url: bridge.as_ref().map(|b| b.url.clone()),
        permission_hook_token: bridge.as_ref().map(|b| b.token.clone()),
    };

    let subagent_cache: Arc<StdMutex<HashMap<String, SubagentInfo>>> =
        Arc::new(StdMutex::new(HashMap::new()));
    let store_cb = runtime.store().clone();
    let cache_cb = Arc::clone(&subagent_cache);
    let forward = Arc::clone(&on_event);
    let relayed_cb: Arc<dyn Fn(AgentEvent) + Send + Sync> = Arc::new(move |ev| {
        if let AgentEvent::SubagentEvent { ref event, .. } = ev {
            match event {
                SubagentEvent::Started { subagent } => {
                    if let Ok(mut g) = cache_cb.lock() {
                        g.insert(subagent.id.clone(), subagent.clone());
                    }
                    let _ = store_cb.upsert_subagent(subagent);
                }
                SubagentEvent::Completed {
                    subagent_id,
                    summary,
                    usage,
                } => {
                    if let Ok(mut g) = cache_cb.lock() {
                        if let Some(info) = g.get_mut(subagent_id) {
                            info.status = SubagentStatus::Completed;
                            info.result_summary = Some(summary.clone());
                            info.input_tokens += usage.input_tokens;
                            info.output_tokens += usage.output_tokens;
                            info.ended_at = Some(Utc::now().to_rfc3339());
                            let _ = store_cb.upsert_subagent(info);
                        }
                    }
                }
                SubagentEvent::Failed { subagent_id, error } => {
                    if let Ok(mut g) = cache_cb.lock() {
                        if let Some(info) = g.get_mut(subagent_id) {
                            info.status = SubagentStatus::Failed;
                            info.result_summary = Some(error.clone());
                            info.ended_at = Some(Utc::now().to_rfc3339());
                            let _ = store_cb.upsert_subagent(info);
                        }
                    }
                }
                _ => {}
            }
        }
        forward(ev);
    });

    let outcome = tokio::select! {
        res = ClaudeCliDriver::run_turn(cfg, relayed_cb) => Some(res),
        _ = cancel.cancelled() => None,
    };

    if let Some(b) = bridge {
        b.shutdown().await;
    }
    runtime.clear_active_run(&session.id, &run.id).await;

    let Some(res) = outcome else {
        let _ = runtime
            .store()
            .finish_run(&run.id, RunStatus::Cancelled, None, 0, 0, 0);
        on_event(AgentEvent::RunCancelled {
            session_id: session.id,
            run_id: run.id,
        });
        return Ok(());
    };

    match res {
        Ok(turn_res) => {
            if let Some(cli_sid) = turn_res.claude_session_id {
                let _ = runtime.store().update_session(
                    &session.id,
                    UpdateSessionRequest {
                        claude_cli_session_id: Some(cli_sid),
                        ..Default::default()
                    },
                );
            }
            if !turn_res.assistant_text.trim().is_empty() {
                let _ = runtime.store().append_turn(
                    &session.id,
                    Some(&run.id),
                    TurnRole::Assistant,
                    vec![ContentBlock::text(turn_res.assistant_text)],
                    Some(model),
                    None,
                    Some(turn_res.usage.clone()),
                    None,
                );
            }
            let _ = runtime.store().add_session_tokens(
                &session.id,
                turn_res.usage.input_tokens,
                turn_res.usage.output_tokens,
            );
            let status = if turn_res.is_error {
                RunStatus::Failed
            } else {
                RunStatus::Completed
            };
            let _ = runtime.store().finish_run(
                &run.id,
                status,
                if turn_res.is_error {
                    Some("Claude CLI exited with error")
                } else {
                    None
                },
                turn_res.usage.input_tokens,
                turn_res.usage.output_tokens,
                0,
            );
            if turn_res.is_error {
                on_event(AgentEvent::RunFailed {
                    session_id: session.id,
                    run_id: run.id,
                    error: "Claude CLI exited with error".to_string(),
                });
            } else {
                on_event(AgentEvent::RunCompleted {
                    session_id: session.id,
                    run_id: run.id,
                    usage: turn_res.usage,
                    stop_reason: None,
                });
            }
            Ok(())
        }
        Err(err) => {
            let msg = err.to_string();
            let _ = runtime
                .store()
                .finish_run(&run.id, RunStatus::Failed, Some(&msg), 0, 0, 0);
            on_event(AgentEvent::RunFailed {
                session_id: session.id,
                run_id: run.id,
                error: msg,
            });
            Err(err)
        }
    }
}
