//! MCP Host Client supporting Stdio (newline-delimited JSON-RPC 2.0) and HTTP/SSE (e.g. FreeLLMAPI `/mcp`).

use std::collections::HashMap;
use std::path::Path;
use std::process::Stdio;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

use serde_json::{json, Value};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, ChildStdout, Command};
use tokio::sync::Mutex;
use ucc_core::{
    McpConnectionState, McpPromptArgument, McpPromptInfo, McpPromptResult, McpResourceInfo,
    McpResourceReadResult, McpServerConfig, McpServerStatus, McpToolCallRequest, McpToolCallResult,
    McpToolInfo, McpTransport, Result, UccError,
};

struct StdioConn {
    child: Child,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
    next_id: AtomicU64,
}

impl StdioConn {
    async fn rpc(&mut self, server: &str, method: &str, params: Value) -> Result<Value> {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let req = json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": method,
            "params": params,
        });
        let line = format!("{}\n", serde_json::to_string(&req)?);
        self.stdin
            .write_all(line.as_bytes())
            .await
            .map_err(|e| UccError::Mcp {
                server: server.into(),
                message: format!("Stdio write failed: {e}"),
            })?;
        self.stdin.flush().await.map_err(|e| UccError::Mcp {
            server: server.into(),
            message: format!("Stdio flush failed: {e}"),
        })?;

        let deadline = tokio::time::Instant::now() + Duration::from_secs(30);
        let mut buf = String::new();
        loop {
            buf.clear();
            let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
            if remaining.is_zero() {
                return Err(UccError::Mcp {
                    server: server.into(),
                    message: format!("Timed out waiting for response to {method}"),
                });
            }
            let n = tokio::time::timeout(remaining, self.stdout.read_line(&mut buf))
                .await
                .map_err(|_| UccError::Mcp {
                    server: server.into(),
                    message: format!("Timed out reading response to {method}"),
                })?
                .map_err(|e| UccError::Mcp {
                    server: server.into(),
                    message: format!("Stdio read failed: {e}"),
                })?;
            if n == 0 {
                return Err(UccError::Mcp {
                    server: server.into(),
                    message: "MCP server closed stdout unexpectedly".into(),
                });
            }
            let trimmed = buf.trim();
            if trimmed.is_empty() {
                continue;
            }
            let msg: Value = match serde_json::from_str(trimmed) {
                Ok(v) => v,
                Err(_) => continue,
            };
            if msg.get("id").and_then(Value::as_u64) == Some(id) {
                if let Some(err) = msg.get("error") {
                    return Err(UccError::Mcp {
                        server: server.into(),
                        message: err.to_string(),
                    });
                }
                return Ok(msg.get("result").cloned().unwrap_or(Value::Null));
            }
        }
    }

    async fn notify(&mut self, server: &str, method: &str, params: Value) -> Result<()> {
        let req = json!({
            "jsonrpc": "2.0",
            "method": method,
            "params": params,
        });
        let line = format!("{}\n", serde_json::to_string(&req)?);
        self.stdin
            .write_all(line.as_bytes())
            .await
            .map_err(|e| UccError::Mcp {
                server: server.into(),
                message: format!("Stdio notify failed: {e}"),
            })?;
        self.stdin.flush().await.map_err(|e| UccError::Mcp {
            server: server.into(),
            message: format!("Stdio flush failed: {e}"),
        })?;
        Ok(())
    }
}

struct ConnectedServer {
    status: McpServerStatus,
    stdio: Option<Arc<Mutex<StdioConn>>>,
    http_session_id: Option<String>,
}

/// Manages active stdio and HTTP/SSE MCP server connections.
#[derive(Clone, Default)]
pub struct McpHost {
    servers: Arc<Mutex<HashMap<String, ConnectedServer>>>,
    http: reqwest::Client,
}

impl std::fmt::Debug for McpHost {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("McpHost").finish()
    }
}

impl McpHost {
    pub fn new() -> Self {
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(30))
            .build()
            .unwrap_or_default();
        Self {
            servers: Arc::new(Mutex::new(HashMap::new())),
            http,
        }
    }

    pub async fn connect(&self, cfg: McpServerConfig) -> Result<McpServerStatus> {
        // Disconnect any previous connection for this ID first.
        let _ = self.disconnect(&cfg.id).await;

        let res = match cfg.transport {
            McpTransport::Stdio => self.connect_stdio(&cfg).await,
            McpTransport::Http | McpTransport::Sse => self.connect_http(&cfg).await,
        };

        match res {
            Ok(connected) => {
                let status = connected.status.clone();
                self.servers.lock().await.insert(cfg.id.clone(), connected);
                Ok(status)
            }
            Err(e) => {
                let err_status = McpServerStatus {
                    config: cfg.clone(),
                    state: McpConnectionState::Error,
                    tools: Vec::new(),
                    resources: Vec::new(),
                    prompts: Vec::new(),
                    error: Some(e.to_string()),
                };
                self.servers.lock().await.insert(
                    cfg.id,
                    ConnectedServer {
                        status: err_status,
                        stdio: None,
                        http_session_id: None,
                    },
                );
                Err(e)
            }
        }
    }

    async fn connect_stdio(&self, cfg: &McpServerConfig) -> Result<ConnectedServer> {
        let program = cfg.command.as_deref().ok_or_else(|| UccError::Mcp {
            server: cfg.name.clone(),
            message: "Stdio MCP server requires 'command'".into(),
        })?;
        let mut cmd = Command::new(program);
        cmd.args(&cfg.args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true);
        for (k, v) in &cfg.env {
            cmd.env(k, v);
        }
        #[cfg(windows)]
        {
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            cmd.creation_flags(CREATE_NO_WINDOW);
        }

        let mut child = cmd.spawn().map_err(|e| UccError::Mcp {
            server: cfg.name.clone(),
            message: format!("Failed to spawn '{program}': {e}"),
        })?;
        let stdin = child.stdin.take().ok_or_else(|| UccError::Mcp {
            server: cfg.name.clone(),
            message: "Failed to capture stdin".into(),
        })?;
        let stdout = child.stdout.take().ok_or_else(|| UccError::Mcp {
            server: cfg.name.clone(),
            message: "Failed to capture stdout".into(),
        })?;
        let mut conn = StdioConn {
            child,
            stdin,
            stdout: BufReader::new(stdout),
            next_id: AtomicU64::new(1),
        };

        let _ = conn
            .rpc(
                &cfg.name,
                "initialize",
                json!({
                    "protocolVersion": "2024-11-05",
                    "capabilities": {},
                    "clientInfo": { "name": "aetherforge", "version": "0.1.0" }
                }),
            )
            .await?;
        let _ = conn
            .notify(&cfg.name, "notifications/initialized", json!({}))
            .await;

        let tools_res = conn
            .rpc(&cfg.name, "tools/list", json!({}))
            .await
            .unwrap_or(Value::Null);
        let resources_res = conn
            .rpc(&cfg.name, "resources/list", json!({}))
            .await
            .unwrap_or(Value::Null);
        let prompts_res = conn
            .rpc(&cfg.name, "prompts/list", json!({}))
            .await
            .unwrap_or(Value::Null);

        let tools = parse_tools_list(&cfg.id, &cfg.name, &tools_res);
        let resources = parse_resources_list(&cfg.id, &resources_res);
        let prompts = parse_prompts_list(&cfg.id, &cfg.name, &prompts_res);

        Ok(ConnectedServer {
            status: McpServerStatus {
                config: cfg.clone(),
                state: McpConnectionState::Connected,
                tools,
                resources,
                prompts,
                error: None,
            },
            stdio: Some(Arc::new(Mutex::new(conn))),
            http_session_id: None,
        })
    }

    async fn http_rpc(
        &self,
        cfg: &McpServerConfig,
        session_id: Option<&str>,
        id: u64,
        method: &str,
        params: Value,
    ) -> Result<(Value, Option<String>)> {
        let url = cfg.url.as_deref().ok_or_else(|| UccError::Mcp {
            server: cfg.name.clone(),
            message: "HTTP MCP server requires 'url'".into(),
        })?;
        let body = json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": method,
            "params": params,
        });
        let mut req = self
            .http
            .post(url)
            .header("Accept", "application/json, text/event-stream")
            .header("Content-Type", "application/json")
            .json(&body);
        if let Some(sid) = session_id {
            req = req.header("mcp-session-id", sid);
        }
        for (k, v) in &cfg.headers {
            req = req.header(k, v);
        }

        let resp = req.send().await.map_err(|e| UccError::Mcp {
            server: cfg.name.clone(),
            message: format!("HTTP request failed: {e}"),
        })?;
        let new_sid = resp
            .headers()
            .get("mcp-session-id")
            .and_then(|v| v.to_str().ok())
            .map(ToOwned::to_owned);
        let status = resp.status();
        let text = resp.text().await.map_err(|e| UccError::Mcp {
            server: cfg.name.clone(),
            message: format!("Failed reading HTTP body: {e}"),
        })?;
        if !status.is_success() {
            return Err(UccError::Mcp {
                server: cfg.name.clone(),
                message: format!("HTTP {status}: {text}"),
            });
        }
        let msg = parse_jsonrpc_response_body(&text).map_err(|e| UccError::Mcp {
            server: cfg.name.clone(),
            message: e,
        })?;
        if let Some(err) = msg.get("error") {
            return Err(UccError::Mcp {
                server: cfg.name.clone(),
                message: err.to_string(),
            });
        }
        Ok((msg.get("result").cloned().unwrap_or(Value::Null), new_sid))
    }

    async fn connect_http(&self, cfg: &McpServerConfig) -> Result<ConnectedServer> {
        let (_init, sid) = self
            .http_rpc(
                cfg,
                None,
                1,
                "initialize",
                json!({
                    "protocolVersion": "2024-11-05",
                    "capabilities": {},
                    "clientInfo": { "name": "aetherforge", "version": "0.1.0" }
                }),
            )
            .await?;

        let (tools_res, _) = self
            .http_rpc(cfg, sid.as_deref(), 2, "tools/list", json!({}))
            .await
            .unwrap_or((Value::Null, None));
        let (resources_res, _) = self
            .http_rpc(cfg, sid.as_deref(), 3, "resources/list", json!({}))
            .await
            .unwrap_or((Value::Null, None));
        let (prompts_res, _) = self
            .http_rpc(cfg, sid.as_deref(), 4, "prompts/list", json!({}))
            .await
            .unwrap_or((Value::Null, None));

        let tools = parse_tools_list(&cfg.id, &cfg.name, &tools_res);
        let resources = parse_resources_list(&cfg.id, &resources_res);
        let prompts = parse_prompts_list(&cfg.id, &cfg.name, &prompts_res);

        Ok(ConnectedServer {
            status: McpServerStatus {
                config: cfg.clone(),
                state: McpConnectionState::Connected,
                tools,
                resources,
                prompts,
                error: None,
            },
            stdio: None,
            http_session_id: sid,
        })
    }

    pub async fn disconnect(&self, server_id: &str) -> Result<()> {
        let removed = self.servers.lock().await.remove(server_id);
        if let Some(conn) = removed {
            if let Some(stdio) = conn.stdio {
                let mut guard = stdio.lock().await;
                let _ = guard.child.kill().await;
            }
        }
        Ok(())
    }

    pub async fn statuses(&self) -> Vec<McpServerStatus> {
        self.servers
            .lock()
            .await
            .values()
            .map(|s| s.status.clone())
            .collect()
    }

    pub async fn all_tools(&self) -> Vec<McpToolInfo> {
        self.servers
            .lock()
            .await
            .values()
            .flat_map(|s| s.status.tools.iter().cloned())
            .collect()
    }

    pub async fn call_tool(&self, req: McpToolCallRequest) -> Result<McpToolCallResult> {
        let (cfg, stdio, sid) = {
            let map = self.servers.lock().await;
            let entry = map
                .get(&req.server_id)
                .ok_or_else(|| UccError::Mcp {
                    server: req.server_id.clone(),
                    message: "MCP server is not connected".into(),
                })?;
            (
                entry.status.config.clone(),
                entry.stdio.clone(),
                entry.http_session_id.clone(),
            )
        };

        let params = json!({
            "name": req.tool_name,
            "arguments": req.arguments,
        });

        let result = if let Some(stdio_arc) = stdio {
            let mut guard = stdio_arc.lock().await;
            guard.rpc(&cfg.name, "tools/call", params).await?
        } else {
            let (val, _) = self
                .http_rpc(&cfg, sid.as_deref(), 100, "tools/call", params)
                .await?;
            val
        };

        let is_error = result
            .get("isError")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let content = result
            .get("content")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_else(|| vec![result]);

        Ok(McpToolCallResult { is_error, content })
    }

    pub async fn read_resource(&self, server_id: &str, uri: &str) -> Result<McpResourceReadResult> {
        let (cfg, stdio, sid) = {
            let map = self.servers.lock().await;
            let entry = map.get(server_id).ok_or_else(|| UccError::Mcp {
                server: server_id.to_string(),
                message: "MCP server is not connected".into(),
            })?;
            (
                entry.status.config.clone(),
                entry.stdio.clone(),
                entry.http_session_id.clone(),
            )
        };
        let params = json!({ "uri": uri });
        let result = if let Some(stdio_arc) = stdio {
            let mut guard = stdio_arc.lock().await;
            guard.rpc(&cfg.name, "resources/read", params).await?
        } else {
            let (val, _) = self
                .http_rpc(&cfg, sid.as_deref(), 101, "resources/read", params)
                .await?;
            val
        };
        let contents = result
            .get("contents")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        Ok(McpResourceReadResult {
            uri: uri.to_string(),
            contents,
        })
    }

    pub async fn get_prompt(
        &self,
        server_id: &str,
        name: &str,
        arguments: Value,
    ) -> Result<McpPromptResult> {
        let (cfg, stdio, sid) = {
            let map = self.servers.lock().await;
            let entry = map.get(server_id).ok_or_else(|| UccError::Mcp {
                server: server_id.to_string(),
                message: "MCP server is not connected".into(),
            })?;
            (
                entry.status.config.clone(),
                entry.stdio.clone(),
                entry.http_session_id.clone(),
            )
        };
        let params = json!({
            "name": name,
            "arguments": arguments,
        });
        let result = if let Some(stdio_arc) = stdio {
            let mut guard = stdio_arc.lock().await;
            guard.rpc(&cfg.name, "prompts/get", params).await?
        } else {
            let (val, _) = self
                .http_rpc(&cfg, sid.as_deref(), 102, "prompts/get", params)
                .await?;
            val
        };
        Ok(McpPromptResult {
            description: result
                .get("description")
                .and_then(Value::as_str)
                .map(ToOwned::to_owned),
            messages: result
                .get("messages")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default(),
        })
    }
}

pub fn parse_prompts_list(server_id: &str, server_name: &str, val: &Value) -> Vec<McpPromptInfo> {
    val.get("prompts")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|item| {
                    let name = item.get("name")?.as_str()?.to_string();
                    let arguments = item
                        .get("arguments")
                        .and_then(Value::as_array)
                        .map(|args| {
                            args.iter()
                                .filter_map(|a| {
                                    Some(McpPromptArgument {
                                        name: a.get("name")?.as_str()?.to_string(),
                                        description: a
                                            .get("description")
                                            .and_then(Value::as_str)
                                            .map(ToOwned::to_owned),
                                        required: a
                                            .get("required")
                                            .and_then(Value::as_bool)
                                            .unwrap_or(false),
                                    })
                                })
                                .collect()
                        })
                        .unwrap_or_default();
                    Some(McpPromptInfo {
                        server_id: server_id.to_string(),
                        server_name: server_name.to_string(),
                        name,
                        description: item
                            .get("description")
                            .and_then(Value::as_str)
                            .map(ToOwned::to_owned),
                        arguments,
                    })
                })
                .collect()
        })
        .unwrap_or_default()
}

/// Parse a JSON-RPC 2.0 response whether delivered as raw JSON or SSE (`data: {...}`).
pub fn parse_jsonrpc_response_body(body: &str) -> std::result::Result<Value, String> {
    let trimmed = body.trim();
    if trimmed.starts_with('{') || trimmed.starts_with('[') {
        return serde_json::from_str(trimmed).map_err(|e| format!("Invalid JSON-RPC body: {e}"));
    }
    let mut last_json: Option<Value> = None;
    for line in trimmed.lines() {
        let line = line.trim();
        if let Some(data) = line.strip_prefix("data:") {
            let payload = data.trim();
            if payload.is_empty() || payload == "[DONE]" {
                continue;
            }
            if let Ok(v) = serde_json::from_str::<Value>(payload) {
                last_json = Some(v);
            }
        }
    }
    last_json.ok_or_else(|| format!("No JSON-RPC payload found in response: {trimmed}"))
}

pub fn parse_tools_list(server_id: &str, server_name: &str, val: &Value) -> Vec<McpToolInfo> {
    val.get("tools")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|item| {
                    let name = item.get("name")?.as_str()?.to_string();
                    Some(McpToolInfo {
                        server_id: server_id.to_string(),
                        server_name: server_name.to_string(),
                        name,
                        description: item
                            .get("description")
                            .and_then(Value::as_str)
                            .map(ToOwned::to_owned),
                        input_schema: item
                            .get("inputSchema")
                            .cloned()
                            .unwrap_or_else(|| json!({"type": "object", "properties": {}})),
                    })
                })
                .collect()
        })
        .unwrap_or_default()
}

pub fn parse_resources_list(server_id: &str, val: &Value) -> Vec<McpResourceInfo> {
    val.get("resources")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|item| {
                    let uri = item.get("uri")?.as_str()?.to_string();
                    let name = item
                        .get("name")
                        .and_then(Value::as_str)
                        .unwrap_or(&uri)
                        .to_string();
                    Some(McpResourceInfo {
                        server_id: server_id.to_string(),
                        uri,
                        name,
                        mime_type: item
                            .get("mimeType")
                            .and_then(Value::as_str)
                            .map(ToOwned::to_owned),
                    })
                })
                .collect()
        })
        .unwrap_or_default()
}

/// Discover MCP server definitions from `<workspace>/.mcp.json` and `~/.claude.json`.
pub fn load_mcp_configs_from_workspace(workspace: &Path) -> Vec<McpServerConfig> {
    let mut out = Vec::new();
    let project_mcp = workspace.join(".mcp.json");
    if project_mcp.is_file() {
        out.extend(parse_mcp_json_file(&project_mcp, "project"));
    }
    if let Some(home) = home_dir() {
        let global_claude = home.join(".claude.json");
        if global_claude.is_file() {
            out.extend(parse_mcp_json_file(&global_claude, "global"));
        }
    }
    out
}

pub fn parse_mcp_json_file(path: &Path, scope: &str) -> Vec<McpServerConfig> {
    let raw = match std::fs::read_to_string(path) {
        Ok(s) => s,
        Err(_) => return Vec::new(),
    };
    let doc: Value = match serde_json::from_str(&raw) {
        Ok(v) => v,
        Err(_) => return Vec::new(),
    };
    let Some(servers) = doc.get("mcpServers").and_then(Value::as_object) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for (name, val) in servers {
        let Some(obj) = val.as_object() else {
            continue;
        };
        let url = obj.get("url").and_then(Value::as_str).map(ToOwned::to_owned);
        let command = obj
            .get("command")
            .and_then(Value::as_str)
            .map(ToOwned::to_owned);
        let kind = obj
            .get("type")
            .and_then(Value::as_str)
            .unwrap_or(if url.is_some() { "http" } else { "stdio" });
        let transport = match kind {
            "sse" => McpTransport::Sse,
            "http" | "streamable-http" => McpTransport::Http,
            _ => McpTransport::Stdio,
        };
        let args = obj
            .get("args")
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .filter_map(Value::as_str)
                    .map(ToOwned::to_owned)
                    .collect()
            })
            .unwrap_or_default();
        let env = obj
            .get("env")
            .and_then(Value::as_object)
            .map(|m| {
                m.iter()
                    .filter_map(|(k, v)| v.as_str().map(|s| (k.clone(), s.to_string())))
                    .collect()
            })
            .unwrap_or_default();
        let headers = obj
            .get("headers")
            .and_then(Value::as_object)
            .map(|m| {
                m.iter()
                    .filter_map(|(k, v)| v.as_str().map(|s| (k.clone(), s.to_string())))
                    .collect()
            })
            .unwrap_or_default();

        out.push(McpServerConfig {
            id: format!("{scope}:{name}"),
            name: name.clone(),
            transport,
            command,
            args,
            env,
            url,
            headers,
            enabled: true,
            scope: scope.to_string(),
        });
    }
    out
}

fn home_dir() -> Option<std::path::PathBuf> {
    std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))
        .map(std::path::PathBuf::from)
}
