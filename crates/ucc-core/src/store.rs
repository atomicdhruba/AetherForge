//! Thread-safe SQLite WAL persistence store for AetherForge.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use chrono::Utc;
use rand::RngCore;
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::Value;
use sha2::{Digest, Sha256};
use uuid::Uuid;

use crate::error::{Result, UccError};
use crate::settings::default_app_settings;
use crate::types::{
    AgentBackend, AgentEvent, AppApiKeyCreated, AppApiKeyInfo, AppSettings, Checkpoint,
    CheckpointSummary, ContentBlock, CreateSessionRequest, FileSnapshot, ForkSessionRequest,
    GatewayMode, HookMatcher, InterruptedRunInfo, McpServerConfig, PermissionMode, PermissionRule,
    PermissionRuleAction, RunStatus, Session, SessionRun, SessionSearchHit, SessionSummary,
    StopReason, SubagentInfo, SubagentStatus, TodoItem, TokenUsage, Turn, TurnRole,
    UpdateSessionRequest, UpsertVaultKeyRequest, VaultKeyInfo, VaultModelInfo, VaultModelInput,
};
use crate::vault::{
    decrypt_secret_hex, encrypt_secret_hex, generate_master_key, load_or_create_master_key,
    mask_secret,
};

const SCHEMA_SQL: &str = r#"
PRAGMA journal_mode = WAL;
PRAGMA foreign_keys = ON;
PRAGMA busy_timeout = 5000;

CREATE TABLE IF NOT EXISTS schema_migrations (
    version INTEGER PRIMARY KEY,
    applied_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS sessions (
    id TEXT PRIMARY KEY,
    title TEXT NOT NULL,
    workspace_path TEXT NOT NULL,
    model TEXT NOT NULL,
    permission_mode TEXT NOT NULL,
    backend TEXT NOT NULL,
    system_prompt TEXT,
    parent_session_id TEXT REFERENCES sessions(id) ON DELETE SET NULL,
    forked_from_turn_id TEXT,
    claude_cli_session_id TEXT,
    worktree_path TEXT,
    pinned INTEGER NOT NULL DEFAULT 0,
    archived INTEGER NOT NULL DEFAULT 0,
    total_input_tokens INTEGER NOT NULL DEFAULT 0,
    total_output_tokens INTEGER NOT NULL DEFAULT 0,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS runs (
    id TEXT PRIMARY KEY,
    session_id TEXT NOT NULL REFERENCES sessions(id) ON DELETE CASCADE,
    status TEXT NOT NULL,
    model TEXT NOT NULL,
    routed_via TEXT,
    routing_strategy TEXT,
    compression_header TEXT,
    error_message TEXT,
    input_tokens INTEGER NOT NULL DEFAULT 0,
    output_tokens INTEGER NOT NULL DEFAULT 0,
    web_search_requests INTEGER NOT NULL DEFAULT 0,
    started_at TEXT NOT NULL,
    ended_at TEXT
);

CREATE TABLE IF NOT EXISTS turns (
    id TEXT PRIMARY KEY,
    session_id TEXT NOT NULL REFERENCES sessions(id) ON DELETE CASCADE,
    run_id TEXT REFERENCES runs(id) ON DELETE SET NULL,
    seq INTEGER NOT NULL,
    role TEXT NOT NULL,
    content_json TEXT NOT NULL,
    model TEXT,
    stop_reason TEXT,
    usage_json TEXT,
    checkpoint_id TEXT,
    compacted INTEGER NOT NULL DEFAULT 0,
    created_at TEXT NOT NULL,
    UNIQUE(session_id, seq)
);

CREATE TABLE IF NOT EXISTS checkpoints (
    id TEXT PRIMARY KEY,
    session_id TEXT NOT NULL REFERENCES sessions(id) ON DELETE CASCADE,
    turn_id TEXT,
    label TEXT NOT NULL,
    created_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS checkpoint_files (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    checkpoint_id TEXT NOT NULL REFERENCES checkpoints(id) ON DELETE CASCADE,
    path TEXT NOT NULL,
    existed INTEGER NOT NULL,
    content_before TEXT,
    content_after TEXT,
    sha256_before TEXT,
    sha256_after TEXT
);

CREATE TABLE IF NOT EXISTS todos (
    session_id TEXT PRIMARY KEY REFERENCES sessions(id) ON DELETE CASCADE,
    items_json TEXT NOT NULL,
    updated_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS permission_rules (
    id TEXT PRIMARY KEY,
    tool_pattern TEXT NOT NULL,
    argument_pattern TEXT,
    action TEXT NOT NULL,
    scope TEXT NOT NULL DEFAULT 'global',
    created_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS mcp_servers (
    id TEXT PRIMARY KEY,
    config_json TEXT NOT NULL,
    updated_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS hooks (
    id TEXT PRIMARY KEY,
    matcher_json TEXT NOT NULL,
    updated_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS subagents (
    id TEXT PRIMARY KEY,
    parent_session_id TEXT NOT NULL REFERENCES sessions(id) ON DELETE CASCADE,
    parent_run_id TEXT NOT NULL,
    tool_use_id TEXT,
    name TEXT NOT NULL,
    description TEXT NOT NULL,
    prompt TEXT NOT NULL,
    model TEXT NOT NULL,
    status TEXT NOT NULL,
    result_summary TEXT,
    tool_calls INTEGER NOT NULL DEFAULT 0,
    input_tokens INTEGER NOT NULL DEFAULT 0,
    output_tokens INTEGER NOT NULL DEFAULT 0,
    started_at TEXT NOT NULL,
    ended_at TEXT,
    worktree_path TEXT,
    branch TEXT
);

CREATE TABLE IF NOT EXISTS settings (
    key TEXT PRIMARY KEY,
    value_json TEXT NOT NULL,
    updated_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS events (
    cursor INTEGER PRIMARY KEY AUTOINCREMENT,
    session_id TEXT NOT NULL,
    run_id TEXT,
    event_type TEXT NOT NULL,
    payload_json TEXT NOT NULL,
    created_at TEXT NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_turns_session_seq ON turns(session_id, seq);
CREATE INDEX IF NOT EXISTS idx_runs_session ON runs(session_id, started_at);
CREATE INDEX IF NOT EXISTS idx_checkpoints_session ON checkpoints(session_id, created_at);
CREATE INDEX IF NOT EXISTS idx_events_session_cursor ON events(session_id, cursor);
CREATE INDEX IF NOT EXISTS idx_subagents_session ON subagents(parent_session_id, started_at);

CREATE VIRTUAL TABLE IF NOT EXISTS turns_fts USING fts5(
    turn_id UNINDEXED,
    session_id UNINDEXED,
    seq UNINDEXED,
    role UNINDEXED,
    content_text
);

CREATE TABLE IF NOT EXISTS semantic_chunks (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    workspace_path TEXT NOT NULL,
    file_path TEXT NOT NULL,
    start_line INTEGER NOT NULL,
    end_line INTEGER NOT NULL,
    symbol_name TEXT NOT NULL,
    content TEXT NOT NULL,
    embedding_blob BLOB NOT NULL,
    updated_at TEXT NOT NULL,
    UNIQUE(workspace_path, file_path, start_line, end_line)
);

CREATE INDEX IF NOT EXISTS idx_semantic_chunks_workspace ON semantic_chunks(workspace_path);

CREATE TABLE IF NOT EXISTS vault_keys (
    id TEXT PRIMARY KEY,
    platform TEXT NOT NULL,
    label TEXT NOT NULL DEFAULT '',
    encrypted_key TEXT NOT NULL DEFAULT '',
    iv TEXT NOT NULL DEFAULT '',
    auth_tag TEXT NOT NULL DEFAULT '',
    base_url TEXT,
    enabled INTEGER NOT NULL DEFAULT 1,
    priority INTEGER NOT NULL DEFAULT 100,
    status TEXT NOT NULL DEFAULT 'untested',
    last_error TEXT,
    last_checked_at TEXT,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS app_api_keys (
    id TEXT PRIMARY KEY,
    name TEXT NOT NULL,
    key_prefix TEXT NOT NULL,
    key_hash TEXT NOT NULL,
    encrypted_key TEXT NOT NULL,
    iv TEXT NOT NULL,
    auth_tag TEXT NOT NULL,
    enabled INTEGER NOT NULL DEFAULT 1,
    last_used_at TEXT,
    created_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS vault_models (
    id TEXT PRIMARY KEY,
    platform TEXT NOT NULL,
    model_id TEXT NOT NULL,
    display_name TEXT NOT NULL,
    context_window INTEGER,
    supports_vision INTEGER NOT NULL DEFAULT 0,
    supports_tools INTEGER NOT NULL DEFAULT 1,
    supports_thinking INTEGER NOT NULL DEFAULT 0,
    intelligence_rank INTEGER NOT NULL DEFAULT 50,
    speed_rank INTEGER NOT NULL DEFAULT 50,
    enabled INTEGER NOT NULL DEFAULT 1,
    priority INTEGER NOT NULL DEFAULT 100,
    source TEXT NOT NULL DEFAULT 'imported',
    created_at TEXT NOT NULL,
    monthly_token_budget TEXT NOT NULL DEFAULT '',
    monthly_token_budget_tokens INTEGER,
    rpm_limit INTEGER,
    rpd_limit INTEGER,
    tpm_limit INTEGER,
    tpd_limit INTEGER,
    UNIQUE(platform, model_id)
);

CREATE TABLE IF NOT EXISTS model_monthly_usage (
    platform TEXT NOT NULL,
    model_id TEXT NOT NULL,
    month TEXT NOT NULL,
    tokens INTEGER NOT NULL DEFAULT 0,
    updated_at TEXT NOT NULL,
    PRIMARY KEY (platform, model_id, month)
);

CREATE INDEX IF NOT EXISTS idx_vault_keys_platform ON vault_keys(platform, enabled, priority);
CREATE INDEX IF NOT EXISTS idx_vault_models_platform ON vault_models(platform, enabled, priority);
"#;

/// Stored semantic chunk row: `(file_path, start_line, end_line, symbol_name, content, embedding)`.
pub type SemanticChunkRow = (String, u32, u32, String, String, Vec<f32>);

type VaultKeyExistingRow = (
    String,
    String,
    String,
    String,
    String,
    Option<String>,
    bool,
    i32,
    String,
    Option<String>,
    Option<String>,
    String,
);

#[derive(Clone)]
pub struct UccStore {
    conn: Arc<Mutex<Connection>>,
    data_dir: Option<PathBuf>,
    master_key: [u8; 32],
}

impl UccStore {
    pub fn open(path: &Path) -> Result<Self> {
        let data_dir = path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .map(PathBuf::from);
        if let Some(dir) = &data_dir {
            std::fs::create_dir_all(dir)?;
        }
        let master_key = match &data_dir {
            Some(dir) => load_or_create_master_key(dir)?,
            None => generate_master_key(),
        };
        let conn = Connection::open(path)?;
        Self::init_conn(conn, data_dir, master_key)
    }

    pub fn open_in_memory() -> Result<Self> {
        let conn = Connection::open_in_memory()?;
        Self::init_conn(conn, None, generate_master_key())
    }

    pub fn data_dir(&self) -> Option<&Path> {
        self.data_dir.as_deref()
    }

    fn init_conn(
        conn: Connection,
        data_dir: Option<PathBuf>,
        master_key: [u8; 32],
    ) -> Result<Self> {
        conn.execute_batch(SCHEMA_SQL)?;
        conn.execute(
            "INSERT OR IGNORE INTO schema_migrations (version, applied_at) VALUES (1, ?1)",
            params![now_rfc3339()],
        )?;
        Self::migrate_v2(&conn)?;
        Self::migrate_v3(&conn)?;
        Self::migrate_v4(&conn)?;
        Ok(Self {
            conn: Arc::new(Mutex::new(conn)),
            data_dir,
            master_key,
        })
    }

    fn migrate_v4(conn: &Connection) -> Result<()> {
        let mut cols = std::collections::HashSet::new();
        {
            let mut stmt = conn.prepare("PRAGMA table_info(vault_models)")?;
            let rows = stmt.query_map([], |row| row.get::<_, String>(1))?;
            for name in rows {
                cols.insert(name?);
            }
        }
        let additions = [
            (
                "monthly_token_budget",
                "ALTER TABLE vault_models ADD COLUMN monthly_token_budget TEXT NOT NULL DEFAULT ''",
            ),
            (
                "monthly_token_budget_tokens",
                "ALTER TABLE vault_models ADD COLUMN monthly_token_budget_tokens INTEGER",
            ),
            (
                "rpm_limit",
                "ALTER TABLE vault_models ADD COLUMN rpm_limit INTEGER",
            ),
            (
                "rpd_limit",
                "ALTER TABLE vault_models ADD COLUMN rpd_limit INTEGER",
            ),
            (
                "tpm_limit",
                "ALTER TABLE vault_models ADD COLUMN tpm_limit INTEGER",
            ),
            (
                "tpd_limit",
                "ALTER TABLE vault_models ADD COLUMN tpd_limit INTEGER",
            ),
        ];
        for (col, sql) in additions {
            if !cols.contains(col) {
                conn.execute_batch(sql)?;
            }
        }
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS model_monthly_usage (
                platform TEXT NOT NULL,
                model_id TEXT NOT NULL,
                month TEXT NOT NULL,
                tokens INTEGER NOT NULL DEFAULT 0,
                updated_at TEXT NOT NULL,
                PRIMARY KEY (platform, model_id, month)
            );",
        )?;
        let applied_v4: bool = conn
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM schema_migrations WHERE version = 4)",
                [],
                |row| row.get::<_, i64>(0),
            )?
            != 0;
        if !applied_v4 {
            conn.execute_batch("PRAGMA user_version = 4;")?;
            conn.execute(
                "INSERT OR IGNORE INTO schema_migrations (version, applied_at) VALUES (4, ?1)",
                params![now_rfc3339()],
            )?;
        } else {
            let uv: i64 = conn.query_row("PRAGMA user_version", [], |row| row.get(0))?;
            if uv < 4 {
                conn.execute_batch("PRAGMA user_version = 4;")?;
            }
        }
        Ok(())
    }

    fn migrate_v3(conn: &Connection) -> Result<()> {
        let applied_v3: bool = conn
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM schema_migrations WHERE version = 3)",
                [],
                |row| row.get::<_, i64>(0),
            )?
            != 0;
        if !applied_v3 {
            conn.execute_batch(
                "PRAGMA user_version = 3;",
            )?;
            conn.execute(
                "INSERT OR IGNORE INTO schema_migrations (version, applied_at) VALUES (3, ?1)",
                params![now_rfc3339()],
            )?;
        } else {
            let uv: i64 = conn.query_row("PRAGMA user_version", [], |row| row.get(0))?;
            if uv < 3 {
                conn.execute_batch("PRAGMA user_version = 3;")?;
            }
        }
        Ok(())
    }

    fn migrate_v2(conn: &Connection) -> Result<()> {
        // Ensure existing v1 `subagents` tables gain worktree_path & branch safely.
        let mut has_worktree = false;
        let mut has_branch = false;
        {
            let mut stmt = conn.prepare("PRAGMA table_info(subagents)")?;
            let cols = stmt.query_map([], |row| row.get::<_, String>(1))?;
            for col in cols {
                match col?.as_str() {
                    "worktree_path" => has_worktree = true,
                    "branch" => has_branch = true,
                    _ => {}
                }
            }
        }
        if !has_worktree {
            conn.execute("ALTER TABLE subagents ADD COLUMN worktree_path TEXT", [])?;
        }
        if !has_branch {
            conn.execute("ALTER TABLE subagents ADD COLUMN branch TEXT", [])?;
        }

        let applied_v2: bool = conn
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM schema_migrations WHERE version = 2)",
                [],
                |row| row.get::<_, i64>(0),
            )?
            != 0;
        if !applied_v2 {
            // Backfill FTS5 index for any turns created before v2.
            let mut rows_to_index: Vec<(String, String, i64, String, String)> = Vec::new();
            {
                let mut stmt = conn.prepare(
                    "SELECT id, session_id, seq, role, content_json FROM turns
                     WHERE id NOT IN (SELECT turn_id FROM turns_fts)",
                )?;
                let rows = stmt.query_map([], |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, i64>(2)?,
                        row.get::<_, String>(3)?,
                        row.get::<_, String>(4)?,
                    ))
                })?;
                for r in rows {
                    rows_to_index.push(r?);
                }
            }
            for (turn_id, session_id, seq, role, content_json) in rows_to_index {
                let blocks: Vec<ContentBlock> =
                    serde_json::from_str(&content_json).unwrap_or_default();
                let text = extract_turn_search_text(&blocks);
                conn.execute(
                    "INSERT INTO turns_fts (turn_id, session_id, seq, role, content_text)
                     VALUES (?1, ?2, ?3, ?4, ?5)",
                    params![turn_id, session_id, seq, role, text],
                )?;
            }
            conn.execute(
                "INSERT OR IGNORE INTO schema_migrations (version, applied_at) VALUES (2, ?1)",
                params![now_rfc3339()],
            )?;
        }
        Ok(())
    }

    fn lock(&self) -> Result<std::sync::MutexGuard<'_, Connection>> {
        self.conn
            .lock()
            .map_err(|_| UccError::Storage("SQLite mutex poisoned".to_string()))
    }

    // ------------------------------------------------------------------------
    // Settings
    // ------------------------------------------------------------------------

    pub fn get_settings(&self) -> Result<AppSettings> {
        let conn = self.lock()?;
        let raw: Option<String> = conn
            .query_row(
                "SELECT value_json FROM settings WHERE key = 'app_settings'",
                [],
                |row| row.get(0),
            )
            .optional()?;
        match raw {
            Some(json) => Ok(serde_json::from_str(&json)?),
            None => Ok(default_app_settings()),
        }
    }

    pub fn save_settings(&self, settings: &AppSettings) -> Result<()> {
        let json = serde_json::to_string(settings)?;
        let conn = self.lock()?;
        conn.execute(
            "INSERT INTO settings (key, value_json, updated_at) VALUES ('app_settings', ?1, ?2)
             ON CONFLICT(key) DO UPDATE SET value_json = excluded.value_json, updated_at = excluded.updated_at",
            params![json, now_rfc3339()],
        )?;
        Ok(())
    }

    pub fn get_setting_raw(&self, key: &str) -> Result<Option<Value>> {
        let conn = self.lock()?;
        let raw: Option<String> = conn
            .query_row(
                "SELECT value_json FROM settings WHERE key = ?1",
                params![key],
                |row| row.get(0),
            )
            .optional()?;
        raw.map(|s| serde_json::from_str(&s).map_err(Into::into))
            .transpose()
    }

    pub fn set_setting_raw(&self, key: &str, value: &Value) -> Result<()> {
        let json = serde_json::to_string(value)?;
        let conn = self.lock()?;
        conn.execute(
            "INSERT INTO settings (key, value_json, updated_at) VALUES (?1, ?2, ?3)
             ON CONFLICT(key) DO UPDATE SET value_json = excluded.value_json, updated_at = excluded.updated_at",
            params![key, json, now_rfc3339()],
        )?;
        Ok(())
    }

    /// One-time migration that moves legacy `Connect`/`Launch` installs onto the
    /// self-contained `BuiltIn` Rust FreeLLM Engine, while honoring any later
    /// explicit user switch back to an external mode.
    pub fn ensure_self_dependent_defaults(&self) -> Result<AppSettings> {
        let mut settings = self.get_settings()?;
        if self.get_setting_raw("self_dependent_v1")?.is_none() {
            if matches!(
                settings.gateway.mode,
                GatewayMode::Connect | GatewayMode::Launch
            ) {
                settings.gateway.mode = GatewayMode::BuiltIn;
                settings.gateway.auto_launch_freellmapi = false;
                settings.gateway.builtin_server_enabled = true;
                self.save_settings(&settings)?;
            }
            self.set_setting_raw("self_dependent_v1", &Value::Bool(true))?;
        }
        Ok(settings)
    }

    // ------------------------------------------------------------------------
    // Sessions
    // ------------------------------------------------------------------------

    pub fn create_session(&self, req: CreateSessionRequest) -> Result<Session> {
        let settings = self.get_settings()?;
        let now = now_rfc3339();
        let session = Session {
            id: Uuid::new_v4().to_string(),
            title: req.title.unwrap_or_else(|| "New Session".to_string()),
            workspace_path: req.workspace_path,
            model: req.model.unwrap_or(settings.default_model),
            permission_mode: req
                .permission_mode
                .unwrap_or(settings.default_permission_mode),
            backend: req.backend.unwrap_or(settings.default_backend),
            system_prompt: req.system_prompt,
            parent_session_id: None,
            forked_from_turn_id: None,
            claude_cli_session_id: None,
            worktree_path: None,
            pinned: false,
            archived: false,
            total_input_tokens: 0,
            total_output_tokens: 0,
            turn_count: 0,
            created_at: now.clone(),
            updated_at: now,
        };
        let conn = self.lock()?;
        conn.execute(
            "INSERT INTO sessions (
                id, title, workspace_path, model, permission_mode, backend,
                system_prompt, parent_session_id, forked_from_turn_id,
                claude_cli_session_id, worktree_path, pinned, archived,
                total_input_tokens, total_output_tokens, created_at, updated_at
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17)",
            params![
                session.id,
                session.title,
                session.workspace_path,
                session.model,
                enum_str(&session.permission_mode)?,
                enum_str(&session.backend)?,
                session.system_prompt,
                session.parent_session_id,
                session.forked_from_turn_id,
                session.claude_cli_session_id,
                session.worktree_path,
                session.pinned as i32,
                session.archived as i32,
                session.total_input_tokens as i64,
                session.total_output_tokens as i64,
                session.created_at,
                session.updated_at,
            ],
        )?;
        Ok(session)
    }

    pub fn get_session(&self, id: &str) -> Result<Session> {
        let conn = self.lock()?;
        conn.query_row(
            "SELECT s.id, s.title, s.workspace_path, s.model, s.permission_mode, s.backend,
                    s.system_prompt, s.parent_session_id, s.forked_from_turn_id,
                    s.claude_cli_session_id, s.worktree_path, s.pinned, s.archived,
                    s.total_input_tokens, s.total_output_tokens,
                    (SELECT COUNT(*) FROM turns t WHERE t.session_id = s.id),
                    s.created_at, s.updated_at
             FROM sessions s WHERE s.id = ?1",
            params![id],
            row_to_session,
        )
        .optional()?
        .ok_or_else(|| UccError::NotFound(format!("Session {id}")))
    }

    pub fn list_sessions(&self, include_archived: bool) -> Result<Vec<SessionSummary>> {
        let conn = self.lock()?;
        let sql = if include_archived {
            "SELECT s.id, s.title, s.workspace_path, s.model, s.permission_mode, s.backend,
                    s.parent_session_id, s.pinned, s.archived, s.total_input_tokens,
                    s.total_output_tokens,
                    (SELECT COUNT(*) FROM turns t WHERE t.session_id = s.id),
                    (SELECT r.status FROM runs r WHERE r.session_id = s.id ORDER BY r.started_at DESC LIMIT 1),
                    s.created_at, s.updated_at
             FROM sessions s
             ORDER BY s.pinned DESC, s.updated_at DESC"
        } else {
            "SELECT s.id, s.title, s.workspace_path, s.model, s.permission_mode, s.backend,
                    s.parent_session_id, s.pinned, s.archived, s.total_input_tokens,
                    s.total_output_tokens,
                    (SELECT COUNT(*) FROM turns t WHERE t.session_id = s.id),
                    (SELECT r.status FROM runs r WHERE r.session_id = s.id ORDER BY r.started_at DESC LIMIT 1),
                    s.created_at, s.updated_at
             FROM sessions s
             WHERE s.archived = 0
             ORDER BY s.pinned DESC, s.updated_at DESC"
        };
        let mut stmt = conn.prepare(sql)?;
        let rows = stmt.query_map([], row_to_session_summary)?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    }

    pub fn update_session(&self, id: &str, req: UpdateSessionRequest) -> Result<Session> {
        let mut session = self.get_session(id)?;
        if let Some(title) = req.title {
            session.title = title;
        }
        if let Some(model) = req.model {
            session.model = model;
        }
        if let Some(mode) = req.permission_mode {
            session.permission_mode = mode;
        }
        if let Some(backend) = req.backend {
            session.backend = backend;
        }
        if let Some(prompt) = req.system_prompt {
            session.system_prompt = Some(prompt);
        }
        if let Some(pinned) = req.pinned {
            session.pinned = pinned;
        }
        if let Some(archived) = req.archived {
            session.archived = archived;
        }
        if let Some(cli_id) = req.claude_cli_session_id {
            session.claude_cli_session_id = Some(cli_id);
        }
        if let Some(wt) = req.worktree_path {
            session.worktree_path = Some(wt);
        }
        session.updated_at = now_rfc3339();
        let conn = self.lock()?;
        conn.execute(
            "UPDATE sessions SET title=?2, model=?3, permission_mode=?4, backend=?5,
                system_prompt=?6, pinned=?7, archived=?8, claude_cli_session_id=?9,
                worktree_path=?10, updated_at=?11
             WHERE id=?1",
            params![
                session.id,
                session.title,
                session.model,
                enum_str(&session.permission_mode)?,
                enum_str(&session.backend)?,
                session.system_prompt,
                session.pinned as i32,
                session.archived as i32,
                session.claude_cli_session_id,
                session.worktree_path,
                session.updated_at,
            ],
        )?;
        Ok(session)
    }

    pub fn delete_session(&self, id: &str) -> Result<()> {
        let mut conn = self.lock()?;
        let tx = conn.transaction()?;
        tx.execute("DELETE FROM turns_fts WHERE session_id = ?1", params![id])?;
        let affected = tx.execute("DELETE FROM sessions WHERE id = ?1", params![id])?;
        if affected == 0 {
            return Err(UccError::NotFound(format!("Session {id}")));
        }
        tx.commit()?;
        Ok(())
    }

    pub fn fork_session(&self, req: ForkSessionRequest) -> Result<Session> {
        let source = self.get_session(&req.source_session_id)?;
        let source_turns = self.list_turns(&source.id)?;
        let cutoff_seq = if let Some(turn_id) = &req.up_to_turn_id {
            source_turns
                .iter()
                .find(|t| &t.id == turn_id)
                .map(|t| t.seq)
                .ok_or_else(|| UccError::NotFound(format!("Turn {turn_id}")))?
        } else {
            i64::MAX
        };

        let now = now_rfc3339();
        let forked = Session {
            id: Uuid::new_v4().to_string(),
            title: req.title.unwrap_or_else(|| format!("{} (fork)", source.title)),
            workspace_path: source.workspace_path,
            model: source.model,
            permission_mode: source.permission_mode,
            backend: source.backend,
            system_prompt: source.system_prompt,
            parent_session_id: Some(source.id.clone()),
            forked_from_turn_id: req.up_to_turn_id,
            claude_cli_session_id: None,
            worktree_path: source.worktree_path,
            pinned: false,
            archived: false,
            total_input_tokens: 0,
            total_output_tokens: 0,
            turn_count: 0,
            created_at: now.clone(),
            updated_at: now.clone(),
        };

        let mut conn = self.lock()?;
        let tx = conn.transaction()?;
        tx.execute(
            "INSERT INTO sessions (
                id, title, workspace_path, model, permission_mode, backend,
                system_prompt, parent_session_id, forked_from_turn_id,
                claude_cli_session_id, worktree_path, pinned, archived,
                total_input_tokens, total_output_tokens, created_at, updated_at
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, 0, 0, 0, 0, ?12, ?13)",
            params![
                forked.id,
                forked.title,
                forked.workspace_path,
                forked.model,
                enum_str(&forked.permission_mode)?,
                enum_str(&forked.backend)?,
                forked.system_prompt,
                forked.parent_session_id,
                forked.forked_from_turn_id,
                forked.claude_cli_session_id,
                forked.worktree_path,
                forked.created_at,
                forked.updated_at,
            ],
        )?;

        let mut count = 0u64;
        for turn in source_turns.into_iter().filter(|t| t.seq <= cutoff_seq) {
            let new_turn_id = Uuid::new_v4().to_string();
            let role_s = enum_str(&turn.role)?;
            let content_json = serde_json::to_string(&turn.content)?;
            let usage_json = turn.usage.as_ref().map(serde_json::to_string).transpose()?;
            let stop_str = turn.stop_reason.as_ref().map(enum_str).transpose()?;
            let search_text = extract_turn_search_text(&turn.content);
            tx.execute(
                "INSERT INTO turns (
                    id, session_id, run_id, seq, role, content_json, model,
                    stop_reason, usage_json, checkpoint_id, compacted, created_at
                ) VALUES (?1, ?2, NULL, ?3, ?4, ?5, ?6, ?7, ?8, NULL, ?9, ?10)",
                params![
                    new_turn_id,
                    forked.id,
                    turn.seq,
                    role_s,
                    content_json,
                    turn.model,
                    stop_str,
                    usage_json,
                    turn.compacted as i32,
                    turn.created_at,
                ],
            )?;
            tx.execute(
                "INSERT INTO turns_fts (turn_id, session_id, seq, role, content_text)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
                params![new_turn_id, forked.id, turn.seq, role_s, search_text],
            )?;
            count += 1;
        }
        tx.commit()?;
        drop(conn);
        let mut out = forked;
        out.turn_count = count;
        Ok(out)
    }

    pub fn add_session_tokens(&self, session_id: &str, input: u64, output: u64) -> Result<()> {
        let conn = self.lock()?;
        conn.execute(
            "UPDATE sessions SET total_input_tokens = total_input_tokens + ?2,
                total_output_tokens = total_output_tokens + ?3, updated_at = ?4
             WHERE id = ?1",
            params![session_id, input as i64, output as i64, now_rfc3339()],
        )?;
        Ok(())
    }

    // ------------------------------------------------------------------------
    // Runs & Turns
    // ------------------------------------------------------------------------

    pub fn create_run(&self, session_id: &str, model: &str) -> Result<SessionRun> {
        let run = SessionRun {
            id: Uuid::new_v4().to_string(),
            session_id: session_id.to_string(),
            status: RunStatus::Running,
            model: model.to_string(),
            routed_via: None,
            routing_strategy: None,
            compression_header: None,
            error_message: None,
            input_tokens: 0,
            output_tokens: 0,
            web_search_requests: 0,
            started_at: now_rfc3339(),
            ended_at: None,
        };
        let conn = self.lock()?;
        conn.execute(
            "INSERT INTO runs (id, session_id, status, model, started_at)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![
                run.id,
                run.session_id,
                enum_str(&run.status)?,
                run.model,
                run.started_at
            ],
        )?;
        Ok(run)
    }

    pub fn finish_run(
        &self,
        run_id: &str,
        status: RunStatus,
        error_message: Option<&str>,
        input_tokens: u64,
        output_tokens: u64,
        web_search_requests: u64,
    ) -> Result<()> {
        let conn = self.lock()?;
        conn.execute(
            "UPDATE runs SET status=?2, error_message=?3, input_tokens=?4,
                output_tokens=?5, web_search_requests=?6, ended_at=?7
             WHERE id=?1",
            params![
                run_id,
                enum_str(&status)?,
                error_message,
                input_tokens as i64,
                output_tokens as i64,
                web_search_requests as i64,
                now_rfc3339(),
            ],
        )?;
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    pub fn append_turn(
        &self,
        session_id: &str,
        run_id: Option<&str>,
        role: TurnRole,
        content: Vec<ContentBlock>,
        model: Option<String>,
        stop_reason: Option<StopReason>,
        usage: Option<TokenUsage>,
        checkpoint_id: Option<String>,
    ) -> Result<Turn> {
        let conn = self.lock()?;
        let next_seq: i64 = conn.query_row(
            "SELECT COALESCE(MAX(seq), 0) + 1 FROM turns WHERE session_id = ?1",
            params![session_id],
            |row| row.get(0),
        )?;
        let turn = Turn {
            id: Uuid::new_v4().to_string(),
            session_id: session_id.to_string(),
            run_id: run_id.map(ToOwned::to_owned),
            seq: next_seq,
            role,
            content,
            model,
            stop_reason,
            usage,
            checkpoint_id,
            compacted: false,
            created_at: now_rfc3339(),
        };
        let role_s = enum_str(&turn.role)?;
        let content_json = serde_json::to_string(&turn.content)?;
        let usage_json = turn.usage.as_ref().map(serde_json::to_string).transpose()?;
        let stop_str = turn.stop_reason.as_ref().map(enum_str).transpose()?;
        let search_text = extract_turn_search_text(&turn.content);
        conn.execute(
            "INSERT INTO turns (
                id, session_id, run_id, seq, role, content_json, model,
                stop_reason, usage_json, checkpoint_id, compacted, created_at
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, 0, ?11)",
            params![
                turn.id,
                turn.session_id,
                turn.run_id,
                turn.seq,
                role_s,
                content_json,
                turn.model,
                stop_str,
                usage_json,
                turn.checkpoint_id,
                turn.created_at,
            ],
        )?;
        conn.execute(
            "INSERT INTO turns_fts (turn_id, session_id, seq, role, content_text)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![turn.id, turn.session_id, turn.seq, role_s, search_text],
        )?;
        conn.execute(
            "UPDATE sessions SET updated_at = ?2 WHERE id = ?1",
            params![session_id, turn.created_at],
        )?;
        Ok(turn)
    }

    pub fn list_turns(&self, session_id: &str) -> Result<Vec<Turn>> {
        let conn = self.lock()?;
        let mut stmt = conn.prepare(
            "SELECT id, session_id, run_id, seq, role, content_json, model,
                    stop_reason, usage_json, checkpoint_id, compacted, created_at
             FROM turns WHERE session_id = ?1 ORDER BY seq ASC",
        )?;
        let rows = stmt.query_map(params![session_id], row_to_turn)?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    }

    pub fn mark_turns_compacted(&self, turn_ids: &[String]) -> Result<()> {
        let conn = self.lock()?;
        for id in turn_ids {
            conn.execute(
                "UPDATE turns SET compacted = 1 WHERE id = ?1",
                params![id],
            )?;
        }
        Ok(())
    }

    // ------------------------------------------------------------------------
    // Checkpoints
    // ------------------------------------------------------------------------

    pub fn save_checkpoint(
        &self,
        session_id: &str,
        turn_id: Option<&str>,
        label: &str,
        files: &[FileSnapshot],
    ) -> Result<Checkpoint> {
        let cp = Checkpoint {
            id: Uuid::new_v4().to_string(),
            session_id: session_id.to_string(),
            turn_id: turn_id.map(ToOwned::to_owned),
            label: label.to_string(),
            files: files.to_vec(),
            created_at: now_rfc3339(),
        };
        let conn = self.lock()?;
        conn.execute(
            "INSERT INTO checkpoints (id, session_id, turn_id, label, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![cp.id, cp.session_id, cp.turn_id, cp.label, cp.created_at],
        )?;
        for f in files {
            conn.execute(
                "INSERT INTO checkpoint_files (
                    checkpoint_id, path, existed, content_before, content_after,
                    sha256_before, sha256_after
                ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                params![
                    cp.id,
                    f.path,
                    f.existed as i32,
                    f.content_before,
                    f.content_after,
                    f.sha256_before,
                    f.sha256_after,
                ],
            )?;
        }
        Ok(cp)
    }

    pub fn list_checkpoints(&self, session_id: &str) -> Result<Vec<CheckpointSummary>> {
        let conn = self.lock()?;
        let mut stmt = conn.prepare(
            "SELECT c.id, c.session_id, c.turn_id, c.label,
                    (SELECT COUNT(*) FROM checkpoint_files f WHERE f.checkpoint_id = c.id),
                    c.created_at
             FROM checkpoints c WHERE c.session_id = ?1 ORDER BY c.created_at DESC",
        )?;
        let rows = stmt.query_map(params![session_id], |row| {
            Ok(CheckpointSummary {
                id: row.get(0)?,
                session_id: row.get(1)?,
                turn_id: row.get(2)?,
                label: row.get(3)?,
                file_count: row.get::<_, i64>(4)? as usize,
                created_at: row.get(5)?,
            })
        })?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    }

    pub fn get_checkpoint(&self, checkpoint_id: &str) -> Result<Checkpoint> {
        let conn = self.lock()?;
        let (id, session_id, turn_id, label, created_at): (
            String,
            String,
            Option<String>,
            String,
            String,
        ) = conn
            .query_row(
                "SELECT id, session_id, turn_id, label, created_at FROM checkpoints WHERE id = ?1",
                params![checkpoint_id],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?, row.get(4)?)),
            )
            .optional()?
            .ok_or_else(|| UccError::NotFound(format!("Checkpoint {checkpoint_id}")))?;
        let mut stmt = conn.prepare(
            "SELECT path, existed, content_before, content_after, sha256_before, sha256_after
             FROM checkpoint_files WHERE checkpoint_id = ?1 ORDER BY id ASC",
        )?;
        let rows = stmt.query_map(params![checkpoint_id], |row| {
            Ok(FileSnapshot {
                path: row.get(0)?,
                existed: row.get::<_, i32>(1)? != 0,
                content_before: row.get(2)?,
                content_after: row.get(3)?,
                sha256_before: row.get(4)?,
                sha256_after: row.get(5)?,
            })
        })?;
        let mut files = Vec::new();
        for row in rows {
            files.push(row?);
        }
        Ok(Checkpoint {
            id,
            session_id,
            turn_id,
            label,
            files,
            created_at,
        })
    }

    // ------------------------------------------------------------------------
    // Todos
    // ------------------------------------------------------------------------

    pub fn get_todos(&self, session_id: &str) -> Result<Vec<TodoItem>> {
        let conn = self.lock()?;
        let raw: Option<String> = conn
            .query_row(
                "SELECT items_json FROM todos WHERE session_id = ?1",
                params![session_id],
                |row| row.get(0),
            )
            .optional()?;
        match raw {
            Some(json) => Ok(serde_json::from_str(&json)?),
            None => Ok(Vec::new()),
        }
    }

    pub fn set_todos(&self, session_id: &str, items: &[TodoItem]) -> Result<()> {
        let json = serde_json::to_string(items)?;
        let conn = self.lock()?;
        conn.execute(
            "INSERT INTO todos (session_id, items_json, updated_at) VALUES (?1, ?2, ?3)
             ON CONFLICT(session_id) DO UPDATE SET items_json = excluded.items_json, updated_at = excluded.updated_at",
            params![session_id, json, now_rfc3339()],
        )?;
        Ok(())
    }

    // ------------------------------------------------------------------------
    // Permission Rules, MCP Servers, Hooks
    // ------------------------------------------------------------------------

    pub fn list_permission_rules(&self) -> Result<Vec<PermissionRule>> {
        let conn = self.lock()?;
        let mut stmt = conn.prepare(
            "SELECT id, tool_pattern, argument_pattern, action, scope, created_at
             FROM permission_rules ORDER BY created_at ASC",
        )?;
        let rows = stmt.query_map([], |row| {
            let action_s: String = row.get(3)?;
            Ok(PermissionRule {
                id: row.get(0)?,
                tool_pattern: row.get(1)?,
                argument_pattern: row.get(2)?,
                action: parse_enum(&action_s).unwrap_or(PermissionRuleAction::Ask),
                scope: row.get(4)?,
                created_at: row.get(5)?,
            })
        })?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    }

    pub fn upsert_permission_rule(&self, rule: &PermissionRule) -> Result<()> {
        let conn = self.lock()?;
        conn.execute(
            "INSERT INTO permission_rules (id, tool_pattern, argument_pattern, action, scope, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)
             ON CONFLICT(id) DO UPDATE SET tool_pattern = excluded.tool_pattern,
                argument_pattern = excluded.argument_pattern,
                action = excluded.action,
                scope = excluded.scope",
            params![
                rule.id,
                rule.tool_pattern,
                rule.argument_pattern,
                enum_str(&rule.action)?,
                rule.scope,
                rule.created_at,
            ],
        )?;
        Ok(())
    }

    pub fn delete_permission_rule(&self, id: &str) -> Result<()> {
        let conn = self.lock()?;
        conn.execute("DELETE FROM permission_rules WHERE id = ?1", params![id])?;
        Ok(())
    }

    pub fn list_mcp_servers(&self) -> Result<Vec<McpServerConfig>> {
        let conn = self.lock()?;
        let mut stmt =
            conn.prepare("SELECT config_json FROM mcp_servers ORDER BY updated_at ASC")?;
        let rows = stmt.query_map([], |row| row.get::<_, String>(0))?;
        let mut out = Vec::new();
        for row in rows {
            out.push(serde_json::from_str(&row?)?);
        }
        Ok(out)
    }

    pub fn upsert_mcp_server(&self, cfg: &McpServerConfig) -> Result<()> {
        let json = serde_json::to_string(cfg)?;
        let conn = self.lock()?;
        conn.execute(
            "INSERT INTO mcp_servers (id, config_json, updated_at) VALUES (?1, ?2, ?3)
             ON CONFLICT(id) DO UPDATE SET config_json = excluded.config_json, updated_at = excluded.updated_at",
            params![cfg.id, json, now_rfc3339()],
        )?;
        Ok(())
    }

    pub fn delete_mcp_server(&self, id: &str) -> Result<()> {
        let conn = self.lock()?;
        conn.execute("DELETE FROM mcp_servers WHERE id = ?1", params![id])?;
        Ok(())
    }

    pub fn list_hooks(&self) -> Result<Vec<HookMatcher>> {
        let conn = self.lock()?;
        let mut stmt = conn.prepare("SELECT matcher_json FROM hooks ORDER BY updated_at ASC")?;
        let rows = stmt.query_map([], |row| row.get::<_, String>(0))?;
        let mut out = Vec::new();
        for row in rows {
            out.push(serde_json::from_str(&row?)?);
        }
        Ok(out)
    }

    pub fn upsert_hook(&self, matcher: &HookMatcher) -> Result<()> {
        let json = serde_json::to_string(matcher)?;
        let conn = self.lock()?;
        conn.execute(
            "INSERT INTO hooks (id, matcher_json, updated_at) VALUES (?1, ?2, ?3)
             ON CONFLICT(id) DO UPDATE SET matcher_json = excluded.matcher_json, updated_at = excluded.updated_at",
            params![matcher.id, json, now_rfc3339()],
        )?;
        Ok(())
    }

    pub fn delete_hook(&self, id: &str) -> Result<()> {
        let conn = self.lock()?;
        conn.execute("DELETE FROM hooks WHERE id = ?1", params![id])?;
        Ok(())
    }

    // ------------------------------------------------------------------------
    // Subagents & Event Cursor Log
    // ------------------------------------------------------------------------

    pub fn upsert_subagent(&self, info: &SubagentInfo) -> Result<()> {
        let conn = self.lock()?;
        conn.execute(
            "INSERT INTO subagents (
                id, parent_session_id, parent_run_id, tool_use_id, name, description,
                prompt, model, status, result_summary, tool_calls, input_tokens,
                output_tokens, started_at, ended_at, worktree_path, branch
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17)
            ON CONFLICT(id) DO UPDATE SET
                status = excluded.status,
                result_summary = excluded.result_summary,
                tool_calls = excluded.tool_calls,
                input_tokens = excluded.input_tokens,
                output_tokens = excluded.output_tokens,
                ended_at = excluded.ended_at,
                worktree_path = excluded.worktree_path,
                branch = excluded.branch",
            params![
                info.id,
                info.parent_session_id,
                info.parent_run_id,
                info.tool_use_id,
                info.name,
                info.description,
                info.prompt,
                info.model,
                enum_str(&info.status)?,
                info.result_summary,
                info.tool_calls as i64,
                info.input_tokens as i64,
                info.output_tokens as i64,
                info.started_at,
                info.ended_at,
                info.worktree_path,
                info.branch,
            ],
        )?;
        Ok(())
    }

    pub fn list_subagents(&self, session_id: &str) -> Result<Vec<SubagentInfo>> {
        let conn = self.lock()?;
        let mut stmt = conn.prepare(
            "SELECT id, parent_session_id, parent_run_id, tool_use_id, name, description,
                    prompt, model, status, result_summary, tool_calls, input_tokens,
                    output_tokens, started_at, ended_at, worktree_path, branch
             FROM subagents WHERE parent_session_id = ?1 ORDER BY started_at DESC",
        )?;
        let rows = stmt.query_map(params![session_id], |row| {
            let status_s: String = row.get(8)?;
            Ok(SubagentInfo {
                id: row.get(0)?,
                parent_session_id: row.get(1)?,
                parent_run_id: row.get(2)?,
                tool_use_id: row.get(3)?,
                name: row.get(4)?,
                description: row.get(5)?,
                prompt: row.get(6)?,
                model: row.get(7)?,
                status: parse_enum(&status_s).unwrap_or(SubagentStatus::Pending),
                result_summary: row.get(9)?,
                tool_calls: row.get::<_, i64>(10)? as u32,
                input_tokens: row.get::<_, i64>(11)? as u64,
                output_tokens: row.get::<_, i64>(12)? as u64,
                started_at: row.get(13)?,
                ended_at: row.get(14)?,
                worktree_path: row.get(15)?,
                branch: row.get(16)?,
            })
        })?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    }

    // ------------------------------------------------------------------------
    // FTS5 Turn Search, Crash Recovery & Semantic Chunks (Schema v2)
    // ------------------------------------------------------------------------

    /// Full-text searches persisted turns using SQLite FTS5 (`bm25` + `snippet`).
    pub fn search_turns_fts(&self, query: &str, limit: usize) -> Result<Vec<SessionSearchHit>> {
        let trimmed = query.trim();
        if trimmed.is_empty() || limit == 0 {
            return Ok(Vec::new());
        }
        let limit_i64 = limit.min(200) as i64;
        let conn = self.lock()?;

        let run_query = |fts_expr: &str| -> rusqlite::Result<Vec<SessionSearchHit>> {
            let mut stmt = conn.prepare(
                "SELECT f.session_id, s.title, s.workspace_path, f.turn_id, f.seq, f.role,
                        snippet(turns_fts, 4, '[', ']', '…', 20),
                        bm25(turns_fts),
                        t.created_at
                 FROM turns_fts f
                 INNER JOIN sessions s ON s.id = f.session_id
                 LEFT JOIN turns t ON t.id = f.turn_id
                 WHERE turns_fts MATCH ?1
                 ORDER BY bm25(turns_fts) ASC
                 LIMIT ?2",
            )?;
            let rows = stmt.query_map(params![fts_expr, limit_i64], |row| {
                Ok(SessionSearchHit {
                    session_id: row.get(0)?,
                    session_title: row.get(1)?,
                    workspace_path: row.get(2)?,
                    turn_id: row.get(3)?,
                    seq: row.get(4)?,
                    role: row.get(5)?,
                    snippet: row.get(6)?,
                    score: row.get::<_, f64>(7)?,
                    created_at: row.get::<_, Option<String>>(8)?.unwrap_or_default(),
                })
            })?;
            let mut out = Vec::new();
            for r in rows {
                out.push(r?);
            }
            Ok(out)
        };

        match run_query(trimmed) {
            Ok(hits) => Ok(hits),
            Err(_) => {
                // Escape arbitrary user text into safe quoted FTS5 prefix tokens.
                let safe_expr = sanitize_fts5_query(trimmed);
                if safe_expr.is_empty() {
                    return Ok(Vec::new());
                }
                Ok(run_query(&safe_expr)?)
            }
        }
    }

    /// Finds any runs left in `running` or `waiting_permission` after an ungraceful exit,
    /// marks them `failed` with `"Interrupted by app restart"`, and returns them for resume UI.
    pub fn recover_interrupted_runs(&self) -> Result<Vec<InterruptedRunInfo>> {
        let mut conn = self.lock()?;
        let tx = conn.transaction()?;
        let mut found = Vec::new();
        {
            let mut stmt = tx.prepare(
                "SELECT r.id, r.session_id, s.title, s.workspace_path, r.model, r.status, r.started_at
                 FROM runs r
                 INNER JOIN sessions s ON s.id = r.session_id
                 WHERE r.status IN ('running', 'waiting_permission')
                 ORDER BY r.started_at DESC",
            )?;
            let rows = stmt.query_map([], |row| {
                let status_s: String = row.get(5)?;
                Ok(InterruptedRunInfo {
                    run_id: row.get(0)?,
                    session_id: row.get(1)?,
                    session_title: row.get(2)?,
                    workspace_path: row.get(3)?,
                    model: row.get(4)?,
                    previous_status: parse_enum(&status_s).unwrap_or(RunStatus::Running),
                    started_at: row.get(6)?,
                })
            })?;
            for r in rows {
                found.push(r?);
            }
        }
        if !found.is_empty() {
            let now = now_rfc3339();
            for item in &found {
                tx.execute(
                    "UPDATE runs SET status = 'failed', error_message = 'Interrupted by app restart', ended_at = ?2
                     WHERE id = ?1",
                    params![item.run_id, now],
                )?;
            }
        }
        tx.commit()?;
        Ok(found)
    }

    /// Upserts semantic code chunk embeddings for a workspace:
    /// `(file_path, start_line, end_line, symbol_name, content, embedding)`.
    pub fn upsert_semantic_chunks(
        &self,
        workspace_path: &str,
        chunks: &[SemanticChunkRow],
    ) -> Result<()> {
        let mut conn = self.lock()?;
        let tx = conn.transaction()?;
        let now = now_rfc3339();
        for (file_path, start_line, end_line, symbol_name, content, embedding) in chunks {
            let blob = encode_f32_vec(embedding);
            tx.execute(
                "INSERT INTO semantic_chunks (
                    workspace_path, file_path, start_line, end_line,
                    symbol_name, content, embedding_blob, updated_at
                ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
                ON CONFLICT(workspace_path, file_path, start_line, end_line) DO UPDATE SET
                    symbol_name = excluded.symbol_name,
                    content = excluded.content,
                    embedding_blob = excluded.embedding_blob,
                    updated_at = excluded.updated_at",
                params![
                    workspace_path,
                    file_path,
                    *start_line as i64,
                    *end_line as i64,
                    symbol_name,
                    content,
                    blob,
                    now,
                ],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    /// Lists all persisted semantic code chunks for a workspace.
    pub fn list_semantic_chunks(&self, workspace_path: &str) -> Result<Vec<SemanticChunkRow>> {
        let conn = self.lock()?;
        let mut stmt = conn.prepare(
            "SELECT file_path, start_line, end_line, symbol_name, content, embedding_blob
             FROM semantic_chunks
             WHERE workspace_path = ?1
             ORDER BY file_path ASC, start_line ASC",
        )?;
        let rows = stmt.query_map(params![workspace_path], |row| {
            let blob: Vec<u8> = row.get(5)?;
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, i64>(1)? as u32,
                row.get::<_, i64>(2)? as u32,
                row.get::<_, String>(3)?,
                row.get::<_, String>(4)?,
                decode_f32_vec(&blob),
            ))
        })?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r?);
        }
        Ok(out)
    }

    /// Removes all indexed semantic chunks for a workspace.
    pub fn clear_semantic_chunks(&self, workspace_path: &str) -> Result<()> {
        let conn = self.lock()?;
        conn.execute(
            "DELETE FROM semantic_chunks WHERE workspace_path = ?1",
            params![workspace_path],
        )?;
        Ok(())
    }

    /// Returns `(indexed_files, chunk_count)` for a workspace.
    pub fn count_semantic_chunks(&self, workspace_path: &str) -> Result<(usize, usize)> {
        let conn = self.lock()?;
        let (files, chunks): (i64, i64) = conn.query_row(
            "SELECT COUNT(DISTINCT file_path), COUNT(*) FROM semantic_chunks WHERE workspace_path = ?1",
            params![workspace_path],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )?;
        Ok((files as usize, chunks as usize))
    }

    pub fn record_event(
        &self,
        session_id: &str,
        run_id: Option<&str>,
        event: &AgentEvent,
    ) -> Result<i64> {
        let payload = serde_json::to_value(event)?;
        let event_type = payload
            .get("type")
            .and_then(|v| v.as_str())
            .unwrap_or("unknown")
            .to_string();
        let json = serde_json::to_string(&payload)?;
        let conn = self.lock()?;
        conn.execute(
            "INSERT INTO events (session_id, run_id, event_type, payload_json, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![session_id, run_id, event_type, json, now_rfc3339()],
        )?;
        Ok(conn.last_insert_rowid())
    }

    // ------------------------------------------------------------------------
    // Encrypted Provider Key Vault, App API Keys & Model Catalog (Schema v3)
    // ------------------------------------------------------------------------

    /// Lists all provider keys with masked previews only (never returns plaintext secrets).
    pub fn list_vault_keys(&self) -> Result<Vec<VaultKeyInfo>> {
        let conn = self.lock()?;
        let mut stmt = conn.prepare(
            "SELECT id, platform, label, encrypted_key, iv, auth_tag, base_url,
                    enabled, priority, status, last_error, last_checked_at, created_at, updated_at
             FROM vault_keys
             ORDER BY priority ASC, platform ASC, created_at ASC",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, String>(3)?,
                row.get::<_, String>(4)?,
                row.get::<_, String>(5)?,
                row.get::<_, Option<String>>(6)?,
                row.get::<_, i32>(7)? != 0,
                row.get::<_, i32>(8)?,
                row.get::<_, String>(9)?,
                row.get::<_, Option<String>>(10)?,
                row.get::<_, Option<String>>(11)?,
                row.get::<_, String>(12)?,
                row.get::<_, String>(13)?,
            ))
        })?;
        let mut out = Vec::new();
        for r in rows {
            let (
                id,
                platform,
                label,
                enc,
                iv,
                tag,
                base_url,
                enabled,
                priority,
                status,
                last_error,
                last_checked_at,
                created_at,
                updated_at,
            ) = r?;
            let has_key = !enc.is_empty();
            let masked_key = if has_key {
                decrypt_secret_hex(&self.master_key, &enc, &iv, &tag)
                    .map(|p| mask_secret(&p))
                    .unwrap_or_else(|_| "••••".to_string())
            } else {
                String::new()
            };
            out.push(VaultKeyInfo {
                id,
                platform,
                label,
                masked_key,
                has_key,
                base_url,
                enabled,
                priority,
                status,
                last_error,
                last_checked_at,
                created_at,
                updated_at,
            });
        }
        Ok(out)
    }

    /// Inserts or updates a provider key in the encrypted vault.
    pub fn upsert_vault_key(&self, req: UpsertVaultKeyRequest) -> Result<VaultKeyInfo> {
        let now = now_rfc3339();
        let platform = req.platform.trim().to_ascii_lowercase();
        if platform.is_empty() {
            return Err(UccError::InvalidInput("Provider platform cannot be empty".into()));
        }
        let conn = self.lock()?;

        if let Some(existing_id) = req.id.as_deref().filter(|s| !s.trim().is_empty()) {
            let existing: Option<VaultKeyExistingRow> = conn
                .query_row(
                    "SELECT label, encrypted_key, iv, auth_tag, platform, base_url,
                            enabled, priority, status, last_error, last_checked_at, created_at
                     FROM vault_keys WHERE id = ?1",
                    params![existing_id],
                    |row| {
                        Ok((
                            row.get(0)?,
                            row.get(1)?,
                            row.get(2)?,
                            row.get(3)?,
                            row.get(4)?,
                            row.get(5)?,
                            row.get::<_, i32>(6)? != 0,
                            row.get(7)?,
                            row.get(8)?,
                            row.get(9)?,
                            row.get(10)?,
                            row.get(11)?,
                        ))
                    },
                )
                .optional()?;

            if let Some((
                old_label,
                old_enc,
                old_iv,
                old_tag,
                _old_platform,
                old_base_url,
                old_enabled,
                old_priority,
                old_status,
                old_last_error,
                old_last_checked,
                created_at,
            )) = existing
            {
                let (enc, iv, tag, masked_key, has_key) = match req.api_key.as_deref() {
                    Some(raw) => {
                        let trimmed = raw.trim();
                        if trimmed.is_empty() {
                            (old_enc.clone(), old_iv.clone(), old_tag.clone(), {
                                if old_enc.is_empty() {
                                    String::new()
                                } else {
                                    decrypt_secret_hex(&self.master_key, &old_enc, &old_iv, &old_tag)
                                        .map(|p| mask_secret(&p))
                                        .unwrap_or_else(|_| "••••".to_string())
                                }
                            }, !old_enc.is_empty())
                        } else {
                            let (e, i, t) = encrypt_secret_hex(&self.master_key, trimmed)?;
                            (e, i, t, mask_secret(trimmed), true)
                        }
                    }
                    None => (
                        old_enc.clone(),
                        old_iv.clone(),
                        old_tag.clone(),
                        if old_enc.is_empty() {
                            String::new()
                        } else {
                            decrypt_secret_hex(&self.master_key, &old_enc, &old_iv, &old_tag)
                                .map(|p| mask_secret(&p))
                                .unwrap_or_else(|_| "••••".to_string())
                        },
                        !old_enc.is_empty(),
                    ),
                };

                let label = req.label.unwrap_or(old_label);
                let base_url = req
                    .base_url
                    .map(|u| u.trim().to_string())
                    .filter(|u| !u.is_empty())
                    .or(old_base_url);
                let enabled = req.enabled.unwrap_or(old_enabled);
                let priority = req.priority.unwrap_or(old_priority);

                conn.execute(
                    "UPDATE vault_keys
                     SET platform=?2, label=?3, encrypted_key=?4, iv=?5, auth_tag=?6,
                         base_url=?7, enabled=?8, priority=?9, updated_at=?10
                     WHERE id=?1",
                    params![
                        existing_id,
                        platform,
                        label,
                        enc,
                        iv,
                        tag,
                        base_url,
                        enabled as i32,
                        priority,
                        now,
                    ],
                )?;

                return Ok(VaultKeyInfo {
                    id: existing_id.to_string(),
                    platform,
                    label,
                    masked_key,
                    has_key,
                    base_url,
                    enabled,
                    priority,
                    status: old_status,
                    last_error: old_last_error,
                    last_checked_at: old_last_checked,
                    created_at,
                    updated_at: now,
                });
            }
        }

        let id = req
            .id
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| Uuid::new_v4().to_string());
        let label = req.label.unwrap_or_default();
        let raw_key = req.api_key.as_deref().unwrap_or("").trim();
        let (enc, iv, tag, masked_key, has_key) = if raw_key.is_empty() {
            (String::new(), String::new(), String::new(), String::new(), false)
        } else {
            let (e, i, t) = encrypt_secret_hex(&self.master_key, raw_key)?;
            (e, i, t, mask_secret(raw_key), true)
        };
        let base_url = req
            .base_url
            .map(|u| u.trim().to_string())
            .filter(|u| !u.is_empty());
        let enabled = req.enabled.unwrap_or(true);
        let priority = req.priority.unwrap_or(100);
        let status = "untested".to_string();

        conn.execute(
            "INSERT INTO vault_keys (
                id, platform, label, encrypted_key, iv, auth_tag, base_url,
                enabled, priority, status, last_error, last_checked_at, created_at, updated_at
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, NULL, NULL, ?11, ?12)",
            params![
                id,
                platform,
                label,
                enc,
                iv,
                tag,
                base_url,
                enabled as i32,
                priority,
                status,
                now,
                now,
            ],
        )?;

        Ok(VaultKeyInfo {
            id,
            platform,
            label,
            masked_key,
            has_key,
            base_url,
            enabled,
            priority,
            status,
            last_error: None,
            last_checked_at: None,
            created_at: now.clone(),
            updated_at: now,
        })
    }

    pub fn update_vault_key_status(
        &self,
        id: &str,
        status: &str,
        last_error: Option<&str>,
    ) -> Result<()> {
        let now = now_rfc3339();
        let conn = self.lock()?;
        let affected = conn.execute(
            "UPDATE vault_keys SET status=?2, last_error=?3, last_checked_at=?4, updated_at=?4
             WHERE id=?1",
            params![id, status, last_error, now],
        )?;
        if affected == 0 {
            return Err(UccError::NotFound(format!("Vault key {id}")));
        }
        Ok(())
    }

    pub fn delete_vault_key(&self, id: &str) -> Result<()> {
        let conn = self.lock()?;
        let affected = conn.execute("DELETE FROM vault_keys WHERE id = ?1", params![id])?;
        if affected == 0 {
            return Err(UccError::NotFound(format!("Vault key {id}")));
        }
        Ok(())
    }

    /// Explicitly decrypts a single provider key for reveal/copy UI actions.
    pub fn reveal_vault_key(&self, id: &str) -> Result<String> {
        let conn = self.lock()?;
        let row: (String, String, String) = conn
            .query_row(
                "SELECT encrypted_key, iv, auth_tag FROM vault_keys WHERE id = ?1",
                params![id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()?
            .ok_or_else(|| UccError::NotFound(format!("Vault key {id}")))?;
        if row.0.is_empty() {
            return Ok(String::new());
        }
        decrypt_secret_hex(&self.master_key, &row.0, &row.1, &row.2)
    }

    /// Returns enabled provider keys with decrypted plaintext for the built-in Rust router
    /// and key tester. NEVER log the returned plaintext strings!
    pub fn list_decrypted_enabled_keys_for_routing(&self) -> Result<Vec<(VaultKeyInfo, String)>> {
        let conn = self.lock()?;
        let mut stmt = conn.prepare(
            "SELECT id, platform, label, encrypted_key, iv, auth_tag, base_url,
                    enabled, priority, status, last_error, last_checked_at, created_at, updated_at
             FROM vault_keys
             WHERE enabled = 1
             ORDER BY priority ASC, platform ASC, created_at ASC",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, String>(3)?,
                row.get::<_, String>(4)?,
                row.get::<_, String>(5)?,
                row.get::<_, Option<String>>(6)?,
                row.get::<_, i32>(7)? != 0,
                row.get::<_, i32>(8)?,
                row.get::<_, String>(9)?,
                row.get::<_, Option<String>>(10)?,
                row.get::<_, Option<String>>(11)?,
                row.get::<_, String>(12)?,
                row.get::<_, String>(13)?,
            ))
        })?;
        let mut out = Vec::new();
        for r in rows {
            let (
                id,
                platform,
                label,
                enc,
                iv,
                tag,
                base_url,
                enabled,
                priority,
                status,
                last_error,
                last_checked_at,
                created_at,
                updated_at,
            ) = r?;
            let has_key = !enc.is_empty();
            let plaintext = if has_key {
                match decrypt_secret_hex(&self.master_key, &enc, &iv, &tag) {
                    Ok(p) => p,
                    Err(_) => continue,
                }
            } else {
                String::new()
            };
            let masked_key = mask_secret(&plaintext);
            out.push((
                VaultKeyInfo {
                    id,
                    platform,
                    label,
                    masked_key,
                    has_key,
                    base_url,
                    enabled,
                    priority,
                    status,
                    last_error,
                    last_checked_at,
                    created_at,
                    updated_at,
                },
                plaintext,
            ));
        }
        Ok(out)
    }

    /// Lists all generated AetherForge app API keys (masked previews only).
    pub fn list_app_api_keys(&self) -> Result<Vec<AppApiKeyInfo>> {
        let conn = self.lock()?;
        let mut stmt = conn.prepare(
            "SELECT id, name, key_prefix, enabled, last_used_at, created_at
             FROM app_api_keys
             ORDER BY created_at DESC",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok(AppApiKeyInfo {
                id: row.get(0)?,
                name: row.get(1)?,
                masked_key: row.get(2)?,
                enabled: row.get::<_, i32>(3)? != 0,
                last_used_at: row.get(4)?,
                created_at: row.get(5)?,
            })
        })?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r?);
        }
        Ok(out)
    }

    /// Creates a new local AetherForge app API key (`af-<48 hex>`), storing its SHA-256 hash
    /// and AES-256-GCM ciphertext while returning the plaintext `raw_key` once.
    pub fn create_app_api_key(&self, name: &str) -> Result<AppApiKeyCreated> {
        let trimmed = name.trim();
        if trimmed.is_empty() {
            return Err(UccError::InvalidInput("API key name cannot be empty".into()));
        }
        let mut random = [0u8; 24];
        rand::rng().fill_bytes(&mut random);
        let raw_key = format!("af-{}", hex::encode(random));
        let masked_key = mask_secret(&raw_key);
        let key_hash = sha256_hex_str(&raw_key);
        let (enc, iv, tag) = encrypt_secret_hex(&self.master_key, &raw_key)?;
        let id = Uuid::new_v4().to_string();
        let now = now_rfc3339();

        let conn = self.lock()?;
        conn.execute(
            "INSERT INTO app_api_keys (
                id, name, key_prefix, key_hash, encrypted_key, iv, auth_tag,
                enabled, last_used_at, created_at
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, 1, NULL, ?8)",
            params![id, trimmed, masked_key, key_hash, enc, iv, tag, now],
        )?;

        Ok(AppApiKeyCreated {
            info: AppApiKeyInfo {
                id,
                name: trimmed.to_string(),
                masked_key,
                enabled: true,
                last_used_at: None,
                created_at: now,
            },
            raw_key,
        })
    }

    pub fn revoke_app_api_key(&self, id: &str) -> Result<()> {
        let conn = self.lock()?;
        let affected = conn.execute(
            "UPDATE app_api_keys SET enabled = 0 WHERE id = ?1",
            params![id],
        )?;
        if affected == 0 {
            return Err(UccError::NotFound(format!("App API key {id}")));
        }
        Ok(())
    }

    pub fn reveal_app_api_key(&self, id: &str) -> Result<String> {
        let conn = self.lock()?;
        let row: (String, String, String) = conn
            .query_row(
                "SELECT encrypted_key, iv, auth_tag FROM app_api_keys WHERE id = ?1",
                params![id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()?
            .ok_or_else(|| UccError::NotFound(format!("App API key {id}")))?;
        decrypt_secret_hex(&self.master_key, &row.0, &row.1, &row.2)
    }

    /// Verifies a bearer token against enabled `app_api_keys` (SHA-256 constant-time compare),
    /// updates `last_used_at`, and returns the matching key ID if valid.
    pub fn verify_app_api_key(&self, bearer: &str) -> Result<Option<String>> {
        let trimmed = bearer.trim();
        if trimmed.is_empty() {
            return Ok(None);
        }
        let target_hash = sha256_hex_str(trimmed);
        let conn = self.lock()?;
        let mut stmt =
            conn.prepare("SELECT id, key_hash FROM app_api_keys WHERE enabled = 1")?;
        let candidates: Vec<(String, String)> = stmt
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        drop(stmt);

        let mut matched_id: Option<String> = None;
        for (id, stored_hash) in candidates {
            if constant_time_eq(stored_hash.as_bytes(), target_hash.as_bytes()) {
                matched_id = Some(id);
            }
        }
        if let Some(ref id) = matched_id {
            conn.execute(
                "UPDATE app_api_keys SET last_used_at = ?2 WHERE id = ?1",
                params![id, now_rfc3339()],
            )?;
        }
        Ok(matched_id)
    }

    /// Lists all models in the vault model catalog.
    pub fn list_vault_models(&self) -> Result<Vec<VaultModelInfo>> {
        let conn = self.lock()?;
        let mut stmt = conn.prepare(
            "SELECT id, platform, model_id, display_name, context_window,
                    supports_vision, supports_tools, supports_thinking,
                    intelligence_rank, speed_rank, enabled, priority, source, created_at,
                    monthly_token_budget, monthly_token_budget_tokens,
                    rpm_limit, rpd_limit, tpm_limit, tpd_limit
             FROM vault_models
             ORDER BY priority ASC, intelligence_rank DESC, platform ASC, model_id ASC",
        )?;
        let rows = stmt.query_map([], |row| {
            let budget_raw: String = row.get(14)?;
            let monthly_token_budget = {
                let trimmed = budget_raw.trim();
                if trimmed.is_empty() {
                    None
                } else {
                    Some(trimmed.to_string())
                }
            };
            Ok(VaultModelInfo {
                id: row.get(0)?,
                platform: row.get(1)?,
                model_id: row.get(2)?,
                display_name: row.get(3)?,
                context_window: row.get::<_, Option<i64>>(4)?.map(|v| v as u64),
                supports_vision: row.get::<_, i32>(5)? != 0,
                supports_tools: row.get::<_, i32>(6)? != 0,
                supports_thinking: row.get::<_, i32>(7)? != 0,
                intelligence_rank: row.get(8)?,
                speed_rank: row.get(9)?,
                enabled: row.get::<_, i32>(10)? != 0,
                priority: row.get(11)?,
                source: row.get(12)?,
                created_at: row.get(13)?,
                monthly_token_budget,
                monthly_token_budget_tokens: row.get::<_, Option<i64>>(15)?.map(|v| v.max(0) as u64),
                rpm_limit: row.get::<_, Option<i64>>(16)?.map(|v| v.max(0) as u64),
                rpd_limit: row.get::<_, Option<i64>>(17)?.map(|v| v.max(0) as u64),
                tpm_limit: row.get::<_, Option<i64>>(18)?.map(|v| v.max(0) as u64),
                tpd_limit: row.get::<_, Option<i64>>(19)?.map(|v| v.max(0) as u64),
            })
        })?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r?);
        }
        Ok(out)
    }

    /// Bulk-upserts models into `vault_models` keyed by `(platform, model_id)`.
    pub fn upsert_vault_models(&self, models: &[VaultModelInput]) -> Result<usize> {
        let mut conn = self.lock()?;
        let tx = conn.transaction()?;
        let now = now_rfc3339();
        let mut count = 0usize;
        for m in models {
            let platform = m.platform.trim().to_ascii_lowercase();
            let model_id = m.model_id.trim();
            if platform.is_empty() || model_id.is_empty() {
                continue;
            }
            let id = format!("{platform}:{model_id}");
            let budget_label = m
                .monthly_token_budget
                .as_deref()
                .map(str::trim)
                .unwrap_or("");
            tx.execute(
                "INSERT INTO vault_models (
                    id, platform, model_id, display_name, context_window,
                    supports_vision, supports_tools, supports_thinking,
                    intelligence_rank, speed_rank, enabled, priority, source, created_at,
                    monthly_token_budget, monthly_token_budget_tokens,
                    rpm_limit, rpd_limit, tpm_limit, tpd_limit
                ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?20)
                ON CONFLICT(platform, model_id) DO UPDATE SET
                    display_name = excluded.display_name,
                    context_window = COALESCE(excluded.context_window, vault_models.context_window),
                    supports_vision = excluded.supports_vision,
                    supports_tools = excluded.supports_tools,
                    supports_thinking = excluded.supports_thinking,
                    intelligence_rank = excluded.intelligence_rank,
                    speed_rank = excluded.speed_rank,
                    enabled = excluded.enabled,
                    priority = excluded.priority,
                    source = excluded.source,
                    monthly_token_budget = CASE
                        WHEN excluded.monthly_token_budget != '' THEN excluded.monthly_token_budget
                        ELSE vault_models.monthly_token_budget
                    END,
                    monthly_token_budget_tokens = COALESCE(excluded.monthly_token_budget_tokens, vault_models.monthly_token_budget_tokens),
                    rpm_limit = COALESCE(excluded.rpm_limit, vault_models.rpm_limit),
                    rpd_limit = COALESCE(excluded.rpd_limit, vault_models.rpd_limit),
                    tpm_limit = COALESCE(excluded.tpm_limit, vault_models.tpm_limit),
                    tpd_limit = COALESCE(excluded.tpd_limit, vault_models.tpd_limit)",
                params![
                    id,
                    platform,
                    model_id,
                    m.display_name,
                    m.context_window.map(|v| v as i64),
                    m.supports_vision as i32,
                    m.supports_tools as i32,
                    m.supports_thinking as i32,
                    m.intelligence_rank,
                    m.speed_rank,
                    m.enabled as i32,
                    m.priority,
                    m.source,
                    now,
                    budget_label,
                    m.monthly_token_budget_tokens.map(|v| v as i64),
                    m.rpm_limit.map(|v| v as i64),
                    m.rpd_limit.map(|v| v as i64),
                    m.tpm_limit.map(|v| v as i64),
                    m.tpd_limit.map(|v| v as i64),
                ],
            )?;
            count += 1;
        }
        tx.commit()?;
        Ok(count)
    }

    pub fn toggle_vault_model(&self, id: &str, enabled: bool) -> Result<()> {
        let conn = self.lock()?;
        let affected = conn.execute(
            "UPDATE vault_models SET enabled = ?2 WHERE id = ?1",
            params![id, enabled as i32],
        )?;
        if affected == 0 {
            return Err(UccError::NotFound(format!("Vault model {id}")));
        }
        Ok(())
    }

    /// Returns the current UTC calendar month formatted as `YYYY-MM`.
    pub fn current_utc_month(&self) -> Result<String> {
        let conn = self.lock()?;
        let month: String = conn.query_row("SELECT strftime('%Y-%m', 'now')", [], |r| r.get(0))?;
        Ok(month)
    }

    /// Adds `delta_tokens` to `model_monthly_usage` for `(platform, model_id, month)`.
    pub fn record_model_monthly_usage(
        &self,
        platform: &str,
        model_id: &str,
        month: Option<&str>,
        delta_tokens: u64,
    ) -> Result<()> {
        if delta_tokens == 0 {
            return Ok(());
        }
        let platform = platform.trim().to_ascii_lowercase();
        let model_id = model_id.trim();
        if platform.is_empty() || model_id.is_empty() {
            return Ok(());
        }
        let conn = self.lock()?;
        let month_key = match month.map(str::trim).filter(|s| !s.is_empty()) {
            Some(m) => m.to_string(),
            None => conn.query_row("SELECT strftime('%Y-%m', 'now')", [], |r| r.get(0))?,
        };
        conn.execute(
            "INSERT INTO model_monthly_usage (platform, model_id, month, tokens, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT(platform, model_id, month) DO UPDATE SET
                 tokens = model_monthly_usage.tokens + excluded.tokens,
                 updated_at = excluded.updated_at",
            params![platform, model_id, month_key, delta_tokens as i64, now_rfc3339()],
        )?;
        Ok(())
    }

    /// Upserts `model_monthly_usage` keeping `MAX(existing, tokens)`.
    pub fn set_model_monthly_usage_if_higher(
        &self,
        platform: &str,
        model_id: &str,
        month: &str,
        tokens: u64,
    ) -> Result<()> {
        let platform = platform.trim().to_ascii_lowercase();
        let model_id = model_id.trim();
        let month = month.trim();
        if platform.is_empty() || model_id.is_empty() || month.is_empty() {
            return Ok(());
        }
        let conn = self.lock()?;
        conn.execute(
            "INSERT INTO model_monthly_usage (platform, model_id, month, tokens, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT(platform, model_id, month) DO UPDATE SET
                 tokens = MAX(model_monthly_usage.tokens, excluded.tokens),
                 updated_at = excluded.updated_at",
            params![platform, model_id, month, tokens as i64, now_rfc3339()],
        )?;
        Ok(())
    }

    /// Lists `(platform, model_id, tokens)` rows for `month` (defaults to current UTC month).
    pub fn list_model_monthly_usage(&self, month: Option<&str>) -> Result<Vec<(String, String, u64)>> {
        let conn = self.lock()?;
        let month_key = match month.map(str::trim).filter(|s| !s.is_empty()) {
            Some(m) => m.to_string(),
            None => conn.query_row("SELECT strftime('%Y-%m', 'now')", [], |r| r.get(0))?,
        };
        let mut stmt = conn.prepare(
            "SELECT platform, model_id, tokens
             FROM model_monthly_usage
             WHERE month = ?1
             ORDER BY platform ASC, model_id ASC",
        )?;
        let rows = stmt.query_map(params![month_key], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, i64>(2)?.max(0) as u64,
            ))
        })?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r?);
        }
        Ok(out)
    }
}

fn now_rfc3339() -> String {
    Utc::now().to_rfc3339()
}

fn enum_str<T: serde::Serialize>(val: &T) -> Result<String> {
    let s = serde_json::to_value(val)?
        .as_str()
        .map(ToOwned::to_owned)
        .unwrap_or_default();
    Ok(s)
}

fn parse_enum<T: serde::de::DeserializeOwned>(s: &str) -> Result<T> {
    Ok(serde_json::from_value(Value::String(s.to_string()))?)
}

fn extract_turn_search_text(blocks: &[ContentBlock]) -> String {
    let mut parts = Vec::new();
    for block in blocks {
        match block {
            ContentBlock::Text { text, .. } => parts.push(text.clone()),
            ContentBlock::Thinking { thinking, .. } => parts.push(thinking.clone()),
            ContentBlock::ToolUse { name, input, .. } => {
                parts.push(name.clone());
                parts.push(input.to_string());
            }
            ContentBlock::ToolResult { content, .. } => {
                parts.push(content.as_text());
            }
            ContentBlock::ServerToolUse { name, input, .. } => {
                parts.push(name.clone());
                parts.push(input.to_string());
            }
            ContentBlock::WebSearchToolResult { content, .. } => {
                for item in content {
                    parts.push(item.title.clone());
                    parts.push(item.url.clone());
                    if let Some(snippet) = &item.snippet {
                        parts.push(snippet.clone());
                    }
                }
            }
            ContentBlock::Document { title, .. } => {
                if let Some(t) = title {
                    parts.push(t.clone());
                }
            }
            ContentBlock::Image { .. } => {}
        }
    }
    parts.join("\n")
}

fn sanitize_fts5_query(query: &str) -> String {
    query
        .split_whitespace()
        .map(|tok| tok.trim_matches(|c: char| matches!(c, '(' | ')' | '"' | '\'' | '*' | '^' | ':')))
        .filter(|tok| !tok.is_empty())
        .map(|tok| format!("\"{}\"", tok.replace('"', "\"\"")))
        .collect::<Vec<_>>()
        .join(" ")
}

fn encode_f32_vec(values: &[f32]) -> Vec<u8> {
    let mut out = Vec::with_capacity(values.len() * 4);
    for v in values {
        out.extend_from_slice(&v.to_le_bytes());
    }
    out
}

fn decode_f32_vec(bytes: &[u8]) -> Vec<f32> {
    bytes
        .as_chunks::<4>()
        .0
        .iter()
        .map(|chunk| f32::from_le_bytes(*chunk))
        .collect()
}

fn sha256_hex_str(s: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(s.as_bytes());
    hex::encode(hasher.finalize())
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (x, y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

fn row_to_session(row: &rusqlite::Row<'_>) -> rusqlite::Result<Session> {
    let mode_s: String = row.get(4)?;
    let backend_s: String = row.get(5)?;
    Ok(Session {
        id: row.get(0)?,
        title: row.get(1)?,
        workspace_path: row.get(2)?,
        model: row.get(3)?,
        permission_mode: parse_enum(&mode_s).unwrap_or(PermissionMode::Default),
        backend: parse_enum(&backend_s).unwrap_or(AgentBackend::NativeRust),
        system_prompt: row.get(6)?,
        parent_session_id: row.get(7)?,
        forked_from_turn_id: row.get(8)?,
        claude_cli_session_id: row.get(9)?,
        worktree_path: row.get(10)?,
        pinned: row.get::<_, i32>(11)? != 0,
        archived: row.get::<_, i32>(12)? != 0,
        total_input_tokens: row.get::<_, i64>(13)? as u64,
        total_output_tokens: row.get::<_, i64>(14)? as u64,
        turn_count: row.get::<_, i64>(15)? as u64,
        created_at: row.get(16)?,
        updated_at: row.get(17)?,
    })
}

fn row_to_session_summary(row: &rusqlite::Row<'_>) -> rusqlite::Result<SessionSummary> {
    let mode_s: String = row.get(4)?;
    let backend_s: String = row.get(5)?;
    let last_status_s: Option<String> = row.get(12)?;
    Ok(SessionSummary {
        id: row.get(0)?,
        title: row.get(1)?,
        workspace_path: row.get(2)?,
        model: row.get(3)?,
        permission_mode: parse_enum(&mode_s).unwrap_or(PermissionMode::Default),
        backend: parse_enum(&backend_s).unwrap_or(AgentBackend::NativeRust),
        parent_session_id: row.get(6)?,
        pinned: row.get::<_, i32>(7)? != 0,
        archived: row.get::<_, i32>(8)? != 0,
        total_input_tokens: row.get::<_, i64>(9)? as u64,
        total_output_tokens: row.get::<_, i64>(10)? as u64,
        turn_count: row.get::<_, i64>(11)? as u64,
        last_run_status: last_status_s.and_then(|s| parse_enum(&s).ok()),
        created_at: row.get(13)?,
        updated_at: row.get(14)?,
    })
}

fn row_to_turn(row: &rusqlite::Row<'_>) -> rusqlite::Result<Turn> {
    let role_s: String = row.get(4)?;
    let content_json: String = row.get(5)?;
    let stop_s: Option<String> = row.get(7)?;
    let usage_json: Option<String> = row.get(8)?;
    let content: Vec<ContentBlock> = serde_json::from_str(&content_json).unwrap_or_default();
    let usage: Option<TokenUsage> = usage_json.and_then(|s| serde_json::from_str(&s).ok());
    Ok(Turn {
        id: row.get(0)?,
        session_id: row.get(1)?,
        run_id: row.get(2)?,
        seq: row.get(3)?,
        role: parse_enum(&role_s).unwrap_or(TurnRole::User),
        content,
        model: row.get(6)?,
        stop_reason: stop_s.and_then(|s| parse_enum(&s).ok()),
        usage,
        checkpoint_id: row.get(9)?,
        compacted: row.get::<_, i32>(10)? != 0,
        created_at: row.get(11)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fts5_search_syncs_on_append_fork_and_delete() {
        let store = UccStore::open_in_memory().unwrap();
        let s = store
            .create_session(CreateSessionRequest {
                title: Some("Alpha Session".into()),
                workspace_path: "D:\\proj".into(),
                model: None,
                permission_mode: None,
                backend: None,
                system_prompt: None,
            })
            .unwrap();
        store
            .append_turn(
                &s.id,
                None,
                TurnRole::User,
                vec![ContentBlock::text("Please fix the frobnicate widget bug")],
                None,
                None,
                None,
                None,
            )
            .unwrap();
        store
            .append_turn(
                &s.id,
                None,
                TurnRole::Assistant,
                vec![ContentBlock::text("Updated widget parser successfully")],
                Some("auto".into()),
                Some(StopReason::EndTurn),
                None,
                None,
            )
            .unwrap();

        let hits = store.search_turns_fts("frobnicate", 10).unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].session_id, s.id);
        assert!(hits[0].snippet.contains("frobnicate"));

        // Malformed FTS5 syntax falls back safely instead of erroring.
        let weird_hits = store.search_turns_fts("frobnicate (bug\"", 10).unwrap();
        assert_eq!(weird_hits.len(), 1);
        assert!(store.search_turns_fts("((unclosed\" \"\" OR", 10).is_ok());

        // Fork copies FTS entries.
        let forked = store
            .fork_session(ForkSessionRequest {
                source_session_id: s.id.clone(),
                up_to_turn_id: None,
                title: Some("Beta Fork".into()),
            })
            .unwrap();
        assert_eq!(store.search_turns_fts("frobnicate", 10).unwrap().len(), 2);

        // Delete removes FTS entries.
        store.delete_session(&forked.id).unwrap();
        assert_eq!(store.search_turns_fts("frobnicate", 10).unwrap().len(), 1);
    }

    #[test]
    fn v1_to_v2_migration_backfills_fts_and_subagent_columns() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(
            r#"
            CREATE TABLE schema_migrations (version INTEGER PRIMARY KEY, applied_at TEXT NOT NULL);
            INSERT INTO schema_migrations VALUES (1, '2026-01-01T00:00:00Z');
            CREATE TABLE sessions (
                id TEXT PRIMARY KEY, title TEXT NOT NULL, workspace_path TEXT NOT NULL,
                model TEXT NOT NULL, permission_mode TEXT NOT NULL, backend TEXT NOT NULL,
                system_prompt TEXT, parent_session_id TEXT, forked_from_turn_id TEXT,
                claude_cli_session_id TEXT, worktree_path TEXT, pinned INTEGER NOT NULL DEFAULT 0,
                archived INTEGER NOT NULL DEFAULT 0, total_input_tokens INTEGER NOT NULL DEFAULT 0,
                total_output_tokens INTEGER NOT NULL DEFAULT 0, created_at TEXT NOT NULL, updated_at TEXT NOT NULL
            );
            CREATE TABLE runs (
                id TEXT PRIMARY KEY, session_id TEXT NOT NULL, status TEXT NOT NULL, model TEXT NOT NULL,
                routed_via TEXT, routing_strategy TEXT, compression_header TEXT, error_message TEXT,
                input_tokens INTEGER NOT NULL DEFAULT 0, output_tokens INTEGER NOT NULL DEFAULT 0,
                web_search_requests INTEGER NOT NULL DEFAULT 0, started_at TEXT NOT NULL, ended_at TEXT
            );
            CREATE TABLE turns (
                id TEXT PRIMARY KEY, session_id TEXT NOT NULL, run_id TEXT, seq INTEGER NOT NULL,
                role TEXT NOT NULL, content_json TEXT NOT NULL, model TEXT, stop_reason TEXT,
                usage_json TEXT, checkpoint_id TEXT, compacted INTEGER NOT NULL DEFAULT 0, created_at TEXT NOT NULL,
                UNIQUE(session_id, seq)
            );
            CREATE TABLE subagents (
                id TEXT PRIMARY KEY, parent_session_id TEXT NOT NULL, parent_run_id TEXT NOT NULL,
                tool_use_id TEXT, name TEXT NOT NULL, description TEXT NOT NULL, prompt TEXT NOT NULL,
                model TEXT NOT NULL, status TEXT NOT NULL, result_summary TEXT,
                tool_calls INTEGER NOT NULL DEFAULT 0, input_tokens INTEGER NOT NULL DEFAULT 0,
                output_tokens INTEGER NOT NULL DEFAULT 0, started_at TEXT NOT NULL, ended_at TEXT
            );
            INSERT INTO sessions VALUES ('s1', 'Legacy', 'C:\\repo', 'auto', 'default', 'native_rust', NULL, NULL, NULL, NULL, NULL, 0, 0, 0, 0, '2026-01-01', '2026-01-01');
            INSERT INTO turns VALUES ('t1', 's1', NULL, 1, 'user', '[{"type":"text","text":"legacy nebula token"}]', NULL, NULL, NULL, NULL, 0, '2026-01-01');
            "#,
        )
        .unwrap();

        let store = UccStore::init_conn(conn, None, generate_master_key()).unwrap();
        let hits = store.search_turns_fts("nebula", 5).unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].turn_id, "t1");

        // Subagent insert with worktree_path + branch succeeds post-migration.
        store
            .upsert_subagent(&SubagentInfo {
                id: "sa1".into(),
                parent_session_id: "s1".into(),
                parent_run_id: "r1".into(),
                tool_use_id: None,
                name: "Agent".into(),
                description: "wt task".into(),
                prompt: "do it".into(),
                model: "auto".into(),
                status: SubagentStatus::Running,
                result_summary: None,
                tool_calls: 0,
                input_tokens: 0,
                output_tokens: 0,
                started_at: "2026-01-01".into(),
                ended_at: None,
                worktree_path: Some("C:\\repo\\.wt".into()),
                branch: Some("ucc/sa1".into()),
            })
            .unwrap();
        let list = store.list_subagents("s1").unwrap();
        assert_eq!(list[0].worktree_path.as_deref(), Some("C:\\repo\\.wt"));
        assert_eq!(list[0].branch.as_deref(), Some("ucc/sa1"));
    }

    #[test]
    fn recover_interrupted_runs_marks_failed_and_returns_info() {
        let store = UccStore::open_in_memory().unwrap();
        let s = store
            .create_session(CreateSessionRequest {
                title: Some("Crash Test".into()),
                workspace_path: "D:\\proj".into(),
                model: Some("auto".into()),
                permission_mode: None,
                backend: None,
                system_prompt: None,
            })
            .unwrap();
        let r = store.create_run(&s.id, "auto").unwrap();
        let recovered = store.recover_interrupted_runs().unwrap();
        assert_eq!(recovered.len(), 1);
        assert_eq!(recovered[0].run_id, r.id);
        assert_eq!(recovered[0].previous_status, RunStatus::Running);
        assert_eq!(recovered[0].session_title, "Crash Test");

        // Second call finds nothing.
        assert!(store.recover_interrupted_runs().unwrap().is_empty());
    }

    #[test]
    fn semantic_chunks_crud_roundtrip() {
        let store = UccStore::open_in_memory().unwrap();
        let chunks = vec![
            (
                "src/main.rs".to_string(),
                1u32,
                20u32,
                "main".to_string(),
                "fn main() {}".to_string(),
                vec![0.1f32, 0.2f32, 0.3f32],
            ),
            (
                "src/lib.rs".to_string(),
                10u32,
                40u32,
                "init".to_string(),
                "pub fn init() {}".to_string(),
                vec![0.5f32, -0.25f32, 0.75f32],
            ),
        ];
        store.upsert_semantic_chunks("D:\\ws", &chunks).unwrap();
        let (files, count) = store.count_semantic_chunks("D:\\ws").unwrap();
        assert_eq!((files, count), (2, 2));

        let loaded = store.list_semantic_chunks("D:\\ws").unwrap();
        assert_eq!(loaded.len(), 2);
        assert_eq!(loaded[1].0, "src/main.rs");
        assert_eq!(loaded[1].5, vec![0.1f32, 0.2f32, 0.3f32]);

        // Upsert updates existing chunk cleanly without duplicating.
        store
            .upsert_semantic_chunks(
                "D:\\ws",
                &[(
                    "src/main.rs".to_string(),
                    1u32,
                    20u32,
                    "main_v2".to_string(),
                    "fn main() { println!(\"v2\"); }".to_string(),
                    vec![1.0f32, 0.0f32, 0.0f32],
                )],
            )
            .unwrap();
        assert_eq!(store.count_semantic_chunks("D:\\ws").unwrap(), (2, 2));

        store.clear_semantic_chunks("D:\\ws").unwrap();
        assert_eq!(store.count_semantic_chunks("D:\\ws").unwrap(), (0, 0));
    }

    #[test]
    fn schema_v3_vault_keys_app_api_keys_and_models_roundtrip() {
        let dir = std::env::temp_dir().join(format!("ucc_store_v3_{}", Uuid::new_v4()));
        let db_path = dir.join("ucc.db");
        let store = UccStore::open(&db_path).unwrap();
        assert_eq!(store.data_dir(), Some(dir.as_path()));
        assert!(dir.join(".encryption-key").exists());

        // Provider vault key CRUD (masked in list, decrypted on explicit reveal/routing).
        let inserted = store
            .upsert_vault_key(UpsertVaultKeyRequest {
                id: None,
                platform: "Groq".into(),
                label: Some("Primary Groq".into()),
                api_key: Some("gsk_supersecretkey123456".into()),
                base_url: None,
                enabled: Some(true),
                priority: Some(10),
            })
            .unwrap();
        assert_eq!(inserted.platform, "groq");
        assert!(inserted.has_key);
        assert_eq!(inserted.masked_key, "gsk_••••3456");

        let listed = store.list_vault_keys().unwrap();
        assert_eq!(listed.len(), 1);
        assert!(!listed[0].masked_key.contains("supersecret"));
        assert_eq!(
            store.reveal_vault_key(&inserted.id).unwrap(),
            "gsk_supersecretkey123456"
        );

        let routing_keys = store.list_decrypted_enabled_keys_for_routing().unwrap();
        assert_eq!(routing_keys.len(), 1);
        assert_eq!(routing_keys[0].1, "gsk_supersecretkey123456");

        // Update metadata without passing api_key preserves existing encrypted secret.
        let updated = store
            .upsert_vault_key(UpsertVaultKeyRequest {
                id: Some(inserted.id.clone()),
                platform: "groq".into(),
                label: Some("Renamed Groq".into()),
                api_key: None,
                base_url: Some("https://api.groq.com/openai/v1".into()),
                enabled: Some(true),
                priority: Some(5),
            })
            .unwrap();
        assert_eq!(updated.label, "Renamed Groq");
        assert_eq!(
            store.reveal_vault_key(&inserted.id).unwrap(),
            "gsk_supersecretkey123456"
        );

        store
            .update_vault_key_status(&inserted.id, "healthy", None)
            .unwrap();
        assert_eq!(store.list_vault_keys().unwrap()[0].status, "healthy");

        // App API key create / verify / reveal / revoke.
        let created = store.create_app_api_key("Cursor External").unwrap();
        assert!(created.raw_key.starts_with("af-"));
        assert_eq!(created.info.masked_key, mask_secret(&created.raw_key));
        assert_eq!(
            store.verify_app_api_key(&created.raw_key).unwrap(),
            Some(created.info.id.clone())
        );
        assert_eq!(store.verify_app_api_key("af-wrong").unwrap(), None);
        assert_eq!(
            store.reveal_app_api_key(&created.info.id).unwrap(),
            created.raw_key
        );
        store.revoke_app_api_key(&created.info.id).unwrap();
        assert_eq!(store.verify_app_api_key(&created.raw_key).unwrap(), None);

        // Vault model catalog bulk upsert & toggle.
        let n = store
            .upsert_vault_models(&[VaultModelInput {
                platform: "Groq".into(),
                model_id: "llama-3.3-70b-versatile".into(),
                display_name: "Llama 3.3 70B".into(),
                context_window: Some(131072),
                supports_vision: false,
                supports_tools: true,
                supports_thinking: false,
                intelligence_rank: 85,
                speed_rank: 95,
                enabled: true,
                priority: 10,
                source: "catalog".into(),
                ..Default::default()
            }])
            .unwrap();
        assert_eq!(n, 1);
        let models = store.list_vault_models().unwrap();
        assert_eq!(models.len(), 1);
        assert!(models[0].enabled);
        store.toggle_vault_model(&models[0].id, false).unwrap();
        assert!(!store.list_vault_models().unwrap()[0].enabled);

        store.delete_vault_key(&inserted.id).unwrap();
        assert!(store.list_vault_keys().unwrap().is_empty());

        // Check PRAGMA user_version == 4.
        let uv: i64 = store
            .lock()
            .unwrap()
            .query_row("PRAGMA user_version", [], |r| r.get(0))
            .unwrap();
        assert_eq!(uv, 4);

        drop(store);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn schema_v4_budget_columns_and_monthly_usage_roundtrip() {
        let dir = std::env::temp_dir().join(format!("ucc_store_v4_{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let db_path = dir.join("ucc.db");
        {
            // Simulate a v3 database missing the 6 budget/limit columns on vault_models.
            let conn = Connection::open(&db_path).unwrap();
            conn.execute_batch(
                "CREATE TABLE vault_models (
                    id TEXT PRIMARY KEY,
                    platform TEXT NOT NULL,
                    model_id TEXT NOT NULL,
                    display_name TEXT NOT NULL,
                    context_window INTEGER,
                    supports_vision INTEGER NOT NULL DEFAULT 0,
                    supports_tools INTEGER NOT NULL DEFAULT 1,
                    supports_thinking INTEGER NOT NULL DEFAULT 0,
                    intelligence_rank INTEGER NOT NULL DEFAULT 50,
                    speed_rank INTEGER NOT NULL DEFAULT 50,
                    enabled INTEGER NOT NULL DEFAULT 1,
                    priority INTEGER NOT NULL DEFAULT 100,
                    source TEXT NOT NULL DEFAULT 'imported',
                    created_at TEXT NOT NULL,
                    UNIQUE(platform, model_id)
                );
                CREATE TABLE schema_migrations (version INTEGER PRIMARY KEY, applied_at TEXT NOT NULL);
                INSERT INTO schema_migrations (version, applied_at) VALUES (3, '2026-01-01T00:00:00Z');
                PRAGMA user_version = 3;",
            )
            .unwrap();
        }

        let store = UccStore::open(&db_path).unwrap();
        let uv: i64 = store
            .lock()
            .unwrap()
            .query_row("PRAGMA user_version", [], |r| r.get(0))
            .unwrap();
        assert_eq!(uv, 4);

        // Insert model with budget/limit metadata.
        store
            .upsert_vault_models(&[VaultModelInput {
                platform: "Groq".into(),
                model_id: "llama-3.3-70b-versatile".into(),
                display_name: "Llama 3.3 70B".into(),
                monthly_token_budget: Some("~15M".into()),
                monthly_token_budget_tokens: Some(15_000_000),
                rpm_limit: Some(30),
                rpd_limit: Some(1000),
                tpm_limit: Some(12_000),
                tpd_limit: Some(500_000),
                ..Default::default()
            }])
            .unwrap();

        // Upserting empty metadata preserves existing values via COALESCE/CASE.
        store
            .upsert_vault_models(&[VaultModelInput {
                platform: "groq".into(),
                model_id: "llama-3.3-70b-versatile".into(),
                display_name: "Llama 3.3 70B Updated".into(),
                monthly_token_budget: Some("".into()),
                ..Default::default()
            }])
            .unwrap();
        let models = store.list_vault_models().unwrap();
        assert_eq!(models.len(), 1);
        assert_eq!(models[0].display_name, "Llama 3.3 70B Updated");
        assert_eq!(models[0].monthly_token_budget.as_deref(), Some("~15M"));
        assert_eq!(models[0].monthly_token_budget_tokens, Some(15_000_000));
        assert_eq!(models[0].rpm_limit, Some(30));
        assert_eq!(models[0].rpd_limit, Some(1000));
        assert_eq!(models[0].tpm_limit, Some(12_000));
        assert_eq!(models[0].tpd_limit, Some(500_000));

        // Monthly usage tracking + MAX upsert + UTC default.
        let month = store.current_utc_month().unwrap();
        assert_eq!(month.len(), 7);
        assert_eq!(month.as_bytes()[4], b'-');
        store
            .record_model_monthly_usage("Groq", "llama-3.3-70b-versatile", None, 0)
            .unwrap();
        assert!(store.list_model_monthly_usage(None).unwrap().is_empty());
        store
            .record_model_monthly_usage("Groq", " llama-3.3-70b-versatile ", None, 1_500)
            .unwrap();
        store
            .record_model_monthly_usage("groq", "llama-3.3-70b-versatile", Some(&month), 500)
            .unwrap();
        store
            .set_model_monthly_usage_if_higher("groq", "llama-3.3-70b-versatile", &month, 1_000)
            .unwrap();
        assert_eq!(
            store.list_model_monthly_usage(None).unwrap(),
            vec![("groq".into(), "llama-3.3-70b-versatile".into(), 2_000)]
        );
        store
            .set_model_monthly_usage_if_higher("GROQ", "llama-3.3-70b-versatile", &month, 5_000)
            .unwrap();
        assert_eq!(
            store.list_model_monthly_usage(Some(&month)).unwrap(),
            vec![("groq".into(), "llama-3.3-70b-versatile".into(), 5_000)]
        );

        drop(store);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn ensure_self_dependent_defaults_upgrades_once_then_respects_user_choice() {
        let store = UccStore::open_in_memory().unwrap();
        let mut legacy = default_app_settings();
        legacy.gateway.mode = GatewayMode::Connect;
        legacy.gateway.auto_launch_freellmapi = true;
        legacy.gateway.builtin_server_enabled = false;
        store.save_settings(&legacy).unwrap();

        // First boot upgrades legacy Connect + auto-launch -> BuiltIn self-contained.
        let upgraded = store.ensure_self_dependent_defaults().unwrap();
        assert_eq!(upgraded.gateway.mode, GatewayMode::BuiltIn);
        assert!(!upgraded.gateway.auto_launch_freellmapi);
        assert!(upgraded.gateway.builtin_server_enabled);

        // If user explicitly chooses Connect afterward, second boot honors it.
        let mut explicit = upgraded;
        explicit.gateway.mode = GatewayMode::Connect;
        explicit.gateway.auto_launch_freellmapi = true;
        store.save_settings(&explicit).unwrap();

        let second = store.ensure_self_dependent_defaults().unwrap();
        assert_eq!(second.gateway.mode, GatewayMode::Connect);
        assert!(second.gateway.auto_launch_freellmapi);
    }
}
