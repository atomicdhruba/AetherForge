//! Interactive permission evaluation, diff previews, session/persistent rule
//! promotion, and `AskUserQuestion` prompting.

use std::path::Path;

use chrono::Utc;
use serde_json::Value;
use tokio::sync::oneshot;
use ucc_core::{
    classify_tool_risk, evaluate_permission, AgentEvent, FileDiff, PermissionDecision,
    PermissionMode, PermissionPolicy, PermissionRequest, PermissionResponse, PermissionRule,
    PermissionRuleAction, Result, ToolRiskLevel,
};
use ucc_tools::resolve_workspace_path;
use uuid::Uuid;

use crate::{AgentRuntime, CancelToken, PendingPermission};

#[derive(Debug)]
pub enum GateOutcome {
    Allow(Value),
    Deny(String),
    Cancelled,
}

/// Builds the effective `PermissionPolicy` from mode, persistent rules, and session rules.
pub async fn build_policy(
    runtime: &AgentRuntime,
    session_id: &str,
    mode: PermissionMode,
) -> Result<PermissionPolicy> {
    let mut policy = PermissionPolicy {
        mode,
        allow_rules: Vec::new(),
        deny_rules: Vec::new(),
        ask_rules: Vec::new(),
    };

    for rule in runtime.store().list_permission_rules()? {
        let pattern = match rule
            .argument_pattern
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            Some(arg) => format!("{}({arg})", rule.tool_pattern),
            None => rule.tool_pattern,
        };
        match rule.action {
            PermissionRuleAction::Allow => policy.allow_rules.push(pattern),
            PermissionRuleAction::Ask => policy.ask_rules.push(pattern),
            PermissionRuleAction::Deny => policy.deny_rules.push(pattern),
        }
    }

    for rule in runtime.list_session_allow_rules(session_id).await {
        if !policy.allow_rules.contains(&rule) {
            policy.allow_rules.push(rule);
        }
    }

    Ok(policy)
}

/// Evaluates permission for a tool invocation, prompting the user interactively on `Ask`.
#[allow(clippy::too_many_arguments)]
pub(crate) async fn check_permission(
    runtime: &AgentRuntime,
    session_id: &str,
    run_id: &str,
    workspace: &Path,
    mode: PermissionMode,
    tool_use_id: &str,
    tool_name: &str,
    input: &Value,
    cancel: &CancelToken,
    on_event: &(dyn Fn(AgentEvent) + Send + Sync),
) -> Result<GateOutcome> {
    if cancel.is_cancelled() {
        return Ok(GateOutcome::Cancelled);
    }

    let policy = build_policy(runtime, session_id, mode).await?;
    match evaluate_permission(&policy, tool_name, input) {
        PermissionRuleAction::Allow => Ok(GateOutcome::Allow(input.clone())),
        PermissionRuleAction::Deny => Ok(GateOutcome::Deny(format!(
            "Tool '{tool_name}' denied by permission policy ({mode:?} mode)."
        ))),
        PermissionRuleAction::Ask => {
            let risk_level = classify_tool_risk(tool_name, input);
            let preview_diff = compute_preview_diff(runtime, workspace, tool_name, input);
            let summary = summarize_tool_call(tool_name, input);
            let suggested_rule = suggest_rule(tool_name, input);
            let request_id = Uuid::new_v4().to_string();

            let request = PermissionRequest {
                id: request_id.clone(),
                session_id: session_id.to_string(),
                run_id: run_id.to_string(),
                tool_use_id: tool_use_id.to_string(),
                tool_name: tool_name.to_string(),
                input: input.clone(),
                risk_level,
                summary: Some(summary),
                suggested_rule: Some(suggested_rule.clone()),
                preview_diff,
                created_at: Utc::now().to_rfc3339(),
            };

            let resp = await_user_response(
                runtime,
                request,
                session_id,
                tool_name,
                input,
                cancel,
                on_event,
            )
            .await;

            let Some(resp) = resp else {
                return Ok(GateOutcome::Cancelled);
            };

            match resp.decision {
                PermissionDecision::Allow => {
                    Ok(GateOutcome::Allow(resp.updated_input.unwrap_or_else(|| input.clone())))
                }
                PermissionDecision::AllowSession => {
                    runtime
                        .add_session_allow_rule(session_id, suggested_rule)
                        .await;
                    Ok(GateOutcome::Allow(resp.updated_input.unwrap_or_else(|| input.clone())))
                }
                PermissionDecision::AllowAlways => {
                    runtime
                        .add_session_allow_rule(session_id, suggested_rule.clone())
                        .await;
                    let (tool_pattern, argument_pattern) = split_rule(&suggested_rule);
                    let rule_id = format!("allow:{suggested_rule}");
                    let _ = runtime.store().upsert_permission_rule(&PermissionRule {
                        id: rule_id,
                        tool_pattern,
                        argument_pattern,
                        action: PermissionRuleAction::Allow,
                        scope: "global".to_string(),
                        created_at: Utc::now().to_rfc3339(),
                    });
                    Ok(GateOutcome::Allow(resp.updated_input.unwrap_or_else(|| input.clone())))
                }
                PermissionDecision::Deny => {
                    let reason = resp
                        .reason
                        .filter(|s| !s.trim().is_empty())
                        .unwrap_or_else(|| format!("User denied execution of '{tool_name}'."));
                    Ok(GateOutcome::Deny(reason))
                }
            }
        }
    }
}

/// Emits `PermissionRequested` for `AskUserQuestion`, carrying `options` JSON in `suggested_rule`,
/// and returns the user's answer from `PermissionResponse.reason`.
#[allow(clippy::too_many_arguments)]
pub(crate) async fn ask_user_question(
    runtime: &AgentRuntime,
    session_id: &str,
    run_id: &str,
    tool_use_id: &str,
    input: &Value,
    cancel: &CancelToken,
    on_event: &(dyn Fn(AgentEvent) + Send + Sync),
) -> GateOutcome {
    if cancel.is_cancelled() {
        return GateOutcome::Cancelled;
    }

    let question = input
        .get("question")
        .and_then(Value::as_str)
        .unwrap_or("Please provide clarification to continue.")
        .to_string();
    let options_json = input
        .get("options")
        .filter(|v| !v.is_null())
        .and_then(|v| serde_json::to_string(v).ok());

    let request = PermissionRequest {
        id: Uuid::new_v4().to_string(),
        session_id: session_id.to_string(),
        run_id: run_id.to_string(),
        tool_use_id: tool_use_id.to_string(),
        tool_name: "AskUserQuestion".to_string(),
        input: input.clone(),
        risk_level: ToolRiskLevel::ReadOnly,
        summary: Some(question),
        suggested_rule: options_json,
        preview_diff: None,
        created_at: Utc::now().to_rfc3339(),
    };

    let Some(resp) = await_user_response(
        runtime,
        request,
        session_id,
        "AskUserQuestion",
        input,
        cancel,
        on_event,
    )
    .await
    else {
        return GateOutcome::Cancelled;
    };

    match resp.decision {
        PermissionDecision::Deny => GateOutcome::Deny(
            resp.reason
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| "User declined to answer.".to_string()),
        ),
        _ => {
            let answer = resp
                .reason
                .filter(|s| !s.trim().is_empty())
                .or_else(|| {
                    resp.updated_input
                        .as_ref()
                        .and_then(|v| v.get("answer").and_then(Value::as_str))
                        .map(ToOwned::to_owned)
                })
                .unwrap_or_else(|| "User approved without additional notes.".to_string());
            GateOutcome::Allow(Value::String(answer))
        }
    }
}

async fn await_user_response(
    runtime: &AgentRuntime,
    request: PermissionRequest,
    session_id: &str,
    tool_name: &str,
    input: &Value,
    cancel: &CancelToken,
    on_event: &(dyn Fn(AgentEvent) + Send + Sync),
) -> Option<PermissionResponse> {
    let request_id = request.id.clone();
    let (tx, rx) = oneshot::channel();
    {
        let mut map = runtime.state.pending_permissions.lock().await;
        map.insert(
            request_id.clone(),
            PendingPermission {
                sender: tx,
                session_id: session_id.to_string(),
                tool_name: tool_name.to_string(),
                input: input.clone(),
            },
        );
    }

    on_event(AgentEvent::PermissionRequested { request });

    tokio::select! {
        res = rx => {
            match res {
                Ok(resp) => {
                    on_event(AgentEvent::PermissionResolved {
                        request_id,
                        decision: resp.decision,
                    });
                    Some(resp)
                }
                Err(_) => None,
            }
        }
        _ = cancel.cancelled() => {
            let mut map = runtime.state.pending_permissions.lock().await;
            map.remove(&request_id);
            on_event(AgentEvent::PermissionResolved {
                request_id,
                decision: PermissionDecision::Deny,
            });
            None
        }
    }
}

fn summarize_tool_call(tool_name: &str, input: &Value) -> String {
    match tool_name {
        "Bash" => input
            .get("command")
            .and_then(Value::as_str)
            .map(|c| format!("Run shell command: {c}"))
            .unwrap_or_else(|| "Run shell command".to_string()),
        "Write" => {
            let p = input
                .get("file_path")
                .or_else(|| input.get("path"))
                .and_then(Value::as_str)
                .unwrap_or("<file>");
            format!("Write file: {p}")
        }
        "Edit" | "MultiEdit" => {
            let p = input
                .get("file_path")
                .or_else(|| input.get("path"))
                .and_then(Value::as_str)
                .unwrap_or("<file>");
            format!("{tool_name} file: {p}")
        }
        "WebFetch" => {
            let u = input.get("url").and_then(Value::as_str).unwrap_or("<url>");
            format!("Fetch URL: {u}")
        }
        "WebSearch" => {
            let q = input
                .get("query")
                .and_then(Value::as_str)
                .unwrap_or("<query>");
            format!("Web search: {q}")
        }
        "BashBackground" => input
            .get("command")
            .and_then(Value::as_str)
            .map(|c| format!("Start background command: {c}"))
            .unwrap_or_else(|| "Start background command".to_string()),
        "TaskOutput" => "Inspect background task output".to_string(),
        "TaskKill" => "Kill background task".to_string(),
        "Browser" => input
            .get("action")
            .and_then(Value::as_str)
            .map(|a| format!("Browser action: {a}"))
            .unwrap_or_else(|| "Browser action".to_string()),
        "SemanticSearch" => input
            .get("query")
            .and_then(Value::as_str)
            .map(|q| format!("Semantic codebase search: {q}"))
            .unwrap_or_else(|| "Semantic codebase search".to_string()),
        "RepoMap" => "Generate AST repository map".to_string(),
        "SymbolSearch" => input
            .get("query")
            .and_then(Value::as_str)
            .map(|q| format!("Search AST symbols: {q}"))
            .unwrap_or_else(|| "Search AST symbols".to_string()),
        "Agent" => {
            let d = input
                .get("description")
                .and_then(Value::as_str)
                .unwrap_or("subtask");
            format!("Spawn subagent: {d}")
        }
        other => format!("Execute tool: {other}"),
    }
}

fn suggest_rule(tool_name: &str, input: &Value) -> String {
    match tool_name {
        "Bash" => {
            let cmd = input
                .get("command")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim();
            if cmd.is_empty() {
                "Bash".to_string()
            } else if let Some((first, _)) = cmd.split_once(char::is_whitespace) {
                format!("Bash({first} *)")
            } else {
                format!("Bash({cmd})")
            }
        }
        "WebFetch" => {
            if let Some(raw_url) = input.get("url").and_then(Value::as_str) {
                if let Some(rest) = raw_url
                    .strip_prefix("https://")
                    .or_else(|| raw_url.strip_prefix("http://"))
                {
                    let host = rest.split('/').next().unwrap_or("");
                    if !host.is_empty() {
                        return format!("WebFetch(*://{host}*)");
                    }
                }
            }
            "WebFetch".to_string()
        }
        other => other.to_string(),
    }
}

fn split_rule(rule: &str) -> (String, Option<String>) {
    let trimmed = rule.trim();
    if let (Some(open), Some(close)) = (trimmed.find('('), trimmed.rfind(')')) {
        if close > open {
            let tool = trimmed[..open].to_string();
            let arg = trimmed[open + 1..close].to_string();
            return (tool, if arg.is_empty() { None } else { Some(arg) });
        }
    }
    (trimmed.to_string(), None)
}

/// Generates a non-mutating preview `FileDiff` for `Write`, `Edit`, and `MultiEdit`.
pub fn compute_preview_diff(
    runtime: &AgentRuntime,
    workspace: &Path,
    tool_name: &str,
    input: &Value,
) -> Option<FileDiff> {
    if !matches!(tool_name, "Write" | "Edit" | "MultiEdit") {
        return None;
    }
    let rel_or_abs = input
        .get("file_path")
        .or_else(|| input.get("path"))
        .and_then(Value::as_str)?;
    let target = resolve_workspace_path(workspace, rel_or_abs).ok()?;
    let before = if target.exists() && target.is_file() {
        std::fs::read_to_string(&target).ok()
    } else {
        None
    };

    let after = match tool_name {
        "Write" => Some(input.get("content")?.as_str()?.to_string()),
        "Edit" => {
            let cur = before.as_deref()?;
            let old = input.get("old_string")?.as_str()?;
            let new = input.get("new_string")?.as_str()?;
            let replace_all = input
                .get("replace_all")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            if old.is_empty() {
                return None;
            }
            if replace_all {
                if !cur.contains(old) {
                    return None;
                }
                Some(cur.replace(old, new))
            } else {
                if cur.matches(old).count() != 1 {
                    return None;
                }
                Some(cur.replacen(old, new, 1))
            }
        }
        "MultiEdit" => {
            let mut cur = before.clone()?;
            let edits = input.get("edits")?.as_array()?;
            for edit in edits {
                let old = edit.get("old_string")?.as_str()?;
                let new = edit.get("new_string")?.as_str()?;
                let replace_all = edit
                    .get("replace_all")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                if old.is_empty() {
                    return None;
                }
                if replace_all {
                    if !cur.contains(old) {
                        return None;
                    }
                    cur = cur.replace(old, new);
                } else {
                    if cur.matches(old).count() != 1 {
                        return None;
                    }
                    cur = cur.replacen(old, new, 1);
                }
            }
            Some(cur)
        }
        _ => None,
    }?;

    let display = ucc_tools::display_rel_path(workspace, &target);
    Some(
        runtime
            .tools()
            .compute_file_diff(&display, before.as_deref(), Some(&after)),
    )
}