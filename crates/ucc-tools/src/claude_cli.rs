//! Claude Code CLI probe and `stream-json` subprocess driver with FCC env policy & subagent stack tracking.

use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;

use chrono::Utc;
use serde_json::Value;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::Command;
use ucc_core::{
    AgentEvent, ClaudeCliInfo, ContentBlockStub, ContentDelta, MessageDeltaPayload, Result,
    StopReason, SubagentEvent, SubagentInfo, SubagentStatus, TokenUsage, UccError,
};
use uuid::Uuid;

/// Probe standard Windows/POSIX locations for the `claude` CLI binary and read `~/.claude/settings.json`.
pub fn probe_claude_cli_impl() -> ClaudeCliInfo {
    let found_path = find_claude_binary();
    let version = found_path.as_deref().and_then(get_claude_version);
    let (settings_configured, configured_base_url) = read_claude_settings_info();
    ClaudeCliInfo {
        found: found_path.is_some(),
        path: found_path.map(|p| p.to_string_lossy().to_string()),
        version,
        settings_configured,
        configured_base_url,
    }
}

pub fn find_claude_binary() -> Option<PathBuf> {
    let candidates: &[&str] = if cfg!(windows) {
        &["claude.exe", "claude.cmd", "claude"]
    } else {
        &["claude"]
    };

    if let Some(path_var) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path_var) {
            for name in candidates {
                let p = dir.join(name);
                if p.is_file() {
                    return Some(p);
                }
            }
        }
    }

    let mut extra_dirs = Vec::new();
    if let Some(appdata) = std::env::var_os("APPDATA") {
        extra_dirs.push(PathBuf::from(appdata).join("npm"));
    }
    if let Some(local) = std::env::var_os("LOCALAPPDATA") {
        let local_p = PathBuf::from(local);
        extra_dirs.push(local_p.join("Programs").join("claude"));
        extra_dirs.push(local_p.join("Microsoft").join("WinGet").join("Links"));
    }
    if let Some(home) = home_dir() {
        extra_dirs.push(home.join(".local").join("bin"));
        extra_dirs.push(home.join(".claude").join("local"));
        extra_dirs.push(home.join(".npm-global").join("bin"));
    }

    for dir in extra_dirs {
        for name in candidates {
            let p = dir.join(name);
            if p.is_file() {
                return Some(p);
            }
        }
    }
    None
}

fn get_claude_version(bin: &Path) -> Option<String> {
    let mut cmd = std::process::Command::new(bin);
    cmd.arg("--version");
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    let out = cmd.output().ok()?;
    if !out.status.success() {
        return None;
    }
    let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if s.is_empty() {
        None
    } else {
        Some(s)
    }
}

fn read_claude_settings_info() -> (bool, Option<String>) {
    let Some(home) = home_dir() else {
        return (false, None);
    };
    let path = home.join(".claude").join("settings.json");
    let Ok(raw) = std::fs::read_to_string(path) else {
        return (false, None);
    };
    let Ok(doc) = serde_json::from_str::<Value>(&raw) else {
        return (false, None);
    };
    let base_url = doc
        .get("env")
        .and_then(|e| e.get("ANTHROPIC_BASE_URL"))
        .and_then(Value::as_str)
        .map(ToOwned::to_owned);
    (base_url.is_some(), base_url)
}

/// Configuration for running one Claude Code CLI `stream-json` turn.
#[derive(Debug, Clone)]
pub struct ClaudeCliTurnConfig {
    pub workspace: PathBuf,
    pub session_id: String,
    pub run_id: String,
    pub prompt: String,
    pub model: Option<String>,
    pub resume_session_id: Option<String>,
    pub fork_session: bool,
    pub base_url: String,
    pub auth_token: Option<String>,
    pub dangerously_skip_permissions: bool,
    pub allowed_dirs: Vec<String>,
    pub permission_hook_url: Option<String>,
    pub permission_hook_token: Option<String>,
}

struct TempSettingsGuard(PathBuf);
impl Drop for TempSettingsGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// Result returned when a Claude CLI turn finishes.
#[derive(Debug, Clone, Default)]
pub struct ClaudeCliTurnResult {
    pub claude_session_id: Option<String>,
    pub assistant_text: String,
    pub usage: TokenUsage,
    pub is_error: bool,
}

/// Tracks nested `Task`/`Agent` subagent call stack across `stream-json` events (ported from FCC).
#[derive(Debug, Default)]
pub struct SubagentStack {
    stack: Vec<(String, SubagentInfo)>,
}

impl SubagentStack {
    pub fn push(&mut self, tool_use_id: String, info: SubagentInfo) {
        self.stack.push((tool_use_id, info));
    }

    pub fn current(&self) -> Option<&SubagentInfo> {
        self.stack.last().map(|(_, i)| i)
    }

    pub fn close_for_tool_result(&mut self, tool_use_id: &str) -> Option<SubagentInfo> {
        let pos = self
            .stack
            .iter()
            .rposition(|(id, _)| id == tool_use_id || tool_use_id.starts_with(id) || id.starts_with(tool_use_id))?;
        let (_, mut info) = self.stack.remove(pos);
        // Pop any nested unclosed children above it.
        self.stack.truncate(pos);
        info.status = SubagentStatus::Completed;
        info.ended_at = Some(Utc::now().to_rfc3339());
        Some(info)
    }
}

/// Drives the official `claude` CLI in `--output-format stream-json --input-format stream-json` mode.
pub struct ClaudeCliDriver;

impl ClaudeCliDriver {
    pub async fn run_turn(
        cfg: ClaudeCliTurnConfig,
        on_event: Arc<dyn Fn(AgentEvent) + Send + Sync>,
    ) -> Result<ClaudeCliTurnResult> {
        let bin = find_claude_binary().ok_or_else(|| {
            UccError::NotFound("Claude Code CLI binary ('claude') not found on PATH".into())
        })?;

        let mut cmd = Command::new(&bin);
        cmd.current_dir(&cfg.workspace)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);

        if let Some(ref sid) = cfg.resume_session_id {
            if !sid.is_empty() {
                cmd.args(["--resume", sid]);
                if cfg.fork_session {
                    cmd.arg("--fork-session");
                }
            }
        }
        if let Some(ref m) = cfg.model {
            if !m.is_empty() {
                cmd.args(["--model", m]);
            }
        }
        cmd.args([
            "-p",
            "--output-format",
            "stream-json",
            "--input-format",
            "stream-json",
            "--verbose",
        ]);
        if cfg.dangerously_skip_permissions {
            cmd.arg("--dangerously-skip-permissions");
        }
        let mut _hook_settings_guard: Option<TempSettingsGuard> = None;
        if !cfg.dangerously_skip_permissions {
            if let Some(ref hook_url) = cfg.permission_hook_url {
                let settings_path =
                    std::env::temp_dir().join(format!("ucc_claude_hook_{}.json", Uuid::new_v4()));
                let auth_hdr = cfg
                    .permission_hook_token
                    .as_deref()
                    .map(|t| format!(" -H \"Authorization: Bearer {t}\""))
                    .unwrap_or_default();
                let hook_cmd = format!(
                    "curl -fsSL -X POST -H \"Content-Type: application/json\"{auth_hdr} -d @- \"{hook_url}\""
                );
                let settings_json = serde_json::json!({
                    "hooks": {
                        "PreToolUse": [{
                            "matcher": "*",
                            "hooks": [{
                                "type": "command",
                                "command": hook_cmd,
                                "timeout": 120
                            }]
                        }]
                    }
                });
                if std::fs::write(&settings_path, serde_json::to_string_pretty(&settings_json)?).is_ok() {
                    cmd.arg("--settings").arg(&settings_path);
                    _hook_settings_guard = Some(TempSettingsGuard(settings_path));
                }
            }
        }
        for dir in &cfg.allowed_dirs {
            cmd.args(["--add-dir", dir]);
        }

        // Apply clean per-process gateway env matching FreeLLMAPI & FCC policies.
        let base_url_clean = cfg
            .base_url
            .trim_end_matches('/')
            .strip_suffix("/v1")
            .unwrap_or_else(|| cfg.base_url.trim_end_matches('/'));
        cmd.env_remove("CLAUDE_CODE_PROVIDER_MANAGED_BY_HOST");
        cmd.env_remove("CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC");
        cmd.env("ANTHROPIC_BASE_URL", base_url_clean);
        if let Some(ref tok) = cfg.auth_token {
            cmd.env("ANTHROPIC_AUTH_TOKEN", tok);
        }
        cmd.env("CLAUDE_CODE_AUTO_MODE_SERVER", "0");
        cmd.env("CLAUDE_CODE_ENABLE_GATEWAY_MODEL_DISCOVERY", "1");
        cmd.env("CLAUDE_CODE_DISABLE_ADVISOR_TOOL", "1");
        cmd.env("CLAUDE_ENABLE_STREAM_WATCHDOG", "0");
        cmd.env("CLAUDE_ENABLE_BYTE_WATCHDOG", "0");
        cmd.env("API_FORCE_IDLE_TIMEOUT", "0");
        cmd.env("DISABLE_FEEDBACK_COMMAND", "1");
        cmd.env("DISABLE_ERROR_REPORTING", "1");
        cmd.env("PYTHONIOENCODING", "utf-8");

        #[cfg(windows)]
        {
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            cmd.creation_flags(CREATE_NO_WINDOW);
        }

        let mut child = cmd.spawn().map_err(|e| UccError::Tool {
            tool: "ClaudeCLI".into(),
            message: format!("Failed to spawn claude CLI: {e}"),
        })?;

        // Send prompt via stdin using stream-json user message envelope.
        if let Some(mut stdin) = child.stdin.take() {
            let envelope = serde_json::json!({
                "type": "user",
                "message": {
                    "role": "user",
                    "content": cfg.prompt,
                }
            });
            let payload = format!("{}\n", serde_json::to_string(&envelope)?);
            let _ = stdin.write_all(payload.as_bytes()).await;
            let _ = stdin.flush().await;
            drop(stdin);
        }

        let stdout = child.stdout.take().ok_or_else(|| UccError::Tool {
            tool: "ClaudeCLI".into(),
            message: "Failed to capture stdout".into(),
        })?;
        let mut reader = BufReader::new(stdout).lines();
        let mut result = ClaudeCliTurnResult::default();
        let mut subagents = SubagentStack::default();
        let turn_id = Uuid::new_v4().to_string();

        on_event(AgentEvent::MessageStart {
            session_id: cfg.session_id.clone(),
            run_id: cfg.run_id.clone(),
            turn_id: turn_id.clone(),
            model: cfg.model.clone().unwrap_or_else(|| "claude-cli".into()),
            meta: None,
        });

        while let Ok(Some(line)) = reader.next_line().await {
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            let Ok(event) = serde_json::from_str::<Value>(trimmed) else {
                continue;
            };
            process_stream_json_line(
                &event,
                &cfg,
                &mut result,
                &mut subagents,
                on_event.as_ref(),
            );
        }

        let status = child.wait().await.map_err(|e| UccError::Tool {
            tool: "ClaudeCLI".into(),
            message: format!("Wait failed: {e}"),
        })?;
        if !status.success() {
            result.is_error = true;
        }

        on_event(AgentEvent::MessageStop {
            session_id: cfg.session_id.clone(),
            run_id: cfg.run_id.clone(),
            turn_id,
        });
        Ok(result)
    }
}

/// Extract session ID from supported Claude CLI `stream-json` event shapes.
pub fn extract_session_id(event: &Value) -> Option<String> {
    for key in ["session_id", "sessionId"] {
        if let Some(s) = event.get(key).and_then(Value::as_str) {
            if !s.is_empty() {
                return Some(s.to_string());
            }
        }
    }
    for container in ["init", "system", "result", "metadata"] {
        if let Some(obj) = event.get(container) {
            for key in ["session_id", "sessionId"] {
                if let Some(s) = obj.get(key).and_then(Value::as_str) {
                    if !s.is_empty() {
                        return Some(s.to_string());
                    }
                }
            }
        }
    }
    None
}

fn process_stream_json_line(
    event: &Value,
    cfg: &ClaudeCliTurnConfig,
    result: &mut ClaudeCliTurnResult,
    subagents: &mut SubagentStack,
    on_event: &(dyn Fn(AgentEvent) + Send + Sync),
) {
    if result.claude_session_id.is_none() {
        result.claude_session_id = extract_session_id(event);
    }

    let kind = event.get("type").and_then(Value::as_str).unwrap_or("");
    match kind {
        "stream_event" => {
            if let Some(inner) = event.get("event") {
                let itype = inner.get("type").and_then(Value::as_str).unwrap_or("");
                match itype {
                    "content_block_start" => {
                        let idx = inner.get("index").and_then(Value::as_u64).unwrap_or(0) as usize;
                        if let Some(cb) = inner
                            .get("content_block")
                            .and_then(|v| serde_json::from_value::<ContentBlockStub>(v.clone()).ok())
                        {
                            on_event(AgentEvent::ContentBlockStart {
                                session_id: cfg.session_id.clone(),
                                run_id: cfg.run_id.clone(),
                                index: idx,
                                content_block: cb,
                            });
                        }
                    }
                    "content_block_delta" => {
                        let idx = inner.get("index").and_then(Value::as_u64).unwrap_or(0) as usize;
                        if let Some(delta) = inner
                            .get("delta")
                            .and_then(|v| serde_json::from_value::<ContentDelta>(v.clone()).ok())
                        {
                            if let ContentDelta::TextDelta { ref text } = delta {
                                result.assistant_text.push_str(text);
                            }
                            on_event(AgentEvent::ContentBlockDelta {
                                session_id: cfg.session_id.clone(),
                                run_id: cfg.run_id.clone(),
                                index: idx,
                                delta,
                            });
                        }
                    }
                    "content_block_stop" => {
                        let idx = inner.get("index").and_then(Value::as_u64).unwrap_or(0) as usize;
                        on_event(AgentEvent::ContentBlockStop {
                            session_id: cfg.session_id.clone(),
                            run_id: cfg.run_id.clone(),
                            index: idx,
                        });
                    }
                    "message_delta" => {
                        if let Some(delta) = inner
                            .get("delta")
                            .and_then(|v| serde_json::from_value::<MessageDeltaPayload>(v.clone()).ok())
                        {
                            let usage = inner
                                .get("usage")
                                .and_then(|v| serde_json::from_value::<TokenUsage>(v.clone()).ok());
                            on_event(AgentEvent::MessageDelta {
                                session_id: cfg.session_id.clone(),
                                run_id: cfg.run_id.clone(),
                                delta,
                                usage,
                            });
                        }
                    }
                    _ => {}
                }
            }
        }
        "assistant" => {
            if let Some(blocks) = event
                .get("message")
                .and_then(|m| m.get("content"))
                .and_then(Value::as_array)
            {
                for b in blocks {
                    match b.get("type").and_then(Value::as_str) {
                        Some("text") => {
                            if result.assistant_text.is_empty() {
                                if let Some(t) = b.get("text").and_then(Value::as_str) {
                                    result.assistant_text.push_str(t);
                                }
                            }
                        }
                        Some("tool_use") => {
                            let id = b
                                .get("id")
                                .and_then(Value::as_str)
                                .unwrap_or("")
                                .to_string();
                            let name = b
                                .get("name")
                                .and_then(Value::as_str)
                                .unwrap_or("")
                                .to_string();
                            let input = b.get("input").cloned().unwrap_or(Value::Null);
                            if matches!(name.as_str(), "Task" | "Agent") {
                                let desc = input
                                    .get("description")
                                    .and_then(Value::as_str)
                                    .unwrap_or("Subagent task")
                                    .to_string();
                                let prompt = input
                                    .get("prompt")
                                    .and_then(Value::as_str)
                                    .unwrap_or("")
                                    .to_string();
                                let info = SubagentInfo {
                                    id: Uuid::new_v4().to_string(),
                                    parent_session_id: cfg.session_id.clone(),
                                    parent_run_id: cfg.run_id.clone(),
                                    tool_use_id: Some(id.clone()),
                                    name: name.clone(),
                                    description: desc,
                                    prompt,
                                    model: cfg.model.clone().unwrap_or_default(),
                                    status: SubagentStatus::Running,
                                    result_summary: None,
                                    tool_calls: 0,
                                    input_tokens: 0,
                                    output_tokens: 0,
                                    started_at: Utc::now().to_rfc3339(),
                                    ended_at: None,
                                    worktree_path: None,
                                    branch: None,
                                };
                                subagents.push(id.clone(), info.clone());
                                on_event(AgentEvent::SubagentEvent {
                                    session_id: cfg.session_id.clone(),
                                    run_id: cfg.run_id.clone(),
                                    event: SubagentEvent::Started { subagent: info },
                                });
                            }
                            on_event(AgentEvent::ToolStarted {
                                session_id: cfg.session_id.clone(),
                                run_id: cfg.run_id.clone(),
                                tool_use_id: id,
                                tool_name: name,
                                input,
                            });
                        }
                        _ => {}
                    }
                }
            }
        }
        "user" => {
            if let Some(blocks) = event
                .get("message")
                .and_then(|m| m.get("content"))
                .and_then(Value::as_array)
            {
                for b in blocks {
                    if b.get("type").and_then(Value::as_str) == Some("tool_result") {
                        let tool_use_id = b
                            .get("tool_use_id")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_string();
                        let is_error = b.get("is_error").and_then(Value::as_bool).unwrap_or(false);
                        let content = match b.get("content") {
                            Some(Value::String(s)) => s.clone(),
                            Some(other) => other.to_string(),
                            None => String::new(),
                        };
                        if let Some(info) = subagents.close_for_tool_result(&tool_use_id) {
                            on_event(AgentEvent::SubagentEvent {
                                session_id: cfg.session_id.clone(),
                                run_id: cfg.run_id.clone(),
                                event: SubagentEvent::Completed {
                                    subagent_id: info.id,
                                    summary: content.chars().take(400).collect(),
                                    usage: TokenUsage::default(),
                                },
                            });
                        }
                        on_event(AgentEvent::ToolCompleted {
                            session_id: cfg.session_id.clone(),
                            run_id: cfg.run_id.clone(),
                            tool_use_id,
                            tool_name: "tool".to_string(),
                            output: content,
                            is_error,
                            duration_ms: 0,
                            diff: None,
                        });
                    }
                }
            }
        }
        "result" => {
            if let Some(u) = event
                .get("usage")
                .and_then(|v| serde_json::from_value::<TokenUsage>(v.clone()).ok())
            {
                result.usage = u;
            }
            if let Some(is_err) = event.get("is_error").and_then(Value::as_bool) {
                result.is_error = is_err;
            }
            if let Some(r_text) = event.get("result").and_then(Value::as_str) {
                if result.assistant_text.is_empty() {
                    result.assistant_text = r_text.to_string();
                }
            }
            let stop_reason = if result.is_error {
                Some(StopReason::EndTurn)
            } else {
                Some(StopReason::EndTurn)
            };
            on_event(AgentEvent::MessageDelta {
                session_id: cfg.session_id.clone(),
                run_id: cfg.run_id.clone(),
                delta: MessageDeltaPayload {
                    stop_reason,
                    stop_sequence: None,
                    safeguard_results: None,
                },
                usage: Some(result.usage.clone()),
            });
        }
        _ => {}
    }
}

fn home_dir() -> Option<PathBuf> {
    std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))
        .map(PathBuf::from)
}
