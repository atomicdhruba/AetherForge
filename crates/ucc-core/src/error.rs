use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Canonical error type across all AetherForge crates.
#[derive(Debug, Error)]
pub enum UccError {
    #[error("Storage error: {0}")]
    Storage(String),

    #[error("Database error: {0}")]
    Database(#[from] rusqlite::Error),

    #[error("Serialization error: {0}")]
    Serialization(#[from] serde_json::Error),

    #[error("IO error: {0}")]
    Io(#[from] std::io::Error),

    #[error("Gateway error ({status:?}): {message}")]
    Gateway {
        status: Option<u16>,
        code: Option<String>,
        message: String,
    },

    #[error("Tool error in {tool}: {message}")]
    Tool { tool: String, message: String },

    #[error("Permission denied for {tool}: {reason}")]
    PermissionDenied { tool: String, reason: String },

    #[error("Hook error ({event}): {message}")]
    Hook { event: String, message: String },

    #[error("MCP error ({server}): {message}")]
    Mcp { server: String, message: String },

    #[error("PTY error: {0}")]
    Pty(String),

    #[error("Git error: {0}")]
    Git(String),

    #[error("Not found: {0}")]
    NotFound(String),

    #[error("Invalid input: {0}")]
    InvalidInput(String),

    #[error("Operation cancelled")]
    Cancelled,

    #[error("Internal error: {0}")]
    Internal(String),
}

pub type Result<T> = std::result::Result<T, UccError>;

/// Serializable error payload returned over Tauri IPC and streaming events.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ErrorPayload {
    pub kind: String,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub code: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub status: Option<u16>,
}

impl UccError {
    pub fn kind(&self) -> &'static str {
        match self {
            UccError::Storage(_) => "storage",
            UccError::Database(_) => "database",
            UccError::Serialization(_) => "serialization",
            UccError::Io(_) => "io",
            UccError::Gateway { .. } => "gateway",
            UccError::Tool { .. } => "tool",
            UccError::PermissionDenied { .. } => "permission_denied",
            UccError::Hook { .. } => "hook",
            UccError::Mcp { .. } => "mcp",
            UccError::Pty(_) => "pty",
            UccError::Git(_) => "git",
            UccError::NotFound(_) => "not_found",
            UccError::InvalidInput(_) => "invalid_input",
            UccError::Cancelled => "cancelled",
            UccError::Internal(_) => "internal",
        }
    }

    pub fn to_payload(&self) -> ErrorPayload {
        let (code, status) = match self {
            UccError::Gateway { code, status, .. } => (code.clone(), *status),
            _ => (None, None),
        };
        ErrorPayload {
            kind: self.kind().to_string(),
            message: self.to_string(),
            code,
            status,
        }
    }
}

impl From<UccError> for String {
    fn from(err: UccError) -> Self {
        err.to_string()
    }
}
