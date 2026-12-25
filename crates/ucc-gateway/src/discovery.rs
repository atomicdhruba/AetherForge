use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use rusqlite::{Connection, OpenFlags};
use serde::Deserialize;
use ucc_core::{GatewayConfig, GatewayMode, Result, UccError};

pub const DEFAULT_FREELLMAPI_PORT: u16 = 31415;
pub const DEFAULT_FREELLMAPI_BASE_URL: &str = "http://127.0.0.1:31415";
pub const DEFAULT_FCC_BASE_URL: &str = "http://127.0.0.1:8082";

/// Minimal subset of `%APPDATA%\FreeLLMAPI\config.json`.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FreeLlmApiConfigFile {
    pub port: Option<u16>,
    pub lan_access: Option<bool>,
}

/// Normalizes an Anthropic base URL: trims whitespace and trailing slashes, and
/// removes a trailing `/v1` segment (case-insensitive) to prevent `/v1/v1/...`.
pub fn normalize_anthropic_base_url(raw: &str) -> String {
    let mut s = raw.trim().trim_end_matches('/').to_string();
    loop {
        let lower = s.to_ascii_lowercase();
        if lower.ends_with("/v1") {
            let new_len = s.len() - 3;
            s.truncate(new_len);
            s = s.trim_end_matches('/').to_string();
        } else {
            break;
        }
    }
    if s.is_empty() {
        DEFAULT_FREELLMAPI_BASE_URL.to_string()
    } else {
        s
    }
}

/// Extracts port from a URL, falling back to scheme defaults when explicit port is absent.
pub fn extract_port(base_url: &str) -> Option<u16> {
    url::Url::parse(base_url)
        .ok()
        .and_then(|u| u.port_or_known_default())
}

/// Returns whether a URL points to a loopback host.
pub fn is_loopback_url(base_url: &str) -> bool {
    let Ok(u) = url::Url::parse(base_url) else {
        return false;
    };
    match u.host_str() {
        Some("127.0.0.1") | Some("localhost") | Some("::1") | Some("[::1]") => true,
        Some(h) => h.to_ascii_lowercase().ends_with(".localhost"),
        None => false,
    }
}

/// Returns the user's home directory (`USERPROFILE` on Windows, `HOME` elsewhere).
pub fn user_home_dir() -> Option<PathBuf> {
    std::env::var("USERPROFILE")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .or_else(|| std::env::var("HOME").ok().filter(|s| !s.trim().is_empty()))
        .map(PathBuf::from)
}

/// Resolves the FreeLLMAPI user-data directory (`%APPDATA%\FreeLLMAPI` by default).
pub fn resolve_freellmapi_data_dir(cfg: &GatewayConfig) -> PathBuf {
    if let Some(dir) = cfg.freellmapi_data_dir.as_deref() {
        let trimmed = dir.trim();
        if !trimmed.is_empty() {
            return PathBuf::from(trimmed);
        }
    }
    ucc_core::default_freellmapi_data_dir()
}

/// Reads `%APPDATA%\FreeLLMAPI\config.json` if present and valid.
pub fn read_freellmapi_config(data_dir: &Path) -> Option<FreeLlmApiConfigFile> {
    let path = data_dir.join("config.json");
    let raw = std::fs::read_to_string(path).ok()?;
    serde_json::from_str::<FreeLlmApiConfigFile>(&raw).ok()
}

/// Resolves the effective FreeLLMAPI base URL (without `/v1`).
///
/// For `Connect`/`Launch`, if `cfg.base_url` is a loopback URL matching the default port
/// (or empty), the live port from `config.json` is preferred so port-scanned launches
/// (`31416+`) are picked up automatically.
pub fn resolve_freellmapi_base_url(cfg: &GatewayConfig) -> String {
    let normalized = normalize_anthropic_base_url(&cfg.base_url);
    if matches!(cfg.mode, GatewayMode::Connect | GatewayMode::Launch)
        && is_loopback_url(&normalized)
    {
        let data_dir = resolve_freellmapi_data_dir(cfg);
        if let Some(port) = read_freellmapi_config(&data_dir).and_then(|c| c.port) {
            if port > 0 {
                return format!("http://127.0.0.1:{port}");
            }
        }
    }
    normalized
}

/// Resolves the active inference base URL (no `/v1` suffix) based on `GatewayMode`.
pub fn resolve_inference_base_url(cfg: &GatewayConfig) -> String {
    match cfg.mode {
        GatewayMode::FccProxy => cfg
            .fcc_base_url
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .map(normalize_anthropic_base_url)
            .unwrap_or_else(|| DEFAULT_FCC_BASE_URL.to_string()),
        GatewayMode::DirectAnthropic => normalize_anthropic_base_url(&cfg.base_url),
        GatewayMode::BuiltIn => format!("http://127.0.0.1:{}", cfg.builtin_server_port),
        GatewayMode::Connect | GatewayMode::Launch => resolve_freellmapi_base_url(cfg),
    }
}

/// Discovers `FreeLLMAPI.exe` from explicit config or default Windows install path.
pub fn discover_freellmapi_exe(cfg: &GatewayConfig) -> Option<PathBuf> {
    if let Some(configured) = cfg.freellmapi_exe_path.as_deref() {
        let trimmed = configured.trim();
        if !trimmed.is_empty() {
            let p = PathBuf::from(trimmed);
            if p.exists() {
                return Some(p);
            }
        }
    }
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

/// Opens `freeapi.db` strictly read-only with a 5s busy timeout and reads `settings.unified_api_key`.
pub fn read_unified_key_from_db(data_dir: &Path) -> Result<Option<String>> {
    let db_path = data_dir.join("freeapi.db");
    if !db_path.exists() {
        return Ok(None);
    }
    let flags = OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX;
    let conn = Connection::open_with_flags(&db_path, flags)?;
    conn.busy_timeout(Duration::from_millis(5_000))?;
    let mut stmt = conn.prepare("SELECT value FROM settings WHERE key = 'unified_api_key' LIMIT 1")?;
    let mut rows = stmt.query([])?;
    if let Some(row) = rows.next()? {
        let value: String = row.get(0)?;
        let trimmed = value.trim();
        if !trimmed.is_empty() {
            return Ok(Some(trimmed.to_string()));
        }
    }
    Ok(None)
}

/// Reads `env.ANTHROPIC_AUTH_TOKEN` from `~/.claude/settings.json` if present.
pub fn read_claude_settings_token() -> Option<String> {
    let path = user_home_dir()?.join(".claude").join("settings.json");
    let raw = std::fs::read_to_string(path).ok()?;
    let val: serde_json::Value = serde_json::from_str(&raw).ok()?;
    val.get("env")
        .and_then(|e| e.get("ANTHROPIC_AUTH_TOKEN"))
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
}

/// Spawns `FreeLLMAPI.exe` detached with no visible console window on Windows.
pub fn spawn_freellmapi_detached(exe: &Path) -> Result<()> {
    let mut cmd = std::process::Command::new(exe);
    cmd.stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());

    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        const DETACHED_PROCESS: u32 = 0x0000_0008;
        cmd.creation_flags(CREATE_NO_WINDOW | DETACHED_PROCESS);
    }

    cmd.spawn().map_err(|e| UccError::Gateway {
        status: None,
        code: Some("launch_failed".to_string()),
        message: format!("Failed to launch {}: {e}", exe.display()),
    })?;
    Ok(())
}

/// Builds a `UccError::Gateway` from an HTTP status and optional response body.
pub fn http_status_error(status: u16, code: Option<&str>, message: impl Into<String>) -> UccError {
    UccError::Gateway {
        status: Some(status),
        code: code.map(ToOwned::to_owned),
        message: message.into(),
    }
}

/// Extracts a concise error message + optional error code from an Anthropic/Express JSON error body.
pub fn parse_api_error_body(body: &str, fallback_status: u16) -> (Option<String>, String) {
    if let Ok(val) = serde_json::from_str::<serde_json::Value>(body) {
        let err_obj = val.get("error").unwrap_or(&val);
        let code = err_obj
            .get("code")
            .or_else(|| err_obj.get("type"))
            .and_then(|v| v.as_str())
            .map(ToOwned::to_owned);
        if let Some(msg) = err_obj.get("message").and_then(|v| v.as_str()) {
            return (code, msg.to_string());
        }
        if let Some(msg) = val.get("message").and_then(|v| v.as_str()) {
            return (code, msg.to_string());
        }
    }
    let trimmed = body.trim();
    if trimmed.is_empty() {
        (None, format!("HTTP {fallback_status}"))
    } else {
        let snippet: String = trimmed.chars().take(400).collect();
        (None, format!("HTTP {fallback_status}: {snippet}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_anthropic_base_urls() {
        assert_eq!(
            normalize_anthropic_base_url("http://127.0.0.1:31415"),
            "http://127.0.0.1:31415"
        );
        assert_eq!(
            normalize_anthropic_base_url("http://127.0.0.1:31415/"),
            "http://127.0.0.1:31415"
        );
        assert_eq!(
            normalize_anthropic_base_url("http://127.0.0.1:31415/v1"),
            "http://127.0.0.1:31415"
        );
        assert_eq!(
            normalize_anthropic_base_url("http://127.0.0.1:31415/v1/v1/"),
            "http://127.0.0.1:31415"
        );
        assert_eq!(
            normalize_anthropic_base_url("  https://api.anthropic.com/V1/  "),
            "https://api.anthropic.com"
        );
    }

    #[test]
    fn extracts_ports_and_loopback() {
        assert_eq!(extract_port("http://127.0.0.1:31415"), Some(31415));
        assert_eq!(extract_port("https://api.anthropic.com"), Some(443));
        assert!(is_loopback_url("http://127.0.0.1:31415"));
        assert!(is_loopback_url("http://localhost:8082"));
        assert!(is_loopback_url("http://[::1]:31415"));
        assert!(!is_loopback_url("https://api.anthropic.com"));
    }

    #[test]
    fn reads_freellmapi_config_and_db_readonly() {
        let dir = std::env::temp_dir().join(format!("ucc-gw-disc-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("config.json"), r#"{"port":31419,"lanAccess":false}"#).unwrap();
        let cfg = read_freellmapi_config(&dir).unwrap();
        assert_eq!(cfg.port, Some(31419));
        assert_eq!(cfg.lan_access, Some(false));

        let db_path = dir.join("freeapi.db");
        let conn = Connection::open(&db_path).unwrap();
        conn.execute("CREATE TABLE settings (key TEXT PRIMARY KEY, value TEXT NOT NULL)", [])
            .unwrap();
        conn.execute(
            "INSERT INTO settings (key, value) VALUES ('unified_api_key', 'freellmapi-test-key')",
            [],
        )
        .unwrap();
        drop(conn);

        let key = read_unified_key_from_db(&dir).unwrap();
        assert_eq!(key.as_deref(), Some("freellmapi-test-key"));

        let _ = std::fs::remove_dir_all(&dir);
    }
}
