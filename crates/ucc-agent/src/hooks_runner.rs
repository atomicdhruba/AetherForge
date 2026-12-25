//! Hooks discovery and execution (`PreToolUse`, `PostToolUse`, `Stop`,
//! `SubagentStop`, `UserPromptSubmit`, `PreCompact`, `SessionStart`, `Notification`).

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::{Duration, Instant};

use regex::Regex;
use serde_json::{json, Value};
use tokio::io::AsyncWriteExt;
use tokio::process::Command;
use ucc_core::{
    load_hooks_config, AgentEvent, HookEvent, HookMatcher, HookResult, DEFAULT_HOOK_TIMEOUT_MS,
};

use crate::AgentRuntime;

/// Aggregated result from executing all matching hooks for one event.
#[derive(Debug, Default)]
pub struct HookBatchOutcome {
    pub results: Vec<HookResult>,
    pub blocked: bool,
    pub block_reason: Option<String>,
    pub updated_input: Option<Value>,
}

fn home_dir() -> Option<PathBuf> {
    std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))
        .map(PathBuf::from)
}

/// Loads enabled hook matchers from SQLite, workspace `.claude/settings.json`,
/// and `~/.claude/settings.json`, deduplicating identical `(event, matcher, command)` entries.
pub fn load_effective_hooks(runtime: &AgentRuntime, workspace: &Path) -> Vec<HookMatcher> {
    let mut matchers = Vec::new();

    match runtime.store().list_hooks() {
        Ok(stored) => matchers.extend(stored),
        Err(err) => tracing::warn!(error = %err, "Failed loading hooks from store"),
    }

    if !workspace.as_os_str().is_empty() && workspace.is_dir() {
        let project_settings = workspace.join(".claude").join("settings.json");
        if project_settings.exists() {
            match load_hooks_config(&project_settings) {
                Ok(cfg) => matchers.extend(cfg.matchers),
                Err(err) => {
                    tracing::warn!(path = %project_settings.display(), error = %err, "Failed loading workspace hooks")
                }
            }
        }
    }

    if let Some(home) = home_dir() {
        let user_settings = home.join(".claude").join("settings.json");
        if user_settings.exists() {
            match load_hooks_config(&user_settings) {
                Ok(cfg) => matchers.extend(cfg.matchers),
                Err(err) => {
                    tracing::warn!(path = %user_settings.display(), error = %err, "Failed loading user hooks")
                }
            }
        }
    }

    // Deduplicate individual handlers while preserving order.
    let mut seen: HashSet<(HookEvent, Option<String>, String)> = HashSet::new();
    let mut deduped = Vec::new();
    for mut m in matchers {
        if !m.enabled {
            continue;
        }
        let norm_matcher = m
            .matcher
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned);
        m.hooks.retain(|h| {
            let cmd = h.command.trim();
            if cmd.is_empty() {
                return false;
            }
            seen.insert((m.event, norm_matcher.clone(), cmd.to_string()))
        });
        if !m.hooks.is_empty() {
            deduped.push(m);
        }
    }
    deduped
}

fn matcher_applies(matcher: &HookMatcher, event: HookEvent, tool_name: Option<&str>) -> bool {
    if !matcher.enabled || matcher.event != event {
        return false;
    }
    let Some(pat) = matcher
        .matcher
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    else {
        return true;
    };
    if pat == "*" {
        return true;
    }
    let target = tool_name.unwrap_or("");
    match Regex::new(pat) {
        Ok(re) => re.is_match(target),
        Err(err) => {
            tracing::warn!(pattern = %pat, error = %err, "Skipping hook matcher with invalid regex");
            false
        }
    }
}

/// Runs all matching hooks for `event`, emitting `AgentEvent::HookExecuted` for each handler.
#[allow(clippy::too_many_arguments)]
pub async fn run_hooks(
    runtime: &AgentRuntime,
    session_id: &str,
    run_id: &str,
    workspace: &Path,
    event: HookEvent,
    tool_name: Option<&str>,
    tool_input: Option<&Value>,
    tool_response: Option<&Value>,
    prompt: Option<&str>,
    on_event: &(dyn Fn(AgentEvent) + Send + Sync),
) -> HookBatchOutcome {
    let mut outcome = HookBatchOutcome::default();
    let hooks = load_effective_hooks(runtime, workspace);
    if hooks.is_empty() {
        return outcome;
    }

    let mut current_input = tool_input.cloned();
    for matcher in hooks {
        if !matcher_applies(&matcher, event, tool_name) {
            continue;
        }
        for handler in matcher.hooks {
            if handler.kind != "command" && !handler.kind.is_empty() {
                continue;
            }
            let payload = json!({
                "hook_event_name": event,
                "session_id": session_id,
                "run_id": run_id,
                "cwd": workspace.to_string_lossy(),
                "tool_name": tool_name,
                "tool_input": current_input,
                "tool_response": tool_response,
                "prompt": prompt,
            });
            let timeout_ms = handler.timeout_ms.unwrap_or(DEFAULT_HOOK_TIMEOUT_MS).max(100);
            let result = execute_command_hook(
                event,
                &handler.command,
                workspace,
                &payload,
                timeout_ms,
            )
            .await;

            if let Some(ref updated) = result.updated_input {
                current_input = Some(updated.clone());
                outcome.updated_input = Some(updated.clone());
            }
            if result.blocked && !outcome.blocked {
                outcome.blocked = true;
                let msg = result.stderr.trim();
                outcome.block_reason = Some(if msg.is_empty() {
                    format!("Blocked by {:?} hook (exit code {})", event, result.exit_code)
                } else {
                    msg.to_string()
                });
            }

            on_event(AgentEvent::HookExecuted {
                session_id: session_id.to_string(),
                run_id: run_id.to_string(),
                result: result.clone(),
            });
            outcome.results.push(result);

            if outcome.blocked {
                return outcome;
            }
        }
    }

    outcome
}

async fn execute_command_hook(
    event: HookEvent,
    command: &str,
    workspace: &Path,
    payload: &Value,
    timeout_ms: u64,
) -> HookResult {
    let start = Instant::now();
    let mut cmd = build_shell_command(command, workspace);
    cmd.stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);

    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(err) => {
            return HookResult {
                event,
                command: command.to_string(),
                exit_code: -1,
                stdout: String::new(),
                stderr: format!("Failed to spawn hook command: {err}"),
                blocked: false,
                duration_ms: start.elapsed().as_millis() as u64,
                updated_input: None,
            };
        }
    };

    if let Some(mut stdin) = child.stdin.take() {
        if let Ok(bytes) = serde_json::to_vec(payload) {
            let _ = stdin.write_all(&bytes).await;
            let _ = stdin.flush().await;
        }
        drop(stdin);
    }

    match tokio::time::timeout(Duration::from_millis(timeout_ms), child.wait_with_output()).await {
        Ok(Ok(output)) => {
            let exit_code = output.status.code().unwrap_or(-1);
            let stdout = String::from_utf8_lossy(&output.stdout).to_string();
            let stderr = String::from_utf8_lossy(&output.stderr).to_string();
            let updated_input = parse_updated_input(&stdout);
            let blocked = exit_code == 2;
            HookResult {
                event,
                command: command.to_string(),
                exit_code,
                stdout,
                stderr,
                blocked,
                duration_ms: start.elapsed().as_millis() as u64,
                updated_input,
            }
        }
        Ok(Err(err)) => HookResult {
            event,
            command: command.to_string(),
            exit_code: -1,
            stdout: String::new(),
            stderr: format!("Hook wait error: {err}"),
            blocked: false,
            duration_ms: start.elapsed().as_millis() as u64,
            updated_input: None,
        },
        Err(_) => HookResult {
            event,
            command: command.to_string(),
            exit_code: -1,
            stdout: String::new(),
            stderr: format!("Hook timed out after {timeout_ms}ms"),
            blocked: false,
            duration_ms: start.elapsed().as_millis() as u64,
            updated_input: None,
        },
    }
}

fn build_shell_command(command: &str, workspace: &Path) -> Command {
    #[cfg(windows)]
    let mut cmd = {
        let mut c = Command::new("powershell.exe");
        c.args(["-NoLogo", "-NoProfile", "-NonInteractive", "-Command", command]);
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        c.creation_flags(CREATE_NO_WINDOW);
        c
    };
    #[cfg(not(windows))]
    let mut cmd = {
        let mut c = Command::new("sh");
        c.args(["-c", command]);
        c
    };
    if workspace.is_dir() {
        cmd.current_dir(workspace);
    }
    cmd
}

/// Parses optional `updatedInput` (or `updated_input` / `hookSpecificOutput.updatedInput`) from hook JSON stdout.
fn parse_updated_input(stdout: &str) -> Option<Value> {
    let trimmed = stdout.trim();
    if trimmed.is_empty() {
        return None;
    }
    let val: Value = serde_json::from_str(trimmed).ok()?;
    val.get("updatedInput")
        .or_else(|| val.get("updated_input"))
        .or_else(|| {
            val.get("hookSpecificOutput")
                .and_then(|h| h.get("updatedInput").or_else(|| h.get("updated_input")))
        })
        .filter(|v| !v.is_null())
        .cloned()
}