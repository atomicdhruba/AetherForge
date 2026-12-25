//! Git status, diff, staging, commit, and parallel worktree management.

use std::path::Path;
use std::process::Command;

use ucc_core::{GitFileEntry, GitStatus, GitWorktree, Result, UccError, WorktreeMergeResult};

fn git_cmd(workspace: &Path) -> Command {
    let mut cmd = Command::new("git");
    cmd.current_dir(workspace);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd
}

fn run_git(workspace: &Path, args: &[&str]) -> Result<String> {
    let output = git_cmd(workspace)
        .args(args)
        .output()
        .map_err(|e| UccError::Git(format!("Failed to run git: {e}")))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        let stdout = String::from_utf8_lossy(&output.stdout).trim().to_string();
        return Err(UccError::Git(if !stderr.is_empty() {
            stderr
        } else if !stdout.is_empty() {
            stdout
        } else {
            format!("git {:?} exited with {}", args, output.status)
        }));
    }
    Ok(String::from_utf8_lossy(&output.stdout).to_string())
}

pub fn git_status_impl(workspace: &Path) -> Result<GitStatus> {
    let root_out = match run_git(workspace, &["rev-parse", "--show-toplevel"]) {
        Ok(s) => s.trim().to_string(),
        Err(_) => {
            return Ok(GitStatus {
                is_repo: false,
                root: workspace.to_string_lossy().to_string(),
                branch: None,
                ahead: 0,
                behind: 0,
                dirty: false,
                files: Vec::new(),
            });
        }
    };

    let raw = run_git(workspace, &["status", "--porcelain=v1", "-b"])?;
    let mut branch = None;
    let mut ahead = 0u32;
    let mut behind = 0u32;
    let mut files = Vec::new();

    for line in raw.lines() {
        if let Some(rest) = line.strip_prefix("## ") {
            let (b_part, track_part) = rest.split_once(" [").unwrap_or((rest, ""));
            let b_name = b_part.split("...").next().unwrap_or(b_part).trim();
            if !b_name.is_empty() && b_name != "HEAD (no branch)" {
                branch = Some(b_name.to_string());
            } else {
                branch = Some("HEAD".to_string());
            }
            if !track_part.is_empty() {
                let inner = track_part.trim_end_matches(']');
                for part in inner.split(',') {
                    let p = part.trim();
                    if let Some(n) = p.strip_prefix("ahead ") {
                        ahead = n.parse().unwrap_or(0);
                    } else if let Some(n) = p.strip_prefix("behind ") {
                        behind = n.parse().unwrap_or(0);
                    }
                }
            }
            continue;
        }
        if line.len() < 4 {
            continue;
        }
        let bytes = line.as_bytes();
        let x = bytes[0] as char;
        let y = bytes[1] as char;
        let path_part = line[3..].trim();
        let path = path_part
            .rsplit(" -> ")
            .next()
            .unwrap_or(path_part)
            .trim_matches('"')
            .to_string();

        if x == '?' && y == '?' {
            files.push(GitFileEntry {
                path,
                status: "??".to_string(),
                staged: false,
            });
        } else {
            if x != ' ' {
                files.push(GitFileEntry {
                    path: path.clone(),
                    status: x.to_string(),
                    staged: true,
                });
            }
            if y != ' ' {
                files.push(GitFileEntry {
                    path,
                    status: y.to_string(),
                    staged: false,
                });
            }
        }
    }

    Ok(GitStatus {
        is_repo: true,
        root: root_out,
        branch,
        ahead,
        behind,
        dirty: !files.is_empty(),
        files,
    })
}

pub fn git_diff_impl(workspace: &Path, path: Option<&str>, staged: bool) -> Result<String> {
    let mut args = vec!["diff"];
    if staged {
        args.push("--cached");
    }
    if let Some(p) = path {
        if !p.is_empty() {
            args.push("--");
            args.push(p);
        }
    }
    run_git(workspace, &args)
}

pub fn git_list_worktrees_impl(workspace: &Path) -> Result<Vec<GitWorktree>> {
    let raw = run_git(workspace, &["worktree", "list", "--porcelain"])?;
    let mut out = Vec::new();
    let mut current: Option<GitWorktree> = None;

    for line in raw.lines() {
        if line.is_empty() {
            if let Some(wt) = current.take() {
                out.push(wt);
            }
            continue;
        }
        if let Some(p) = line.strip_prefix("worktree ") {
            if let Some(wt) = current.take() {
                out.push(wt);
            }
            current = Some(GitWorktree {
                path: p.trim().to_string(),
                branch: None,
                head: None,
                is_main: out.is_empty(),
            });
        } else if let Some(h) = line.strip_prefix("HEAD ") {
            if let Some(wt) = current.as_mut() {
                wt.head = Some(h.trim().to_string());
            }
        } else if let Some(b) = line.strip_prefix("branch ") {
            if let Some(wt) = current.as_mut() {
                let short = b
                    .trim()
                    .strip_prefix("refs/heads/")
                    .unwrap_or(b.trim())
                    .to_string();
                wt.branch = Some(short);
            }
        }
    }
    if let Some(wt) = current {
        out.push(wt);
    }
    Ok(out)
}

pub fn git_create_worktree_impl(
    workspace: &Path,
    branch: &str,
    target_dir: &Path,
) -> Result<GitWorktree> {
    let branch_clean = branch.trim();
    if branch_clean.is_empty() {
        return Err(UccError::InvalidInput("Branch name cannot be empty".into()));
    }
    let target_s = target_dir.to_string_lossy().to_string();
    let res = run_git(
        workspace,
        &["worktree", "add", "-b", branch_clean, &target_s],
    );
    if res.is_err() {
        // Branch may already exist; fall back to attaching existing branch.
        run_git(workspace, &["worktree", "add", &target_s, branch_clean])?;
    }
    let head = run_git(target_dir, &["rev-parse", "HEAD"])
        .ok()
        .map(|s| s.trim().to_string());
    Ok(GitWorktree {
        path: target_s,
        branch: Some(branch_clean.to_string()),
        head,
        is_main: false,
    })
}

pub fn git_stage_impl(workspace: &Path, paths: &[String]) -> Result<()> {
    if paths.is_empty() {
        run_git(workspace, &["add", "-A"])?;
    } else {
        let mut args = vec!["add", "--"];
        for p in paths {
            args.push(p.as_str());
        }
        run_git(workspace, &args)?;
    }
    Ok(())
}

pub fn git_commit_impl(workspace: &Path, message: &str) -> Result<String> {
    let msg = message.trim();
    if msg.is_empty() {
        return Err(UccError::InvalidInput("Commit message cannot be empty".into()));
    }
    run_git(workspace, &["commit", "-m", msg])?;
    let sha = run_git(workspace, &["rev-parse", "--short", "HEAD"])?;
    Ok(sha.trim().to_string())
}

pub fn git_remove_worktree_impl(workspace: &Path, worktree_path: &Path) -> Result<()> {
    let wt_s = worktree_path.to_string_lossy().to_string();
    let res = run_git(workspace, &["worktree", "remove", &wt_s]);
    if res.is_err() {
        run_git(workspace, &["worktree", "remove", "--force", &wt_s])?;
    }
    let _ = run_git(workspace, &["worktree", "prune"]);
    Ok(())
}

pub fn git_merge_worktree_impl(
    workspace: &Path,
    branch: &str,
    remove_worktree_path: Option<&Path>,
) -> Result<WorktreeMergeResult> {
    let branch_clean = branch.trim();
    if branch_clean.is_empty() {
        return Err(UccError::InvalidInput("Branch name cannot be empty".into()));
    }
    let target_branch = run_git(workspace, &["rev-parse", "--abbrev-ref", "HEAD"])
        .map(|s| s.trim().to_string())
        .unwrap_or_else(|_| "HEAD".to_string());

    let diff_files = run_git(
        workspace,
        &["diff", "--name-only", &format!("{target_branch}...{branch_clean}")],
    )
    .map(|s| s.lines().map(str::trim).filter(|l| !l.is_empty()).map(ToOwned::to_owned).collect::<Vec<_>>())
    .unwrap_or_default();

    let merge_res = run_git(workspace, &["merge", "--no-ff", "--no-edit", branch_clean]);
    match merge_res {
        Ok(msg) => {
            if let Some(wt_path) = remove_worktree_path {
                let _ = git_remove_worktree_impl(workspace, wt_path);
            }
            Ok(WorktreeMergeResult {
                success: true,
                branch: branch_clean.to_string(),
                target_branch,
                message: msg.trim().to_string(),
                conflicts: Vec::new(),
                merged_files: diff_files,
            })
        }
        Err(e) => {
            let conflicts = run_git(workspace, &["diff", "--name-only", "--diff-filter=U"])
                .map(|s| {
                    s.lines()
                        .map(str::trim)
                        .filter(|l| !l.is_empty())
                        .map(ToOwned::to_owned)
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default();
            Ok(WorktreeMergeResult {
                success: false,
                branch: branch_clean.to_string(),
                target_branch,
                message: e.to_string(),
                conflicts,
                merged_files: Vec::new(),
            })
        }
    }
}
