//! ConPTY / PTY multi-terminal session manager backed by `portable-pty`.

use std::collections::HashMap;
use std::io::{Read, Write};
use std::sync::{Arc, Mutex};
use std::thread;

use chrono::Utc;
use portable_pty::{native_pty_system, ChildKiller, CommandBuilder, MasterPty, PtySize};
use ucc_core::{
    PtyCreateRequest, PtyExitEvent, PtyOutputEvent, PtyResizeRequest, PtySessionInfo,
    PtyWriteRequest, Result, UccError,
};
use uuid::Uuid;

struct PtyEntry {
    info: PtySessionInfo,
    master: Box<dyn MasterPty + Send>,
    writer: Box<dyn Write + Send>,
    killer: Box<dyn ChildKiller + Send + Sync>,
}

/// Thread-safe registry of live interactive ConPTY sessions.
#[derive(Clone, Default)]
pub struct PtyManager {
    sessions: Arc<Mutex<HashMap<String, PtyEntry>>>,
}

impl std::fmt::Debug for PtyManager {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let count = self.sessions.lock().map(|m| m.len()).unwrap_or(0);
        f.debug_struct("PtyManager")
            .field("active_sessions", &count)
            .finish()
    }
}

impl PtyManager {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn create(
        &self,
        req: PtyCreateRequest,
        on_output: Arc<dyn Fn(PtyOutputEvent) + Send + Sync>,
        on_exit: Arc<dyn Fn(PtyExitEvent) + Send + Sync>,
    ) -> Result<PtySessionInfo> {
        let pty_system = native_pty_system();
        let cols = req.cols.max(20);
        let rows = req.rows.max(5);
        let pair = pty_system
            .openpty(PtySize {
                rows,
                cols,
                pixel_width: 0,
                pixel_height: 0,
            })
            .map_err(|e| UccError::Pty(format!("Failed to open PTY: {e}")))?;

        let shell = req.shell.clone().unwrap_or_else(default_shell);
        let mut cmd = CommandBuilder::new(&shell);
        if !req.cwd.is_empty() {
            cmd.cwd(&req.cwd);
        }
        #[cfg(windows)]
        if shell.to_ascii_lowercase().contains("powershell") {
            cmd.arg("-NoLogo");
        }
        for (k, v) in &req.env {
            cmd.env(k, v);
        }

        let mut child = pair
            .slave
            .spawn_command(cmd)
            .map_err(|e| UccError::Pty(format!("Failed to spawn '{shell}': {e}")))?;
        let killer = child.clone_killer();
        drop(pair.slave);

        let mut reader = pair
            .master
            .try_clone_reader()
            .map_err(|e| UccError::Pty(format!("Failed to clone PTY reader: {e}")))?;
        let writer = pair
            .master
            .take_writer()
            .map_err(|e| UccError::Pty(format!("Failed to open PTY writer: {e}")))?;

        let id = Uuid::new_v4().to_string();
        let info = PtySessionInfo {
            id: id.clone(),
            title: req.title.unwrap_or_else(|| shell_display_name(&shell)),
            shell,
            cwd: req.cwd,
            cols,
            rows,
            alive: true,
            created_at: Utc::now().to_rfc3339(),
        };

        {
            let mut map = self
                .sessions
                .lock()
                .map_err(|_| UccError::Pty("PTY lock poisoned".into()))?;
            map.insert(
                id.clone(),
                PtyEntry {
                    info: info.clone(),
                    master: pair.master,
                    writer,
                    killer,
                },
            );
        }

        // Background stdout reader thread.
        let out_id = id.clone();
        thread::spawn(move || {
            let mut buf = [0u8; 8192];
            loop {
                match reader.read(&mut buf) {
                    Ok(0) => break,
                    Ok(n) => {
                        let data = String::from_utf8_lossy(&buf[..n]).to_string();
                        on_output(PtyOutputEvent {
                            id: out_id.clone(),
                            data,
                        });
                    }
                    Err(_) => break,
                }
            }
        });

        // Background exit watcher thread.
        let sessions_ref = self.sessions.clone();
        let exit_id = id;
        thread::spawn(move || {
            let exit_code = child.wait().ok().map(|s| s.exit_code());
            if let Ok(mut map) = sessions_ref.lock() {
                if let Some(entry) = map.get_mut(&exit_id) {
                    entry.info.alive = false;
                }
            }
            on_exit(PtyExitEvent {
                id: exit_id,
                exit_code,
            });
        });

        Ok(info)
    }

    pub fn write(&self, req: &PtyWriteRequest) -> Result<()> {
        let mut map = self
            .sessions
            .lock()
            .map_err(|_| UccError::Pty("PTY lock poisoned".into()))?;
        let entry = map
            .get_mut(&req.id)
            .ok_or_else(|| UccError::NotFound(format!("PTY session {}", req.id)))?;
        entry
            .writer
            .write_all(req.data.as_bytes())
            .map_err(|e| UccError::Pty(format!("PTY write failed: {e}")))?;
        entry
            .writer
            .flush()
            .map_err(|e| UccError::Pty(format!("PTY flush failed: {e}")))?;
        Ok(())
    }

    pub fn resize(&self, req: &PtyResizeRequest) -> Result<()> {
        let mut map = self
            .sessions
            .lock()
            .map_err(|_| UccError::Pty("PTY lock poisoned".into()))?;
        let entry = map
            .get_mut(&req.id)
            .ok_or_else(|| UccError::NotFound(format!("PTY session {}", req.id)))?;
        let cols = req.cols.max(20);
        let rows = req.rows.max(5);
        entry
            .master
            .resize(PtySize {
                rows,
                cols,
                pixel_width: 0,
                pixel_height: 0,
            })
            .map_err(|e| UccError::Pty(format!("PTY resize failed: {e}")))?;
        entry.info.cols = cols;
        entry.info.rows = rows;
        Ok(())
    }

    pub fn list(&self) -> Vec<PtySessionInfo> {
        self.sessions
            .lock()
            .map(|map| map.values().map(|e| e.info.clone()).collect())
            .unwrap_or_default()
    }

    pub fn kill(&self, id: &str) -> Result<()> {
        let mut map = self
            .sessions
            .lock()
            .map_err(|_| UccError::Pty("PTY lock poisoned".into()))?;
        let mut entry = map
            .remove(id)
            .ok_or_else(|| UccError::NotFound(format!("PTY session {id}")))?;
        let _ = entry.killer.kill();
        Ok(())
    }
}

fn default_shell() -> String {
    #[cfg(windows)]
    {
        "powershell.exe".to_string()
    }
    #[cfg(not(windows))]
    {
        std::env::var("SHELL").unwrap_or_else(|_| "/bin/sh".to_string())
    }
}

fn shell_display_name(shell: &str) -> String {
    let lower = shell.to_ascii_lowercase();
    if lower.contains("powershell") || lower.contains("pwsh") {
        "PowerShell".to_string()
    } else if lower.contains("cmd") {
        "Command Prompt".to_string()
    } else if lower.contains("fcc-claude") {
        "fcc-claude".to_string()
    } else if lower.contains("claude") {
        "Claude CLI".to_string()
    } else {
        std::path::Path::new(shell)
            .file_name()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_else(|| "Terminal".to_string())
    }
}
