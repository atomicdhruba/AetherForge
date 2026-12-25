//! Shell execution tool (`Bash`), Windows Job Object tree cleanup, sandbox modes (`JobObject`/`Docker`/`Wsl`),
//! RTK-style shell output compression, and managed `BackgroundTaskManager`.

use std::collections::HashMap;
use std::path::Path;
use std::process::Stdio;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use chrono::Utc;
use regex::Regex;
use serde_json::Value;
use tokio::io::AsyncReadExt;
use tokio::process::Command;
use tokio::sync::oneshot;
use ucc_core::{
    BackgroundTaskInfo, BackgroundTaskOutput, BackgroundTaskStatus, Result, SandboxMode,
    UccError,
};
use uuid::Uuid;

use crate::ToolExecutionOutput;

const DEFAULT_TIMEOUT_MS: u64 = 120_000;
const MAX_OUTPUT_CHARS: usize = 30_000;
const MAX_BG_BUFFER_BYTES: usize = 256 * 1024;

// ============================================================================
// Windows Job Object wrapper (kills entire child process tree on close/drop)
// ============================================================================

#[cfg(windows)]
pub struct WinJobGuard {
    handle: windows_sys::Win32::Foundation::HANDLE,
}

#[cfg(windows)]
unsafe impl Send for WinJobGuard {}
#[cfg(windows)]
unsafe impl Sync for WinJobGuard {}

#[cfg(windows)]
impl WinJobGuard {
    pub fn create_kill_on_close() -> Option<Self> {
        use windows_sys::Win32::System::JobObjects::{
            JobObjectExtendedLimitInformation, SetInformationJobObject,
            JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
        };
        #[link(name = "kernel32")]
        extern "system" {
            fn CreateJobObjectW(
                lp_job_attributes: *const std::ffi::c_void,
                lp_name: *const u16,
            ) -> windows_sys::Win32::Foundation::HANDLE;
        }
        unsafe {
            let handle = CreateJobObjectW(std::ptr::null(), std::ptr::null());
            if handle.is_null() {
                return None;
            }
            let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
            info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            let ok = SetInformationJobObject(
                handle,
                JobObjectExtendedLimitInformation,
                &info as *const _ as *const std::ffi::c_void,
                std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            );
            if ok == 0 {
                windows_sys::Win32::Foundation::CloseHandle(handle);
                return None;
            }
            Some(Self { handle })
        }
    }

    pub fn assign_pid(&self, pid: u32) -> bool {
        use windows_sys::Win32::Foundation::CloseHandle;
        use windows_sys::Win32::System::JobObjects::AssignProcessToJobObject;
        use windows_sys::Win32::System::Threading::{
            OpenProcess, PROCESS_SET_QUOTA, PROCESS_TERMINATE,
        };
        unsafe {
            let proc_handle = OpenProcess(PROCESS_SET_QUOTA | PROCESS_TERMINATE, 0, pid);
            if proc_handle.is_null() {
                return false;
            }
            let ok = AssignProcessToJobObject(self.handle, proc_handle);
            CloseHandle(proc_handle);
            ok != 0
        }
    }
}

#[cfg(windows)]
impl Drop for WinJobGuard {
    fn drop(&mut self) {
        unsafe {
            windows_sys::Win32::Foundation::CloseHandle(self.handle);
        }
    }
}

// ============================================================================
// RTK-style shell output compressor
// ============================================================================

fn ansi_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"\x1b\[[0-9;?]*[a-zA-Z]|\x1b\][^\x07]*\x07").unwrap())
}

fn progress_line_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"^\s*(Compiling|Downloading|Downloaded|Updating|Fetching|Checking|Locking|Adding)\s+\S+").unwrap()
    })
}

/// Condense verbose build/CLI output (RTK-style): strips ANSI escapes, normalizes CR spinners,
/// and collapses repetitive `Compiling`/`Downloading` lines while keeping errors, warnings, and summaries.
pub fn compress_shell_output(raw: &str) -> String {
    let stripped = ansi_regex().replace_all(raw, "");
    let prog_re = progress_line_regex();

    let mut out: Vec<String> = Vec::new();
    let mut collapsed_progress = 0usize;
    let mut last_progress_verb = String::new();

    let flush_progress = |out: &mut Vec<String>, count: &mut usize, verb: &mut String| {
        if *count > 2 {
            out.push(format!("  ... ({} more {} lines condensed)", *count, verb));
        }
        *count = 0;
        verb.clear();
    };

    for raw_line in stripped.split('\n') {
        // Handle carriage-return spinner overwrites: keep only the final segment.
        let line = raw_line
            .rsplit('\r')
            .find(|s| !s.trim().is_empty())
            .unwrap_or(raw_line.trim_end_matches('\r'));

        let trimmed = line.trim();
        let lower = trimmed.to_ascii_lowercase();
        let is_important = lower.contains("error")
            || lower.contains("warn")
            || lower.contains("failed")
            || lower.contains("panic")
            || lower.contains("exception")
            || lower.starts_with("test result:");

        if !is_important {
            if let Some(cap) = prog_re.captures(line) {
                let verb = cap.get(1).map(|m| m.as_str()).unwrap_or("progress");
                if collapsed_progress == 0 || last_progress_verb != verb {
                    if collapsed_progress > 2 {
                        flush_progress(&mut out, &mut collapsed_progress, &mut last_progress_verb);
                    }
                    out.push(line.to_string());
                    last_progress_verb = verb.to_string();
                    collapsed_progress = 1;
                } else {
                    collapsed_progress += 1;
                    if collapsed_progress == 2 {
                        // keep second only if total ends at 2; wait until flush
                    }
                }
                continue;
            }
        }

        if collapsed_progress > 0 {
            flush_progress(&mut out, &mut collapsed_progress, &mut last_progress_verb);
        }
        // Collapse consecutive blank lines.
        if trimmed.is_empty() && out.last().map(|l| l.trim().is_empty()).unwrap_or(false) {
            continue;
        }
        out.push(line.to_string());
    }
    if collapsed_progress > 0 {
        flush_progress(&mut out, &mut collapsed_progress, &mut last_progress_verb);
    }

    out.join("\n")
}

// ============================================================================
// Foreground Bash execution with sandbox modes & Job Object cleanup
// ============================================================================

/// Execute a command in `workspace` with default JobObject isolation and shell compression.
pub async fn exec_bash(workspace: &Path, input: &Value) -> Result<ToolExecutionOutput> {
    exec_bash_with_options(workspace, input, None, true).await
}

pub async fn exec_bash_with_options(
    workspace: &Path,
    input: &Value,
    sandbox_mode: Option<SandboxMode>,
    compress_shell: bool,
) -> Result<ToolExecutionOutput> {
    let command = input
        .get("command")
        .and_then(Value::as_str)
        .ok_or_else(|| UccError::Tool {
            tool: "Bash".into(),
            message: "Missing required string parameter 'command'".into(),
        })?;
    let timeout_ms = input
        .get("timeout_ms")
        .or_else(|| input.get("timeout"))
        .and_then(Value::as_u64)
        .unwrap_or(DEFAULT_TIMEOUT_MS)
        .clamp(1_000, 600_000);
    let shell_kind = input
        .get("shell")
        .and_then(Value::as_str)
        .unwrap_or("default");

    let mut cmd = build_shell_command(workspace, shell_kind, command, sandbox_mode);
    cmd.stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);

    #[cfg(windows)]
    {
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }

    let child = cmd.spawn().map_err(|e| UccError::Tool {
        tool: "Bash".into(),
        message: format!("Failed to spawn shell: {e}"),
    })?;

    // Hold the Windows Job Object guard until the command finishes or times out.
    #[cfg(windows)]
    let _job_guard = WinJobGuard::create_kill_on_close().inspect(|job| {
        if let Some(pid) = child.id() {
            let _ = job.assign_pid(pid);
        }
    });

    let output = match tokio::time::timeout(
        Duration::from_millis(timeout_ms),
        child.wait_with_output(),
    )
    .await
    {
        Ok(Ok(out)) => out,
        Ok(Err(e)) => {
            return Err(UccError::Tool {
                tool: "Bash".into(),
                message: format!("Failed waiting for command: {e}"),
            });
        }
        Err(_) => {
            // `_job_guard` drops here, killing the entire child process tree on Windows.
            return Ok(ToolExecutionOutput {
                content: format!("Error: Command timed out after {timeout_ms}ms"),
                is_error: true,
                diff: None,
                images: Vec::new(),
            });
        }
    };

    let stdout_raw = String::from_utf8_lossy(&output.stdout);
    let stderr_raw = String::from_utf8_lossy(&output.stderr);
    let stdout = if compress_shell {
        compress_shell_output(&stdout_raw)
    } else {
        stdout_raw.to_string()
    };
    let stderr = if compress_shell {
        compress_shell_output(&stderr_raw)
    } else {
        stderr_raw.to_string()
    };
    let code = output.status.code().unwrap_or(-1);

    let mut combined = String::new();
    if !stdout.is_empty() {
        combined.push_str(&stdout);
    }
    if !stderr.is_empty() {
        if !combined.is_empty() && !combined.ends_with('\n') {
            combined.push('\n');
        }
        combined.push_str("[stderr]\n");
        combined.push_str(&stderr);
    }
    if combined.trim().is_empty() {
        combined = format!("(exit code {code}, no output)");
    } else if code != 0 {
        if !combined.ends_with('\n') {
            combined.push('\n');
        }
        combined.push_str(&format!("[exit code {code}]"));
    }

    if combined.chars().count() > MAX_OUTPUT_CHARS {
        let tail_chars: Vec<char> = combined.chars().collect();
        let head: String = tail_chars.iter().take(MAX_OUTPUT_CHARS / 2).collect();
        let tail_start = tail_chars.len().saturating_sub(MAX_OUTPUT_CHARS / 2);
        let tail: String = tail_chars[tail_start..].iter().collect();
        combined = format!(
            "{head}\n\n... [output truncated, {} total chars] ...\n\n{tail}",
            tail_chars.len()
        );
    }

    Ok(ToolExecutionOutput {
        content: combined,
        is_error: !output.status.success(),
        diff: None,
        images: Vec::new(),
    })
}

fn build_shell_command(
    workspace: &Path,
    shell_kind: &str,
    command: &str,
    sandbox_mode: Option<SandboxMode>,
) -> Command {
    match sandbox_mode {
        Some(SandboxMode::Docker) => {
            let mut c = Command::new("docker");
            let ws_mount = format!("{}:/workspace", workspace.to_string_lossy());
            c.args([
                "run",
                "--rm",
                "-v",
                &ws_mount,
                "-w",
                "/workspace",
                "alpine",
                "sh",
                "-c",
                command,
            ]);
            c
        }
        Some(SandboxMode::Wsl) => {
            let mut c = Command::new("wsl");
            c.args([
                "--cd",
                &workspace.to_string_lossy(),
                "bash",
                "-lc",
                command,
            ]);
            c
        }
        _ => {
            #[cfg(windows)]
            {
                let mut c = if shell_kind.eq_ignore_ascii_case("cmd") {
                    let mut c = Command::new("cmd.exe");
                    c.args(["/C", command]);
                    c
                } else {
                    let mut c = Command::new("powershell.exe");
                    c.args([
                        "-NoLogo",
                        "-NoProfile",
                        "-NonInteractive",
                        "-Command",
                        command,
                    ]);
                    c
                };
                c.current_dir(workspace);
                c
            }
            #[cfg(not(windows))]
            {
                let _ = shell_kind;
                let mut c = Command::new("sh");
                c.args(["-lc", command]);
                c.current_dir(workspace);
                c
            }
        }
    }
}

// ============================================================================
// Background Task Manager
// ============================================================================

struct BgEntry {
    info: BackgroundTaskInfo,
    stdout: String,
    stderr: String,
    truncated: bool,
    kill_tx: Option<oneshot::Sender<()>>,
}

#[derive(Clone, Default)]
pub struct BackgroundTaskManager {
    tasks: Arc<Mutex<HashMap<String, BgEntry>>>,
}

impl std::fmt::Debug for BackgroundTaskManager {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("BackgroundTaskManager").finish()
    }
}

impl BackgroundTaskManager {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn start(
        &self,
        session_id: String,
        workspace: &Path,
        command: String,
        shell_kind: Option<String>,
        on_update: Option<Arc<dyn Fn(BackgroundTaskInfo) + Send + Sync>>,
    ) -> Result<BackgroundTaskInfo> {
        let id = Uuid::new_v4().to_string();
        let cwd = workspace.to_string_lossy().to_string();
        let info = BackgroundTaskInfo {
            id: id.clone(),
            session_id,
            command: command.clone(),
            cwd: cwd.clone(),
            status: BackgroundTaskStatus::Running,
            exit_code: None,
            output_bytes: 0,
            started_at: Utc::now().to_rfc3339(),
            ended_at: None,
        };

        let (kill_tx, mut kill_rx) = oneshot::channel::<()>();
        {
            let mut map = self
                .tasks
                .lock()
                .map_err(|_| UccError::Internal("Background task lock poisoned".into()))?;
            map.insert(
                id.clone(),
                BgEntry {
                    info: info.clone(),
                    stdout: String::new(),
                    stderr: String::new(),
                    truncated: false,
                    kill_tx: Some(kill_tx),
                },
            );
        }

        if let Some(ref cb) = on_update {
            cb(info.clone());
        }

        let tasks_ref = self.tasks.clone();
        let ws_buf = workspace.to_path_buf();
        let shell_s = shell_kind.unwrap_or_else(|| "default".to_string());
        let task_id = id.clone();

        tokio::spawn(async move {
            let mut cmd = build_shell_command(&ws_buf, &shell_s, &command, None);
            cmd.stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .kill_on_drop(true);
            #[cfg(windows)]
            {
                const CREATE_NO_WINDOW: u32 = 0x0800_0000;
                cmd.creation_flags(CREATE_NO_WINDOW);
            }

            let mut child = match cmd.spawn() {
                Ok(c) => c,
                Err(e) => {
                    if let Ok(mut map) = tasks_ref.lock() {
                        if let Some(entry) = map.get_mut(&task_id) {
                            entry.stderr.push_str(&format!("Failed to spawn: {e}\n"));
                            entry.info.status = BackgroundTaskStatus::Failed;
                            entry.info.ended_at = Some(Utc::now().to_rfc3339());
                            entry.kill_tx = None;
                            if let Some(ref cb) = on_update {
                                cb(entry.info.clone());
                            }
                        }
                    }
                    return;
                }
            };

            #[cfg(windows)]
            let job_guard = WinJobGuard::create_kill_on_close().inspect(|job| {
                if let Some(pid) = child.id() {
                    let _ = job.assign_pid(pid);
                }
            });

            // Stream stdout & stderr into bounded buffers.
            let mut stdout_opt = child.stdout.take();
            let mut stderr_opt = child.stderr.take();
            let t_out = tasks_ref.clone();
            let id_out = task_id.clone();
            let stdout_task = tokio::spawn(async move {
                if let Some(mut r) = stdout_opt.take() {
                    let mut buf = [0u8; 4096];
                    while let Ok(n) = r.read(&mut buf).await {
                        if n == 0 {
                            break;
                        }
                        let chunk = String::from_utf8_lossy(&buf[..n]);
                        if let Ok(mut map) = t_out.lock() {
                            if let Some(entry) = map.get_mut(&id_out) {
                                append_bounded(&mut entry.stdout, &chunk, &mut entry.truncated);
                                entry.info.output_bytes += n as u64;
                            }
                        }
                    }
                }
            });

            let t_err = tasks_ref.clone();
            let id_err = task_id.clone();
            let stderr_task = tokio::spawn(async move {
                if let Some(mut r) = stderr_opt.take() {
                    let mut buf = [0u8; 4096];
                    while let Ok(n) = r.read(&mut buf).await {
                        if n == 0 {
                            break;
                        }
                        let chunk = String::from_utf8_lossy(&buf[..n]);
                        if let Ok(mut map) = t_err.lock() {
                            if let Some(entry) = map.get_mut(&id_err) {
                                append_bounded(&mut entry.stderr, &chunk, &mut entry.truncated);
                                entry.info.output_bytes += n as u64;
                            }
                        }
                    }
                }
            });

            let mut killed = false;
            let exit_code: Option<i32> = tokio::select! {
                res = child.wait() => res.ok().and_then(|s| s.code()),
                _ = &mut kill_rx => {
                    killed = true;
                    let _ = child.kill().await;
                    None
                }
            };

            #[cfg(windows)]
            drop(job_guard);

            let _ = stdout_task.await;
            let _ = stderr_task.await;

            if let Ok(mut map) = tasks_ref.lock() {
                if let Some(entry) = map.get_mut(&task_id) {
                    entry.info.exit_code = exit_code;
                    entry.info.ended_at = Some(Utc::now().to_rfc3339());
                    entry.kill_tx = None;
                    entry.info.status = if killed {
                        BackgroundTaskStatus::Killed
                    } else if exit_code == Some(0) {
                        BackgroundTaskStatus::Completed
                    } else {
                        BackgroundTaskStatus::Failed
                    };
                    if let Some(ref cb) = on_update {
                        cb(entry.info.clone());
                    }
                }
            }
        });

        Ok(info)
    }

    pub fn output(&self, task_id: &str) -> Result<BackgroundTaskOutput> {
        let map = self
            .tasks
            .lock()
            .map_err(|_| UccError::Internal("Background task lock poisoned".into()))?;
        let entry = map
            .get(task_id)
            .ok_or_else(|| UccError::NotFound(format!("Background task {task_id}")))?;
        Ok(BackgroundTaskOutput {
            task: entry.info.clone(),
            stdout: entry.stdout.clone(),
            stderr: entry.stderr.clone(),
            truncated: entry.truncated,
        })
    }

    pub fn list(&self, session_id: Option<&str>) -> Vec<BackgroundTaskInfo> {
        self.tasks
            .lock()
            .map(|map| {
                map.values()
                    .filter(|e| session_id.map(|s| e.info.session_id == s).unwrap_or(true))
                    .map(|e| e.info.clone())
                    .collect()
            })
            .unwrap_or_default()
    }

    pub fn kill(&self, task_id: &str) -> Result<BackgroundTaskInfo> {
        let mut map = self
            .tasks
            .lock()
            .map_err(|_| UccError::Internal("Background task lock poisoned".into()))?;
        let entry = map
            .get_mut(task_id)
            .ok_or_else(|| UccError::NotFound(format!("Background task {task_id}")))?;
        if let Some(tx) = entry.kill_tx.take() {
            let _ = tx.send(());
            entry.info.status = BackgroundTaskStatus::Killed;
            entry.info.ended_at = Some(Utc::now().to_rfc3339());
        }
        Ok(entry.info.clone())
    }
}

fn append_bounded(buf: &mut String, chunk: &str, truncated: &mut bool) {
    buf.push_str(chunk);
    if buf.len() > MAX_BG_BUFFER_BYTES {
        *truncated = true;
        let cut = buf.len() - MAX_BG_BUFFER_BYTES;
        let mut safe_cut = cut;
        while safe_cut < buf.len() && !buf.is_char_boundary(safe_cut) {
            safe_cut += 1;
        }
        buf.drain(..safe_cut);
    }
}
