//! Token estimation and manual/automatic conversation compaction.

use std::path::Path;
use std::sync::Arc;

use ucc_core::{
    AgentEvent, AnthropicMessage, AnthropicMessageRequest, ContentBlock, HookEvent, Result,
    SessionContextInfo, SystemPrompt, Turn, TurnRole,
};

use crate::{hooks_runner, AgentRuntime};

/// Rough token estimate (~4 chars/token) for a slice of text.
pub fn estimate_text_tokens(text: &str) -> u64 {
    ((text.chars().count() as u64) + 3) / 4
}

/// Estimates token count across a slice of `ContentBlock`s.
pub fn estimate_blocks_tokens(blocks: &[ContentBlock]) -> u64 {
    let mut total = 0u64;
    for block in blocks {
        total += match block {
            ContentBlock::Text { text, .. } => estimate_text_tokens(text),
            ContentBlock::Thinking { thinking, .. } => estimate_text_tokens(thinking),
            ContentBlock::ToolUse { name, input, .. } => {
                estimate_text_tokens(name) + estimate_text_tokens(&input.to_string()) + 8
            }
            ContentBlock::ToolResult { content, .. } => {
                estimate_text_tokens(&content.as_text()) + 6
            }
            ContentBlock::Image { .. } => 1000,
            ContentBlock::Document { source, title, .. } => {
                title.as_deref().map(estimate_text_tokens).unwrap_or(0)
                    + source.data.as_deref().map(estimate_text_tokens).unwrap_or(0)
                    + source
                        .content
                        .as_ref()
                        .map(|v| estimate_text_tokens(&v.to_string()))
                        .unwrap_or(0)
            }
            ContentBlock::ServerToolUse { name, input, .. } => {
                estimate_text_tokens(name) + estimate_text_tokens(&input.to_string()) + 8
            }
            ContentBlock::WebSearchToolResult { content, .. } => {
                content
                    .iter()
                    .map(|r| {
                        estimate_text_tokens(&r.title)
                            + estimate_text_tokens(&r.url)
                            + r.snippet.as_deref().map(estimate_text_tokens).unwrap_or(0)
                    })
                    .sum::<u64>()
                    + 8
            }
        };
    }
    total
}

/// Estimates token count across all turns passed (including small per-turn framing overhead).
pub fn estimate_turns_tokens(turns: &[Turn]) -> u64 {
    turns
        .iter()
        .filter(|t| !t.compacted)
        .map(|t| estimate_blocks_tokens(&t.content) + 4)
        .sum()
}

pub fn get_session_context_info_impl(
    runtime: &AgentRuntime,
    session_id: &str,
) -> Result<SessionContextInfo> {
    let _session = runtime.store().get_session(session_id)?;
    let settings = runtime.store().get_settings()?;
    let turns = runtime.store().list_turns(session_id)?;

    let turn_count = turns.len() as u64;
    let compacted_turn_count = turns.iter().filter(|t| t.compacted).count() as u64;
    let estimated_tokens = estimate_turns_tokens(&turns);
    let context_window = settings.gateway.auto_compact_window.max(1);
    let compact_threshold = context_window.saturating_mul(85) / 100;

    Ok(SessionContextInfo {
        session_id: session_id.to_string(),
        estimated_tokens,
        context_window,
        compact_threshold,
        turn_count,
        compacted_turn_count,
    })
}

/// Picks how many leading uncompacted turns to compact while preserving at least
/// the most recent 2 turns (and never splitting a `tool_use` / `tool_result` pair).
fn pick_compaction_prefix(uncompacted: &[&Turn]) -> usize {
    if uncompacted.len() <= 2 {
        return 0;
    }
    let default_keep = 2usize;
    let mut split = uncompacted.len().saturating_sub(default_keep);

    // Ensure kept suffix doesn't begin with a tool_result turn separated from its tool_use.
    while split > 0 && split < uncompacted.len() {
        let first_kept = uncompacted[split];
        let starts_with_tool_result = first_kept
            .content
            .iter()
            .any(|b| matches!(b, ContentBlock::ToolResult { .. }));
        if starts_with_tool_result {
            split -= 1;
        } else {
            break;
        }
    }
    split
}

fn turn_to_transcript(turn: &Turn) -> String {
    let role = match turn.role {
        TurnRole::System => "SYSTEM_SUMMARY",
        TurnRole::User => "USER",
        TurnRole::Assistant => "ASSISTANT",
    };
    let mut parts = Vec::new();
    for block in &turn.content {
        match block {
            ContentBlock::Text { text, .. } => parts.push(text.clone()),
            ContentBlock::Thinking { .. } => {}
            ContentBlock::ToolUse { name, input, .. } => {
                let s = input.to_string();
                let preview: String = s.chars().take(300).collect();
                parts.push(format!("[Tool call: {name} {preview}]"));
            }
            ContentBlock::ToolResult {
                content, is_error, ..
            } => {
                let tag = if is_error.unwrap_or(false) {
                    "Tool error"
                } else {
                    "Tool result"
                };
                let s = content.as_text();
                let preview: String = s.chars().take(400).collect();
                parts.push(format!("[{tag}: {preview}]"));
            }
            ContentBlock::Image { .. } => parts.push("[Image attached]".to_string()),
            ContentBlock::Document { title, .. } => {
                parts.push(format!("[Document: {}]", title.as_deref().unwrap_or("doc")))
            }
            ContentBlock::ServerToolUse { name, input, .. } => {
                parts.push(format!("[Server tool: {name} {}]", input))
            }
            ContentBlock::WebSearchToolResult { content, .. } => {
                parts.push(format!("[Web search returned {} results]", content.len()))
            }
        }
    }
    format!("{role}: {}", parts.join("\n"))
}

fn fallback_deterministic_summary(turns: &[&Turn]) -> String {
    let mut user_points = Vec::new();
    let mut tool_names = Vec::new();
    let mut last_assistant = String::new();

    for t in turns {
        match t.role {
            TurnRole::System => {
                for b in &t.content {
                    if let ContentBlock::Text { text, .. } = b {
                        let snippet: String = text.chars().take(300).collect();
                        user_points.push(format!("Prior summary: {snippet}"));
                    }
                }
            }
            TurnRole::User => {
                for b in &t.content {
                    if let ContentBlock::Text { text, .. } = b {
                        let trimmed = text.trim();
                        if !trimmed.is_empty() {
                            let snippet: String = trimmed.chars().take(160).collect();
                            user_points.push(snippet);
                        }
                    }
                }
            }
            TurnRole::Assistant => {
                for b in &t.content {
                    match b {
                        ContentBlock::Text { text, .. } => {
                            if !text.trim().is_empty() {
                                last_assistant = text.chars().take(240).collect();
                            }
                        }
                        ContentBlock::ToolUse { name, .. } => {
                            if !tool_names.contains(name) {
                                tool_names.push(name.clone());
                            }
                        }
                        _ => {}
                    }
                }
            }
        }
    }

    let mut out = String::from("Conversation compacted (offline deterministic summary):\n");
    if !user_points.is_empty() {
        out.push_str("- Key user requests:\n");
        for p in user_points.into_iter().take(6) {
            out.push_str(&format!("  - {p}\n"));
        }
    }
    if !tool_names.is_empty() {
        out.push_str(&format!("- Tools used: {}\n", tool_names.join(", ")));
    }
    if !last_assistant.is_empty() {
        out.push_str(&format!("- Latest state: {last_assistant}\n"));
    }
    out
}

/// Runs `PreCompact` hook, summarizes older uncompacted turns, marks them compacted,
/// and appends a `TurnRole::System` summary turn. Returns `true` if compaction occurred.
pub async fn compact_session_with_events(
    runtime: &AgentRuntime,
    session_id: &str,
    run_id: Option<&str>,
    on_event: Arc<dyn Fn(AgentEvent) + Send + Sync>,
) -> Result<bool> {
    let session = runtime.store().get_session(session_id)?;
    let turns = runtime.store().list_turns(session_id)?;
    let uncompacted: Vec<&Turn> = turns.iter().filter(|t| !t.compacted).collect();
    let split = pick_compaction_prefix(&uncompacted);
    if split == 0 {
        return Ok(false);
    }

    let to_compact = &uncompacted[..split];
    let workspace = Path::new(
        session
            .worktree_path
            .as_deref()
            .filter(|s| !s.is_empty() && Path::new(s).is_dir())
            .unwrap_or(&session.workspace_path),
    );
    let hook_run_id = run_id.unwrap_or("compact");
    let hook_out = hooks_runner::run_hooks(
        runtime,
        session_id,
        hook_run_id,
        workspace,
        HookEvent::PreCompact,
        None,
        None,
        None,
        None,
        on_event.as_ref(),
    )
    .await;
    if hook_out.blocked {
        on_event(AgentEvent::GatewayNotice {
            session_id: session_id.to_string(),
            message: hook_out
                .block_reason
                .unwrap_or_else(|| "Compaction blocked by PreCompact hook.".to_string()),
        });
        return Ok(false);
    }

    on_event(AgentEvent::CompactionStarted {
        session_id: session_id.to_string(),
        turn_count: to_compact.len(),
    });

    let transcript = to_compact
        .iter()
        .map(|t| turn_to_transcript(t))
        .collect::<Vec<_>>()
        .join("\n\n");
    let req = AnthropicMessageRequest {
        model: session.model.clone(),
        max_tokens: Some(1024),
        messages: vec![AnthropicMessage {
            role: "user".to_string(),
            content: vec![ContentBlock::text(format!(
                "Summarize the following earlier coding conversation concisely so work can continue seamlessly. Preserve key goals, decisions, modified file paths, errors encountered, and current status.\n\n{transcript}"
            ))],
        }],
        system: Some(SystemPrompt::Text(
            "You are a concise technical session compactor. Respond only with the factual summary bullet points.".to_string(),
        )),
        temperature: Some(0.1),
        top_p: None,
        top_k: None,
        stream: false,
        stop_sequences: None,
        tools: None,
        tool_choice: None,
        thinking: None,
        safeguards: None,
    };

    let cross_gw = runtime
        .store()
        .get_settings()
        .map(|s| s.cross_gateway_fallback)
        .unwrap_or(true);
    let gateway = runtime.gateway_arc();
    let summary = match gateway
        .send_message_with_options(&req, Some(session_id), None, None, cross_gw)
        .await
    {
        Ok(resp) => {
            let text = resp
                .content
                .iter()
                .filter_map(|b| match b {
                    ContentBlock::Text { text, .. } => Some(text.as_str()),
                    _ => None,
                })
                .collect::<Vec<_>>()
                .join("\n")
                .trim()
                .to_string();
            if text.is_empty() {
                fallback_deterministic_summary(to_compact)
            } else {
                text
            }
        }
        Err(err) => {
            on_event(AgentEvent::GatewayNotice {
                session_id: session_id.to_string(),
                message: format!(
                    "Gateway unavailable for LLM compaction ({err}); used offline summary."
                ),
            });
            fallback_deterministic_summary(to_compact)
        }
    };

    let turn_ids: Vec<String> = to_compact.iter().map(|t| t.id.clone()).collect();
    let compacted_count = turn_ids.len();
    runtime.store().mark_turns_compacted(&turn_ids)?;

    let summary_text = format!("[Compacted conversation summary]\n{summary}");
    let summary_tokens = estimate_text_tokens(&summary_text);
    runtime.store().append_turn(
        session_id,
        run_id,
        TurnRole::System,
        vec![ContentBlock::text(summary_text)],
        Some(session.model),
        None,
        None,
        None,
    )?;

    on_event(AgentEvent::CompactionCompleted {
        session_id: session_id.to_string(),
        compacted_turns: compacted_count,
        summary_tokens,
    });
    Ok(true)
}