use serde_json::Value;

use crate::types::{PermissionMode, PermissionPolicy, PermissionRuleAction, ToolRiskLevel};

/// Classifies the baseline risk of a Claude Code tool invocation.
pub fn classify_tool_risk(tool_name: &str, input: &Value) -> ToolRiskLevel {
    match tool_name {
        "Read" | "Glob" | "Grep" | "LS" | "TodoWrite" | "NotebookRead" => ToolRiskLevel::ReadOnly,
        "WebSearch" | "WebFetch" => ToolRiskLevel::Network,
        "Edit" | "MultiEdit" | "Write" | "NotebookEdit" => ToolRiskLevel::Edit,
        "Bash" => {
            let cmd = input
                .get("command")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_lowercase();
            let destructive_tokens = [
                "rm -rf",
                "rmdir /s",
                "remove-item -recurse",
                "git reset --hard",
                "git clean -fd",
                "git push --force",
                "format ",
                "del /f /s",
                "drop table",
            ];
            if destructive_tokens.iter().any(|t| cmd.contains(t)) {
                ToolRiskLevel::Destructive
            } else {
                ToolRiskLevel::Execute
            }
        }
        "Task" | "Subagent" => ToolRiskLevel::Execute,
        name if name.starts_with("mcp__") => ToolRiskLevel::Network,
        _ => ToolRiskLevel::Execute,
    }
}

/// Evaluates whether a tool call should be allowed, asked, or denied under the given policy.
pub fn evaluate_permission(
    policy: &PermissionPolicy,
    tool_name: &str,
    input: &Value,
) -> PermissionRuleAction {
    let summary = summarize_tool_target(tool_name, input);

    // Explicit deny rules always take precedence.
    for rule in &policy.deny_rules {
        if rule_matches(rule, tool_name, &summary) {
            return PermissionRuleAction::Deny;
        }
    }

    // Explicit ask rules override permissive modes (except bypass).
    if policy.mode != PermissionMode::BypassPermissions {
        for rule in &policy.ask_rules {
            if rule_matches(rule, tool_name, &summary) {
                return PermissionRuleAction::Ask;
            }
        }
    }

    // Explicit allow rules short-circuit prompting.
    for rule in &policy.allow_rules {
        if rule_matches(rule, tool_name, &summary) {
            return PermissionRuleAction::Allow;
        }
    }

    let risk = classify_tool_risk(tool_name, input);
    match policy.mode {
        PermissionMode::BypassPermissions => PermissionRuleAction::Allow,
        PermissionMode::Plan => match risk {
            ToolRiskLevel::ReadOnly | ToolRiskLevel::Network => PermissionRuleAction::Allow,
            ToolRiskLevel::Edit | ToolRiskLevel::Execute | ToolRiskLevel::Destructive => {
                PermissionRuleAction::Deny
            }
        },
        PermissionMode::AcceptEdits => match risk {
            ToolRiskLevel::ReadOnly | ToolRiskLevel::Edit | ToolRiskLevel::Network => {
                PermissionRuleAction::Allow
            }
            ToolRiskLevel::Execute | ToolRiskLevel::Destructive => PermissionRuleAction::Ask,
        },
        PermissionMode::Auto => match risk {
            ToolRiskLevel::Destructive => PermissionRuleAction::Ask,
            _ => PermissionRuleAction::Allow,
        },
        PermissionMode::Default => match risk {
            ToolRiskLevel::ReadOnly => PermissionRuleAction::Allow,
            ToolRiskLevel::Edit
            | ToolRiskLevel::Execute
            | ToolRiskLevel::Network
            | ToolRiskLevel::Destructive => PermissionRuleAction::Ask,
        },
    }
}

fn summarize_tool_target(tool_name: &str, input: &Value) -> String {
    match tool_name {
        "Bash" => input
            .get("command")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string(),
        "Read" | "Write" | "Edit" | "MultiEdit" | "LS" => input
            .get("file_path")
            .or_else(|| input.get("path"))
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string(),
        "WebFetch" => input
            .get("url")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string(),
        _ => String::new(),
    }
}

/// Supports Claude Code rule syntax such as `Bash`, `Bash(git *)`, `Edit(src/**)`.
fn rule_matches(rule: &str, tool_name: &str, target: &str) -> bool {
    let trimmed = rule.trim();
    if trimmed.is_empty() {
        return false;
    }
    if let (Some(open), Some(close)) = (trimmed.find('('), trimmed.rfind(')')) {
        if close > open {
            let tool_pat = &trimmed[..open];
            let arg_pat = &trimmed[open + 1..close];
            return glob_match(tool_pat, tool_name) && glob_match(arg_pat, target);
        }
    }
    glob_match(trimmed, tool_name)
}

/// Simple wildcard glob matcher (`*` and `?`).
pub fn glob_match(pattern: &str, text: &str) -> bool {
    if pattern == "*" {
        return true;
    }
    let p: Vec<char> = pattern.chars().collect();
    let t: Vec<char> = text.chars().collect();
    let (mut pi, mut ti) = (0usize, 0usize);
    let mut star_idx: Option<usize> = None;
    let mut match_idx = 0usize;

    while ti < t.len() {
        if pi < p.len() && (p[pi] == '?' || p[pi] == t[ti]) {
            pi += 1;
            ti += 1;
        } else if pi < p.len() && p[pi] == '*' {
            star_idx = Some(pi);
            match_idx = ti;
            pi += 1;
        } else if let Some(s) = star_idx {
            pi = s + 1;
            match_idx += 1;
            ti = match_idx;
        } else {
            return false;
        }
    }

    while pi < p.len() && p[pi] == '*' {
        pi += 1;
    }

    pi == p.len()
}
