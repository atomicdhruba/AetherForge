//! Tool execution crate for AetherForge:
//! Read/Write/Edit/MultiEdit/Glob/Grep/Bash/LS/TodoWrite/WebSearch/WebFetch/AskUserQuestion/Agent,
//! AST RepoMap/SymbolSearch (`tree-sitter`), live LSP diagnostics, Windows JobObject + sandbox modes,
//! RTK shell compression, BackgroundTaskManager, headless Chromium/Edge CDP browser,
//! checkpoints & rollback, Git status/diff/worktrees/merge, ConPTY multi-terminal manager,
//! full stdio+HTTP MCP host client (tools/resources/prompts), `.claude` skills/commands/`CLAUDE.md` loader,
//! and optional `claude` CLI `stream-json` driver with `PreToolUse` permission hooks.

pub mod ast_tools;
pub mod browser;
pub mod checkpoint;
pub mod claude_cli;
pub mod context;
pub mod fs_tools;
pub mod git_tools;
pub mod lsp;
pub mod mcp;
pub mod pty;
pub mod search_tools;
pub mod shell_tools;

use std::path::Path;
use std::sync::Arc;

use serde_json::{json, Value};
use ucc_core::{
    AnthropicToolDef, BackgroundTaskInfo, BackgroundTaskOutput, BrowserActionRequest,
    BrowserActionResult, BrowserSessionInfo, ClaudeCliInfo, FileDiff, FileSnapshot, FileTreeEntry,
    GitStatus, GitWorktree, ImageSource, LspDiagnostic, LspServerStatus, McpPromptResult,
    McpResourceReadResult, McpServerConfig, McpServerStatus, McpToolCallRequest, McpToolCallResult,
    McpToolInfo, ProjectContext, PtyCreateRequest, PtyExitEvent, PtyOutputEvent, PtyResizeRequest,
    PtySessionInfo, PtyWriteRequest, RepoMapSummary, Result, RollbackResult, SandboxMode,
    SymbolInfo, UccError, UccStore, WorktreeMergeResult,
};

pub use browser::BrowserManager;
pub use checkpoint::{
    canonicalize_with_existing_ancestor, capture_file_before, compute_file_diff, display_rel_path,
    finalize_file_after, path_is_within, resolve_workspace_path, sha256_hex,
};
pub use claude_cli::{ClaudeCliDriver, ClaudeCliTurnConfig, ClaudeCliTurnResult, SubagentStack};
pub use lsp::LspManager;
pub use mcp::{load_mcp_configs_from_workspace, McpHost};
pub use pty::PtyManager;
pub use shell_tools::{compress_shell_output, BackgroundTaskManager};

/// Result payload of a single tool invocation.
#[derive(Debug, Clone)]
pub struct ToolExecutionOutput {
    pub content: String,
    pub is_error: bool,
    pub diff: Option<FileDiff>,
    pub images: Vec<ImageSource>,
}

/// Facade for workspace tools, AST RepoMap, LSP, browser CDP, background tasks, git, ConPTY,
/// MCP host, project context, and Claude CLI probe.
#[derive(Debug, Clone)]
pub struct ToolRuntime {
    pty: PtyManager,
    mcp: McpHost,
    lsp: LspManager,
    bg: BackgroundTaskManager,
    browser: BrowserManager,
}

impl Default for ToolRuntime {
    fn default() -> Self {
        Self::new()
    }
}

impl ToolRuntime {
    pub fn new() -> Self {
        Self {
            pty: PtyManager::new(),
            mcp: McpHost::new(),
            lsp: LspManager::new(),
            bg: BackgroundTaskManager::new(),
            browser: BrowserManager::new(),
        }
    }

    /// Return the built-in Anthropic JSON Schema tool definitions for the native agent loop.
    pub fn tool_definitions(&self) -> Vec<AnthropicToolDef> {
        vec![
            def(
                "Read",
                "Read a file from the workspace with 1-based line numbers.",
                json!({
                    "type": "object",
                    "properties": {
                        "file_path": { "type": "string", "description": "Path to the file relative to workspace or absolute inside workspace" },
                        "offset": { "type": "integer", "minimum": 1, "description": "1-based starting line number" },
                        "limit": { "type": "integer", "minimum": 1, "description": "Maximum number of lines to read" }
                    },
                    "required": ["file_path"]
                }),
            ),
            def(
                "Write",
                "Create or overwrite a file in the workspace (creates parent directories as needed).",
                json!({
                    "type": "object",
                    "properties": {
                        "file_path": { "type": "string" },
                        "content": { "type": "string" }
                    },
                    "required": ["file_path", "content"]
                }),
            ),
            def(
                "Edit",
                "Perform an exact string replacement in a file. Fails if old_string is not unique unless replace_all is true.",
                json!({
                    "type": "object",
                    "properties": {
                        "file_path": { "type": "string" },
                        "old_string": { "type": "string" },
                        "new_string": { "type": "string" },
                        "replace_all": { "type": "boolean", "default": false }
                    },
                    "required": ["file_path", "old_string", "new_string"]
                }),
            ),
            def(
                "MultiEdit",
                "Apply multiple exact string replacements atomically to a single file.",
                json!({
                    "type": "object",
                    "properties": {
                        "file_path": { "type": "string" },
                        "edits": {
                            "type": "array",
                            "items": {
                                "type": "object",
                                "properties": {
                                    "old_string": { "type": "string" },
                                    "new_string": { "type": "string" },
                                    "replace_all": { "type": "boolean" }
                                },
                                "required": ["old_string", "new_string"]
                            }
                        }
                    },
                    "required": ["file_path", "edits"]
                }),
            ),
            def(
                "LS",
                "List entries in a workspace directory.",
                json!({
                    "type": "object",
                    "properties": {
                        "path": { "type": "string", "description": "Directory path (defaults to '.')" }
                    }
                }),
            ),
            def(
                "Glob",
                "Find files matching a glob pattern, respecting .gitignore and sorted newest first.",
                json!({
                    "type": "object",
                    "properties": {
                        "pattern": { "type": "string", "description": "Glob pattern such as '**/*.rs' or '*.ts'" },
                        "path": { "type": "string", "description": "Optional directory to search within" }
                    },
                    "required": ["pattern"]
                }),
            ),
            def(
                "Grep",
                "Search file contents using regular expressions, respecting .gitignore.",
                json!({
                    "type": "object",
                    "properties": {
                        "pattern": { "type": "string" },
                        "path": { "type": "string" },
                        "glob": { "type": "string" },
                        "type": { "type": "string" },
                        "output_mode": { "type": "string", "enum": ["content", "files_with_matches", "count"] },
                        "-i": { "type": "boolean" },
                        "-n": { "type": "boolean" },
                        "-A": { "type": "integer" },
                        "-B": { "type": "integer" },
                        "-C": { "type": "integer" },
                        "head_limit": { "type": "integer" }
                    },
                    "required": ["pattern"]
                }),
            ),
            def(
                "RepoMap",
                "Generate a compact AST-based map of symbols (functions, structs, classes, traits, impls) across the workspace.",
                json!({
                    "type": "object",
                    "properties": {
                        "max_files": { "type": "integer", "default": 120 },
                        "max_symbols": { "type": "integer", "default": 600 }
                    }
                }),
            ),
            def(
                "SymbolSearch",
                "Search AST symbols (functions, structs, enums, traits, classes, methods) across the workspace.",
                json!({
                    "type": "object",
                    "properties": {
                        "query": { "type": "string", "description": "Case-insensitive symbol name or kind substring" }
                    },
                    "required": ["query"]
                }),
            ),
            def(
                "Bash",
                "Execute a shell command in the workspace (PowerShell by default on Windows with Job Object cleanup).",
                json!({
                    "type": "object",
                    "properties": {
                        "command": { "type": "string" },
                        "timeout_ms": { "type": "integer", "minimum": 1000, "maximum": 600000 },
                        "shell": { "type": "string", "enum": ["default", "cmd", "powershell"] }
                    },
                    "required": ["command"]
                }),
            ),
            def(
                "BashBackground",
                "Start a long-running shell command in the background and return its task_id.",
                json!({
                    "type": "object",
                    "properties": {
                        "command": { "type": "string" },
                        "shell": { "type": "string", "enum": ["default", "cmd", "powershell"] }
                    },
                    "required": ["command"]
                }),
            ),
            def(
                "TaskOutput",
                "Inspect status and buffered stdout/stderr output of a background task.",
                json!({
                    "type": "object",
                    "properties": {
                        "task_id": { "type": "string" }
                    },
                    "required": ["task_id"]
                }),
            ),
            def(
                "TaskKill",
                "Terminate a running background task and its process tree.",
                json!({
                    "type": "object",
                    "properties": {
                        "task_id": { "type": "string" }
                    },
                    "required": ["task_id"]
                }),
            ),
            def(
                "Browser",
                "Control a headless Chromium/Edge browser via CDP for visual verification, screenshots, DOM snapshots, and JS evaluation.",
                json!({
                    "type": "object",
                    "properties": {
                        "action": {
                            "type": "string",
                            "enum": [
                                "navigate", "snapshot", "markdown", "links",
                                "click", "fill", "type", "select", "press_key",
                                "scroll", "back", "forward", "reload",
                                "wait_for", "screenshot", "eval", "close"
                            ]
                        },
                        "url": { "type": "string" },
                        "selector": { "type": "string", "description": "CSS selector or @eN ref from snapshot" },
                        "text": { "type": "string" },
                        "script": { "type": "string" },
                        "key": { "type": "string", "description": "Key name for press_key (Enter, Tab, Escape, ArrowDown, etc.)" },
                        "scroll_y": { "type": "integer", "description": "Vertical scroll delta in pixels" },
                        "timeout_ms": { "type": "integer", "description": "Timeout/settle duration in ms" },
                        "cdp_url": { "type": "string", "description": "Optional external Obscura/CDP endpoint (http:// or ws://)" },
                        "stealth": { "type": "boolean", "description": "Mask automation signals (default true)" },
                        "full_page": { "type": "boolean", "description": "Capture full page screenshot beyond viewport" },
                        "viewport_width": { "type": "integer" },
                        "viewport_height": { "type": "integer" }
                    },
                    "required": ["action"]
                }),
            ),
            def(
                "TodoWrite",
                "Create or update the structured task checklist for the current session.",
                json!({
                    "type": "object",
                    "properties": {
                        "todos": {
                            "type": "array",
                            "items": {
                                "type": "object",
                                "properties": {
                                    "id": { "type": "string" },
                                    "content": { "type": "string" },
                                    "status": { "type": "string", "enum": ["pending", "in_progress", "completed"] },
                                    "activeForm": { "type": "string" }
                                },
                                "required": ["content", "status"]
                            }
                        }
                    },
                    "required": ["todos"]
                }),
            ),
            def(
                "WebSearch",
                "Search the web for up-to-date documentation, APIs, or troubleshooting information.",
                json!({
                    "type": "object",
                    "properties": {
                        "query": { "type": "string" },
                        "max_results": { "type": "integer", "default": 5 },
                        "allowed_domains": { "type": "array", "items": { "type": "string" } },
                        "blocked_domains": { "type": "array", "items": { "type": "string" } }
                    },
                    "required": ["query"]
                }),
            ),
            def(
                "WebFetch",
                "Fetch and extract readable text from a public HTTP/HTTPS URL.",
                json!({
                    "type": "object",
                    "properties": {
                        "url": { "type": "string" },
                        "max_chars": { "type": "integer" }
                    },
                    "required": ["url"]
                }),
            ),
            def(
                "AskUserQuestion",
                "Ask the user a clarifying question before proceeding with ambiguous work.",
                json!({
                    "type": "object",
                    "properties": {
                        "question": { "type": "string" },
                        "options": { "type": "array", "items": { "type": "string" } }
                    },
                    "required": ["question"]
                }),
            ),
            def(
                "Agent",
                "Launch a focused parallel subagent to research or solve an independent subtask.",
                json!({
                    "type": "object",
                    "properties": {
                        "description": { "type": "string", "description": "Short 3-6 word summary" },
                        "prompt": { "type": "string", "description": "Self-contained instructions for the subagent" },
                        "model": { "type": "string", "description": "Optional model override" }
                    },
                    "required": ["description", "prompt"]
                }),
            ),
        ]
    }

    /// Return built-in tools plus dynamically discovered MCP tools (`mcp__<server>__<tool>`).
    pub async fn all_tool_definitions(&self) -> Vec<AnthropicToolDef> {
        let mut defs = self.tool_definitions();
        for tool in self.mcp.all_tools().await {
            let safe_srv = tool.server_id.replace([':', '-', ' '], "_");
            defs.push(def(
                &format!("mcp__{safe_srv}__{}", tool.name),
                tool.description.as_deref().unwrap_or("External MCP tool"),
                tool.input_schema,
            ));
        }
        defs
    }

    /// Execute a native tool (or connected MCP tool) with default options (`sandbox_mode = None`, `compress_shell = true`).
    pub async fn execute(
        &self,
        workspace: &Path,
        tool_name: &str,
        input: &Value,
    ) -> Result<ToolExecutionOutput> {
        self.execute_with_options(workspace, tool_name, input, None, true)
            .await
    }

    /// Execute a native tool (or connected MCP tool) with explicit sandbox mode and RTK shell compression control.
    pub async fn execute_with_options(
        &self,
        workspace: &Path,
        tool_name: &str,
        input: &Value,
        sandbox_mode: Option<SandboxMode>,
        compress_shell: bool,
    ) -> Result<ToolExecutionOutput> {
        match tool_name {
            "Read" => fs_tools::exec_read(workspace, input),
            "Write" => fs_tools::exec_write(workspace, input),
            "Edit" => fs_tools::exec_edit(workspace, input),
            "MultiEdit" => fs_tools::exec_multi_edit(workspace, input),
            "LS" => fs_tools::exec_ls(workspace, input),
            "Glob" => search_tools::exec_glob(workspace, input),
            "Grep" => search_tools::exec_grep(workspace, input),
            "RepoMap" => {
                let max_files = input
                    .get("max_files")
                    .and_then(Value::as_u64)
                    .unwrap_or(120) as usize;
                let max_symbols = input
                    .get("max_symbols")
                    .and_then(Value::as_u64)
                    .unwrap_or(600) as usize;
                let map = self.build_repo_map(workspace, max_files, max_symbols)?;
                let content = if map.formatted.is_empty() {
                    "No supported symbols found in workspace.".to_string()
                } else {
                    map.formatted
                };
                Ok(ToolExecutionOutput {
                    content,
                    is_error: false,
                    diff: None,
                    images: Vec::new(),
                })
            }
            "SymbolSearch" => {
                let query = input.get("query").and_then(Value::as_str).unwrap_or("");
                let hits = self.find_symbols(workspace, query)?;
                let content = if hits.is_empty() {
                    format!("No symbols matched '{query}'.")
                } else {
                    hits.into_iter()
                        .map(|s| {
                            format!(
                                "{}:{} [{}] {}",
                                s.file_path,
                                s.line,
                                s.kind,
                                s.signature.unwrap_or(s.name)
                            )
                        })
                        .collect::<Vec<_>>()
                        .join("\n")
                };
                Ok(ToolExecutionOutput {
                    content,
                    is_error: false,
                    diff: None,
                    images: Vec::new(),
                })
            }
            "Bash" => {
                shell_tools::exec_bash_with_options(workspace, input, sandbox_mode, compress_shell)
                    .await
            }
            "BashBackground" => {
                let command = input
                    .get("command")
                    .and_then(Value::as_str)
                    .ok_or_else(|| UccError::Tool {
                        tool: "BashBackground".into(),
                        message: "Missing required string parameter 'command'".into(),
                    })?
                    .to_string();
                let shell = input
                    .get("shell")
                    .and_then(Value::as_str)
                    .map(ToOwned::to_owned);
                let info = self.bg_start("default".to_string(), workspace, command, shell, None)?;
                Ok(ToolExecutionOutput {
                    content: serde_json::to_string_pretty(&info)?,
                    is_error: false,
                    diff: None,
                    images: Vec::new(),
                })
            }
            "TaskOutput" => {
                let task_id = input
                    .get("task_id")
                    .and_then(Value::as_str)
                    .ok_or_else(|| UccError::Tool {
                        tool: "TaskOutput".into(),
                        message: "Missing required string parameter 'task_id'".into(),
                    })?;
                let out = self.bg_output(task_id)?;
                Ok(ToolExecutionOutput {
                    content: serde_json::to_string_pretty(&out)?,
                    is_error: false,
                    diff: None,
                    images: Vec::new(),
                })
            }
            "TaskKill" => {
                let task_id = input
                    .get("task_id")
                    .and_then(Value::as_str)
                    .ok_or_else(|| UccError::Tool {
                        tool: "TaskKill".into(),
                        message: "Missing required string parameter 'task_id'".into(),
                    })?;
                let info = self.bg_kill(task_id)?;
                Ok(ToolExecutionOutput {
                    content: format!("Killed task {} ({:?})", info.id, info.status),
                    is_error: false,
                    diff: None,
                    images: Vec::new(),
                })
            }
            "Browser" => {
                let req: BrowserActionRequest =
                    serde_json::from_value(input.clone()).map_err(|e| UccError::Tool {
                        tool: "Browser".into(),
                        message: format!("Invalid Browser input: {e}"),
                    })?;
                let res = self.browser_action(req).await?;
                let mut images = Vec::new();
                if let Some(ref b64) = res.screenshot_base64 {
                    images.push(ImageSource {
                        kind: "base64".to_string(),
                        media_type: Some("image/png".to_string()),
                        data: Some(b64.clone()),
                        url: None,
                    });
                }
                let mut text = if res.success {
                    res.text
                        .clone()
                        .unwrap_or_else(|| format!("Browser {} succeeded.", res.action))
                } else {
                    res.error
                        .clone()
                        .unwrap_or_else(|| format!("Browser {} failed.", res.action))
                };
                if !res.console_errors.is_empty() {
                    text.push_str(&format!(
                        "\n\nConsole errors ({}):\n- {}",
                        res.console_errors.len(),
                        res.console_errors.join("\n- ")
                    ));
                }
                if !res.network_errors.is_empty() {
                    text.push_str(&format!(
                        "\n\nNetwork errors ({}):\n- {}",
                        res.network_errors.len(),
                        res.network_errors.join("\n- ")
                    ));
                }
                Ok(ToolExecutionOutput {
                    content: text,
                    is_error: !res.success,
                    diff: None,
                    images,
                })
            }
            "TodoWrite" => Ok(ToolExecutionOutput {
                content: "Todo list updated.".to_string(),
                is_error: false,
                diff: None,
                images: Vec::new(),
            }),
            "AskUserQuestion" => {
                let q = input
                    .get("question")
                    .and_then(Value::as_str)
                    .unwrap_or("Clarification requested.");
                Ok(ToolExecutionOutput {
                    content: format!("Question posed to user: {q}"),
                    is_error: false,
                    diff: None,
                    images: Vec::new(),
                })
            }
            "WebSearch" | "WebFetch" | "Agent" => Err(UccError::Tool {
                tool: tool_name.to_string(),
                message: format!("{tool_name} must be handled by the agent runtime"),
            }),
            other if other.starts_with("mcp__") => self.execute_mcp_tool_by_name(other, input).await,
            other => Err(UccError::Tool {
                tool: other.to_string(),
                message: format!("Unknown tool: {other}"),
            }),
        }
    }

    async fn execute_mcp_tool_by_name(
        &self,
        qualified: &str,
        input: &Value,
    ) -> Result<ToolExecutionOutput> {
        let rest = qualified.strip_prefix("mcp__").unwrap_or(qualified);
        let (safe_srv, tool_name) = rest.split_once("__").ok_or_else(|| UccError::Tool {
            tool: qualified.to_string(),
            message: "Invalid MCP tool name format (expected mcp__<server>__<tool>)".into(),
        })?;
        let tools = self.mcp.all_tools().await;
        let matched = tools
            .into_iter()
            .find(|t| t.server_id.replace([':', '-', ' '], "_") == safe_srv && t.name == tool_name)
            .ok_or_else(|| UccError::Mcp {
                server: safe_srv.to_string(),
                message: format!("Tool '{tool_name}' not found on any connected MCP server"),
            })?;
        let res = self
            .mcp
            .call_tool(McpToolCallRequest {
                server_id: matched.server_id,
                tool_name: matched.name,
                arguments: input.clone(),
            })
            .await?;
        let text = res
            .content
            .iter()
            .map(|c| {
                c.get("text")
                    .and_then(Value::as_str)
                    .map(ToOwned::to_owned)
                    .unwrap_or_else(|| c.to_string())
            })
            .collect::<Vec<_>>()
            .join("\n");
        Ok(ToolExecutionOutput {
            content: text,
            is_error: res.is_error,
            diff: None,
            images: Vec::new(),
        })
    }

    // ------------------------------------------------------------------------
    // AST RepoMap & Symbol Search (`tree-sitter`)
    // ------------------------------------------------------------------------

    pub fn build_repo_map(
        &self,
        workspace: &Path,
        max_files: usize,
        max_symbols: usize,
    ) -> Result<RepoMapSummary> {
        ast_tools::build_repo_map_impl(workspace, max_files, max_symbols)
    }

    pub fn find_symbols(&self, workspace: &Path, query: &str) -> Result<Vec<SymbolInfo>> {
        ast_tools::find_symbols_impl(workspace, query)
    }

    // ------------------------------------------------------------------------
    // LSP Diagnostics
    // ------------------------------------------------------------------------

    pub async fn lsp_status(&self, workspace: &Path) -> Vec<LspServerStatus> {
        self.lsp.status(workspace).await
    }

    pub async fn lsp_notify_file_changed(
        &self,
        workspace: &Path,
        file_path: &str,
        content: &str,
    ) -> Result<Vec<LspDiagnostic>> {
        self.lsp
            .notify_file_changed(workspace, file_path, content)
            .await
    }

    pub async fn lsp_diagnostics(
        &self,
        workspace: &Path,
        file_path: Option<&str>,
    ) -> Vec<LspDiagnostic> {
        self.lsp.diagnostics(workspace, file_path).await
    }

    pub async fn lsp_shutdown_all(&self) {
        self.lsp.shutdown_all().await;
    }

    // ------------------------------------------------------------------------
    // Background Task Manager
    // ------------------------------------------------------------------------

    pub fn bg_start(
        &self,
        session_id: String,
        workspace: &Path,
        command: String,
        shell: Option<String>,
        on_update: Option<Arc<dyn Fn(BackgroundTaskInfo) + Send + Sync>>,
    ) -> Result<BackgroundTaskInfo> {
        self.bg.start(session_id, workspace, command, shell, on_update)
    }

    pub fn bg_output(&self, task_id: &str) -> Result<BackgroundTaskOutput> {
        self.bg.output(task_id)
    }

    pub fn bg_list(&self, session_id: Option<&str>) -> Vec<BackgroundTaskInfo> {
        self.bg.list(session_id)
    }

    pub fn bg_kill(&self, task_id: &str) -> Result<BackgroundTaskInfo> {
        self.bg.kill(task_id)
    }

    // ------------------------------------------------------------------------
    // Headless Browser / CDP
    // ------------------------------------------------------------------------

    pub async fn browser_action(&self, req: BrowserActionRequest) -> Result<BrowserActionResult> {
        self.browser.action(req).await
    }

    pub async fn browser_status(&self) -> BrowserSessionInfo {
        self.browser.status().await
    }

    // ------------------------------------------------------------------------
    // Workspace file helpers (for GUI file explorer & editor)
    // ------------------------------------------------------------------------

    pub fn list_workspace_files(
        &self,
        workspace: &Path,
        max_depth: usize,
    ) -> Result<Vec<FileTreeEntry>> {
        fs_tools::list_workspace_files_impl(workspace, max_depth)
    }

    pub fn read_workspace_file(&self, workspace: &Path, path: &str) -> Result<String> {
        fs_tools::read_workspace_file_impl(workspace, path)
    }

    pub fn write_workspace_file(
        &self,
        workspace: &Path,
        path: &str,
        content: &str,
    ) -> Result<FileDiff> {
        fs_tools::write_workspace_file_impl(workspace, path, content)
    }

    pub fn save_claude_md(
        &self,
        workspace: &Path,
        target_path: &str,
        content: &str,
    ) -> Result<FileDiff> {
        fs_tools::save_claude_md_impl(workspace, target_path, content)
    }

    // ------------------------------------------------------------------------
    // Checkpoints & Rollback
    // ------------------------------------------------------------------------

    pub fn compute_file_diff(
        &self,
        path: &str,
        before: Option<&str>,
        after: Option<&str>,
    ) -> FileDiff {
        compute_file_diff(path, before, after)
    }

    pub fn capture_file_before(&self, workspace: &Path, path: &str) -> Result<FileSnapshot> {
        capture_file_before(workspace, path)
    }

    pub fn finalize_file_after(
        &self,
        snap: FileSnapshot,
        workspace: &Path,
    ) -> Result<FileSnapshot> {
        finalize_file_after(snap, workspace)
    }

    pub fn rollback_checkpoint(
        &self,
        store: &UccStore,
        workspace: &Path,
        checkpoint_id: &str,
    ) -> Result<RollbackResult> {
        checkpoint::rollback_checkpoint_impl(store, workspace, checkpoint_id)
    }

    // ------------------------------------------------------------------------
    // Project context & Claude CLI
    // ------------------------------------------------------------------------

    pub fn load_project_context(&self, workspace: &Path) -> Result<ProjectContext> {
        context::load_project_context_impl(workspace)
    }

    pub fn probe_claude_cli(&self) -> ClaudeCliInfo {
        claude_cli::probe_claude_cli_impl()
    }

    // ------------------------------------------------------------------------
    // Git, Worktrees & Merge
    // ------------------------------------------------------------------------

    pub fn git_status(&self, workspace: &Path) -> Result<GitStatus> {
        git_tools::git_status_impl(workspace)
    }

    pub fn git_diff(
        &self,
        workspace: &Path,
        path: Option<&str>,
        staged: bool,
    ) -> Result<String> {
        git_tools::git_diff_impl(workspace, path, staged)
    }

    pub fn git_list_worktrees(&self, workspace: &Path) -> Result<Vec<GitWorktree>> {
        git_tools::git_list_worktrees_impl(workspace)
    }

    pub fn git_create_worktree(
        &self,
        workspace: &Path,
        branch: &str,
        target_dir: &Path,
    ) -> Result<GitWorktree> {
        git_tools::git_create_worktree_impl(workspace, branch, target_dir)
    }

    pub fn git_remove_worktree(&self, workspace: &Path, worktree_path: &Path) -> Result<()> {
        git_tools::git_remove_worktree_impl(workspace, worktree_path)
    }

    pub fn git_merge_worktree(
        &self,
        workspace: &Path,
        branch: &str,
        remove_worktree_path: Option<&Path>,
    ) -> Result<WorktreeMergeResult> {
        git_tools::git_merge_worktree_impl(workspace, branch, remove_worktree_path)
    }

    pub fn git_stage(&self, workspace: &Path, paths: &[String]) -> Result<()> {
        git_tools::git_stage_impl(workspace, paths)
    }

    pub fn git_commit(&self, workspace: &Path, message: &str) -> Result<String> {
        git_tools::git_commit_impl(workspace, message)
    }

    // ------------------------------------------------------------------------
    // MCP Host (Tools, Resources, Prompts)
    // ------------------------------------------------------------------------

    pub async fn mcp_connect(&self, cfg: McpServerConfig) -> Result<McpServerStatus> {
        self.mcp.connect(cfg).await
    }

    pub async fn mcp_disconnect(&self, server_id: &str) -> Result<()> {
        self.mcp.disconnect(server_id).await
    }

    pub async fn mcp_statuses(&self) -> Vec<McpServerStatus> {
        self.mcp.statuses().await
    }

    pub async fn mcp_all_tools(&self) -> Vec<McpToolInfo> {
        self.mcp.all_tools().await
    }

    pub async fn mcp_call_tool(&self, req: McpToolCallRequest) -> Result<McpToolCallResult> {
        self.mcp.call_tool(req).await
    }

    pub async fn mcp_read_resource(
        &self,
        server_id: &str,
        uri: &str,
    ) -> Result<McpResourceReadResult> {
        self.mcp.read_resource(server_id, uri).await
    }

    pub async fn mcp_get_prompt(
        &self,
        server_id: &str,
        name: &str,
        arguments: Value,
    ) -> Result<McpPromptResult> {
        self.mcp.get_prompt(server_id, name, arguments).await
    }

    pub fn import_workspace_mcp_servers(&self, workspace: &Path) -> Vec<McpServerConfig> {
        mcp::load_mcp_configs_from_workspace(workspace)
    }

    // ------------------------------------------------------------------------
    // ConPTY Multi-Terminal
    // ------------------------------------------------------------------------

    pub fn pty_create_with_events(
        &self,
        req: PtyCreateRequest,
        on_output: Arc<dyn Fn(PtyOutputEvent) + Send + Sync>,
        on_exit: Arc<dyn Fn(PtyExitEvent) + Send + Sync>,
    ) -> Result<PtySessionInfo> {
        self.pty.create(req, on_output, on_exit)
    }

    pub fn pty_create(&self, req: PtyCreateRequest) -> Result<PtySessionInfo> {
        self.pty
            .create(req, Arc::new(|_| {}), Arc::new(|_| {}))
    }

    pub fn pty_write(&self, req: PtyWriteRequest) -> Result<()> {
        self.pty.write(&req)
    }

    pub fn pty_resize(&self, req: PtyResizeRequest) -> Result<()> {
        self.pty.resize(&req)
    }

    pub fn pty_list(&self) -> Vec<PtySessionInfo> {
        self.pty.list()
    }

    pub fn pty_kill(&self, id: &str) -> Result<()> {
        self.pty.kill(id)
    }
}

fn def(name: &str, description: &str, input_schema: Value) -> AnthropicToolDef {
    AnthropicToolDef {
        kind: None,
        name: name.to_string(),
        description: Some(description.to_string()),
        input_schema: Some(input_schema),
        max_uses: None,
        allowed_domains: None,
        blocked_domains: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use ucc_core::{DiffLineKind, McpTransport};
    use uuid::Uuid;

    fn temp_workspace() -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("ucc_tools_test_{}", Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[tokio::test]
    async fn test_write_read_edit_multi_edit_and_ls() {
        let ws = temp_workspace();
        let rt = ToolRuntime::new();

        let w = rt
            .execute(
                &ws,
                "Write",
                &json!({ "file_path": "src/hello.rs", "content": "fn main() {\n    println!(\"hi\");\n}\n" }),
            )
            .await
            .unwrap();
        assert!(!w.is_error);
        let diff = w.diff.expect("write should produce diff");
        assert!(diff.is_new);
        assert_eq!(diff.additions, 3);

        let r = rt
            .execute(
                &ws,
                "Read",
                &json!({ "file_path": "src/hello.rs", "offset": 2, "limit": 1 }),
            )
            .await
            .unwrap();
        assert!(!r.is_error);
        assert!(r.content.contains("2\t    println!(\"hi\");"));

        let dup_write = rt
            .execute(
                &ws,
                "Write",
                &json!({ "file_path": "dup.txt", "content": "foo\nbar\nfoo\n" }),
            )
            .await
            .unwrap();
        assert!(!dup_write.is_error);
        let bad_edit = rt
            .execute(
                &ws,
                "Edit",
                &json!({ "file_path": "dup.txt", "old_string": "foo", "new_string": "baz" }),
            )
            .await
            .unwrap();
        assert!(bad_edit.is_error);
        assert!(bad_edit.content.contains("matched 2 times"));

        let ok_edit = rt
            .execute(
                &ws,
                "Edit",
                &json!({ "file_path": "dup.txt", "old_string": "foo", "new_string": "baz", "replace_all": true }),
            )
            .await
            .unwrap();
        assert!(!ok_edit.is_error);
        assert_eq!(fs::read_to_string(ws.join("dup.txt")).unwrap(), "baz\nbar\nbaz\n");

        let bad_multi = rt
            .execute(
                &ws,
                "MultiEdit",
                &json!({
                    "file_path": "src/hello.rs",
                    "edits": [
                        { "old_string": "hi", "new_string": "world" },
                        { "old_string": "does_not_exist", "new_string": "x" }
                    ]
                }),
            )
            .await
            .unwrap();
        assert!(bad_multi.is_error);
        assert!(fs::read_to_string(ws.join("src/hello.rs"))
            .unwrap()
            .contains("\"hi\""));

        let ok_multi = rt
            .execute(
                &ws,
                "MultiEdit",
                &json!({
                    "file_path": "src/hello.rs",
                    "edits": [
                        { "old_string": "fn main()", "new_string": "pub fn main()" },
                        { "old_string": "\"hi\"", "new_string": "\"hello\"" }
                    ]
                }),
            )
            .await
            .unwrap();
        assert!(!ok_multi.is_error);
        let md = ok_multi.diff.unwrap();
        assert_eq!(md.additions, 2);
        assert_eq!(md.deletions, 2);

        let ls = rt.execute(&ws, "LS", &json!({})).await.unwrap();
        assert!(ls.content.contains("src/"));
        assert!(ls.content.contains("dup.txt"));

        let _ = fs::remove_dir_all(&ws);
    }

    #[test]
    fn test_diff_and_checkpoint_rollback() {
        let ws = temp_workspace();
        let store = UccStore::open_in_memory().unwrap();
        let session = store
            .create_session(ucc_core::CreateSessionRequest {
                title: Some("test".into()),
                workspace_path: ws.to_string_lossy().to_string(),
                model: None,
                permission_mode: None,
                backend: None,
                system_prompt: None,
            })
            .unwrap();

        let existing = ws.join("a.txt");
        fs::write(&existing, "line1\nline2\n").unwrap();

        let s1 = capture_file_before(&ws, "a.txt").unwrap();
        let s2 = capture_file_before(&ws, "new.txt").unwrap();
        assert!(s1.existed);
        assert!(!s2.existed);

        fs::write(&existing, "line1\nchanged\n").unwrap();
        fs::write(ws.join("new.txt"), "created\n").unwrap();

        let s1 = finalize_file_after(s1, &ws).unwrap();
        let s2 = finalize_file_after(s2, &ws).unwrap();
        assert_ne!(s1.sha256_before, s1.sha256_after);

        let diff = compute_file_diff(
            "a.txt",
            s1.content_before.as_deref(),
            s1.content_after.as_deref(),
        );
        assert_eq!(diff.additions, 1);
        assert_eq!(diff.deletions, 1);
        assert!(diff
            .hunks
            .iter()
            .flat_map(|h| &h.lines)
            .any(|l| l.kind == DiffLineKind::Added && l.content.contains("changed")));

        let cp = store
            .save_checkpoint(&session.id, None, "before edit", &[s1, s2])
            .unwrap();
        let rt = ToolRuntime::new();
        let rb = rt.rollback_checkpoint(&store, &ws, &cp.id).unwrap();
        assert_eq!(rb.restored_files, vec!["a.txt"]);
        assert_eq!(rb.removed_files, vec!["new.txt"]);
        assert_eq!(fs::read_to_string(&existing).unwrap(), "line1\nline2\n");
        assert!(!ws.join("new.txt").exists());

        let _ = fs::remove_dir_all(&ws);
    }

    #[test]
    fn test_glob_grep_and_path_traversal_guard() {
        let ws = temp_workspace();
        fs::create_dir_all(ws.join("sub")).unwrap();
        fs::write(ws.join("sub/alpha.rs"), "pub fn needle_fn() {}\nlet x = 1;\n").unwrap();
        fs::write(ws.join("sub/beta.ts"), "export const needle = 42;\n").unwrap();

        let glob = search_tools::exec_glob(&ws, &json!({ "pattern": "**/*.rs" })).unwrap();
        assert!(glob.content.contains("sub/alpha.rs"));
        assert!(!glob.content.contains("beta.ts"));

        let grep_files = search_tools::exec_grep(
            &ws,
            &json!({ "pattern": "needle", "output_mode": "files_with_matches" }),
        )
        .unwrap();
        assert!(grep_files.content.contains("sub/alpha.rs"));
        assert!(grep_files.content.contains("sub/beta.ts"));

        let grep_rust = search_tools::exec_grep(
            &ws,
            &json!({ "pattern": "needle", "type": "rs", "output_mode": "count" }),
        )
        .unwrap();
        assert_eq!(grep_rust.content.trim(), "sub/alpha.rs:1");

        assert!(resolve_workspace_path(&ws, "../../etc/passwd").is_err());

        let _ = fs::remove_dir_all(&ws);
    }

    #[test]
    fn test_mcp_jsonrpc_prompts_and_workspace_discovery() {
        let sse = "event: message\ndata: {\"jsonrpc\":\"2.0\",\"id\":1,\"result\":{\"tools\":[{\"name\":\"ping\",\"description\":\"pong\",\"inputSchema\":{\"type\":\"object\"}}]}}\n\n";
        let parsed = mcp::parse_jsonrpc_response_body(sse).unwrap();
        let tools = mcp::parse_tools_list("srv1", "Test", &parsed["result"]);
        assert_eq!(tools.len(), 1);
        assert_eq!(tools[0].name, "ping");

        let prompts_val = json!({
            "prompts": [{
                "name": "review_pr",
                "description": "Review a pull request",
                "arguments": [{ "name": "diff", "description": "Git diff", "required": true }]
            }]
        });
        let prompts = mcp::parse_prompts_list("srv1", "Test", &prompts_val);
        assert_eq!(prompts.len(), 1);
        assert_eq!(prompts[0].name, "review_pr");
        assert!(prompts[0].arguments[0].required);

        let ws = temp_workspace();
        fs::write(
            ws.join(".mcp.json"),
            r#"{"mcpServers":{"free":{"type":"http","url":"http://127.0.0.1:31415/mcp"}}}"#,
        )
        .unwrap();
        let cfgs = mcp::parse_mcp_json_file(&ws.join(".mcp.json"), "project");
        assert_eq!(cfgs.len(), 1);
        assert_eq!(cfgs[0].transport, McpTransport::Http);
        assert_eq!(cfgs[0].url.as_deref(), Some("http://127.0.0.1:31415/mcp"));

        let _ = fs::remove_dir_all(&ws);
    }

    #[test]
    fn test_project_context_discovery_and_frontmatter() {
        let ws = temp_workspace();
        fs::write(ws.join("CLAUDE.md"), "# Project Rules\nUse Rust.").unwrap();
        fs::create_dir_all(ws.join(".claude/skills/demo")).unwrap();
        fs::write(
            ws.join(".claude/skills/demo/SKILL.md"),
            "---\nname: demo-skill\ndescription: A demo skill\n---\n# Body\nDo stuff.",
        )
        .unwrap();
        fs::create_dir_all(ws.join(".claude/commands")).unwrap();
        fs::write(
            ws.join(".claude/commands/review.md"),
            "---\ndescription: Review diff\n---\nPlease review git diff.",
        )
        .unwrap();

        let ctx = context::load_project_context_impl(&ws).unwrap();
        assert!(ctx.claude_md.iter().any(|c| c.scope == "project" && c.content.contains("Use Rust")));
        assert!(ctx.skills.iter().any(|s| s.name == "demo-skill" && s.description == "A demo skill"));
        assert!(ctx.commands.iter().any(|c| c.name == "/review" && c.scope == "project"));
        assert!(ctx.commands.iter().any(|c| c.name == "/compact" && c.scope == "builtin"));

        let _ = fs::remove_dir_all(&ws);
    }

    #[test]
    fn test_tool_definitions_complete() {
        let rt = ToolRuntime::new();
        let names: Vec<String> = rt.tool_definitions().into_iter().map(|t| t.name).collect();
        for expected in [
            "Read",
            "Write",
            "Edit",
            "MultiEdit",
            "LS",
            "Glob",
            "Grep",
            "RepoMap",
            "SymbolSearch",
            "Bash",
            "BashBackground",
            "TaskOutput",
            "TaskKill",
            "Browser",
            "TodoWrite",
            "WebSearch",
            "WebFetch",
            "AskUserQuestion",
            "Agent",
        ] {
            assert!(names.contains(&expected.to_string()), "missing tool {expected}");
        }
    }

    #[test]
    fn test_subagent_stack_and_session_id_extract() {
        let mut stack = SubagentStack::default();
        stack.push(
            "tu_1".into(),
            ucc_core::SubagentInfo {
                id: "sa_1".into(),
                parent_session_id: "s".into(),
                parent_run_id: "r".into(),
                tool_use_id: Some("tu_1".into()),
                name: "Agent".into(),
                description: "task".into(),
                prompt: "p".into(),
                model: "auto".into(),
                status: ucc_core::SubagentStatus::Running,
                result_summary: None,
                tool_calls: 0,
                input_tokens: 0,
                output_tokens: 0,
                started_at: "t".into(),
                ended_at: None,
                worktree_path: None,
                branch: None,
            },
        );
        assert!(stack.current().is_some());
        let closed = stack.close_for_tool_result("tu_1").unwrap();
        assert_eq!(closed.id, "sa_1");
        assert!(stack.current().is_none());

        let sid = claude_cli::extract_session_id(&json!({"system": {"session_id": "abc-123"}}));
        assert_eq!(sid.as_deref(), Some("abc-123"));
    }

    #[test]
    fn test_save_claude_md_policy_and_canonical_guard() {
        let ws = temp_workspace();
        let outside = temp_workspace();
        let rt = ToolRuntime::new();

        for name in ["CLAUDE.md", "CLAUDE.local.md", "AGENTS.md"] {
            let diff = rt
                .save_claude_md(&ws, name, &format!("# {name}\nhello\n"))
                .unwrap();
            assert!(diff.is_new);
            assert!(ws.join(name).is_file());
        }

        let nested_diff = rt
            .save_claude_md(&ws, "sub/CLAUDE.md", "# nested\n")
            .unwrap();
        assert!(nested_diff.is_new);

        assert!(rt.save_claude_md(&ws, "evil.rs", "fn main() {}").is_err());

        let outside_claude = outside.join("CLAUDE.md");
        assert!(rt
            .save_claude_md(&ws, &outside_claude.to_string_lossy(), "# nope")
            .is_err());
        assert!(rt.save_claude_md(&ws, "../CLAUDE.md", "# nope").is_err());

        if let Some(home) = std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME")) {
            let global_path = std::path::PathBuf::from(home).join(".claude").join("CLAUDE.md");
            if let Ok(orig) = std::fs::read_to_string(&global_path) {
                assert!(rt
                    .save_claude_md(&ws, &global_path.to_string_lossy(), &orig)
                    .is_ok());
            } else {
                assert!(rt
                    .save_claude_md(&ws, &global_path.to_string_lossy(), "# temp test")
                    .is_ok());
                let _ = fs::remove_file(&global_path);
            }
        }

        let canon = checkpoint::resolve_workspace_path(&ws, "deep/new/file.txt").unwrap();
        assert!(checkpoint::path_is_within(&canon, &ws));

        #[cfg(windows)]
        {
            let link = ws.join("escape_junction");
            let status = std::process::Command::new("cmd")
                .args([
                    "/C",
                    "mklink",
                    "/J",
                    &link.to_string_lossy(),
                    &outside.to_string_lossy(),
                ])
                .output();
            if status.map(|o| o.status.success()).unwrap_or(false) {
                assert!(
                    checkpoint::resolve_workspace_path(&ws, "escape_junction/secret.txt").is_err()
                );
                let _ = fs::remove_dir(&link);
            }
        }

        let _ = fs::remove_dir_all(&ws);
        let _ = fs::remove_dir_all(&outside);
    }

    #[test]
    fn test_tree_sitter_repo_map_and_symbol_search() {
        let ws = temp_workspace();
        fs::write(
            ws.join("lib.rs"),
            "pub struct Engine {}\npub trait Runner { fn run(&self); }\nimpl Runner for Engine { fn run(&self) {} }\npub fn boot_engine() {}\n",
        )
        .unwrap();
        fs::write(
            ws.join("app.ts"),
            "export interface Config { host: string }\nexport class Client { connect() {} }\nexport const helperFn = () => 1;\n",
        )
        .unwrap();
        fs::write(
            ws.join("script.py"),
            "class Worker:\n    def execute(self):\n        pass\ndef launch_all():\n    pass\n",
        )
        .unwrap();

        let rt = ToolRuntime::new();
        let map = rt.build_repo_map(&ws, 50, 200).unwrap();
        assert_eq!(map.file_count, 3);
        assert!(map.symbols.iter().any(|s| s.name == "Engine" && s.kind == "struct"));
        assert!(map.symbols.iter().any(|s| s.name == "boot_engine" && s.kind == "function"));
        assert!(map.symbols.iter().any(|s| s.name == "Config" && s.kind == "interface"));
        assert!(map.symbols.iter().any(|s| s.name == "Client" && s.kind == "class"));
        assert!(map.symbols.iter().any(|s| s.name == "helperFn" && s.kind == "function"));
        assert!(map.symbols.iter().any(|s| s.name == "Worker" && s.kind == "class"));
        assert!(map.symbols.iter().any(|s| s.name == "execute" && s.kind == "method"));
        assert!(map.symbols.iter().any(|s| s.name == "launch_all" && s.kind == "function"));

        let found = rt.find_symbols(&ws, "boot").unwrap();
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].name, "boot_engine");

        let _ = fs::remove_dir_all(&ws);
    }

    #[test]
    fn test_rtk_shell_compression() {
        let noisy = "\x1b[32mCompiling foo v0.1.0\x1b[0m\nCompiling bar v0.2.0\nCompiling baz v0.3.0\nCompiling qux v0.4.0\nCompiling quux v0.5.0\nwarning: unused variable x\nerror[E0308]: mismatched types\n\n\n\ntest result: FAILED. 0 passed; 1 failed;\n";
        let out = compress_shell_output(noisy);
        assert!(!out.contains("\x1b["));
        assert!(out.contains("condensed"));
        assert!(out.contains("warning: unused variable x"));
        assert!(out.contains("error[E0308]: mismatched types"));
        assert!(out.contains("test result: FAILED"));
    }

    #[tokio::test]
    async fn test_bash_job_object_timeout_and_worktree_merge() {
        let ws = temp_workspace();
        let rt = ToolRuntime::new();

        // Timeout cleanly returns error result (JobObject kills tree on Windows).
        let timed = rt
            .execute_with_options(
                &ws,
                "Bash",
                &json!({ "command": "Start-Sleep -Seconds 10", "timeout_ms": 1000 }),
                None,
                true,
            )
            .await
            .unwrap();
        assert!(timed.is_error);
        assert!(timed.content.to_lowercase().contains("timed out"));

        // Worktree create & merge test.
        let init = std::process::Command::new("git")
            .args(["init", "-b", "main"])
            .current_dir(&ws)
            .output();
        if init.map(|o| o.status.success()).unwrap_or(false) {
            let _ = std::process::Command::new("git")
                .args(["config", "user.email", "test@ucc.local"])
                .current_dir(&ws)
                .output();
            let _ = std::process::Command::new("git")
                .args(["config", "user.name", "UCC Test"])
                .current_dir(&ws)
                .output();
            fs::write(ws.join("base.txt"), "base\n").unwrap();
            let _ = std::process::Command::new("git")
                .args(["add", "-A"])
                .current_dir(&ws)
                .output();
            let _ = std::process::Command::new("git")
                .args(["commit", "-m", "init"])
                .current_dir(&ws)
                .output();

            let wt_dir = temp_workspace();
            let _ = fs::remove_dir_all(&wt_dir);
            let wt = rt.git_create_worktree(&ws, "feat-sub", &wt_dir).unwrap();
            assert_eq!(wt.branch.as_deref(), Some("feat-sub"));
            fs::write(wt_dir.join("added.txt"), "from worktree\n").unwrap();
            rt.git_stage(&wt_dir, &[]).unwrap();
            rt.git_commit(&wt_dir, "add file in wt").unwrap();

            let merged = rt.git_merge_worktree(&ws, "feat-sub", Some(&wt_dir)).unwrap();
            assert!(merged.success);
            assert!(ws.join("added.txt").is_file());
        }

        let _ = fs::remove_dir_all(&ws);
    }

    #[test]
    fn test_lsp_diagnostics_parser() {
        let ws = temp_workspace();
        let uri = if cfg!(windows) {
            format!("file:///{}/src/main.rs", ws.to_string_lossy().replace('\\', "/"))
        } else {
            format!("file://{}/src/main.rs", ws.to_string_lossy())
        };
        let params = json!({
            "uri": uri,
            "diagnostics": [{
                "range": { "start": { "line": 4, "character": 2 } },
                "severity": 1,
                "code": "E0308",
                "source": "rustc",
                "message": "mismatched types"
            }]
        });
        let (rel, diags) = lsp::parse_publish_diagnostics(&ws, &params).unwrap();
        assert!(rel.ends_with("src/main.rs"));
        assert_eq!(diags.len(), 1);
        assert_eq!(diags[0].line, 5);
        assert_eq!(diags[0].column, 3);
        assert_eq!(diags[0].severity, "error");
        let _ = fs::remove_dir_all(&ws);
    }
}
