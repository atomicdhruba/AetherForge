//! Fast gitignore-respecting `Glob` and `Grep` search tools using `ignore` + `regex`.

use std::path::Path;
use std::time::SystemTime;

use ignore::WalkBuilder;
use regex::RegexBuilder;
use serde_json::Value;
use ucc_core::{glob_match, Result, UccError};

use crate::checkpoint::{display_rel_path, resolve_workspace_path};
use crate::ToolExecutionOutput;

const MAX_GLOB_RESULTS: usize = 500;
const MAX_GREP_LINES: usize = 500;

/// Match files by glob pattern respecting `.gitignore`, sorted by modification time (newest first).
pub fn exec_glob(workspace: &Path, input: &Value) -> Result<ToolExecutionOutput> {
    let pattern = input
        .get("pattern")
        .and_then(Value::as_str)
        .ok_or_else(|| UccError::Tool {
            tool: "Glob".into(),
            message: "Missing required string parameter 'pattern'".into(),
        })?;
    let base_arg = input.get("path").and_then(Value::as_str).unwrap_or(".");
    let base = resolve_workspace_path(workspace, base_arg)?;
    if !base.exists() {
        return Ok(ToolExecutionOutput {
            content: format!("Error: Directory does not exist: {base_arg}"),
            is_error: true,
            diff: None,
            images: Vec::new(),
        });
    }

    let walker = WalkBuilder::new(&base)
        .hidden(false)
        .git_ignore(true)
        .git_exclude(true)
        .ignore(true)
        .build();

    let norm_pattern = pattern.replace('\\', "/");
    let match_basename = !norm_pattern.contains('/');

    let mut matches: Vec<(SystemTime, String)> = Vec::new();
    for entry in walker.flatten() {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let rel_to_base = path
            .strip_prefix(&base)
            .unwrap_or(path)
            .to_string_lossy()
            .replace('\\', "/");
        let file_name = path
            .file_name()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_default();
        let matched = glob_match(&norm_pattern, &rel_to_base)
            || (match_basename && glob_match(&norm_pattern, &file_name))
            || (norm_pattern.starts_with("**/")
                && glob_match(&norm_pattern[3..], &rel_to_base));
        if matched {
            let mtime = entry
                .metadata()
                .ok()
                .and_then(|m| m.modified().ok())
                .unwrap_or(SystemTime::UNIX_EPOCH);
            matches.push((mtime, display_rel_path(workspace, path)));
        }
    }

    matches.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    let total = matches.len();
    let truncated = total > MAX_GLOB_RESULTS;
    let shown: Vec<String> = matches
        .into_iter()
        .take(MAX_GLOB_RESULTS)
        .map(|(_, p)| p)
        .collect();

    if shown.is_empty() {
        return Ok(ToolExecutionOutput {
            content: format!("No files matched pattern: {pattern}"),
            is_error: false,
            diff: None,
            images: Vec::new(),
        });
    }
    let mut out = shown.join("\n");
    if truncated {
        out.push_str(&format!("\n... ({total} total matches; showing first {MAX_GLOB_RESULTS})"));
    }
    Ok(ToolExecutionOutput {
        content: out,
        is_error: false,
        diff: None,
        images: Vec::new(),
    })
}

fn extension_matches_type(ext: &str, file_type: &str) -> bool {
    let ext = ext.to_ascii_lowercase();
    match file_type.to_ascii_lowercase().as_str() {
        "rust" | "rs" => ext == "rs",
        "ts" | "typescript" => matches!(ext.as_str(), "ts" | "tsx" | "mts" | "cts"),
        "js" | "javascript" => matches!(ext.as_str(), "js" | "jsx" | "mjs" | "cjs"),
        "py" | "python" => ext == "py",
        "json" => ext == "json",
        "toml" => ext == "toml",
        "yaml" | "yml" => matches!(ext.as_str(), "yaml" | "yml"),
        "md" | "markdown" => ext == "md",
        "html" => matches!(ext.as_str(), "html" | "htm"),
        "css" => matches!(ext.as_str(), "css" | "scss" | "sass"),
        "go" => ext == "go",
        "sql" => ext == "sql",
        _ => ext == file_type.to_ascii_lowercase(),
    }
}

/// Fast regex search across workspace files with context lines, glob/type filtering, and output modes.
pub fn exec_grep(workspace: &Path, input: &Value) -> Result<ToolExecutionOutput> {
    let pattern = input
        .get("pattern")
        .and_then(Value::as_str)
        .ok_or_else(|| UccError::Tool {
            tool: "Grep".into(),
            message: "Missing required string parameter 'pattern'".into(),
        })?;
    let case_insensitive = input
        .get("-i")
        .or_else(|| input.get("case_insensitive"))
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let regex = RegexBuilder::new(pattern)
        .case_insensitive(case_insensitive)
        .build()
        .map_err(|e| UccError::Tool {
            tool: "Grep".into(),
            message: format!("Invalid regex '{pattern}': {e}"),
        })?;

    let path_arg = input.get("path").and_then(Value::as_str).unwrap_or(".");
    let base = resolve_workspace_path(workspace, path_arg)?;
    if !base.exists() {
        return Ok(ToolExecutionOutput {
            content: format!("Error: Path does not exist: {path_arg}"),
            is_error: true,
            diff: None,
            images: Vec::new(),
        });
    }

    let glob_filter = input.get("glob").and_then(Value::as_str);
    let type_filter = input.get("type").and_then(Value::as_str);
    let output_mode = input
        .get("output_mode")
        .and_then(Value::as_str)
        .unwrap_or("content");
    let show_numbers = input
        .get("-n")
        .or_else(|| input.get("line_numbers"))
        .and_then(Value::as_bool)
        .unwrap_or(true);
    let ctx_c = input
        .get("-C")
        .or_else(|| input.get("context"))
        .and_then(Value::as_u64)
        .unwrap_or(0) as usize;
    let ctx_b = input
        .get("-B")
        .and_then(Value::as_u64)
        .map(|v| v as usize)
        .unwrap_or(ctx_c);
    let ctx_a = input
        .get("-A")
        .and_then(Value::as_u64)
        .map(|v| v as usize)
        .unwrap_or(ctx_c);
    let head_limit = input
        .get("head_limit")
        .and_then(Value::as_u64)
        .map(|v| v as usize)
        .unwrap_or(MAX_GREP_LINES);

    let files: Vec<std::path::PathBuf> = if base.is_file() {
        vec![base.clone()]
    } else {
        WalkBuilder::new(&base)
            .hidden(false)
            .git_ignore(true)
            .git_exclude(true)
            .ignore(true)
            .build()
            .flatten()
            .filter(|e| e.path().is_file())
            .map(|e| e.into_path())
            .collect()
    };

    let mut out_lines: Vec<String> = Vec::new();
    let mut matched_files: Vec<String> = Vec::new();
    let mut counts: Vec<(String, usize)> = Vec::new();

    'outer: for file in files {
        let rel = display_rel_path(workspace, &file);
        if let Some(gf) = glob_filter {
            let norm = gf.replace('\\', "/");
            let file_name = file
                .file_name()
                .map(|s| s.to_string_lossy().to_string())
                .unwrap_or_default();
            if !glob_match(&norm, &rel) && !glob_match(&norm, &file_name) {
                continue;
            }
        }
        if let Some(tf) = type_filter {
            let ext = file
                .extension()
                .map(|s| s.to_string_lossy().to_string())
                .unwrap_or_default();
            if !extension_matches_type(&ext, tf) {
                continue;
            }
        }

        let bytes = match std::fs::read(&file) {
            Ok(b) => b,
            Err(_) => continue,
        };
        if bytes[..bytes.len().min(4096)].contains(&0) {
            continue;
        }
        let text = String::from_utf8_lossy(&bytes);
        let lines: Vec<&str> = text.lines().collect();
        let match_indices: Vec<usize> = lines
            .iter()
            .enumerate()
            .filter(|(_, line)| regex.is_match(line))
            .map(|(i, _)| i)
            .collect();

        if match_indices.is_empty() {
            continue;
        }

        match output_mode {
            "files_with_matches" => {
                matched_files.push(rel);
                if matched_files.len() >= head_limit {
                    break;
                }
            }
            "count" => {
                counts.push((rel, match_indices.len()));
                if counts.len() >= head_limit {
                    break;
                }
            }
            _ => {
                let mut emitted = vec![false; lines.len()];
                for idx in match_indices {
                    let start = idx.saturating_sub(ctx_b);
                    let end = (idx + ctx_a + 1).min(lines.len());
                    for j in start..end {
                        if emitted[j] {
                            continue;
                        }
                        emitted[j] = true;
                        let sep = if j == idx { ":" } else { "-" };
                        if show_numbers {
                            out_lines.push(format!("{rel}{sep}{}{sep}{}", j + 1, lines[j]));
                        } else {
                            out_lines.push(format!("{rel}{sep}{}", lines[j]));
                        }
                        if out_lines.len() >= head_limit {
                            break 'outer;
                        }
                    }
                }
            }
        }
    }

    let content = match output_mode {
        "files_with_matches" => {
            if matched_files.is_empty() {
                "No matches found.".to_string()
            } else {
                matched_files.join("\n")
            }
        }
        "count" => {
            if counts.is_empty() {
                "No matches found.".to_string()
            } else {
                counts
                    .into_iter()
                    .map(|(f, c)| format!("{f}:{c}"))
                    .collect::<Vec<_>>()
                    .join("\n")
            }
        }
        _ => {
            if out_lines.is_empty() {
                "No matches found.".to_string()
            } else {
                out_lines.join("\n")
            }
        }
    };

    Ok(ToolExecutionOutput {
        content,
        is_error: false,
        diff: None,
        images: Vec::new(),
    })
}
