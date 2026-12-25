//! Filesystem tools: `Read`, `Write`, `Edit`, `MultiEdit`, `LS`, and workspace file helpers.

use std::path::Path;

use serde_json::Value;
use ucc_core::{FileDiff, FileTreeEntry, Result, UccError};

use crate::checkpoint::{compute_file_diff, display_rel_path, resolve_workspace_path};
use crate::ToolExecutionOutput;

const DEFAULT_READ_LIMIT: usize = 2000;
const MAX_LINE_CHARS: usize = 2000;

const IGNORED_DIRS: &[&str] = &[
    ".git",
    "node_modules",
    "target",
    "dist",
    "build",
    ".next",
    ".venv",
    "__pycache__",
];

fn is_binary(bytes: &[u8]) -> bool {
    let sample_len = bytes.len().min(8192);
    bytes[..sample_len].contains(&0)
}

/// Read a file with 1-based line numbers (`cat -n` style), optional `offset`/`limit`, and binary guard.
pub fn exec_read(workspace: &Path, input: &Value) -> Result<ToolExecutionOutput> {
    let file_path = input
        .get("file_path")
        .or_else(|| input.get("path"))
        .and_then(Value::as_str)
        .ok_or_else(|| UccError::Tool {
            tool: "Read".into(),
            message: "Missing required string parameter 'file_path'".into(),
        })?;
    let target = resolve_workspace_path(workspace, file_path)?;
    if !target.exists() {
        return Ok(ToolExecutionOutput {
            content: format!("Error: File does not exist: {file_path}"),
            is_error: true,
            diff: None,
            images: Vec::new(),
        });
    }
    if target.is_dir() {
        return Ok(ToolExecutionOutput {
            content: format!("Error: Path is a directory (use LS instead): {file_path}"),
            is_error: true,
            diff: None,
            images: Vec::new(),
        });
    }
    let bytes = std::fs::read(&target)?;
    if is_binary(&bytes) {
        return Ok(ToolExecutionOutput {
            content: format!(
                "Binary file ({} bytes): {}",
                bytes.len(),
                display_rel_path(workspace, &target)
            ),
            is_error: false,
            diff: None,
            images: Vec::new(),
        });
    }
    let text = String::from_utf8_lossy(&bytes);
    let lines: Vec<&str> = text.lines().collect();
    let total = lines.len();

    let offset = input
        .get("offset")
        .and_then(Value::as_u64)
        .map(|v| v.max(1) as usize)
        .unwrap_or(1);
    let limit = input
        .get("limit")
        .and_then(Value::as_u64)
        .map(|v| v as usize)
        .unwrap_or(DEFAULT_READ_LIMIT);

    if total == 0 {
        return Ok(ToolExecutionOutput {
            content: "(empty file)".to_string(),
            is_error: false,
            diff: None,
            images: Vec::new(),
        });
    }
    if offset > total {
        return Ok(ToolExecutionOutput {
            content: format!("(offset {offset} is past end of file with {total} lines)"),
            is_error: false,
            diff: None,
            images: Vec::new(),
        });
    }

    let start_idx = offset - 1;
    let end_idx = (start_idx + limit).min(total);
    let mut out = String::new();
    for (i, line) in lines[start_idx..end_idx].iter().enumerate() {
        let lineno = start_idx + i + 1;
        let clipped = if line.chars().count() > MAX_LINE_CHARS {
            let truncated: String = line.chars().take(MAX_LINE_CHARS).collect();
            format!("{truncated}… [truncated]")
        } else {
            (*line).to_string()
        };
        out.push_str(&format!("{lineno:>6}\t{clipped}\n"));
    }
    if end_idx < total {
        out.push_str(&format!(
            "\n... ({} more lines; use offset={} to continue)",
            total - end_idx,
            end_idx + 1
        ));
    }
    Ok(ToolExecutionOutput {
        content: out,
        is_error: false,
        diff: None,
        images: Vec::new(),
    })
}

/// Write a file (creating parent directories as needed) and return a structured `FileDiff`.
pub fn exec_write(workspace: &Path, input: &Value) -> Result<ToolExecutionOutput> {
    let file_path = input
        .get("file_path")
        .or_else(|| input.get("path"))
        .and_then(Value::as_str)
        .ok_or_else(|| UccError::Tool {
            tool: "Write".into(),
            message: "Missing required string parameter 'file_path'".into(),
        })?;
    let content = input
        .get("content")
        .and_then(Value::as_str)
        .ok_or_else(|| UccError::Tool {
            tool: "Write".into(),
            message: "Missing required string parameter 'content'".into(),
        })?;

    let target = resolve_workspace_path(workspace, file_path)?;
    let rel = display_rel_path(workspace, &target);
    let before = if target.exists() && target.is_file() {
        Some(std::fs::read_to_string(&target).unwrap_or_default())
    } else {
        None
    };

    if let Some(parent) = target.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)?;
        }
    }
    std::fs::write(&target, content)?;

    let diff = compute_file_diff(&rel, before.as_deref(), Some(content));
    let verb = if before.is_some() {
        "Updated"
    } else {
        "Created"
    };
    Ok(ToolExecutionOutput {
        content: format!(
            "{verb} {rel} (+{} -{}, {} bytes)",
            diff.additions,
            diff.deletions,
            content.len()
        ),
        is_error: false,
        diff: Some(diff),
        images: Vec::new(),
    })
}

fn apply_single_edit(
    current: &str,
    old_string: &str,
    new_string: &str,
    replace_all: bool,
    rel: &str,
) -> std::result::Result<(String, usize), String> {
    if old_string.is_empty() {
        return Err(format!("old_string must not be empty for {rel}"));
    }
    if old_string == new_string {
        return Err(format!("old_string and new_string are identical for {rel}"));
    }
    let count = current.matches(old_string).count();
    if count == 0 {
        return Err(format!("old_string not found in {rel}"));
    }
    if count > 1 && !replace_all {
        return Err(format!(
            "old_string matched {count} times in {rel}; provide more context or set replace_all=true"
        ));
    }
    let updated = if replace_all {
        current.replace(old_string, new_string)
    } else {
        current.replacen(old_string, new_string, 1)
    };
    Ok((updated, if replace_all { count } else { 1 }))
}

/// Apply an exact `old_string` -> `new_string` replacement and return structured `FileDiff`.
pub fn exec_edit(workspace: &Path, input: &Value) -> Result<ToolExecutionOutput> {
    let file_path = input
        .get("file_path")
        .or_else(|| input.get("path"))
        .and_then(Value::as_str)
        .ok_or_else(|| UccError::Tool {
            tool: "Edit".into(),
            message: "Missing required string parameter 'file_path'".into(),
        })?;
    let old_string = input
        .get("old_string")
        .and_then(Value::as_str)
        .ok_or_else(|| UccError::Tool {
            tool: "Edit".into(),
            message: "Missing required string parameter 'old_string'".into(),
        })?;
    let new_string = input
        .get("new_string")
        .and_then(Value::as_str)
        .ok_or_else(|| UccError::Tool {
            tool: "Edit".into(),
            message: "Missing required string parameter 'new_string'".into(),
        })?;
    let replace_all = input
        .get("replace_all")
        .and_then(Value::as_bool)
        .unwrap_or(false);

    let target = resolve_workspace_path(workspace, file_path)?;
    let rel = display_rel_path(workspace, &target);
    if !target.exists() {
        return Ok(ToolExecutionOutput {
            content: format!("Error: File does not exist: {rel}"),
            is_error: true,
            diff: None,
            images: Vec::new(),
        });
    }
    let before = std::fs::read_to_string(&target)?;
    let (after, replaced) = match apply_single_edit(&before, old_string, new_string, replace_all, &rel) {
        Ok(res) => res,
        Err(msg) => {
            return Ok(ToolExecutionOutput {
                content: format!("Error: {msg}"),
                is_error: true,
                diff: None,
                images: Vec::new(),
            });
        }
    };

    std::fs::write(&target, &after)?;
    let diff = compute_file_diff(&rel, Some(&before), Some(&after));
    Ok(ToolExecutionOutput {
        content: format!(
            "Edited {rel} ({replaced} replacement{}, +{} -{})",
            if replaced == 1 { "" } else { "s" },
            diff.additions,
            diff.deletions
        ),
        is_error: false,
        diff: Some(diff),
        images: Vec::new(),
    })
}

/// Apply multiple sequential exact edits atomically to a single file.
pub fn exec_multi_edit(workspace: &Path, input: &Value) -> Result<ToolExecutionOutput> {
    let file_path = input
        .get("file_path")
        .or_else(|| input.get("path"))
        .and_then(Value::as_str)
        .ok_or_else(|| UccError::Tool {
            tool: "MultiEdit".into(),
            message: "Missing required string parameter 'file_path'".into(),
        })?;
    let edits = input
        .get("edits")
        .and_then(Value::as_array)
        .ok_or_else(|| UccError::Tool {
            tool: "MultiEdit".into(),
            message: "Missing required array parameter 'edits'".into(),
        })?;
    if edits.is_empty() {
        return Ok(ToolExecutionOutput {
            content: "Error: 'edits' array must not be empty".to_string(),
            is_error: true,
            diff: None,
            images: Vec::new(),
        });
    }

    let target = resolve_workspace_path(workspace, file_path)?;
    let rel = display_rel_path(workspace, &target);
    if !target.exists() {
        return Ok(ToolExecutionOutput {
            content: format!("Error: File does not exist: {rel}"),
            is_error: true,
            diff: None,
            images: Vec::new(),
        });
    }

    let before = std::fs::read_to_string(&target)?;
    let mut current = before.clone();
    let mut total_replaced = 0usize;

    for (idx, edit) in edits.iter().enumerate() {
        let old_string = edit
            .get("old_string")
            .and_then(Value::as_str)
            .ok_or_else(|| UccError::Tool {
                tool: "MultiEdit".into(),
                message: format!("Edit #{idx} missing 'old_string'"),
            })?;
        let new_string = edit
            .get("new_string")
            .and_then(Value::as_str)
            .ok_or_else(|| UccError::Tool {
                tool: "MultiEdit".into(),
                message: format!("Edit #{idx} missing 'new_string'"),
            })?;
        let replace_all = edit
            .get("replace_all")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        match apply_single_edit(&current, old_string, new_string, replace_all, &rel) {
            Ok((updated, count)) => {
                current = updated;
                total_replaced += count;
            }
            Err(msg) => {
                return Ok(ToolExecutionOutput {
                    content: format!("Error in edit #{idx}: {msg} (no changes written)"),
                    is_error: true,
                    diff: None,
                    images: Vec::new(),
                });
            }
        }
    }

    std::fs::write(&target, &current)?;
    let diff = compute_file_diff(&rel, Some(&before), Some(&current));
    Ok(ToolExecutionOutput {
        content: format!(
            "Applied {} edits ({total_replaced} replacements) to {rel} (+{} -{})",
            edits.len(),
            diff.additions,
            diff.deletions
        ),
        is_error: false,
        diff: Some(diff),
        images: Vec::new(),
    })
}

/// List directory entries cleanly, skipping noisy directories unless explicitly targeted.
pub fn exec_ls(workspace: &Path, input: &Value) -> Result<ToolExecutionOutput> {
    let dir_arg = input.get("path").and_then(Value::as_str).unwrap_or(".");
    let target = resolve_workspace_path(workspace, dir_arg)?;
    if !target.exists() {
        return Ok(ToolExecutionOutput {
            content: format!("Error: Directory does not exist: {dir_arg}"),
            is_error: true,
            diff: None,
            images: Vec::new(),
        });
    }
    if !target.is_dir() {
        return Ok(ToolExecutionOutput {
            content: format!("Error: Path is not a directory: {dir_arg}"),
            is_error: true,
            diff: None,
            images: Vec::new(),
        });
    }
    let mut entries = Vec::new();
    for entry in std::fs::read_dir(&target)? {
        let entry = entry?;
        let name = entry.file_name().to_string_lossy().to_string();
        let meta = entry.metadata()?;
        let is_dir = meta.is_dir();
        if is_dir && IGNORED_DIRS.contains(&name.as_str()) {
            continue;
        }
        entries.push((!is_dir, name, meta.len(), is_dir));
    }
    entries.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.to_lowercase().cmp(&b.1.to_lowercase())));

    if entries.is_empty() {
        return Ok(ToolExecutionOutput {
            content: "(empty directory)".to_string(),
            is_error: false,
            diff: None,
            images: Vec::new(),
        });
    }
    let mut out = String::new();
    for (_, name, size, is_dir) in entries {
        if is_dir {
            out.push_str(&format!("{name}/\n"));
        } else {
            out.push_str(&format!("{name:<40} {size:>10} B\n"));
        }
    }
    Ok(ToolExecutionOutput {
        content: out,
        is_error: false,
        diff: None,
        images: Vec::new(),
    })
}

/// Build a collapsible workspace file tree for the GUI explorer.
pub fn list_workspace_files_impl(workspace: &Path, max_depth: usize) -> Result<Vec<FileTreeEntry>> {
    fn walk(root: &Path, dir: &Path, depth: usize, max_depth: usize) -> Result<Vec<FileTreeEntry>> {
        if depth > max_depth {
            return Ok(Vec::new());
        }
        let mut dirs = Vec::new();
        let mut files = Vec::new();
        let rd = match std::fs::read_dir(dir) {
            Ok(rd) => rd,
            Err(_) => return Ok(Vec::new()),
        };
        for entry in rd.flatten() {
            let name = entry.file_name().to_string_lossy().to_string();
            let path = entry.path();
            let meta = match entry.metadata() {
                Ok(m) => m,
                Err(_) => continue,
            };
            let rel = display_rel_path(root, &path);
            if meta.is_dir() {
                if IGNORED_DIRS.contains(&name.as_str()) {
                    continue;
                }
                let children = if depth < max_depth {
                    Some(walk(root, &path, depth + 1, max_depth)?)
                } else {
                    Some(Vec::new())
                };
                dirs.push(FileTreeEntry {
                    name,
                    path: rel,
                    is_dir: true,
                    size: None,
                    children,
                });
            } else {
                files.push(FileTreeEntry {
                    name,
                    path: rel,
                    is_dir: false,
                    size: Some(meta.len()),
                    children: None,
                });
            }
        }
        dirs.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
        files.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
        dirs.extend(files);
        Ok(dirs)
    }

    walk(workspace, workspace, 0, max_depth)
}

pub fn read_workspace_file_impl(workspace: &Path, path: &str) -> Result<String> {
    let target = resolve_workspace_path(workspace, path)?;
    if !target.exists() {
        return Err(UccError::NotFound(format!("File not found: {path}")));
    }
    let bytes = std::fs::read(&target)?;
    if is_binary(&bytes) {
        return Err(UccError::InvalidInput(format!(
            "Cannot preview binary file: {path}"
        )));
    }
    Ok(String::from_utf8_lossy(&bytes).to_string())
}

pub fn write_workspace_file_impl(workspace: &Path, path: &str, content: &str) -> Result<FileDiff> {
    let target = resolve_workspace_path(workspace, path)?;
    let rel = display_rel_path(workspace, &target);
    let before = if target.exists() && target.is_file() {
        Some(std::fs::read_to_string(&target).unwrap_or_default())
    } else {
        None
    };
    if let Some(parent) = target.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)?;
        }
    }
    std::fs::write(&target, content)?;
    Ok(compute_file_diff(&rel, before.as_deref(), Some(content)))
}

const ALLOWED_MEMORY_FILENAMES: &[&str] = &["CLAUDE.md", "CLAUDE.local.md", "AGENTS.md"];

fn user_home_dir() -> Option<std::path::PathBuf> {
    std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))
        .map(std::path::PathBuf::from)
}

/// Safely write ONLY a permitted memory file:
/// - `<workspace>/.../CLAUDE.md`, `CLAUDE.local.md`, or `AGENTS.md` (inside canonical workspace), OR
/// - `~/.claude/CLAUDE.md` (canonical parent verified against user home `.claude`).
pub fn save_claude_md_impl(
    workspace: &Path,
    target_path: &str,
    content: &str,
) -> Result<FileDiff> {
    use crate::checkpoint::{canonicalize_with_existing_ancestor, path_is_within};

    let raw = Path::new(target_path);
    let file_name = raw
        .file_name()
        .and_then(|s| s.to_str())
        .ok_or_else(|| UccError::InvalidInput(format!("Invalid memory file path: {target_path}")))?;

    if !ALLOWED_MEMORY_FILENAMES.contains(&file_name) {
        return Err(UccError::InvalidInput(format!(
            "Refusing to write '{target_path}': only CLAUDE.md, CLAUDE.local.md, or AGENTS.md are allowed"
        )));
    }

    // 1. Check if this targets the global ~/.claude/CLAUDE.md
    if file_name == "CLAUDE.md" {
        if let Some(home) = user_home_dir() {
            let global_dir = home.join(".claude");
            let global_file = global_dir.join("CLAUDE.md");
            let canon_target = canonicalize_with_existing_ancestor(raw);
            let canon_global = canonicalize_with_existing_ancestor(&global_file);
            let matches_global = if cfg!(windows) {
                canon_target
                    .to_string_lossy()
                    .trim_start_matches(r"\\?\")
                    .replace('/', "\\")
                    .eq_ignore_ascii_case(
                        &canon_global
                            .to_string_lossy()
                            .trim_start_matches(r"\\?\")
                            .replace('/', "\\"),
                    )
            } else {
                canon_target == canon_global
            };
            if matches_global && path_is_within(&canon_target, &global_dir) {
                let before = if canon_global.exists() && canon_global.is_file() {
                    Some(std::fs::read_to_string(&canon_global).unwrap_or_default())
                } else {
                    None
                };
                if let Some(parent) = canon_global.parent() {
                    if !parent.as_os_str().is_empty() {
                        std::fs::create_dir_all(parent)?;
                    }
                }
                std::fs::write(&canon_global, content)?;
                return Ok(compute_file_diff(
                    &canon_global.to_string_lossy(),
                    before.as_deref(),
                    Some(content),
                ));
            }
        }
    }

    // 2. Otherwise it MUST reside strictly inside the canonical workspace root.
    let target = resolve_workspace_path(workspace, target_path)?;
    let rel = display_rel_path(workspace, &target);
    let before = if target.exists() && target.is_file() {
        Some(std::fs::read_to_string(&target).unwrap_or_default())
    } else {
        None
    };
    if let Some(parent) = target.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)?;
        }
    }
    std::fs::write(&target, content)?;
    Ok(compute_file_diff(&rel, before.as_deref(), Some(content)))
}
