//! Live LSP diagnostics client managing persistent stdio JSON-RPC language servers
//! (`rust-analyzer`, `typescript-language-server`, `pyright-langserver`/`ruff`).

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

use serde_json::{json, Value};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, Command};
use tokio::sync::Mutex;
use ucc_core::{LspDiagnostic, LspServerStatus, Result, UccError};

use crate::checkpoint::{display_rel_path, resolve_workspace_path};

struct LspSpec {
    language: &'static str,
    bin: &'static str,
    args: &'static [&'static str],
    extensions: &'static [&'static str],
}

const LSP_SPECS: &[LspSpec] = &[
    LspSpec {
        language: "rust",
        bin: "rust-analyzer",
        args: &[],
        extensions: &["rs"],
    },
    LspSpec {
        language: "typescript",
        bin: "typescript-language-server",
        args: &["--stdio"],
        extensions: &["ts", "tsx", "js", "jsx", "mts", "cts", "mjs", "cjs"],
    },
    LspSpec {
        language: "python",
        bin: "pyright-langserver",
        args: &["--stdio"],
        extensions: &["py"],
    },
    LspSpec {
        language: "python",
        bin: "ruff",
        args: &["server"],
        extensions: &["py"],
    },
];

struct LspProcess {
    #[allow(dead_code)]
    language: String,
    command: String,
    root_path: PathBuf,
    child: Child,
    stdin: ChildStdin,
    next_id: AtomicU64,
    doc_versions: HashMap<String, i32>,
    open_files: HashSet<String>,
    diagnostics: Arc<Mutex<HashMap<String, Vec<LspDiagnostic>>>>,
}

impl LspProcess {
    async fn send_message(&mut self, msg: &Value) -> Result<()> {
        let body = serde_json::to_string(msg)?;
        let header = format!("Content-Length: {}\r\n\r\n", body.len());
        self.stdin
            .write_all(header.as_bytes())
            .await
            .map_err(|e| UccError::Tool {
                tool: "LSP".into(),
                message: format!("Failed writing LSP header: {e}"),
            })?;
        self.stdin
            .write_all(body.as_bytes())
            .await
            .map_err(|e| UccError::Tool {
                tool: "LSP".into(),
                message: format!("Failed writing LSP body: {e}"),
            })?;
        self.stdin.flush().await.map_err(|e| UccError::Tool {
            tool: "LSP".into(),
            message: format!("Failed flushing LSP stdin: {e}"),
        })?;
        Ok(())
    }

    async fn send_request(&mut self, method: &str, params: Value) -> Result<u64> {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let msg = json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": method,
            "params": params,
        });
        self.send_message(&msg).await?;
        Ok(id)
    }

    async fn send_notification(&mut self, method: &str, params: Value) -> Result<()> {
        let msg = json!({
            "jsonrpc": "2.0",
            "method": method,
            "params": params,
        });
        self.send_message(&msg).await
    }
}

/// Manages per-language LSP stdio servers and caches published diagnostics.
#[derive(Clone, Default)]
pub struct LspManager {
    servers: Arc<Mutex<HashMap<String, LspProcess>>>,
}

impl std::fmt::Debug for LspManager {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LspManager").finish()
    }
}

impl LspManager {
    pub fn new() -> Self {
        Self::default()
    }

    pub async fn status(&self, workspace: &Path) -> Vec<LspServerStatus> {
        let running_map = self.servers.lock().await;
        let mut out = Vec::new();
        let mut seen_langs = HashSet::new();

        for spec in LSP_SPECS {
            if seen_langs.contains(spec.language) {
                continue;
            }
            if let Some(proc_ref) = running_map.get(spec.language) {
                seen_langs.insert(spec.language);
                let diag_count: usize = proc_ref
                    .diagnostics
                    .lock()
                    .await
                    .values()
                    .map(Vec::len)
                    .sum();
                out.push(LspServerStatus {
                    language: spec.language.to_string(),
                    command: proc_ref.command.clone(),
                    running: true,
                    root_path: Some(proc_ref.root_path.to_string_lossy().to_string()),
                    open_files: proc_ref.open_files.len(),
                    diagnostic_count: diag_count,
                    error: None,
                });
                continue;
            }
            if let Some(bin_path) = find_on_path(spec.bin) {
                seen_langs.insert(spec.language);
                out.push(LspServerStatus {
                    language: spec.language.to_string(),
                    command: bin_path.to_string_lossy().to_string(),
                    running: false,
                    root_path: Some(workspace.to_string_lossy().to_string()),
                    open_files: 0,
                    diagnostic_count: 0,
                    error: None,
                });
            }
        }

        // Report missing languages cleanly so the UI can explain why they are inactive.
        for (lang, hint) in [
            ("rust", "rust-analyzer not found on PATH"),
            ("typescript", "typescript-language-server not found on PATH"),
            ("python", "pyright-langserver / ruff not found on PATH"),
        ] {
            if !seen_langs.contains(lang) {
                out.push(LspServerStatus {
                    language: lang.to_string(),
                    command: lang.to_string(),
                    running: false,
                    root_path: Some(workspace.to_string_lossy().to_string()),
                    open_files: 0,
                    diagnostic_count: 0,
                    error: Some(hint.to_string()),
                });
            }
        }
        out
    }

    pub async fn notify_file_changed(
        &self,
        workspace: &Path,
        file_path: &str,
        content: &str,
    ) -> Result<Vec<LspDiagnostic>> {
        let abs = resolve_workspace_path(workspace, file_path)?;
        let rel = display_rel_path(workspace, &abs);
        let ext = abs
            .extension()
            .and_then(|s| s.to_str())
            .map(|s| s.to_ascii_lowercase())
            .unwrap_or_default();

        let Some(spec) = LSP_SPECS
            .iter()
            .find(|s| s.extensions.contains(&ext.as_str()) && find_on_path(s.bin).is_some())
        else {
            return Ok(Vec::new());
        };

        let uri = path_to_file_uri(&abs);
        let lang_id = lsp_language_id(&ext);

        let diag_map = {
            let mut map = self.servers.lock().await;
            let needs_spawn = match map.get(spec.language) {
                Some(p) => p.root_path != workspace,
                None => true,
            };
            if needs_spawn {
                if let Some(mut old) = map.remove(spec.language) {
                    let _ = old.child.kill().await;
                }
                let spawned = self.spawn_server(spec, workspace).await?;
                map.insert(spec.language.to_string(), spawned);
            }
            let proc_ref = map.get_mut(spec.language).unwrap();
            let ver = proc_ref.doc_versions.entry(rel.clone()).or_insert(0);
            *ver += 1;
            let version = *ver;
            if proc_ref.open_files.insert(rel.clone()) {
                proc_ref
                    .send_notification(
                        "textDocument/didOpen",
                        json!({
                            "textDocument": {
                                "uri": uri,
                                "languageId": lang_id,
                                "version": version,
                                "text": content,
                            }
                        }),
                    )
                    .await?;
            } else {
                proc_ref
                    .send_notification(
                        "textDocument/didChange",
                        json!({
                            "textDocument": { "uri": uri, "version": version },
                            "contentChanges": [{ "text": content }],
                        }),
                    )
                    .await?;
            }
            proc_ref.diagnostics.clone()
        };

        // Wait briefly for publishDiagnostics to arrive.
        tokio::time::sleep(Duration::from_millis(450)).await;
        let guard = diag_map.lock().await;
        Ok(guard.get(&rel).cloned().unwrap_or_default())
    }

    pub async fn diagnostics(&self, workspace: &Path, file_path: Option<&str>) -> Vec<LspDiagnostic> {
        let map = self.servers.lock().await;
        let filter = file_path.map(|p| {
            resolve_workspace_path(workspace, p)
                .map(|abs| display_rel_path(workspace, &abs))
                .unwrap_or_else(|_| p.replace('\\', "/"))
        });
        let mut out = Vec::new();
        for proc_ref in map.values() {
            if proc_ref.root_path != workspace {
                continue;
            }
            let diags = proc_ref.diagnostics.lock().await;
            if let Some(ref rel) = filter {
                if let Some(list) = diags.get(rel) {
                    out.extend(list.iter().cloned());
                }
            } else {
                for list in diags.values() {
                    out.extend(list.iter().cloned());
                }
            }
        }
        out
    }

    pub async fn shutdown_all(&self) {
        let mut map = self.servers.lock().await;
        for (_, mut proc_ref) in map.drain() {
            let _ = proc_ref.send_request("shutdown", Value::Null).await;
            let _ = proc_ref.send_notification("exit", Value::Null).await;
            let _ = proc_ref.child.kill().await;
        }
    }

    async fn spawn_server(&self, spec: &LspSpec, workspace: &Path) -> Result<LspProcess> {
        let bin = find_on_path(spec.bin).ok_or_else(|| {
            UccError::NotFound(format!("LSP binary '{}' not found on PATH", spec.bin))
        })?;
        let mut cmd = Command::new(&bin);
        cmd.args(spec.args)
            .current_dir(workspace)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true);
        #[cfg(windows)]
        {
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            cmd.creation_flags(CREATE_NO_WINDOW);
        }

        let mut child = cmd.spawn().map_err(|e| UccError::Tool {
            tool: "LSP".into(),
            message: format!("Failed to spawn '{}': {e}", spec.bin),
        })?;
        let stdin = child.stdin.take().ok_or_else(|| UccError::Tool {
            tool: "LSP".into(),
            message: "Failed to capture LSP stdin".into(),
        })?;
        let stdout = child.stdout.take().ok_or_else(|| UccError::Tool {
            tool: "LSP".into(),
            message: "Failed to capture LSP stdout".into(),
        })?;

        let diagnostics: Arc<Mutex<HashMap<String, Vec<LspDiagnostic>>>> =
            Arc::new(Mutex::new(HashMap::new()));
        let diag_clone = diagnostics.clone();
        let ws_clone = workspace.to_path_buf();

        // Background stdout reader for Content-Length framed JSON-RPC messages.
        tokio::spawn(async move {
            let mut reader = BufReader::new(stdout);
            loop {
                let Some(msg) = read_lsp_message(&mut reader).await else {
                    break;
                };
                if msg.get("method").and_then(Value::as_str)
                    == Some("textDocument/publishDiagnostics")
                {
                    if let Some(params) = msg.get("params") {
                        if let Some((rel, list)) = parse_publish_diagnostics(&ws_clone, params) {
                            diag_clone.lock().await.insert(rel, list);
                        }
                    }
                }
            }
        });

        let mut proc = LspProcess {
            language: spec.language.to_string(),
            command: format!("{} {}", bin.to_string_lossy(), spec.args.join(" "))
                .trim()
                .to_string(),
            root_path: workspace.to_path_buf(),
            child,
            stdin,
            next_id: AtomicU64::new(1),
            doc_versions: HashMap::new(),
            open_files: HashSet::new(),
            diagnostics,
        };

        let root_uri = path_to_file_uri(workspace);
        let _ = proc
            .send_request(
                "initialize",
                json!({
                    "processId": std::process::id(),
                    "rootUri": root_uri,
                    "capabilities": {
                        "textDocument": {
                            "publishDiagnostics": { "relatedInformation": false }
                        }
                    }
                }),
            )
            .await?;
        let _ = proc.send_notification("initialized", json!({})).await;

        Ok(proc)
    }
}

async fn read_lsp_message<R: tokio::io::AsyncRead + Unpin>(
    reader: &mut BufReader<R>,
) -> Option<Value> {
    let mut content_length: Option<usize> = None;
    let mut line = String::new();
    loop {
        line.clear();
        let n = reader.read_line(&mut line).await.ok()?;
        if n == 0 {
            return None;
        }
        let trimmed = line.trim();
        if trimmed.is_empty() {
            break;
        }
        if let Some((k, v)) = trimmed.split_once(':') {
            if k.trim().eq_ignore_ascii_case("content-length") {
                content_length = v.trim().parse().ok();
            }
        }
    }
    let len = content_length?;
    let mut buf = vec![0u8; len];
    reader.read_exact(&mut buf).await.ok()?;
    serde_json::from_slice(&buf).ok()
}

pub fn parse_publish_diagnostics(
    workspace: &Path,
    params: &Value,
) -> Option<(String, Vec<LspDiagnostic>)> {
    let uri = params.get("uri")?.as_str()?;
    let path = file_uri_to_path(uri);
    let rel = display_rel_path(workspace, &path);
    let arr = params.get("diagnostics")?.as_array()?;
    let mut out = Vec::new();
    for item in arr {
        let range_start = item.get("range").and_then(|r| r.get("start"));
        let line = range_start
            .and_then(|s| s.get("line"))
            .and_then(Value::as_u64)
            .map(|l| (l + 1) as u32)
            .unwrap_or(1);
        let column = range_start
            .and_then(|s| s.get("character"))
            .and_then(Value::as_u64)
            .map(|c| (c + 1) as u32)
            .unwrap_or(1);
        let severity = match item.get("severity").and_then(Value::as_u64).unwrap_or(1) {
            1 => "error",
            2 => "warning",
            3 => "info",
            _ => "hint",
        }
        .to_string();
        let message = item
            .get("message")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let code = item.get("code").map(|c| match c {
            Value::String(s) => s.clone(),
            other => other.to_string(),
        });
        let source = item
            .get("source")
            .and_then(Value::as_str)
            .map(ToOwned::to_owned);
        out.push(LspDiagnostic {
            file_path: rel.clone(),
            line,
            column,
            severity,
            message,
            code,
            source,
        });
    }
    Some((rel, out))
}

fn lsp_language_id(ext: &str) -> &'static str {
    match ext {
        "rs" => "rust",
        "ts" | "mts" | "cts" => "typescript",
        "tsx" => "typescriptreact",
        "js" | "mjs" | "cjs" => "javascript",
        "jsx" => "javascriptreact",
        "py" => "python",
        _ => "plaintext",
    }
}

fn path_to_file_uri(path: &Path) -> String {
    let s = path.to_string_lossy();
    let stripped = s.strip_prefix(r"\\?\").unwrap_or(&s);
    let forward = stripped.replace('\\', "/");
    if forward.starts_with('/') {
        format!("file://{forward}")
    } else {
        format!("file:///{forward}")
    }
}

fn file_uri_to_path(uri: &str) -> PathBuf {
    let rest = uri.strip_prefix("file:///").or_else(|| uri.strip_prefix("file://")).unwrap_or(uri);
    let decoded = rest.replace("%3A", ":").replace("%3a", ":").replace("%20", " ");
    #[cfg(windows)]
    {
        PathBuf::from(decoded.replace('/', "\\"))
    }
    #[cfg(not(windows))]
    {
        PathBuf::from(format!("/{decoded}"))
    }
}

fn find_on_path(bin: &str) -> Option<PathBuf> {
    let candidates: Vec<String> = if cfg!(windows) {
        vec![format!("{bin}.exe"), format!("{bin}.cmd"), bin.to_string()]
    } else {
        vec![bin.to_string()]
    };
    let path_var = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path_var) {
        for c in &candidates {
            let p = dir.join(c);
            if p.is_file() {
                return Some(p);
            }
        }
    }
    None
}
