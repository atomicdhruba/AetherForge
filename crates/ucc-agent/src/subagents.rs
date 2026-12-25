//! Parallel subagent runner spawned by the parent loop's `Agent` tool.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex as StdMutex};
use std::time::Instant;

use chrono::Utc;
use serde_json::{json, Value};
use ucc_core::{
    AgentEvent, AnthropicMessage, AnthropicMessageRequest, AnthropicStreamEvent,
    AnthropicToolDef, ContentBlock, ContentDelta, FileSnapshot, HookEvent, ImageSource,
    PermissionMode, StopReason, SubagentEvent, SubagentInfo, SubagentStatus, SystemPrompt,
    TokenUsage,
};
use uuid::Uuid;

use crate::{
    hooks_runner,
    loop_runner::{
        collect_agent_tool_defs, execute_bash_background_tool, execute_semantic_search_tool,
        execute_special_web_tool, maybe_append_lsp_diagnostics, tool_output_to_block,
        StreamAccumulator,
    },
    permissions_gate::{self, GateOutcome},
    AgentRuntime, CancelToken,
};

pub const MAX_SUBAGENT_DEPTH: u32 = 2;
const MAX_SUBAGENT_ITERATIONS: u32 = 15;

#[derive(Debug)]
pub struct SubagentRunOutcome {
    pub content: String,
    pub is_error: bool,
    pub usage: TokenUsage,
}

/// Runs a focused child agent turn tracked in `store.upsert_subagent` with depth limiting.
#[allow(clippy::too_many_arguments)]
pub(crate) async fn run_subagent(
    runtime: &AgentRuntime,
    session_id: &str,
    run_id: &str,
    workspace: &Path,
    default_model: &str,
    permission_mode: PermissionMode,
    tool_use_id: &str,
    input: &Value,
    depth: u32,
    auto_checkpoint: bool,
    cancel: &CancelToken,
    on_event: Arc<dyn Fn(AgentEvent) + Send + Sync>,
) -> SubagentRunOutcome {
    if depth >= MAX_SUBAGENT_DEPTH {
        return SubagentRunOutcome {
            content: format!(
                "Subagent depth limit ({MAX_SUBAGENT_DEPTH}) reached; complete this subtask directly without spawning another Agent."
            ),
            is_error: true,
            usage: TokenUsage::default(),
        };
    }

    let description = input
        .get("description")
        .and_then(Value::as_str)
        .unwrap_or("Subagent task")
        .to_string();
    let prompt = input
        .get("prompt")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    if prompt.trim().is_empty() {
        return SubagentRunOutcome {
            content: "Agent tool requires a non-empty 'prompt'.".to_string(),
            is_error: true,
            usage: TokenUsage::default(),
        };
    }
    let model = input
        .get("model")
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
        .unwrap_or(default_model)
        .to_string();

    let subagent_id = Uuid::new_v4().to_string();
    let use_worktree = input
        .get("use_worktree")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let mut effective_workspace = workspace.to_path_buf();
    let mut worktree_path: Option<String> = None;
    let mut branch: Option<String> = None;
    let mut worktree_note: Option<String> = None;

    if use_worktree {
        let short_id: String = subagent_id.chars().take(8).collect();
        let slug = sanitize_branch_slug(&description);
        let target_branch = format!("ucc-agent/{slug}-{short_id}");
        let target_dir = workspace.join(".ucc-worktrees").join(&subagent_id);
        match runtime
            .tools()
            .git_create_worktree(workspace, &target_branch, &target_dir)
        {
            Ok(wt) => {
                effective_workspace = PathBuf::from(&wt.path);
                worktree_path = Some(wt.path);
                branch = wt.branch.or(Some(target_branch));
            }
            Err(err) => {
                tracing::warn!(error = %err, "Failed creating subagent worktree; falling back to shared workspace");
                worktree_note = Some(format!(
                    "(Note: could not create isolated git worktree: {err}; ran in shared workspace.)"
                ));
            }
        }
    }
    let workspace = effective_workspace.as_path();

    let settings = runtime.store().get_settings().ok();
    let sandbox_mode = settings
        .as_ref()
        .filter(|s| s.sandbox_enabled)
        .map(|s| s.sandbox_mode);
    let shell_compression = settings
        .as_ref()
        .map(|s| s.shell_compression)
        .unwrap_or(true);
    let lsp_enabled = settings.as_ref().map(|s| s.lsp_enabled).unwrap_or(true);
    let cross_gw_fallback = settings
        .as_ref()
        .map(|s| s.cross_gateway_fallback)
        .unwrap_or(true);

    let mut info = SubagentInfo {
        id: subagent_id.clone(),
        parent_session_id: session_id.to_string(),
        parent_run_id: run_id.to_string(),
        tool_use_id: Some(tool_use_id.to_string()),
        name: "Agent".to_string(),
        description: description.clone(),
        prompt: prompt.clone(),
        model: model.clone(),
        status: SubagentStatus::Running,
        result_summary: None,
        tool_calls: 0,
        input_tokens: 0,
        output_tokens: 0,
        started_at: Utc::now().to_rfc3339(),
        ended_at: None,
        worktree_path,
        branch,
    };
    let _ = runtime.store().upsert_subagent(&info);
    on_event(AgentEvent::SubagentEvent {
        session_id: session_id.to_string(),
        run_id: run_id.to_string(),
        event: SubagentEvent::Started {
            subagent: info.clone(),
        },
    });

    let mut messages = vec![AnthropicMessage {
        role: "user".to_string(),
        content: vec![ContentBlock::text(prompt)],
    }];
    let system = format!(
        "You are a focused AetherForge subagent (depth {}/{MAX_SUBAGENT_DEPTH}).\n\
         Workspace: {}\n\
         Platform: {}\n\
         Task: {description}\n\
         Complete the assigned subtask thoroughly using available tools and return a concise, factual summary of findings and any edits made.",
        depth + 1,
        workspace.display(),
        if cfg!(windows) { "Windows (PowerShell)" } else { std::env::consts::OS },
    );

    let mut total_usage = TokenUsage::default();
    let mut final_text = String::new();
    let mut failed_error: Option<String> = None;

    for _iter in 0..MAX_SUBAGENT_ITERATIONS {
        if cancel.is_cancelled() {
            failed_error = Some("Cancelled".to_string());
            break;
        }

        let tool_defs = filtered_subagent_tools(runtime, depth).await;
        let req = AnthropicMessageRequest {
            model: model.clone(),
            max_tokens: Some(4096),
            messages: messages.clone(),
            system: Some(SystemPrompt::Text(system.clone())),
            temperature: None,
            top_p: None,
            top_k: None,
            stream: true,
            stop_sequences: None,
            tools: if tool_defs.is_empty() {
                None
            } else {
                Some(tool_defs)
            },
            tool_choice: None,
            thinking: None,
            safeguards: None,
        };

        let acc = Arc::new(StdMutex::new(StreamAccumulator::default()));
        let acc_cb = Arc::clone(&acc);
        let ev_cb = Arc::clone(&on_event);
        let sid = session_id.to_string();
        let rid = run_id.to_string();
        let sub_id = subagent_id.clone();

        let gateway = runtime.gateway_arc();
        let stream_res = tokio::select! {
            res = gateway.stream_message_with_options(
                &req,
                Some(session_id),
                None,
                None,
                cross_gw_fallback,
                |_| {},
                move |ev| {
                if let Ok(mut guard) = acc_cb.lock() {
                    guard.apply(&ev);
                }
                if let AnthropicStreamEvent::ContentBlockDelta {
                    delta: ContentDelta::TextDelta { text },
                    ..
                } = ev
                {
                    ev_cb(AgentEvent::SubagentEvent {
                        session_id: sid.clone(),
                        run_id: rid.clone(),
                        event: SubagentEvent::Delta {
                            subagent_id: sub_id.clone(),
                            text,
                        },
                    });
                }
            }) => res,
            _ = cancel.cancelled() => {
                failed_error = Some("Cancelled".to_string());
                break;
            }
        };

        if let Err(err) = stream_res {
            failed_error = Some(err.to_string());
            break;
        }

        let (assistant_blocks, stop_reason, turn_usage) = {
            let mut guard = acc.lock().unwrap();
            guard.finalize()
        };
        total_usage.input_tokens += turn_usage.input_tokens;
        total_usage.output_tokens += turn_usage.output_tokens;
        info.input_tokens = total_usage.input_tokens;
        info.output_tokens = total_usage.output_tokens;
        let _ = runtime.store().add_session_tokens(
            session_id,
            turn_usage.input_tokens,
            turn_usage.output_tokens,
        );

        let text_in_turn = assistant_blocks
            .iter()
            .filter_map(|b| match b {
                ContentBlock::Text { text, .. } => Some(text.as_str()),
                _ => None,
            })
            .collect::<Vec<_>>()
            .join("\n");
        if !text_in_turn.trim().is_empty() {
            final_text = text_in_turn;
        }

        let tool_uses: Vec<(String, String, Value)> = assistant_blocks
            .iter()
            .filter_map(|b| match b {
                ContentBlock::ToolUse {
                    id, name, input, ..
                } => Some((id.clone(), name.clone(), input.clone())),
                _ => None,
            })
            .collect();

        messages.push(AnthropicMessage {
            role: "assistant".to_string(),
            content: assistant_blocks,
        });

        if tool_uses.is_empty() && stop_reason != Some(StopReason::ToolUse) {
            break;
        }

        let mut tool_results = Vec::new();
        let mut snapshots: BTreeMap<String, FileSnapshot> = BTreeMap::new();

        for (tu_id, tu_name, tu_input) in tool_uses {
            if cancel.is_cancelled() {
                failed_error = Some("Cancelled".to_string());
                break;
            }
            info.tool_calls += 1;
            let _ = runtime.store().upsert_subagent(&info);
            on_event(AgentEvent::SubagentEvent {
                session_id: session_id.to_string(),
                run_id: run_id.to_string(),
                event: SubagentEvent::ToolActivity {
                    subagent_id: subagent_id.clone(),
                    tool_name: tu_name.clone(),
                    summary: summarize_activity(&tu_name, &tu_input),
                },
            });

            let hook_pre = hooks_runner::run_hooks(
                runtime,
                session_id,
                run_id,
                workspace,
                HookEvent::PreToolUse,
                Some(&tu_name),
                Some(&tu_input),
                None,
                None,
                on_event.as_ref(),
            )
            .await;
            if hook_pre.blocked {
                tool_results.push(ContentBlock::tool_result_text(
                    tu_id,
                    hook_pre
                        .block_reason
                        .unwrap_or_else(|| "Blocked by PreToolUse hook".into()),
                    true,
                ));
                continue;
            }
            let effective_input = hook_pre.updated_input.unwrap_or(tu_input);

            let gate = permissions_gate::check_permission(
                runtime,
                session_id,
                run_id,
                workspace,
                permission_mode,
                &tu_id,
                &tu_name,
                &effective_input,
                cancel,
                on_event.as_ref(),
            )
            .await;
            let approved_input = match gate {
                Ok(GateOutcome::Allow(inp)) => inp,
                Ok(GateOutcome::Deny(reason)) => {
                    tool_results.push(ContentBlock::tool_result_text(tu_id, reason, true));
                    continue;
                }
                Ok(GateOutcome::Cancelled) => {
                    failed_error = Some("Cancelled".to_string());
                    break;
                }
                Err(err) => {
                    tool_results.push(ContentBlock::tool_result_text(tu_id, err.to_string(), true));
                    continue;
                }
            };

            if auto_checkpoint && matches!(tu_name.as_str(), "Write" | "Edit" | "MultiEdit") {
                if let Some(p) = approved_input
                    .get("file_path")
                    .or_else(|| approved_input.get("path"))
                    .and_then(Value::as_str)
                {
                    if let Ok(snap) = runtime.tools().capture_file_before(workspace, p) {
                        snapshots.entry(snap.path.clone()).or_insert(snap);
                    }
                }
            }

            let started = Instant::now();
            let mut images: Vec<ImageSource> = Vec::new();
            let (mut out_text, is_err) = match tu_name.as_str() {
                "WebSearch" | "WebFetch" => {
                    execute_special_web_tool(runtime, &tu_name, &approved_input).await
                }
                "BashBackground" => {
                    execute_bash_background_tool(
                        runtime,
                        session_id,
                        workspace,
                        &approved_input,
                        Arc::clone(&on_event),
                    )
                    .await
                }
                "SemanticSearch" => {
                    execute_semantic_search_tool(runtime, workspace, &approved_input).await
                }
                "Agent" => {
                    let nested = Box::pin(run_subagent(
                        runtime,
                        session_id,
                        run_id,
                        workspace,
                        &model,
                        permission_mode,
                        &tu_id,
                        &approved_input,
                        depth + 1,
                        auto_checkpoint,
                        cancel,
                        Arc::clone(&on_event),
                    ))
                    .await;
                    total_usage.input_tokens += nested.usage.input_tokens;
                    total_usage.output_tokens += nested.usage.output_tokens;
                    (nested.content, nested.is_error)
                }
                _ => match runtime
                    .tools()
                    .execute_with_options(
                        workspace,
                        &tu_name,
                        &approved_input,
                        sandbox_mode,
                        shell_compression,
                    )
                    .await
                {
                    Ok(out) => {
                        images = out.images;
                        (out.content, out.is_error)
                    }
                    Err(err) => (err.to_string(), true),
                },
            };
            let _dur = started.elapsed().as_millis() as u64;

            out_text = maybe_append_lsp_diagnostics(
                runtime,
                workspace,
                &tu_name,
                &approved_input,
                out_text,
                is_err,
                lsp_enabled,
            )
            .await;

            let _ = hooks_runner::run_hooks(
                runtime,
                session_id,
                run_id,
                workspace,
                HookEvent::PostToolUse,
                Some(&tu_name),
                Some(&approved_input),
                Some(&json!({ "output": &out_text, "is_error": is_err })),
                None,
                on_event.as_ref(),
            )
            .await;

            tool_results.push(tool_output_to_block(&tu_id, out_text, images, is_err));
        }

        if auto_checkpoint && !snapshots.is_empty() {
            let mut changed = Vec::new();
            for (_, snap) in snapshots {
                if let Ok(finalized) = runtime.tools().finalize_file_after(snap, workspace) {
                    if finalized.sha256_before != finalized.sha256_after {
                        changed.push(finalized);
                    }
                }
            }
            if !changed.is_empty() {
                let label = format!("Subagent: {description}");
                if let Ok(cp) = runtime
                    .store()
                    .save_checkpoint(session_id, None, &label, &changed)
                {
                    on_event(AgentEvent::CheckpointCreated {
                        checkpoint: ucc_core::CheckpointSummary {
                            id: cp.id,
                            session_id: cp.session_id,
                            turn_id: cp.turn_id,
                            label: cp.label,
                            file_count: cp.files.len(),
                            created_at: cp.created_at,
                        },
                    });
                }
            }
        }

        if failed_error.is_some() {
            break;
        }
        messages.push(AnthropicMessage {
            role: "user".to_string(),
            content: tool_results,
        });
    }

    // Fire SubagentStop hook.
    let _ = hooks_runner::run_hooks(
        runtime,
        session_id,
        run_id,
        workspace,
        HookEvent::SubagentStop,
        None,
        None,
        None,
        None,
        on_event.as_ref(),
    )
    .await;

    info.ended_at = Some(Utc::now().to_rfc3339());
    if let Some(err) = failed_error {
        info.status = if err == "Cancelled" {
            SubagentStatus::Cancelled
        } else {
            SubagentStatus::Failed
        };
        info.result_summary = Some(err.clone());
        let _ = runtime.store().upsert_subagent(&info);
        on_event(AgentEvent::SubagentEvent {
            session_id: session_id.to_string(),
            run_id: run_id.to_string(),
            event: SubagentEvent::Failed {
                subagent_id,
                error: err.clone(),
            },
        });
        return SubagentRunOutcome {
            content: format!("Subagent '{description}' failed: {err}"),
            is_error: true,
            usage: total_usage,
        };
    }

    let summary: String = final_text.chars().take(400).collect();
    info.status = SubagentStatus::Completed;
    info.result_summary = Some(summary.clone());
    let _ = runtime.store().upsert_subagent(&info);
    on_event(AgentEvent::SubagentEvent {
        session_id: session_id.to_string(),
        run_id: run_id.to_string(),
        event: SubagentEvent::Completed {
            subagent_id,
            summary,
            usage: total_usage.clone(),
        },
    });

    let body = if final_text.trim().is_empty() {
        "(subagent completed without text output)".to_string()
    } else {
        final_text
    };
    let mut header = format!(
        "Subagent '{}' completed ({} tool calls",
        description, info.tool_calls
    );
    if let Some(ref b) = info.branch {
        header.push_str(&format!(", branch: {b}"));
    }
    header.push_str("):");
    if let Some(note) = worktree_note {
        header.push_str(&format!("\n{note}"));
    }
    SubagentRunOutcome {
        content: format!("{header}\n\n{body}"),
        is_error: false,
        usage: total_usage,
    }
}

fn sanitize_branch_slug(raw: &str) -> String {
    let mut out = String::new();
    let mut last_dash = false;
    for c in raw.chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c.to_ascii_lowercase());
            last_dash = false;
        } else if !last_dash && !out.is_empty() {
            out.push('-');
            last_dash = true;
        }
        if out.len() >= 24 {
            break;
        }
    }
    let trimmed = out.trim_end_matches('-');
    if trimmed.is_empty() {
        "task".to_string()
    } else {
        trimmed.to_string()
    }
}

async fn filtered_subagent_tools(runtime: &AgentRuntime, depth: u32) -> Vec<AnthropicToolDef> {
    let allow_nested = depth + 1 < MAX_SUBAGENT_DEPTH;
    collect_agent_tool_defs(runtime, allow_nested)
        .await
        .into_iter()
        .filter(|t| !matches!(t.name.as_str(), "AskUserQuestion" | "TodoWrite"))
        .collect()
}

fn summarize_activity(tool_name: &str, input: &Value) -> String {
    match tool_name {
        "Bash" => input
            .get("command")
            .and_then(Value::as_str)
            .map(|c| c.chars().take(80).collect())
            .unwrap_or_else(|| "command".into()),
        "Read" | "Write" | "Edit" | "MultiEdit" | "LS" => input
            .get("file_path")
            .or_else(|| input.get("path"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        "Glob" | "Grep" => input
            .get("pattern")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        "WebSearch" => input
            .get("query")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        "WebFetch" => input
            .get("url")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        "Agent" => input
            .get("description")
            .and_then(Value::as_str)
            .unwrap_or("subtask")
            .to_string(),
        _ => String::new(),
    }
}