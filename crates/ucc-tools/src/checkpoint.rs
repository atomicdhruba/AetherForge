//! Checkpoint snapshots, unified/structured diff engine (`similar`), and safe workspace rollback.

use std::path::{Component, Path, PathBuf};

use sha2::{Digest, Sha256};
use similar::{ChangeTag, TextDiff};
use ucc_core::{
    DiffHunk, DiffLine, DiffLineKind, FileDiff, FileSnapshot, Result, RollbackResult, UccError,
    UccStore,
};

/// Compute a hex-encoded SHA-256 hash for file contents.
pub fn sha256_hex(content: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(content.as_bytes());
    let digest = hasher.finalize();
    let mut out = String::with_capacity(digest.len() * 2);
    for b in digest {
        use std::fmt::Write;
        let _ = write!(&mut out, "{b:02x}");
    }
    out
}

/// Resolve `rel_or_abs` strictly within `workspace`, rejecting path traversal (`..` escaping root)
/// and verifying canonicalized ancestors so symlinks/junctions cannot escape the workspace boundary.
pub fn resolve_workspace_path(workspace: &Path, input_path: &str) -> Result<PathBuf> {
    let root = workspace
        .canonicalize()
        .unwrap_or_else(|_| workspace.to_path_buf());
    let raw = Path::new(input_path);
    let joined = if raw.is_absolute() {
        raw.to_path_buf()
    } else {
        root.join(raw)
    };
    let normalized = normalize_lexical(&joined);
    if !path_starts_with_ci(&normalized, &root) {
        return Err(UccError::InvalidInput(format!(
            "Path escapes workspace boundary: {input_path}"
        )));
    }
    // Canonicalize the deepest existing ancestor (or full target if it exists) to defend against
    // symlinks and Windows directory junctions pointing outside the workspace root.
    let canonical_target = canonicalize_with_existing_ancestor(&normalized);
    if !path_starts_with_ci(&canonical_target, &root) {
        return Err(UccError::InvalidInput(format!(
            "Path resolves outside workspace boundary (symlink/junction): {input_path}"
        )));
    }
    Ok(canonical_target)
}

/// Canonicalize `path` directly if it exists, or canonicalize its deepest existing ancestor
/// and re-append the non-existent trailing path components.
pub fn canonicalize_with_existing_ancestor(path: &Path) -> PathBuf {
    if let Ok(canon) = std::fs::canonicalize(path) {
        return canon;
    }
    let mut missing: Vec<std::ffi::OsString> = Vec::new();
    let mut cur = path;
    while !cur.exists() {
        if let Some(name) = cur.file_name() {
            missing.push(name.to_os_string());
        } else {
            break;
        }
        match cur.parent() {
            Some(parent) if parent != cur => cur = parent,
            _ => break,
        }
    }
    let mut resolved = std::fs::canonicalize(cur).unwrap_or_else(|_| cur.to_path_buf());
    for part in missing.into_iter().rev() {
        resolved.push(part);
    }
    resolved
}

/// Check whether `path` is lexically/canonically within `root` (case-insensitive & UNC-safe on Windows).
pub fn path_is_within(path: &Path, root: &Path) -> bool {
    let canon_root = std::fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());
    let canon_path = canonicalize_with_existing_ancestor(path);
    path_starts_with_ci(&canon_path, &canon_root)
}

/// Produce a clean forward-slash relative path string when inside `workspace`.
pub fn display_rel_path(workspace: &Path, target: &Path) -> String {
    let root = workspace
        .canonicalize()
        .unwrap_or_else(|_| workspace.to_path_buf());
    let norm_target = normalize_lexical(target);
    let norm_root = normalize_lexical(&root);
    let rel = if let Ok(stripped) = norm_target.strip_prefix(&norm_root) {
        stripped.to_path_buf()
    } else if let Ok(stripped) = target.strip_prefix(workspace) {
        stripped.to_path_buf()
    } else {
        norm_target
    };
    rel.to_string_lossy().replace('\\', "/")
}

fn normalize_lexical(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for comp in path.components() {
        match comp {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

fn normalize_cmp_path(path: &Path) -> String {
    let s = path.to_string_lossy();
    #[cfg(windows)]
    {
        let stripped = s.strip_prefix(r"\\?\").unwrap_or(&s);
        stripped
            .replace('/', "\\")
            .trim_end_matches('\\')
            .to_lowercase()
    }
    #[cfg(not(windows))]
    {
        s.trim_end_matches('/').to_string()
    }
}

fn path_starts_with_ci(path: &Path, root: &Path) -> bool {
    #[cfg(windows)]
    {
        let p = normalize_cmp_path(path);
        let r = normalize_cmp_path(root);
        if p == r {
            return true;
        }
        p.starts_with(&format!("{r}\\"))
    }
    #[cfg(not(windows))]
    {
        let p = normalize_cmp_path(path);
        let r = normalize_cmp_path(root);
        if p == r {
            return true;
        }
        p.starts_with(&format!("{r}/"))
    }
}

/// Compute a structured `FileDiff` (hunks, line numbers, additions/deletions, unified diff).
pub fn compute_file_diff(path: &str, before: Option<&str>, after: Option<&str>) -> FileDiff {
    let is_new = before.is_none() && after.is_some();
    let is_deleted = before.is_some() && after.is_none();
    let old_text = before.unwrap_or("");
    let new_text = after.unwrap_or("");

    let diff = TextDiff::from_lines(old_text, new_text);
    let mut additions: u32 = 0;
    let mut deletions: u32 = 0;
    let mut hunks = Vec::new();

    for group in diff.grouped_ops(3) {
        let mut lines = Vec::new();
        let first = &group[0];
        let last = &group[group.len() - 1];
        let old_start = (first.old_range().start + 1) as u32;
        let old_end = last.old_range().end as u32;
        let old_lines = old_end.saturating_sub(first.old_range().start as u32);
        let new_start = (first.new_range().start + 1) as u32;
        let new_end = last.new_range().end as u32;
        let new_lines = new_end.saturating_sub(first.new_range().start as u32);

        let header = format!("@@ -{old_start},{old_lines} +{new_start},{new_lines} @@");

        for op in &group {
            for change in diff.iter_changes(op) {
                let kind = match change.tag() {
                    ChangeTag::Equal => DiffLineKind::Context,
                    ChangeTag::Insert => {
                        additions += 1;
                        DiffLineKind::Added
                    }
                    ChangeTag::Delete => {
                        deletions += 1;
                        DiffLineKind::Removed
                    }
                };
                lines.push(DiffLine {
                    kind,
                    content: change.to_string_lossy().to_string(),
                    old_line: change.old_index().map(|i| (i + 1) as u32),
                    new_line: change.new_index().map(|i| (i + 1) as u32),
                });
            }
        }

        hunks.push(DiffHunk {
            header,
            old_start,
            old_lines,
            new_start,
            new_lines,
            lines,
        });
    }

    let old_label = if is_new {
        "/dev/null".to_string()
    } else {
        format!("a/{path}")
    };
    let new_label = if is_deleted {
        "/dev/null".to_string()
    } else {
        format!("b/{path}")
    };
    let unified = diff
        .unified_diff()
        .context_radius(3)
        .header(&old_label, &new_label)
        .to_string();

    FileDiff {
        path: path.to_string(),
        additions,
        deletions,
        is_new,
        is_deleted,
        hunks,
        unified,
    }
}

/// Capture a file's pre-modification state inside `workspace`.
pub fn capture_file_before(workspace: &Path, path: &str) -> Result<FileSnapshot> {
    let target = resolve_workspace_path(workspace, path)?;
    let rel = display_rel_path(workspace, &target);
    if target.exists() && target.is_file() {
        let bytes = std::fs::read(&target)?;
        let text = String::from_utf8(bytes).map_err(|_| {
            UccError::InvalidInput(format!("Cannot snapshot binary file: {rel}"))
        })?;
        let hash = sha256_hex(&text);
        Ok(FileSnapshot {
            path: rel,
            existed: true,
            content_before: Some(text),
            content_after: None,
            sha256_before: Some(hash),
            sha256_after: None,
        })
    } else {
        Ok(FileSnapshot {
            path: rel,
            existed: false,
            content_before: None,
            content_after: None,
            sha256_before: None,
            sha256_after: None,
        })
    }
}

/// Populate `content_after` and `sha256_after` after a tool modified the file.
pub fn finalize_file_after(mut snap: FileSnapshot, workspace: &Path) -> Result<FileSnapshot> {
    let target = resolve_workspace_path(workspace, &snap.path)?;
    if target.exists() && target.is_file() {
        let text = std::fs::read_to_string(&target)?;
        let hash = sha256_hex(&text);
        snap.content_after = Some(text);
        snap.sha256_after = Some(hash);
    } else {
        snap.content_after = None;
        snap.sha256_after = None;
    }
    Ok(snap)
}

/// Roll back all file snapshots belonging to `checkpoint_id` strictly within `workspace`.
pub fn rollback_checkpoint_impl(
    store: &UccStore,
    workspace: &Path,
    checkpoint_id: &str,
) -> Result<RollbackResult> {
    let cp = store.get_checkpoint(checkpoint_id)?;
    let mut restored_files = Vec::new();
    let mut removed_files = Vec::new();
    let mut skipped_files = Vec::new();

    for snap in cp.files.iter().rev() {
        let target = match resolve_workspace_path(workspace, &snap.path) {
            Ok(p) => p,
            Err(_) => {
                skipped_files.push(snap.path.clone());
                continue;
            }
        };
        if snap.existed {
            if let Some(content) = &snap.content_before {
                if let Some(parent) = target.parent() {
                    if !parent.as_os_str().is_empty() {
                        std::fs::create_dir_all(parent)?;
                    }
                }
                std::fs::write(&target, content)?;
                restored_files.push(snap.path.clone());
            } else {
                skipped_files.push(snap.path.clone());
            }
        } else if target.exists() {
            std::fs::remove_file(&target)?;
            removed_files.push(snap.path.clone());
        } else {
            skipped_files.push(snap.path.clone());
        }
    }

    Ok(RollbackResult {
        checkpoint_id: checkpoint_id.to_string(),
        restored_files,
        removed_files,
        skipped_files,
    })
}
