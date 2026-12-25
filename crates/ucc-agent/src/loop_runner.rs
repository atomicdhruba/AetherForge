//! Streaming native Rust agent loop, system prompt assembly, slash-command
//! expansion, special tool dispatch, checkpointing, and conversation normalization.

use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex as StdMutex};
use std::time::Instant;

use futures_util::future::join_all;
use serde_json::{json, Value};
use tokio::sync::Semaphore;
use ucc_core::{
    AgentBackend, AgentEvent, AnthropicMessage, AnthropicMessageRequest, AnthropicStreamEvent,
    AnthropicToolDef, CheckpointSummary, ContentBlock, ContentBlockStub, ContentDelta, FileDiff,
    FileSnapshot, GatewayMode, HookEvent, ImageSource, PermissionMode, ProjectContext, Result,
    RunStatus, SendMessageRequest, StopReason, StreamMetaHeaders, SystemPrompt, TodoItem,
    TodoStatus, TokenUsage, ToolResultContent, Turn, TurnRole, UccError, WebFetchRequest,
    WebSearchRequest, WebSearchResultItem,
};
use uuid::Uuid;

use crate::{
    claude_cli_runner, compaction, hooks_runner,
    permissions_gate::{self, GateOutcome},
    semantic, subagents, AgentRuntime, CancelToken,
};

#[derive(Debug)]
enum BlockBuilder {
    Text(String),
    Thinking {
        thinking: String,
        signature: Option<String>,
    },
    ToolUse {
        id: String,
        name: String,
        initial_input: Value,
        partial_json: String,
        thought_signature: Option<String>,
    },
    ServerToolUse {
        id: String,
        name: String,
        initial_input: Value,
        partial_json: String,
    },
    WebSearchToolResult {
        tool_use_id: String,
        content: Vec<WebSearchResultItem>,
    },
}

/// Reconstructs full `Vec<ContentBlock>`, `StopReason`, and `TokenUsage` from SSE events.
#[derive(Debug, Default)]
pub(crate) struct StreamAccumulator {
    blocks: BTreeMap<usize, BlockBuilder>,
    pub(crate) stop_reason: Option<StopReason>,
    pub(crate) usage: TokenUsage,
}

impl StreamAccumulator {
    pub(crate) fn apply(&mut self, ev: &AnthropicStreamEvent) {
        match ev {
            AnthropicStreamEvent::MessageStart { message } => {
                if let Some(u) = message.get("usage") {
                    if let Ok(parsed) = serde_json::from_value::<TokenUsage>(u.clone()) {
                        if parsed.input_tokens > 0 {
                            self.usage.input_tokens = parsed.input_tokens;
                        }
                        if parsed.output_tokens > 0 {
                            self.usage.output_tokens = parsed.output_tokens;
                        }
                        if parsed.cache_creation_input_tokens.is_some() {
                            self.usage.cache_creation_input_tokens =
                                parsed.cache_creation_input_tokens;
                        }
                        if parsed.cache_read_input_tokens.is_some() {
                            self.usage.cache_read_input_tokens = parsed.cache_read_input_tokens;
                        }
                        if parsed.server_tool_use.is_some() {
                            self.usage.server_tool_use = parsed.server_tool_use;
                        }
                    }
                }
            }
            AnthropicStreamEvent::ContentBlockStart {
                index,
                content_block,
            } => {
                let builder = match content_block {
                    ContentBlockStub::Text { text } => BlockBuilder::Text(text.clone()),
                    ContentBlockStub::Thinking {
                        thinking,
                        signature,
                    } => BlockBuilder::Thinking {
                        thinking: thinking.clone(),
                        signature: signature.clone(),
                    },
                    ContentBlockStub::ToolUse {
                        id,
                        name,
                        input,
                        thought_signature,
                    } => BlockBuilder::ToolUse {
                        id: id.clone(),
                        name: name.clone(),
                        initial_input: input.clone(),
                        partial_json: String::new(),
                        thought_signature: thought_signature.clone(),
                    },
                    ContentBlockStub::ServerToolUse { id, name, input } => {
                        BlockBuilder::ServerToolUse {
                            id: id.clone(),
                            name: name.clone(),
                            initial_input: input.clone(),
                            partial_json: String::new(),
                        }
                    }
                    ContentBlockStub::WebSearchToolResult {
                        tool_use_id,
                        content,
                    } => BlockBuilder::WebSearchToolResult {
                        tool_use_id: tool_use_id.clone(),
                        content: content.clone(),
                    },
                };
                self.blocks.insert(*index, builder);
            }
            AnthropicStreamEvent::ContentBlockDelta { index, delta } => {
                let entry = self
                    .blocks
                    .entry(*index)
                    .or_insert_with(|| BlockBuilder::Text(String::new()));
                match (entry, delta) {
                    (BlockBuilder::Text(t), ContentDelta::TextDelta { text }) => t.push_str(text),
                    (
                        BlockBuilder::Thinking { thinking, .. },
                        ContentDelta::ThinkingDelta { thinking: d },
                    ) => thinking.push_str(d),
                    (
                        BlockBuilder::Thinking { signature, .. },
                        ContentDelta::SignatureDelta { signature: s },
                    ) => {
                        signature.get_or_insert_with(String::new).push_str(s);
                    }
                    (
                        BlockBuilder::ToolUse { partial_json, .. },
                        ContentDelta::InputJsonDelta { partial_json: pj },
                    ) => partial_json.push_str(pj),
                    (
                        BlockBuilder::ServerToolUse { partial_json, .. },
                        ContentDelta::InputJsonDelta { partial_json: pj },
                    ) => partial_json.push_str(pj),
                    _ => {}
                }
            }
            AnthropicStreamEvent::MessageDelta { delta, usage } => {
                if delta.stop_reason.is_some() {
                    self.stop_reason = delta.stop_reason;
                }
                if let Some(u) = usage {
                    if u.input_tokens > 0 {
                        self.usage.input_tokens = u.input_tokens;
                    }
                    if u.output_tokens > 0 {
                        self.usage.output_tokens = u.output_tokens;
                    }
                    if u.cache_creation_input_tokens.is_some() {
                        self.usage.cache_creation_input_tokens = u.cache_creation_input_tokens;
                    }
                    if u.cache_read_input_tokens.is_some() {
                        self.usage.cache_read_input_tokens = u.cache_read_input_tokens;
                    }
                    if u.server_tool_use.is_some() {
                        self.usage.server_tool_use = u.server_tool_use.clone();
                    }
                }
            }
            AnthropicStreamEvent::ContentBlockStop { .. }
            | AnthropicStreamEvent::MessageStop
            | AnthropicStreamEvent::Ping
            | AnthropicStreamEvent::Error { .. } => {}
        }
    }

    pub(crate) fn finalize(&mut self) -> (Vec<ContentBlock>, Option<StopReason>, TokenUsage) {
        let mut out = Vec::with_capacity(self.blocks.len());
        let blocks = std::mem::take(&mut self.blocks);
        for (_, b) in blocks {
            match b {
                BlockBuilder::Text(text) => out.push(ContentBlock::Text {
                    text,
                    cache_control: None,
                }),
                BlockBuilder::Thinking {
                    thinking,
                    signature,
                } => out.push(ContentBlock::Thinking {
                    thinking,
                    signature,
                }),
                BlockBuilder::ToolUse {
                    id,
                    name,
                    initial_input,
                    partial_json,
                    thought_signature,
                } => {
                    let input = if !partial_json.trim().is_empty() {
                        serde_json::from_str::<Value>(&partial_json).unwrap_or_else(|_| {
                            if initial_input.is_null() {
                                json!({})
                            } else {
                                initial_input
                            }
                        })
                    } else if initial_input.is_null() {
                        json!({})
                    } else {
                        initial_input
                    };
                    out.push(ContentBlock::ToolUse {
                        id,
                        name,
                        input,
                        thought_signature,
                    });
                }
                BlockBuilder::ServerToolUse {
                    id,
                    name,
                    initial_input,
                    partial_json,
                } => {
                    let input = if !partial_json.trim().is_empty() {
                        serde_json::from_str::<Value>(&partial_json).unwrap_or(initial_input)
                    } else {
                        initial_input
                    };
                    out.push(ContentBlock::ServerToolUse { id, name, input });
                }
                BlockBuilder::WebSearchToolResult {
                    tool_use_id,
                    content,
                } => out.push(ContentBlock::WebSearchToolResult {
                    tool_use_id,
                    content,
                }),
            }
        }
        (out, self.stop_reason.take(), std::mem::take(&mut self.usage))
    }
}

pub async fn run_message_impl(
    runtime: &AgentRuntime,
    req: SendMessageRequest,
    on_event: Arc<dyn Fn(AgentEvent) + Send + Sync>,
) -> Result<()> {
    let session = runtime.store().get_session(&req.session_id)?;
    if session.backend == AgentBackend::ClaudeCli {
        return claude_cli_runner::run_claude_cli_turn(runtime, req, on_event).await;
    }

    let settings = runtime.store().get_settings()?;
    let workspace_raw = session
        .worktree_path
        .as_deref()
        .filter(|s| !s.is_empty() && PathBuf::from(s).is_dir())
        .unwrap_or(&session.workspace_path);
    let workspace = if workspace_raw.trim().is_empty() {
        PathBuf::new()
    } else {
        PathBuf::from(workspace_raw)
    };
    let model = req.model.clone().unwrap_or_else(|| session.model.clone());
    let permission_mode = req.permission_mode.unwrap_or(session.permission_mode);
    let project_ctx = runtime
        .tools()
        .load_project_context(&workspace)
        .unwrap_or_else(|_| ProjectContext {
            workspace_path: workspace.to_string_lossy().to_string(),
            ..Default::default()
        });

    let user_text = extract_text_from_blocks(&req.content);
    let trimmed_prompt = user_text.trim();

    // Built-in `/compact` slash command shortcut.
    if trimmed_prompt == "/compact" || trimmed_prompt.starts_with("/compact ") {
        let run = runtime.store().create_run(&session.id, &model)?;
        let _cancel = runtime.register_active_run(&session.id, &run.id).await;
        on_event(AgentEvent::RunStarted {
            session_id: session.id.clone(),
            run_id: run.id.clone(),
            model: model.clone(),
        });
        let res = compaction::compact_session_with_events(
            runtime,
            &session.id,
            Some(&run.id),
            Arc::clone(&on_event),
        )
        .await;
        runtime.clear_active_run(&session.id, &run.id).await;
        match res {
            Ok(compacted) => {
                if !compacted {
                    on_event(AgentEvent::GatewayNotice {
                        session_id: session.id.clone(),
                        message: "Not enough uncompacted turns to compact yet.".to_string(),
                    });
                }
                let _ = runtime
                    .store()
                    .finish_run(&run.id, RunStatus::Completed, None, 0, 0, 0);
                on_event(AgentEvent::RunCompleted {
                    session_id: session.id,
                    run_id: run.id,
                    usage: TokenUsage::default(),
                    stop_reason: Some(StopReason::EndTurn),
                });
                return Ok(());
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
                return Err(err);
            }
        }
    }

    // Ensure FreeLLMAPI gateway is running when configured for Launch or auto-launch Connect.
    let gateway_init = runtime.gateway_arc();
    let gw_cfg = gateway_init.config();
    if matches!(gw_cfg.mode, GatewayMode::Launch)
        || (gw_cfg.auto_launch_freellmapi && matches!(gw_cfg.mode, GatewayMode::Connect))
    {
        if let Ok(initial) = gateway_init.health().await {
            if !initial.reachable {
                if let Ok(after) = gateway_init.ensure_freellmapi_running().await {
                    if after.reachable {
                        on_event(AgentEvent::GatewayNotice {
                            session_id: session.id.clone(),
                            message: format!(
                                "Auto-launched FreeLLMAPI gateway at {}.",
                                after.base_url
                            ),
                        });
                    } else if gw_cfg.mode == GatewayMode::Launch {
                        on_event(AgentEvent::GatewayNotice {
                            session_id: session.id.clone(),
                            message: format!(
                                "FreeLLMAPI gateway at {} is unreachable; ensure it is installed or running.",
                                after.base_url
                            ),
                        });
                    }
                }
            }
        }
    }

    // Expand discovered slash command template if prompt begins with a matching `/command`.
    let (user_content, expanded_notice) = expand_slash_command(&req.content, &project_ctx);
    let expanded_prompt_text = extract_text_from_blocks(&user_content);

    let run = runtime.store().create_run(&session.id, &model)?;
    let cancel = runtime.register_active_run(&session.id, &run.id).await;
    on_event(AgentEvent::RunStarted {
        session_id: session.id.clone(),
        run_id: run.id.clone(),
        model: model.clone(),
    });
    if let Some(note) = expanded_notice {
        on_event(AgentEvent::GatewayNotice {
            session_id: session.id.clone(),
            message: note,
        });
    }

    let mut total_usage = TokenUsage::default();
    let mut total_web_search_requests = 0u64;
    let body_res = run_native_loop_body(
        runtime,
        &session,
        &run.id,
        &workspace,
        &model,
        permission_mode,
        &settings,
        &project_ctx,
        &req,
        user_content,
        &expanded_prompt_text,
        &cancel,
        &mut total_usage,
        &mut total_web_search_requests,
        Arc::clone(&on_event),
    )
    .await;

    runtime.clear_active_run(&session.id, &run.id).await;

    match body_res {
        Ok(NativeLoopOutcome::Completed(stop_reason)) => {
            let _ = runtime.store().finish_run(
                &run.id,
                RunStatus::Completed,
                None,
                total_usage.input_tokens,
                total_usage.output_tokens,
                total_web_search_requests,
            );
            on_event(AgentEvent::RunCompleted {
                session_id: session.id,
                run_id: run.id,
                usage: total_usage,
                stop_reason,
            });
            Ok(())
        }
        Ok(NativeLoopOutcome::Cancelled) => {
            let _ = runtime.store().finish_run(
                &run.id,
                RunStatus::Cancelled,
                None,
                total_usage.input_tokens,
                total_usage.output_tokens,
                total_web_search_requests,
            );
            on_event(AgentEvent::RunCancelled {
                session_id: session.id,
                run_id: run.id,
            });
            Ok(())
        }
        Err(err) => {
            let msg = err.to_string();
            let _ = runtime.store().finish_run(
                &run.id,
                RunStatus::Failed,
                Some(&msg),
                total_usage.input_tokens,
                total_usage.output_tokens,
                total_web_search_requests,
            );
            on_event(AgentEvent::RunFailed {
                session_id: session.id,
                run_id: run.id,
                error: msg,
            });
            Err(err)
        }
    }
}

enum NativeLoopOutcome {
    Completed(Option<StopReason>),
    Cancelled,
}

#[allow(clippy::too_many_arguments)]
async fn run_native_loop_body(
    runtime: &AgentRuntime,
    session: &ucc_core::Session,
    run_id: &str,
    workspace: &Path,
    model: &str,
    permission_mode: PermissionMode,
    settings: &ucc_core::AppSettings,
    project_ctx: &ProjectContext,
    req: &SendMessageRequest,
    user_content: Vec<ContentBlock>,
    expanded_prompt_text: &str,
    cancel: &CancelToken,
    total_usage: &mut TokenUsage,
    total_web_search_requests: &mut u64,
    on_event: Arc<dyn Fn(AgentEvent) + Send + Sync>,
) -> Result<NativeLoopOutcome> {
    let existing_turns = runtime.store().list_turns(&session.id)?;
    if existing_turns.is_empty() {
        let _ = hooks_runner::run_hooks(
            runtime,
            &session.id,
            run_id,
            workspace,
            HookEvent::SessionStart,
            None,
            None,
            None,
            Some(expanded_prompt_text),
            on_event.as_ref(),
        )
        .await;
    }

    let prompt_hook = hooks_runner::run_hooks(
        runtime,
        &session.id,
        run_id,
        workspace,
        HookEvent::UserPromptSubmit,
        None,
        None,
        None,
        Some(expanded_prompt_text),
        on_event.as_ref(),
    )
    .await;
    if prompt_hook.blocked {
        let msg = prompt_hook
            .block_reason
            .unwrap_or_else(|| "Prompt blocked by UserPromptSubmit hook.".to_string());
        return Err(UccError::Hook {
            event: "UserPromptSubmit".to_string(),
            message: msg,
        });
    }

    runtime.store().append_turn(
        &session.id,
        Some(run_id),
        TurnRole::User,
        user_content,
        None,
        None,
        None,
        None,
    )?;

    let max_iterations = settings.max_agent_iterations.max(1);
    let max_parallel_subagents = settings.max_parallel_subagents.max(1) as usize;
    let mut last_stop_reason: Option<StopReason> = None;
    let mut finished = false;

    for _iter in 0..max_iterations {
        if cancel.is_cancelled() {
            return Ok(NativeLoopOutcome::Cancelled);
        }

        if settings.auto_compact {
            if let Ok(info) = compaction::get_session_context_info_impl(runtime, &session.id) {
                if info.estimated_tokens >= info.compact_threshold {
                    let _ = compaction::compact_session_with_events(
                        runtime,
                        &session.id,
                        Some(run_id),
                        Arc::clone(&on_event),
                    )
                    .await;
                }
            }
        }

        let turns = runtime.store().list_turns(&session.id)?;
        let todos = runtime.store().get_todos(&session.id).unwrap_or_default();
        let mut tool_defs = collect_agent_tool_defs(runtime, true).await;
        let gateway = runtime.gateway_arc();
        if req.enable_web_search && matches!(gateway.config().mode, GatewayMode::DirectAnthropic) {
            tool_defs.push(AnthropicToolDef {
                kind: Some("web_search_20250305".to_string()),
                name: "web_search".to_string(),
                description: None,
                input_schema: None,
                max_uses: Some(5),
                allowed_domains: None,
                blocked_domains: None,
            });
        }

        let (messages, compacted_summaries) = build_anthropic_messages(&turns);
        let has_workspace = !workspace.as_os_str().is_empty() && workspace.is_dir();
        let repo_map_snippet = if has_workspace {
            build_compact_repo_map_snippet(runtime, workspace)
        } else {
            None
        };
        let system_prompt = assemble_system_prompt(
            session,
            workspace,
            permission_mode,
            project_ctx,
            &todos,
            &tool_defs,
            &compacted_summaries,
            repo_map_snippet.as_deref(),
        );

        let anthropic_req = AnthropicMessageRequest {
            model: model.to_string(),
            max_tokens: Some(8192),
            messages,
            system: Some(SystemPrompt::Text(system_prompt)),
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
            thinking: req.thinking.clone(),
            safeguards: None,
        };

        let turn_id = Uuid::new_v4().to_string();
        let acc = Arc::new(StdMutex::new(StreamAccumulator::default()));
        let started_flag = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let captured_meta: Arc<StdMutex<Option<StreamMetaHeaders>>> =
            Arc::new(StdMutex::new(None));
        let meta_cb = Arc::clone(&captured_meta);
        let meta_read_cb = Arc::clone(&captured_meta);
        let acc_cb = Arc::clone(&acc);
        let started_cb = Arc::clone(&started_flag);
        let ev_cb = Arc::clone(&on_event);
        let sid = session.id.clone();
        let rid = run_id.to_string();
        let tid = turn_id.clone();
        let model_cb = model.to_string();

        let stream_res = tokio::select! {
            res = gateway.stream_message_with_options(
                &anthropic_req,
                Some(&session.id),
                req.routing_strategy,
                req.compression_enabled,
                settings.cross_gateway_fallback,
                move |m| {
                    if let Ok(mut guard) = meta_cb.lock() {
                        *guard = Some(m);
                    }
                },
                move |ev| {
                if let Ok(mut guard) = acc_cb.lock() {
                    guard.apply(&ev);
                }
                match ev {
                    AnthropicStreamEvent::MessageStart { .. } => {
                        if !started_cb.swap(true, std::sync::atomic::Ordering::SeqCst) {
                            let meta_now = meta_read_cb.lock().ok().and_then(|g| g.clone());
                            ev_cb(AgentEvent::MessageStart {
                                session_id: sid.clone(),
                                run_id: rid.clone(),
                                turn_id: tid.clone(),
                                model: model_cb.clone(),
                                meta: meta_now,
                            });
                        }
                    }
                    AnthropicStreamEvent::ContentBlockStart {
                        index,
                        content_block,
                    } => {
                        if !started_cb.swap(true, std::sync::atomic::Ordering::SeqCst) {
                            let meta_now = meta_read_cb.lock().ok().and_then(|g| g.clone());
                            ev_cb(AgentEvent::MessageStart {
                                session_id: sid.clone(),
                                run_id: rid.clone(),
                                turn_id: tid.clone(),
                                model: model_cb.clone(),
                                meta: meta_now,
                            });
                        }
                        ev_cb(AgentEvent::ContentBlockStart {
                            session_id: sid.clone(),
                            run_id: rid.clone(),
                            index,
                            content_block,
                        });
                    }
                    AnthropicStreamEvent::ContentBlockDelta { index, delta } => {
                        ev_cb(AgentEvent::ContentBlockDelta {
                            session_id: sid.clone(),
                            run_id: rid.clone(),
                            index,
                            delta,
                        });
                    }
                    AnthropicStreamEvent::ContentBlockStop { index } => {
                        ev_cb(AgentEvent::ContentBlockStop {
                            session_id: sid.clone(),
                            run_id: rid.clone(),
                            index,
                        });
                    }
                    AnthropicStreamEvent::MessageDelta { delta, usage } => {
                        ev_cb(AgentEvent::MessageDelta {
                            session_id: sid.clone(),
                            run_id: rid.clone(),
                            delta,
                            usage,
                        });
                    }
                    AnthropicStreamEvent::MessageStop => {
                        ev_cb(AgentEvent::MessageStop {
                            session_id: sid.clone(),
                            run_id: rid.clone(),
                            turn_id: tid.clone(),
                        });
                    }
                    AnthropicStreamEvent::Error { error } => {
                        let msg = error
                            .get("message")
                            .and_then(Value::as_str)
                            .map(ToOwned::to_owned)
                            .unwrap_or_else(|| error.to_string());
                        ev_cb(AgentEvent::Error {
                            session_id: sid.clone(),
                            run_id: Some(rid.clone()),
                            message: msg,
                        });
                    }
                    AnthropicStreamEvent::Ping => {}
                }
            }) => Some(res),
            _ = cancel.cancelled() => None,
        };

        let Some(res) = stream_res else {
            return Ok(NativeLoopOutcome::Cancelled);
        };

        let meta = res?;

        if let Some(ref trail) = meta.fallback_trail {
            on_event(AgentEvent::GatewayNotice {
                session_id: session.id.clone(),
                message: format!("Gateway fallback trail: {trail}"),
            });
        }

        let (assistant_blocks, stop_reason, turn_usage) = {
            let mut guard = acc.lock().unwrap();
            guard.finalize()
        };
        last_stop_reason = stop_reason;
        total_usage.input_tokens += turn_usage.input_tokens;
        total_usage.output_tokens += turn_usage.output_tokens;
        if let Some(ref su) = turn_usage.server_tool_use {
            *total_web_search_requests += su.web_search_requests;
        }

        let assistant_turn = runtime.store().append_turn(
            &session.id,
            Some(run_id),
            TurnRole::Assistant,
            assistant_blocks.clone(),
            Some(model.to_string()),
            stop_reason,
            Some(turn_usage.clone()),
            None,
        )?;
        let _ = runtime.store().add_session_tokens(
            &session.id,
            turn_usage.input_tokens,
            turn_usage.output_tokens,
        );

        let tool_uses: Vec<(usize, String, String, Value)> = assistant_blocks
            .iter()
            .filter_map(|b| match b {
                ContentBlock::ToolUse {
                    id, name, input, ..
                } => Some((id.clone(), name.clone(), input.clone())),
                _ => None,
            })
            .enumerate()
            .map(|(i, (id, name, input))| (i, id, name, input))
            .collect();

        if tool_uses.is_empty() && stop_reason != Some(StopReason::ToolUse) {
            let _ = hooks_runner::run_hooks(
                runtime,
                &session.id,
                run_id,
                workspace,
                HookEvent::Stop,
                None,
                None,
                None,
                None,
                on_event.as_ref(),
            )
            .await;
            finished = true;
            break;
        }

        if tool_uses.is_empty() {
            // StopReason::ToolUse with no blocks — terminate cleanly instead of looping empty.
            finished = true;
            break;
        }

        // Partition tool calls so file mutations & TodoWrite execute cleanly before concurrent calls.
        let mut sequential_first = Vec::new();
        let mut concurrent_calls = Vec::new();
        let mut ask_user_calls = Vec::new();
        for call in tool_uses {
            match call.2.as_str() {
                "Write" | "Edit" | "MultiEdit" | "TodoWrite" => sequential_first.push(call),
                "AskUserQuestion" => ask_user_calls.push(call),
                _ => concurrent_calls.push(call),
            }
        }

        let mut indexed_results: Vec<(usize, ContentBlock)> = Vec::new();
        let mut snapshots: BTreeMap<String, FileSnapshot> = BTreeMap::new();

        // 1. Mutating file tools & TodoWrite (sequential for deterministic checkpoints and order).
        for (idx, tu_id, tu_name, tu_input) in sequential_first {
            if cancel.is_cancelled() {
                break;
            }
            let (block, _sub_usage) = execute_single_tool_call(
                runtime,
                &session.id,
                run_id,
                workspace,
                model,
                permission_mode,
                &tu_id,
                &tu_name,
                &tu_input,
                settings,
                &mut Some(&mut snapshots),
                cancel,
                Arc::clone(&on_event),
            )
            .await;
            indexed_results.push((idx, block));
        }

        if settings.auto_checkpoint && !snapshots.is_empty() {
            let mut changed = Vec::new();
            for (_, snap) in snapshots {
                if let Ok(finalized) = runtime.tools().finalize_file_after(snap, workspace) {
                    if finalized.sha256_before != finalized.sha256_after {
                        changed.push(finalized);
                    }
                }
            }
            if !changed.is_empty() {
                let label = if changed.len() == 1 {
                    format!("Edited {}", changed[0].path)
                } else {
                    format!("Modified {} files", changed.len())
                };
                if let Ok(cp) = runtime.store().save_checkpoint(
                    &session.id,
                    Some(&assistant_turn.id),
                    &label,
                    &changed,
                ) {
                    on_event(AgentEvent::CheckpointCreated {
                        checkpoint: CheckpointSummary {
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

        // 2. Concurrent tools (Read/LS/Glob/Grep/Bash/WebSearch/WebFetch/MCP/Agent subagents).
        if !cancel.is_cancelled() && !concurrent_calls.is_empty() {
            let agent_sem = Arc::new(Semaphore::new(max_parallel_subagents));
            let futs = concurrent_calls.into_iter().map(|(idx, tu_id, tu_name, tu_input)| {
                let rt = runtime.clone();
                let sid = session.id.clone();
                let rid = run_id.to_string();
                let ws = workspace.to_path_buf();
                let mdl = model.to_string();
                let c = cancel.clone();
                let ev = Arc::clone(&on_event);
                let sem = Arc::clone(&agent_sem);
                let s_clone = settings.clone();
                async move {
                    let _permit = if tu_name == "Agent" {
                        sem.acquire().await.ok()
                    } else {
                        None
                    };
                    let mut no_snaps = None;
                    let (block, sub_usage) = execute_single_tool_call(
                        &rt,
                        &sid,
                        &rid,
                        &ws,
                        &mdl,
                        permission_mode,
                        &tu_id,
                        &tu_name,
                        &tu_input,
                        &s_clone,
                        &mut no_snaps,
                        &c,
                        ev,
                    )
                    .await;
                    (idx, block, sub_usage)
                }
            });
            for (idx, block, sub_usage) in join_all(futs).await {
                total_usage.input_tokens += sub_usage.input_tokens;
                total_usage.output_tokens += sub_usage.output_tokens;
                indexed_results.push((idx, block));
            }
        }

        // 3. AskUserQuestion prompts sequentially.
        for (idx, tu_id, tu_name, tu_input) in ask_user_calls {
            if cancel.is_cancelled() {
                break;
            }
            let mut no_snaps = None;
            let (block, _sub_usage) = execute_single_tool_call(
                runtime,
                &session.id,
                run_id,
                workspace,
                model,
                permission_mode,
                &tu_id,
                &tu_name,
                &tu_input,
                settings,
                &mut no_snaps,
                cancel,
                Arc::clone(&on_event),
            )
            .await;
            indexed_results.push((idx, block));
        }

        if cancel.is_cancelled() {
            return Ok(NativeLoopOutcome::Cancelled);
        }

        indexed_results.sort_by_key(|(idx, _)| *idx);
        let result_blocks: Vec<ContentBlock> =
            indexed_results.into_iter().map(|(_, b)| b).collect();
        runtime.store().append_turn(
            &session.id,
            Some(run_id),
            TurnRole::User,
            result_blocks,
            None,
            None,
            None,
            None,
        )?;
    }

    if !finished {
        let _ = hooks_runner::run_hooks(
            runtime,
            &session.id,
            run_id,
            workspace,
            HookEvent::Stop,
            None,
            None,
            None,
            None,
            on_event.as_ref(),
        )
        .await;
        on_event(AgentEvent::GatewayNotice {
            session_id: session.id.clone(),
            message: format!("Reached max_agent_iterations ({max_iterations})."),
        });
    }

    Ok(NativeLoopOutcome::Completed(last_stop_reason))
}

#[allow(clippy::too_many_arguments)]
async fn execute_single_tool_call(
    runtime: &AgentRuntime,
    session_id: &str,
    run_id: &str,
    workspace: &Path,
    model: &str,
    permission_mode: PermissionMode,
    tool_use_id: &str,
    tool_name: &str,
    raw_input: &Value,
    settings: &ucc_core::AppSettings,
    snapshots: &mut Option<&mut BTreeMap<String, FileSnapshot>>,
    cancel: &CancelToken,
    on_event: Arc<dyn Fn(AgentEvent) + Send + Sync>,
) -> (ContentBlock, TokenUsage) {
    let auto_checkpoint = settings.auto_checkpoint;
    let sandbox_mode = if settings.sandbox_enabled {
        Some(settings.sandbox_mode)
    } else {
        None
    };
    let started = Instant::now();
    on_event(AgentEvent::ToolStarted {
        session_id: session_id.to_string(),
        run_id: run_id.to_string(),
        tool_use_id: tool_use_id.to_string(),
        tool_name: tool_name.to_string(),
        input: raw_input.clone(),
    });

    let has_workspace = !workspace.as_os_str().is_empty() && workspace.is_dir();
    let fallback_cwd;
    let exec_workspace: &Path = if has_workspace {
        workspace
    } else {
        fallback_cwd = std::env::temp_dir();
        &fallback_cwd
    };

    // 1. PreToolUse hooks
    let pre = hooks_runner::run_hooks(
        runtime,
        session_id,
        run_id,
        exec_workspace,
        HookEvent::PreToolUse,
        Some(tool_name),
        Some(raw_input),
        None,
        None,
        on_event.as_ref(),
    )
    .await;
    if pre.blocked {
        let msg = pre
            .block_reason
            .unwrap_or_else(|| format!("Tool '{tool_name}' blocked by PreToolUse hook."));
        on_event(AgentEvent::ToolCompleted {
            session_id: session_id.to_string(),
            run_id: run_id.to_string(),
            tool_use_id: tool_use_id.to_string(),
            tool_name: tool_name.to_string(),
            output: msg.clone(),
            is_error: true,
            duration_ms: started.elapsed().as_millis() as u64,
            diff: None,
        });
        return (
            ContentBlock::tool_result_text(tool_use_id, msg, true),
            TokenUsage::default(),
        );
    }
    let effective_input = pre.updated_input.unwrap_or_else(|| raw_input.clone());

    // 2. Interactive permission gate (or AskUserQuestion direct prompt).
    let (approved_input, ask_answer) = if tool_name == "AskUserQuestion" {
        match permissions_gate::ask_user_question(
            runtime,
            session_id,
            run_id,
            tool_use_id,
            &effective_input,
            cancel,
            on_event.as_ref(),
        )
        .await
        {
            GateOutcome::Allow(Value::String(answer)) => (effective_input, Some(answer)),
            GateOutcome::Allow(other) => (effective_input, Some(other.to_string())),
            GateOutcome::Deny(reason) => {
                on_event(AgentEvent::ToolCompleted {
                    session_id: session_id.to_string(),
                    run_id: run_id.to_string(),
                    tool_use_id: tool_use_id.to_string(),
                    tool_name: tool_name.to_string(),
                    output: reason.clone(),
                    is_error: true,
                    duration_ms: started.elapsed().as_millis() as u64,
                    diff: None,
                });
                return (
                    ContentBlock::tool_result_text(tool_use_id, reason, true),
                    TokenUsage::default(),
                );
            }
            GateOutcome::Cancelled => {
                return (
                    ContentBlock::tool_result_text(tool_use_id, "Cancelled by user.", true),
                    TokenUsage::default(),
                );
            }
        }
    } else {
        match permissions_gate::check_permission(
            runtime,
            session_id,
            run_id,
            workspace,
            permission_mode,
            tool_use_id,
            tool_name,
            &effective_input,
            cancel,
            on_event.as_ref(),
        )
        .await
        {
            Ok(GateOutcome::Allow(inp)) => (inp, None),
            Ok(GateOutcome::Deny(reason)) => {
                on_event(AgentEvent::ToolCompleted {
                    session_id: session_id.to_string(),
                    run_id: run_id.to_string(),
                    tool_use_id: tool_use_id.to_string(),
                    tool_name: tool_name.to_string(),
                    output: reason.clone(),
                    is_error: true,
                    duration_ms: started.elapsed().as_millis() as u64,
                    diff: None,
                });
                return (
                    ContentBlock::tool_result_text(tool_use_id, reason, true),
                    TokenUsage::default(),
                );
            }
            Ok(GateOutcome::Cancelled) => {
                return (
                    ContentBlock::tool_result_text(tool_use_id, "Cancelled by user.", true),
                    TokenUsage::default(),
                );
            }
            Err(err) => {
                let msg = err.to_string();
                return (
                    ContentBlock::tool_result_text(tool_use_id, msg, true),
                    TokenUsage::default(),
                );
            }
        }
    };

    // 3. Capture pre-edit checkpoint snapshot if enabled.
    if auto_checkpoint && matches!(tool_name, "Write" | "Edit" | "MultiEdit") {
        if let Some(snaps) = snapshots.as_deref_mut() {
            if let Some(p) = approved_input
                .get("file_path")
                .or_else(|| approved_input.get("path"))
                .and_then(Value::as_str)
            {
                if let Ok(snap) = runtime.tools().capture_file_before(workspace, p) {
                    snaps.entry(snap.path.clone()).or_insert(snap);
                }
            }
        }
    }

    // 4. Execute tool (special cases intercepted here).
    let mut sub_usage = TokenUsage::default();
    let mut diff: Option<FileDiff> = None;
    let mut images: Vec<ImageSource> = Vec::new();
    let (mut output, is_error) = match tool_name {
        "TodoWrite" => execute_todo_write(runtime, session_id, &approved_input, on_event.as_ref()),
        "WebSearch" | "WebFetch" => {
            execute_special_web_tool(runtime, tool_name, &approved_input).await
        }
        "BashBackground" => {
            execute_bash_background_tool(
                runtime,
                session_id,
                exec_workspace,
                &approved_input,
                Arc::clone(&on_event),
            )
            .await
        }
        "SemanticSearch" => {
            if !has_workspace {
                (
                    "No workspace folder is attached to this standalone conversation.".to_string(),
                    true,
                )
            } else {
                execute_semantic_search_tool(runtime, workspace, &approved_input).await
            }
        }
        "AskUserQuestion" => (
            format!(
                "User answered: {}",
                ask_answer.unwrap_or_else(|| "(no response)".to_string())
            ),
            false,
        ),
        "Agent" => {
            let outcome = subagents::run_subagent(
                runtime,
                session_id,
                run_id,
                workspace,
                model,
                permission_mode,
                tool_use_id,
                &approved_input,
                0,
                auto_checkpoint,
                cancel,
                Arc::clone(&on_event),
            )
            .await;
            sub_usage = outcome.usage;
            (outcome.content, outcome.is_error)
        }
        _ => match runtime
            .tools()
            .execute_with_options(
                exec_workspace,
                tool_name,
                &approved_input,
                sandbox_mode,
                settings.shell_compression,
            )
            .await
        {
            Ok(out) => {
                diff = out.diff;
                images = out.images;
                (out.content, out.is_error)
            }
            Err(err) => (err.to_string(), true),
        },
    };

    output = maybe_append_lsp_diagnostics(
        runtime,
        exec_workspace,
        tool_name,
        &approved_input,
        output,
        is_error,
        has_workspace && settings.lsp_enabled,
    )
    .await;

    // 5. PostToolUse hooks
    let _ = hooks_runner::run_hooks(
        runtime,
        session_id,
        run_id,
        exec_workspace,
        HookEvent::PostToolUse,
        Some(tool_name),
        Some(&approved_input),
        Some(&json!({ "output": &output, "is_error": is_error })),
        None,
        on_event.as_ref(),
    )
    .await;

    on_event(AgentEvent::ToolCompleted {
        session_id: session_id.to_string(),
        run_id: run_id.to_string(),
        tool_use_id: tool_use_id.to_string(),
        tool_name: tool_name.to_string(),
        output: output.clone(),
        is_error,
        duration_ms: started.elapsed().as_millis() as u64,
        diff,
    });

    (
        tool_output_to_block(tool_use_id, output, images, is_error),
        sub_usage,
    )
}

fn execute_todo_write(
    runtime: &AgentRuntime,
    session_id: &str,
    input: &Value,
    on_event: &(dyn Fn(AgentEvent) + Send + Sync),
) -> (String, bool) {
    let Some(arr) = input.get("todos").and_then(Value::as_array) else {
        return ("TodoWrite requires a 'todos' array.".to_string(), true);
    };
    let mut items = Vec::with_capacity(arr.len());
    for (idx, raw) in arr.iter().enumerate() {
        let Some(content) = raw.get("content").and_then(Value::as_str) else {
            return (format!("Todo item at index {idx} is missing 'content'."), true);
        };
        let status = match raw
            .get("status")
            .and_then(Value::as_str)
            .unwrap_or("pending")
        {
            "in_progress" => TodoStatus::InProgress,
            "completed" => TodoStatus::Completed,
            _ => TodoStatus::Pending,
        };
        let id = raw
            .get("id")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned)
            .unwrap_or_else(|| Uuid::new_v4().to_string());
        let active_form = raw
            .get("activeForm")
            .or_else(|| raw.get("active_form"))
            .and_then(Value::as_str)
            .map(ToOwned::to_owned);
        items.push(TodoItem {
            id,
            content: content.to_string(),
            status,
            active_form,
        });
    }
    if let Err(err) = runtime.store().set_todos(session_id, &items) {
        return (format!("Failed saving todos: {err}"), true);
    }
    on_event(AgentEvent::TodoUpdated {
        session_id: session_id.to_string(),
        items: items.clone(),
    });
    (format!("Updated {} todo item(s).", items.len()), false)
}

pub(crate) async fn execute_special_web_tool(
    runtime: &AgentRuntime,
    tool_name: &str,
    input: &Value,
) -> (String, bool) {
    match tool_name {
        "WebSearch" => {
            let query = match input.get("query").and_then(Value::as_str) {
                Some(q) if !q.trim().is_empty() => q.to_string(),
                _ => return ("WebSearch requires a non-empty 'query'.".to_string(), true),
            };
            let max_results = input
                .get("max_results")
                .and_then(Value::as_u64)
                .unwrap_or(5) as u32;
            let allowed_domains = input
                .get("allowed_domains")
                .and_then(Value::as_array)
                .map(|a| {
                    a.iter()
                        .filter_map(Value::as_str)
                        .map(ToOwned::to_owned)
                        .collect()
                })
                .unwrap_or_default();
            let blocked_domains = input
                .get("blocked_domains")
                .and_then(Value::as_array)
                .map(|a| {
                    a.iter()
                        .filter_map(Value::as_str)
                        .map(ToOwned::to_owned)
                        .collect()
                })
                .unwrap_or_default();
            match runtime
                .gateway_arc()
                .web_search(&WebSearchRequest {
                    query,
                    max_results,
                    allowed_domains,
                    blocked_domains,
                })
                .await
            {
                Ok(resp) => {
                    if resp.results.is_empty() {
                        return (
                            format!("No web results found for '{}' (source: {}).", resp.query, resp.source),
                            false,
                        );
                    }
                    let mut out = format!(
                        "Web search results for '{}' (source: {}):\n",
                        resp.query, resp.source
                    );
                    for (i, item) in resp.results.iter().enumerate() {
                        out.push_str(&format!("\n{}. {} ({})", i + 1, item.title, item.url));
                        if let Some(ref snip) = item.snippet {
                            out.push_str(&format!("\n   {snip}"));
                        }
                    }
                    (out, false)
                }
                Err(err) => (err.to_string(), true),
            }
        }
        "WebFetch" => {
            let url = match input.get("url").and_then(Value::as_str) {
                Some(u) if !u.trim().is_empty() => u.to_string(),
                _ => return ("WebFetch requires a non-empty 'url'.".to_string(), true),
            };
            let max_chars = input
                .get("max_chars")
                .and_then(Value::as_u64)
                .map(|n| n as usize);
            match runtime
                .gateway_arc()
                .web_fetch(&WebFetchRequest { url, max_chars })
                .await
            {
                Ok(resp) => {
                    let mut out = format!("URL: {}\nStatus: {}\n", resp.url, resp.status);
                    if let Some(ref title) = resp.title {
                        out.push_str(&format!("Title: {title}\n"));
                    }
                    if resp.truncated {
                        out.push_str("(Content truncated to max_chars)\n");
                    }
                    out.push('\n');
                    out.push_str(&resp.content);
                    (out, false)
                }
                Err(err) => (err.to_string(), true),
            }
        }
        other => (format!("Unsupported web tool: {other}"), true),
    }
}

pub(crate) async fn collect_agent_tool_defs(
    runtime: &AgentRuntime,
    allow_agent: bool,
) -> Vec<AnthropicToolDef> {
    let mut defs = runtime.tools().all_tool_definitions().await;
    if allow_agent {
        for def in &mut defs {
            if def.name == "Agent" {
                if let Some(Value::Object(ref mut schema)) = def.input_schema {
                    let props = schema
                        .entry("properties".to_string())
                        .or_insert_with(|| json!({}));
                    if let Value::Object(ref mut map) = props {
                        map.entry("use_worktree".to_string()).or_insert_with(|| {
                            json!({
                                "type": "boolean",
                                "description": "Run this subagent in an isolated git worktree branch"
                            })
                        });
                    }
                }
            }
        }
    } else {
        defs.retain(|d| d.name != "Agent");
    }

    if !defs.iter().any(|d| d.name == "SemanticSearch") {
        defs.push(AnthropicToolDef {
            kind: None,
            name: "SemanticSearch".to_string(),
            description: Some(
                "Semantically search indexed workspace code chunks (with optional reranking and offline hash fallback)."
                    .to_string(),
            ),
            input_schema: Some(json!({
                "type": "object",
                "properties": {
                    "query": { "type": "string", "description": "Natural-language or symbol query" },
                    "top_k": { "type": "integer", "default": 8, "minimum": 1, "maximum": 30 },
                    "embedding_model": { "type": "string" },
                    "rerank_model": { "type": "string" }
                },
                "required": ["query"]
            })),
            max_uses: None,
            allowed_domains: None,
            blocked_domains: None,
        });
    }

    defs
}

pub(crate) fn tool_output_to_block(
    tool_use_id: &str,
    text: String,
    images: Vec<ImageSource>,
    is_error: bool,
) -> ContentBlock {
    if images.is_empty() {
        return ContentBlock::tool_result_text(tool_use_id, text, is_error);
    }
    let mut blocks = Vec::with_capacity(images.len() + 1);
    for source in images {
        blocks.push(ContentBlock::Image { source });
    }
    if !text.trim().is_empty() {
        blocks.push(ContentBlock::text(text));
    }
    ContentBlock::ToolResult {
        tool_use_id: tool_use_id.to_string(),
        content: ToolResultContent::Blocks(blocks),
        is_error: Some(is_error),
        cache_control: None,
    }
}

pub(crate) async fn execute_bash_background_tool(
    runtime: &AgentRuntime,
    session_id: &str,
    workspace: &Path,
    input: &Value,
    on_event: Arc<dyn Fn(AgentEvent) + Send + Sync>,
) -> (String, bool) {
    let Some(command) = input.get("command").and_then(Value::as_str) else {
        return (
            "BashBackground requires a string 'command'.".to_string(),
            true,
        );
    };
    let shell = input
        .get("shell")
        .and_then(Value::as_str)
        .map(ToOwned::to_owned);
    let sid = session_id.to_string();
    let ev_cb = Arc::clone(&on_event);
    let on_update: Arc<dyn Fn(ucc_core::BackgroundTaskInfo) + Send + Sync> = Arc::new(move |task| {
        ev_cb(AgentEvent::BackgroundTaskUpdated {
            session_id: sid.clone(),
            task,
        });
    });
    match runtime.tools().bg_start(
        session_id.to_string(),
        workspace,
        command.to_string(),
        shell,
        Some(on_update),
    ) {
        Ok(info) => {
            on_event(AgentEvent::BackgroundTaskUpdated {
                session_id: session_id.to_string(),
                task: info.clone(),
            });
            let body = serde_json::to_string_pretty(&info).unwrap_or_else(|_| info.id.clone());
            (body, false)
        }
        Err(err) => (err.to_string(), true),
    }
}

pub(crate) async fn execute_semantic_search_tool(
    runtime: &AgentRuntime,
    workspace: &Path,
    input: &Value,
) -> (String, bool) {
    let Some(query) = input.get("query").and_then(Value::as_str) else {
        return (
            "SemanticSearch requires a non-empty 'query'.".to_string(),
            true,
        );
    };
    let top_k = input
        .get("top_k")
        .and_then(Value::as_u64)
        .unwrap_or(8)
        .clamp(1, 30) as usize;
    let embedding_model = input.get("embedding_model").and_then(Value::as_str);
    let rerank_model = input.get("rerank_model").and_then(Value::as_str);
    let ws = workspace.to_string_lossy().to_string();
    match semantic::semantic_search_workspace_impl(
        runtime,
        &ws,
        query,
        top_k,
        embedding_model,
        rerank_model,
    )
    .await
    {
        Ok(hits) if hits.is_empty() => (format!("No semantic matches found for '{query}'."), false),
        Ok(hits) => {
            let mut out = format!("Semantic search hits for '{query}':\n");
            for (i, h) in hits.iter().enumerate() {
                let snippet: String = h.content.chars().take(400).collect();
                out.push_str(&format!(
                    "\n{}. {}:{}–{} ({}, score {:.3})\n{}\n",
                    i + 1,
                    h.file_path,
                    h.start_line,
                    h.end_line,
                    h.symbol_name,
                    h.score,
                    snippet
                ));
            }
            (out, false)
        }
        Err(err) => (err.to_string(), true),
    }
}

pub(crate) async fn maybe_append_lsp_diagnostics(
    runtime: &AgentRuntime,
    workspace: &Path,
    tool_name: &str,
    input: &Value,
    mut output: String,
    is_error: bool,
    lsp_enabled: bool,
) -> String {
    if !lsp_enabled || is_error || !matches!(tool_name, "Write" | "Edit" | "MultiEdit") {
        return output;
    }
    let Some(file_path) = input
        .get("file_path")
        .or_else(|| input.get("path"))
        .and_then(Value::as_str)
    else {
        return output;
    };
    let ext = Path::new(file_path)
        .extension()
        .and_then(|s| s.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();
    if !matches!(ext.as_str(), "rs" | "ts" | "tsx" | "js" | "jsx" | "py") {
        return output;
    }
    let Ok(content) = runtime.tools().read_workspace_file(workspace, file_path) else {
        return output;
    };
    let res = tokio::time::timeout(
        std::time::Duration::from_secs(5),
        runtime
            .tools()
            .lsp_notify_file_changed(workspace, file_path, &content),
    )
    .await;
    if let Ok(Ok(diags)) = res {
        if !diags.is_empty() {
            output.push_str("\n\n[LSP Diagnostics]");
            for d in diags.iter().take(20) {
                output.push_str(&format!(
                    "\n{} {}:{} - {}",
                    d.severity, d.line, d.column, d.message
                ));
            }
        }
    }
    output
}

fn build_compact_repo_map_snippet(runtime: &AgentRuntime, workspace: &Path) -> Option<String> {
    let map = runtime.tools().build_repo_map(workspace, 40, 120).ok()?;
    let trimmed = map.formatted.trim();
    if trimmed.is_empty() {
        return None;
    }
    if trimmed.chars().count() <= 3500 {
        Some(trimmed.to_string())
    } else {
        let truncated: String = trimmed.chars().take(3450).collect();
        Some(format!("{truncated}\n... (truncated; call RepoMap for more)"))
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn assemble_system_prompt(
    session: &ucc_core::Session,
    workspace: &Path,
    permission_mode: PermissionMode,
    project_ctx: &ProjectContext,
    todos: &[TodoItem],
    tool_defs: &[AnthropicToolDef],
    compacted_summaries: &[String],
    repo_map_snippet: Option<&str>,
) -> String {
    let mut parts = Vec::new();
    let mcp_tools: Vec<&str> = tool_defs
        .iter()
        .filter(|t| t.name.starts_with("mcp__"))
        .map(|t| t.name.as_str())
        .collect();
    let builtin_tools: Vec<&str> = tool_defs
        .iter()
        .filter(|t| !t.name.starts_with("mcp__"))
        .map(|t| t.name.as_str())
        .collect();

    let platform_label = if cfg!(windows) {
        "Windows (PowerShell default)"
    } else {
        std::env::consts::OS
    };
    let has_workspace = !workspace.as_os_str().is_empty();

    if has_workspace {
        parts.push(format!(
            "You are AetherForge, an AI assistant and software engineering workbench.\n\
             Adapt naturally to the language, tools, and topic of the user's open workspace and request.\n\
             Workspace: {}\n\
             Platform: {platform_label}\n\
             Permission mode: {permission_mode:?}\n\
             Available tools: {}\n\
             Guidance:\n\
             - Prefer targeted searches (`Glob`, `Grep`, `Read`) before editing files.\n\
             - Use `Write`, `Edit`, and `MultiEdit` carefully; edits may be previewed and checkpointed.\n\
             - Use `TodoWrite` to track multi-step tasks so progress stays visible.\n\
             - Spawn parallel `Agent` subagents for independent research or bounded subtasks.\n\
             - Use `AskUserQuestion` when requirements are genuinely ambiguous.\n\
             - Use `Browser` (`navigate`, `snapshot` for `@e1` refs, `click`, `fill`, `markdown`, `links`, `wait_for`, `screenshot`) when interacting with or verifying live web pages.\n\
             - Verify changes with `Bash` when appropriate, and keep responses crisp and direct.",
            workspace.display(),
            builtin_tools.join(", "),
        ));
    } else {
        parts.push(format!(
            "You are AetherForge, a helpful AI assistant in a standalone conversation (no workspace folder attached).\n\
             Answer questions directly and helpfully. Do not assume any programming language or codebase unless the user brings one.\n\
             Platform: {platform_label}\n\
             Permission mode: {permission_mode:?}\n\
             Available tools (for general tasks, web search, or browser automation when needed): {}\n\
             Guidance:\n\
             - Answer general questions directly without inspecting local files unless the user explicitly asks.\n\
             - Use `WebSearch` / `WebFetch` or `Browser` (`navigate`, `snapshot` for `@e1` refs, `click`, `fill`, `markdown`, `links`, `wait_for`, `screenshot`) when live web info or page interaction helps.\n\
             - Use `TodoWrite` to organize multi-step tasks when useful.\n\
             - Spawn parallel `Agent` subagents for independent research or bounded subtasks.\n\
             - Use `AskUserQuestion` when requirements are genuinely ambiguous.\n\
             - Keep responses crisp, accurate, and tailored to what the user actually asked.",
            builtin_tools.join(", "),
        ));
    }

    if !mcp_tools.is_empty() {
        parts.push(format!("Connected MCP tools: {}", mcp_tools.join(", ")));
    }

    if let Some(custom) = session
        .system_prompt
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        parts.push(format!("# Session Instructions\n{custom}"));
    }

    if !project_ctx.claude_md.is_empty() {
        let mut md = String::from("# Project Memory (CLAUDE.md)");
        for entry in &project_ctx.claude_md {
            md.push_str(&format!(
                "\n\n## [{}] {}\n{}",
                entry.scope,
                entry.path,
                entry.content.trim()
            ));
        }
        parts.push(md);
    }

    if !project_ctx.skills.is_empty() {
        let mut sk = String::from("# Active Skills");
        for skill in &project_ctx.skills {
            sk.push_str(&format!(
                "\n- **{}** ({}): {} [path: {}]",
                skill.name, skill.scope, skill.description, skill.path
            ));
        }
        parts.push(sk);
    }

    if !todos.is_empty() {
        let mut td = String::from("# Current Todo List");
        for item in todos {
            let mark = match item.status {
                TodoStatus::Completed => "[x]",
                TodoStatus::InProgress => "[~]",
                TodoStatus::Pending => "[ ]",
            };
            td.push_str(&format!("\n- {mark} {}", item.content));
        }
        parts.push(td);
    }

    if !compacted_summaries.is_empty() {
        parts.push(format!(
            "# Prior Compacted Context\n{}",
            compacted_summaries.join("\n\n")
        ));
    }

    if let Some(repo_map) = repo_map_snippet {
        parts.push(format!("# Repository Map (AST)\n{repo_map}"));
    }

    parts.join("\n\n")
}

/// Converts uncompacted `Turn`s into valid strictly-alternating Anthropic messages,
/// extracting `TurnRole::System` compaction summaries separately so ordering is always preserved.
pub(crate) fn build_anthropic_messages(turns: &[Turn]) -> (Vec<AnthropicMessage>, Vec<String>) {
    let mut summaries = Vec::new();
    let mut merged: Vec<AnthropicMessage> = Vec::new();

    for turn in turns {
        if turn.compacted {
            continue;
        }
        if turn.role == TurnRole::System {
            let text = extract_text_from_blocks(&turn.content);
            if !text.trim().is_empty() {
                summaries.push(text);
            }
            continue;
        }
        if turn.content.is_empty() {
            continue;
        }
        let role = match turn.role {
            TurnRole::User => "user",
            TurnRole::Assistant => "assistant",
            TurnRole::System => unreachable!(),
        };
        if let Some(last) = merged.last_mut() {
            if last.role == role {
                last.content.extend(turn.content.clone());
                continue;
            }
        }
        merged.push(AnthropicMessage {
            role: role.to_string(),
            content: turn.content.clone(),
        });
    }

    if merged.first().map(|m| m.role.as_str()) == Some("assistant") {
        merged.insert(
            0,
            AnthropicMessage {
                role: "user".to_string(),
                content: vec![ContentBlock::text("(Continued session)")],
            },
        );
    }

    // Repair tool_use / tool_result pairing invariants cleanly.
    let mut repaired: Vec<AnthropicMessage> = Vec::with_capacity(merged.len());
    let mut i = 0;
    while i < merged.len() {
        let mut msg = merged[i].clone();
        if msg.role == "user" {
            let valid_ids: HashSet<String> = repaired
                .last()
                .filter(|m| m.role == "assistant")
                .map(|m| {
                    m.content
                        .iter()
                        .filter_map(|b| match b {
                            ContentBlock::ToolUse { id, .. } => Some(id.clone()),
                            _ => None,
                        })
                        .collect()
                })
                .unwrap_or_default();
            msg.content.retain(|b| match b {
                ContentBlock::ToolResult { tool_use_id, .. } => valid_ids.contains(tool_use_id),
                _ => true,
            });
            if msg.content.is_empty() {
                i += 1;
                continue;
            }
        }
        if let Some(last) = repaired.last_mut() {
            if last.role == msg.role {
                last.content.extend(msg.content);
            } else {
                repaired.push(msg);
            }
        } else {
            repaired.push(msg);
        }

        if repaired.last().map(|m| m.role.as_str()) == Some("assistant") {
            let tool_ids: Vec<String> = repaired
                .last()
                .unwrap()
                .content
                .iter()
                .filter_map(|b| match b {
                    ContentBlock::ToolUse { id, .. } => Some(id.clone()),
                    _ => None,
                })
                .collect();
            if !tool_ids.is_empty() {
                let next_results: HashSet<String> = merged
                    .get(i + 1)
                    .filter(|m| m.role == "user")
                    .map(|m| {
                        m.content
                            .iter()
                            .filter_map(|b| match b {
                                ContentBlock::ToolResult { tool_use_id, .. } => {
                                    Some(tool_use_id.clone())
                                }
                                _ => None,
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                let missing: Vec<ContentBlock> = tool_ids
                    .into_iter()
                    .filter(|id| !next_results.contains(id))
                    .map(|id| {
                        ContentBlock::tool_result_text(
                            id,
                            "Tool execution did not complete (interrupted).",
                            true,
                        )
                    })
                    .collect();
                if !missing.is_empty() {
                    if let Some(next) = merged.get_mut(i + 1).filter(|m| m.role == "user") {
                        let mut combined = missing;
                        combined.extend(next.content.clone());
                        next.content = combined;
                    } else {
                        repaired.push(AnthropicMessage {
                            role: "user".to_string(),
                            content: missing,
                        });
                    }
                }
            }
        }
        i += 1;
    }

    (repaired, summaries)
}

fn expand_slash_command(
    content: &[ContentBlock],
    ctx: &ProjectContext,
) -> (Vec<ContentBlock>, Option<String>) {
    let text = extract_text_from_blocks(content);
    let trimmed = text.trim();
    if !trimmed.starts_with('/') {
        return (content.to_vec(), None);
    }
    let (cmd_token, args) = match trimmed.split_once(char::is_whitespace) {
        Some((c, rest)) => (c, rest.trim()),
        None => (trimmed, ""),
    };
    let Some(def) = ctx
        .commands
        .iter()
        .find(|c| c.scope != "builtin" && c.name.eq_ignore_ascii_case(cmd_token))
    else {
        return (content.to_vec(), None);
    };
    if def.template.trim().is_empty() {
        return (content.to_vec(), None);
    }
    let expanded = if def.template.contains("$ARGUMENTS") {
        def.template.replace("$ARGUMENTS", args)
    } else if args.is_empty() {
        def.template.clone()
    } else {
        format!("{}\n\n{args}", def.template.trim())
    };
    let mut out = vec![ContentBlock::text(expanded)];
    // Preserve any non-text blocks (images/documents) attached to the prompt.
    for b in content {
        if !matches!(b, ContentBlock::Text { .. }) {
            out.push(b.clone());
        }
    }
    (out, Some(format!("Expanded slash command {}", def.name)))
}

fn extract_text_from_blocks(blocks: &[ContentBlock]) -> String {
    blocks
        .iter()
        .filter_map(|b| match b {
            ContentBlock::Text { text, .. } => Some(text.as_str()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("\n")
}