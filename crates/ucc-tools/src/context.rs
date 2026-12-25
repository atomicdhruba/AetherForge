//! Project context loader: `CLAUDE.md`, `CLAUDE.local.md`, `AGENTS.md`, skills, and slash commands.

use std::path::{Path, PathBuf};

use ucc_core::{ClaudeMdEntry, ProjectContext, Result, SkillDef, SlashCommandDef};

pub fn load_project_context_impl(workspace: &Path) -> Result<ProjectContext> {
    let mut claude_md = Vec::new();
    let mut skills = Vec::new();
    let mut commands = builtin_slash_commands();

    let home = home_dir();
    let has_ws = !workspace.as_os_str().is_empty() && workspace.is_dir();

    // Global CLAUDE.md
    if let Some(ref h) = home {
        push_claude_md(&mut claude_md, &h.join(".claude").join("CLAUDE.md"), "global");
    }
    // Workspace memory files (only when a valid workspace directory is attached)
    if has_ws {
        push_claude_md(&mut claude_md, &workspace.join("CLAUDE.md"), "project");
        push_claude_md(&mut claude_md, &workspace.join("CLAUDE.local.md"), "local");
        push_claude_md(&mut claude_md, &workspace.join("AGENTS.md"), "project");
    }

    // Skills
    if let Some(ref h) = home {
        load_skills_dir(&mut skills, &h.join(".claude").join("skills"), "global");
    }
    if has_ws {
        load_skills_dir(&mut skills, &workspace.join(".claude").join("skills"), "project");
    }

    // Slash commands
    if let Some(ref h) = home {
        load_commands_dir(&mut commands, &h.join(".claude").join("commands"), "global");
    }
    if has_ws {
        load_commands_dir(&mut commands, &workspace.join(".claude").join("commands"), "project");
    }

    Ok(ProjectContext {
        workspace_path: if has_ws {
            workspace.to_string_lossy().to_string()
        } else {
            String::new()
        },
        claude_md,
        skills,
        commands,
    })
}

fn push_claude_md(out: &mut Vec<ClaudeMdEntry>, path: &Path, scope: &str) {
    if !path.is_file() {
        return;
    }
    if let Ok(content) = std::fs::read_to_string(path) {
        out.push(ClaudeMdEntry {
            path: path.to_string_lossy().to_string(),
            scope: scope.to_string(),
            content,
        });
    }
}

fn load_skills_dir(out: &mut Vec<SkillDef>, dir: &Path, scope: &str) {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in rd.flatten() {
        let skill_file = entry.path().join("SKILL.md");
        if !skill_file.is_file() {
            continue;
        }
        let Ok(raw) = std::fs::read_to_string(&skill_file) else {
            continue;
        };
        let (fm_name, fm_desc, body) = parse_yaml_frontmatter(&raw);
        let fallback_name = entry.file_name().to_string_lossy().to_string();
        let name = fm_name.unwrap_or_else(|| fallback_name.clone());
        let description = fm_desc.unwrap_or_default();
        out.push(SkillDef {
            id: format!("{scope}:{fallback_name}"),
            name,
            description,
            path: skill_file.to_string_lossy().to_string(),
            scope: scope.to_string(),
            body,
        });
    }
    out.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
}

fn load_commands_dir(out: &mut Vec<SlashCommandDef>, dir: &Path, scope: &str) {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in rd.flatten() {
        let path = entry.path();
        if !path.is_file() || path.extension().and_then(|s| s.to_str()) != Some("md") {
            continue;
        }
        let Ok(raw) = std::fs::read_to_string(&path) else {
            continue;
        };
        let stem = path
            .file_stem()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_default();
        let (fm_name, fm_desc, body) = parse_yaml_frontmatter(&raw);
        let cmd_name = fm_name.unwrap_or(stem);
        let description = fm_desc.unwrap_or_else(|| {
            body.lines()
                .find(|l| !l.trim().is_empty())
                .unwrap_or("")
                .trim()
                .chars()
                .take(80)
                .collect()
        });
        out.push(SlashCommandDef {
            name: format!("/{cmd_name}"),
            description,
            path: path.to_string_lossy().to_string(),
            scope: scope.to_string(),
            template: body,
        });
    }
}

/// Extract simple `name:` and `description:` keys from optional YAML frontmatter (`--- ... ---`).
pub fn parse_yaml_frontmatter(raw: &str) -> (Option<String>, Option<String>, String) {
    let trimmed = raw.trim_start_matches('\u{feff}');
    if !trimmed.starts_with("---") {
        return (None, None, raw.to_string());
    }
    let after_open = &trimmed[3..];
    let after_nl = after_open
        .strip_prefix("\r\n")
        .or_else(|| after_open.strip_prefix('\n'));
    let Some(rest) = after_nl else {
        return (None, None, raw.to_string());
    };
    let Some(end_idx) = rest.find("\n---") else {
        return (None, None, raw.to_string());
    };
    let header = &rest[..end_idx];
    let after_close = &rest[end_idx + 4..];
    let body = after_close
        .strip_prefix("\r\n")
        .or_else(|| after_close.strip_prefix('\n'))
        .unwrap_or(after_close)
        .to_string();

    let mut name = None;
    let mut description = None;
    for line in header.lines() {
        let line = line.trim();
        if let Some((k, v)) = line.split_once(':') {
            let key = k.trim().to_ascii_lowercase();
            let val = v.trim().trim_matches('"').trim_matches('\'').to_string();
            if val.is_empty() {
                continue;
            }
            match key.as_str() {
                "name" => name = Some(val),
                "description" => description = Some(val),
                _ => {}
            }
        }
    }
    (name, description, body)
}

pub fn builtin_slash_commands() -> Vec<SlashCommandDef> {
    let builtins = [
        ("/compact", "Compact conversation history to save context tokens"),
        ("/clear", "Clear active view / start a fresh session"),
        ("/cost", "Show token usage and gateway cost/quota summary"),
        ("/model", "Switch active model or FreeLLMAPI routing target"),
        ("/plan", "Switch permission mode to read-only Plan mode"),
        ("/checkpoint", "Inspect or roll back file checkpoints"),
        ("/worktree", "Create or switch a parallel Git worktree"),
        ("/mcp", "Open MCP servers & tool explorer"),
        ("/hooks", "Open permission rules & hooks manager"),
    ];
    builtins
        .into_iter()
        .map(|(name, desc)| SlashCommandDef {
            name: name.to_string(),
            description: desc.to_string(),
            path: "builtin".to_string(),
            scope: "builtin".to_string(),
            template: String::new(),
        })
        .collect()
}

fn home_dir() -> Option<PathBuf> {
    std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))
        .map(PathBuf::from)
}
