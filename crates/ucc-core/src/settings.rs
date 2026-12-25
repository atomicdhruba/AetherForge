use std::collections::HashMap;
use std::path::PathBuf;

use crate::types::{AgentBackend, AppSettings, GatewayConfig, GatewayMode, PermissionMode, SandboxMode};

/// Default data directory for AetherForge (`%APPDATA%\AetherForge` on Windows).
pub fn default_app_data_dir() -> PathBuf {
    if let Ok(appdata) = std::env::var("APPDATA") {
        if !appdata.is_empty() {
            return PathBuf::from(appdata).join("AetherForge");
        }
    }
    if let Ok(home) = std::env::var("USERPROFILE").or_else(|_| std::env::var("HOME")) {
        return PathBuf::from(home).join(".aetherforge");
    }
    PathBuf::from(".aetherforge")
}

/// Legacy data directory from before the AetherForge rename (`%APPDATA%\UltimateClaudeCode`).
pub fn legacy_app_data_dir() -> PathBuf {
    if let Ok(appdata) = std::env::var("APPDATA") {
        if !appdata.is_empty() {
            return PathBuf::from(appdata).join("UltimateClaudeCode");
        }
    }
    if let Ok(home) = std::env::var("USERPROFILE").or_else(|_| std::env::var("HOME")) {
        return PathBuf::from(home).join(".ultimate-claude-code");
    }
    PathBuf::from(".ultimate-claude-code")
}

/// Non-destructively copies `ucc.db` (+ WAL/SHM sidecars and `.encryption-key`) from the
/// legacy `UltimateClaudeCode` directory into `AetherForge` if the new DB does not exist yet.
pub fn migrate_legacy_app_data_dir() -> std::io::Result<()> {
    migrate_data_dir_files(&legacy_app_data_dir(), &default_app_data_dir())
}

fn migrate_data_dir_files(from: &std::path::Path, to: &std::path::Path) -> std::io::Result<()> {
    let target_db = to.join("ucc.db");
    let source_db = from.join("ucc.db");
    if target_db.exists() || !source_db.exists() {
        return Ok(());
    }
    std::fs::create_dir_all(to)?;
    for name in ["ucc.db", "ucc.db-wal", "ucc.db-shm", ".encryption-key"] {
        let src = from.join(name);
        let dst = to.join(name);
        if src.exists() && !dst.exists() {
            let _ = std::fs::copy(&src, &dst);
        }
    }
    Ok(())
}

/// Default FreeLLMAPI Desktop data directory (`%APPDATA%\FreeLLMAPI` on Windows).
pub fn default_freellmapi_data_dir() -> PathBuf {
    if let Ok(appdata) = std::env::var("APPDATA") {
        if !appdata.is_empty() {
            return PathBuf::from(appdata).join("FreeLLMAPI");
        }
    }
    if let Ok(home) = std::env::var("USERPROFILE").or_else(|_| std::env::var("HOME")) {
        return PathBuf::from(home)
            .join(".config")
            .join("FreeLLMAPI");
    }
    PathBuf::from("FreeLLMAPI")
}

/// Default FreeLLMAPI Desktop executable location on Windows.
pub fn default_freellmapi_exe_path() -> Option<PathBuf> {
    if let Ok(local) = std::env::var("LOCALAPPDATA") {
        let candidate = PathBuf::from(local)
            .join("Programs")
            .join("freellmapi-desktop")
            .join("FreeLLMAPI.exe");
        if candidate.exists() {
            return Some(candidate);
        }
    }
    None
}

pub fn default_gateway_config() -> GatewayConfig {
    GatewayConfig {
        mode: GatewayMode::BuiltIn,
        base_url: "http://127.0.0.1:31415".to_string(),
        freellmapi_data_dir: Some(default_freellmapi_data_dir().to_string_lossy().to_string()),
        freellmapi_exe_path: default_freellmapi_exe_path()
            .map(|p| p.to_string_lossy().to_string()),
        fcc_base_url: Some("http://127.0.0.1:8082".to_string()),
        api_key_override: None,
        auto_launch_freellmapi: false,
        auto_enable_mcp: true,
        enable_compression_header: true,
        expose_cc_discovery_aliases: false,
        auto_compact_window: 104_857,
        fallbacks: Vec::new(),
        builtin_server_enabled: true,
        builtin_server_port: 31415,
    }
}

pub fn default_app_settings() -> AppSettings {
    AppSettings {
        default_model: "auto".to_string(),
        default_permission_mode: PermissionMode::Default,
        default_backend: AgentBackend::NativeRust,
        gateway: default_gateway_config(),
        max_agent_iterations: 40,
        max_parallel_subagents: 4,
        auto_checkpoint: true,
        auto_compact: true,
        theme: "obsidian_ember".to_string(),
        font_size: 13,
        recent_workspaces: Vec::new(),
        sandbox_enabled: false,
        sandbox_mode: SandboxMode::JobObject,
        shell_compression: true,
        lsp_enabled: true,
        cross_gateway_fallback: true,
        pinned_workspaces: Vec::new(),
        workspace_groups: HashMap::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn app_data_dirs_and_legacy_migration() {
        let current = default_app_data_dir();
        let legacy = legacy_app_data_dir();
        let cur_name = current.file_name().and_then(|n| n.to_str()).unwrap_or("");
        let leg_name = legacy.file_name().and_then(|n| n.to_str()).unwrap_or("");
        assert!(
            cur_name == "AetherForge" || cur_name == ".aetherforge",
            "unexpected default_app_data_dir: {current:?}"
        );
        assert!(
            leg_name == "UltimateClaudeCode" || leg_name == ".ultimate-claude-code",
            "unexpected legacy_app_data_dir: {legacy:?}"
        );

        let base = std::env::temp_dir().join(format!("af-mig-test-{}", uuid::Uuid::new_v4()));
        let from = base.join("old");
        let to = base.join("new");
        std::fs::create_dir_all(&from).unwrap();
        std::fs::write(from.join("ucc.db"), b"db-bytes").unwrap();
        std::fs::write(from.join(".encryption-key"), b"key-bytes").unwrap();

        migrate_data_dir_files(&from, &to).unwrap();
        assert_eq!(std::fs::read(to.join("ucc.db")).unwrap(), b"db-bytes");
        assert_eq!(std::fs::read(to.join(".encryption-key")).unwrap(), b"key-bytes");
        // Non-destructive: source stays intact.
        assert!(from.join("ucc.db").exists());

        let _ = std::fs::remove_dir_all(&base);
    }
}
