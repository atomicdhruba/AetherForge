use std::path::Path;

use crate::error::{Result, UccError};
use crate::types::{HookConfig, HookEvent, HookMatcher};

pub const DEFAULT_HOOK_TIMEOUT_MS: u64 = 30_000;

/// Loads a `HookConfig` from a JSON file (supports either UCC `matchers` format
/// or Claude Code `.claude/settings.json` `hooks` object format).
pub fn load_hooks_config(path: &Path) -> Result<HookConfig> {
    if !path.exists() {
        return Ok(HookConfig::default());
    }
    let raw = std::fs::read_to_string(path)?;
    let value: serde_json::Value = serde_json::from_str(&raw)?;

    if value.get("matchers").is_some() {
        let cfg: HookConfig = serde_json::from_value(value)?;
        validate_hooks_config(&cfg)?;
        return Ok(cfg);
    }

    // Parse Claude Code settings.json style:
    // { "hooks": { "PreToolUse": [ { "matcher": "Bash", "hooks": [{ "type": "command", "command": "..." }] } ] } }
    let mut matchers = Vec::new();
    if let Some(hooks_obj) = value.get("hooks").and_then(|v| v.as_object()) {
        for (event_name, entries) in hooks_obj {
            let Ok(event) = parse_hook_event(event_name) else {
                continue;
            };
            if let Some(arr) = entries.as_array() {
                for (idx, entry) in arr.iter().enumerate() {
                    let matcher = entry
                        .get("matcher")
                        .and_then(|v| v.as_str())
                        .map(ToOwned::to_owned);
                    let hooks = entry
                        .get("hooks")
                        .cloned()
                        .map(serde_json::from_value)
                        .transpose()?
                        .unwrap_or_default();
                    matchers.push(HookMatcher {
                        id: format!("{event_name}:{idx}"),
                        event,
                        matcher,
                        hooks,
                        enabled: true,
                    });
                }
            }
        }
    }

    let cfg = HookConfig { matchers };
    validate_hooks_config(&cfg)?;
    Ok(cfg)
}

fn parse_hook_event(name: &str) -> std::result::Result<HookEvent, ()> {
    match name {
        "PreToolUse" => Ok(HookEvent::PreToolUse),
        "PostToolUse" => Ok(HookEvent::PostToolUse),
        "Notification" => Ok(HookEvent::Notification),
        "Stop" => Ok(HookEvent::Stop),
        "SubagentStop" => Ok(HookEvent::SubagentStop),
        "UserPromptSubmit" => Ok(HookEvent::UserPromptSubmit),
        "PreCompact" => Ok(HookEvent::PreCompact),
        "SessionStart" => Ok(HookEvent::SessionStart),
        _ => Err(()),
    }
}

pub fn validate_hooks_config(config: &HookConfig) -> Result<()> {
    for matcher in &config.matchers {
        if let Some(pattern) = &matcher.matcher {
            if !pattern.is_empty() {
                regex::Regex::new(pattern).map_err(|e| UccError::Hook {
                    event: format!("{:?}", matcher.event),
                    message: format!("Invalid matcher regex '{pattern}': {e}"),
                })?;
            }
        }
        for handler in &matcher.hooks {
            if handler.command.trim().is_empty() {
                return Err(UccError::Hook {
                    event: format!("{:?}", matcher.event),
                    message: "Hook handler command cannot be empty".to_string(),
                });
            }
        }
    }
    Ok(())
}
