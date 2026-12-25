use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::{Duration, Instant};

use serde_json::{json, Map, Value};
use ucc_core::{
    FccCustomProviderConfig, FccStatus, FccSyncConfig, FccSyncResult, Result, UccError,
};

use crate::discovery::{
    normalize_anthropic_base_url, resolve_freellmapi_base_url, user_home_dir, DEFAULT_FCC_BASE_URL,
};
use crate::GatewayClient;

/// Returns `~/.fcc/.env`.
pub fn fcc_env_path() -> Option<PathBuf> {
    Some(user_home_dir()?.join(".fcc").join(".env"))
}

/// Searches PATH and common Python/uv script locations for an FCC binary (`fcc-server`, `fcc-claude`).
pub fn find_fcc_binary(name: &str) -> Option<PathBuf> {
    let mut dirs: Vec<PathBuf> = Vec::new();
    if let Ok(path_var) = std::env::var("PATH") {
        dirs.extend(std::env::split_paths(&path_var));
    }
    if let Some(home) = user_home_dir() {
        dirs.push(home.join(".local").join("bin"));
        dirs.push(home.join(".fcc").join("bin"));
        dirs.push(home.join(".cargo").join("bin"));
    }
    #[cfg(windows)]
    {
        if let Ok(appdata) = std::env::var("APPDATA") {
            dirs.push(PathBuf::from(&appdata).join("Python").join("Scripts"));
        }
        if let Ok(local) = std::env::var("LOCALAPPDATA") {
            let py_root = PathBuf::from(&local).join("Programs").join("Python");
            if let Ok(entries) = std::fs::read_dir(py_root) {
                for entry in entries.flatten() {
                    dirs.push(entry.path().join("Scripts"));
                }
            }
        }
    }

    let exts: &[&str] = if cfg!(windows) {
        &[".exe", ".cmd", ".bat", ""]
    } else {
        &[""]
    };

    for dir in dirs {
        for ext in exts {
            let candidate = dir.join(format!("{name}{ext}"));
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    None
}

/// Parses KEY=VALUE lines from a `.env` file (ignoring comments and blank lines).
pub fn parse_env_entries(content: &str) -> Vec<(String, String)> {
    let mut entries = Vec::new();
    for line in content.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let Some((k, v)) = trimmed.split_once('=') else {
            continue;
        };
        let key = k.trim().to_string();
        let val = strip_matching_quotes(v.trim());
        entries.push((key, val));
    }
    entries
}

fn strip_matching_quotes(s: &str) -> String {
    if s.len() >= 2 {
        let bytes = s.as_bytes();
        if (bytes[0] == b'\'' && bytes[bytes.len() - 1] == b'\'')
            || (bytes[0] == b'"' && bytes[bytes.len() - 1] == b'"')
        {
            return s[1..s.len() - 1].to_string();
        }
    }
    s.to_string()
}

/// Updates or appends `key=value` inside `.env` text while preserving comments and other keys.
pub fn upsert_env_key(content: &str, key: &str, value: &str) -> String {
    let newline = if content.contains("\r\n") { "\r\n" } else { "\n" };
    let serialized = if value.contains('\n') || value.contains('#') || value.contains(' ') {
        format!("{key}='{}'", value.replace('\'', "'\\''"))
    } else {
        format!("{key}={value}")
    };

    let mut found = false;
    let mut out_lines: Vec<String> = Vec::new();
    for line in content.lines() {
        let trimmed = line.trim();
        if !trimmed.starts_with('#') {
            if let Some((k, _)) = trimmed.split_once('=') {
                if k.trim() == key {
                    if !found {
                        out_lines.push(serialized.clone());
                        found = true;
                    }
                    continue;
                }
            }
        }
        out_lines.push(line.to_string());
    }
    if !found {
        out_lines.push(serialized);
    }
    let mut result = out_lines.join(newline);
    result.push_str(newline);
    result
}

/// Parses `FCC_CUSTOM_PROVIDERS` JSON array from an env value string.
pub fn parse_fcc_custom_providers(raw: &str) -> Vec<Value> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Vec::new();
    }
    serde_json::from_str::<Vec<Value>>(trimmed).unwrap_or_default()
}

fn find_freellmapi_entry(providers: &[Value], target_base_url: &str) -> Option<FccCustomProviderConfig> {
    let norm_target = normalize_anthropic_base_url(target_base_url);
    for entry in providers {
        let name = entry.get("name").and_then(|v| v.as_str()).unwrap_or("");
        let api_format = entry
            .get("api_format")
            .and_then(|v| v.as_str())
            .unwrap_or("anthropic_messages");
        let base_url = entry.get("base_url").and_then(|v| v.as_str()).unwrap_or("");
        let norm_entry = normalize_anthropic_base_url(base_url);

        if name.eq_ignore_ascii_case("freellmapi") || norm_entry == norm_target {
            let api_key_configured = entry
                .get("api_keys")
                .and_then(|v| v.as_array())
                .map(|a| a.iter().any(|k| k.as_str().map(|s| !s.trim().is_empty()).unwrap_or(false)))
                .unwrap_or(false);
            let models = entry
                .get("model_ids")
                .or_else(|| entry.get("models"))
                .and_then(|v| v.as_array())
                .map(|a| {
                    a.iter()
                        .filter_map(|m| m.as_str().map(ToOwned::to_owned))
                        .collect()
                })
                .unwrap_or_default();
            return Some(FccCustomProviderConfig {
                name: name.to_string(),
                api_format: api_format.to_string(),
                base_url: norm_entry,
                api_key_configured,
                models,
            });
        }
    }
    None
}

/// Idempotently upserts FreeLLMAPI inside `FCC_CUSTOM_PROVIDERS` in `.env` content.
pub fn upsert_freellmapi_provider_in_env(
    env_content: &str,
    cfg: &FccSyncConfig,
    api_key: &str,
) -> Result<(String, FccCustomProviderConfig)> {
    let entries = parse_env_entries(env_content);
    let existing_raw = entries
        .iter()
        .find(|(k, _)| k == "FCC_CUSTOM_PROVIDERS")
        .map(|(_, v)| v.as_str())
        .unwrap_or("");
    let mut providers = parse_fcc_custom_providers(existing_raw);

    let provider_name = if cfg.provider_name.trim().is_empty() {
        "freellmapi".to_string()
    } else {
        cfg.provider_name.trim().to_string()
    };
    let freellmapi_base = normalize_anthropic_base_url(&cfg.freellmapi_base_url);
    let models = if cfg.sync_models.is_empty() {
        vec!["auto".to_string()]
    } else {
        cfg.sync_models.clone()
    };

    let mut matched = false;
    for entry in &mut providers {
        let entry_name = entry.get("name").and_then(|v| v.as_str()).unwrap_or("");
        let entry_base = entry.get("base_url").and_then(|v| v.as_str()).unwrap_or("");
        if entry_name.eq_ignore_ascii_case(&provider_name)
            || entry_name.eq_ignore_ascii_case("freellmapi")
            || normalize_anthropic_base_url(entry_base) == freellmapi_base
        {
            if let Some(obj) = entry.as_object_mut() {
                obj.insert("name".to_string(), json!(provider_name));
                obj.insert("api_format".to_string(), json!("anthropic_messages"));
                obj.insert("base_url".to_string(), json!(freellmapi_base));
                obj.insert("api_keys".to_string(), json!([api_key]));
                obj.insert("model_ids".to_string(), json!(models));
            }
            matched = true;
            break;
        }
    }

    if !matched {
        providers.push(json!({
            "name": provider_name,
            "api_format": "anthropic_messages",
            "base_url": freellmapi_base,
            "api_keys": [api_key],
            "model_ids": models,
        }));
    }

    let providers_json = serde_json::to_string(&providers)?;
    let mut updated = upsert_env_key(env_content, "FCC_CUSTOM_PROVIDERS", &providers_json);
    // FreeLLMAPI does not support Anthropic's server-side auto-mode review.
    updated = upsert_env_key(&updated, "CLAUDE_CODE_AUTO_MODE_SERVER", "0");

    let info = FccCustomProviderConfig {
        name: provider_name,
        api_format: "anthropic_messages".to_string(),
        base_url: freellmapi_base,
        api_key_configured: !api_key.trim().is_empty(),
        models,
    };
    Ok((updated, info))
}

fn backup_file(path: &Path) -> Result<Option<PathBuf>> {
    if !path.exists() {
        return Ok(None);
    }
    let backup_path = path.with_extension(
        match path.extension().and_then(|e| e.to_str()) {
            Some(ext) if !ext.is_empty() => format!("{ext}.bak"),
            _ => "bak".to_string(),
        },
    );
    std::fs::copy(path, &backup_path)?;
    Ok(Some(backup_path))
}

fn write_atomic(path: &Path, content: &str) -> Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, content)?;
    std::fs::rename(&tmp, path)?;
    Ok(())
}

impl GatewayClient {
    pub async fn fcc_status(&self) -> Result<FccStatus> {
        let base_url = self
            .config()
            .fcc_base_url
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .map(normalize_anthropic_base_url)
            .unwrap_or_else(|| DEFAULT_FCC_BASE_URL.to_string());

        let env_path = fcc_env_path();
        let env_exists = env_path.as_ref().map(|p| p.exists()).unwrap_or(false);
        let binary_path = find_fcc_binary("fcc-server").or_else(|| find_fcc_binary("fcc-claude"));

        let mut custom_provider = None;
        let freellmapi_base = resolve_freellmapi_base_url(self.config());
        if let Some(ref path) = env_path {
            if let Ok(content) = std::fs::read_to_string(path) {
                let entries = parse_env_entries(&content);
                if let Some((_, raw)) = entries.iter().find(|(k, _)| k == "FCC_CUSTOM_PROVIDERS") {
                    let providers = parse_fcc_custom_providers(raw);
                    custom_provider = find_freellmapi_entry(&providers, &freellmapi_base);
                }
            }
        }

        let health_url = format!("{base_url}/health");
        let (running, error) = match self
            .http()
            .get(&health_url)
            .timeout(Duration::from_secs(2))
            .send()
            .await
        {
            Ok(resp) if resp.status().is_success() => (true, None),
            Ok(resp) => (false, Some(format!("HTTP {}", resp.status().as_u16()))),
            Err(e) => (false, Some(e.to_string())),
        };

        let detected = running || env_exists || binary_path.is_some();
        Ok(FccStatus {
            detected,
            running,
            base_url,
            config_path: env_path.filter(|_| env_exists).map(|p| p.to_string_lossy().to_string()),
            binary_path: binary_path.map(|p| p.to_string_lossy().to_string()),
            freellmapi_linked: custom_provider.is_some(),
            custom_provider,
            error: if running { None } else { error },
        })
    }

    pub async fn sync_fcc_link(&self, cfg: FccSyncConfig) -> Result<FccSyncResult> {
        let env_path = fcc_env_path().ok_or_else(|| {
            UccError::NotFound("Could not determine home directory for ~/.fcc/.env".to_string())
        })?;
        let api_key = self.resolve_api_key().await?.ok_or_else(|| UccError::Gateway {
            status: None,
            code: Some("missing_api_key".to_string()),
            message: "No FreeLLMAPI unified API key found to write into FCC_CUSTOM_PROVIDERS"
                .to_string(),
        })?;

        let existing = std::fs::read_to_string(&env_path).unwrap_or_default();
        let (updated, provider) = upsert_freellmapi_provider_in_env(&existing, &cfg, &api_key)?;

        if cfg.write_env_file {
            if let Some(parent) = env_path.parent() {
                std::fs::create_dir_all(parent)?;
            }
            let backup = backup_file(&env_path)?;
            write_atomic(&env_path, &updated)?;
            let bak_note = backup
                .map(|p| format!(" (backup: {})", p.display()))
                .unwrap_or_default();
            return Ok(FccSyncResult {
                success: true,
                message: format!(
                    "Linked FreeLLMAPI as custom provider '{}' ({}) in {}{}. Note: set CLAUDE_CODE_AUTO_MODE_SERVER=0 when targeting FreeLLMAPI directly.",
                    provider.name,
                    provider.base_url,
                    env_path.display(),
                    bak_note
                ),
                env_path: Some(env_path.to_string_lossy().to_string()),
            });
        }

        Ok(FccSyncResult {
            success: true,
            message: format!(
                "Prepared FCC_CUSTOM_PROVIDERS entry for '{}' -> {} (write_env_file=false; no file written). Set CLAUDE_CODE_AUTO_MODE_SERVER=0 for FreeLLMAPI.",
                provider.name, provider.base_url
            ),
            env_path: Some(env_path.to_string_lossy().to_string()),
        })
    }

    /// Updates `~/.claude/settings.json` atomically (with `.bak` backup) so the
    /// `claude` CLI routes directly through AetherForge (in `BuiltIn` mode) or FreeLLMAPI.
    pub async fn sync_claude_code_settings(&self, model: Option<&str>) -> Result<String> {
        let home = user_home_dir().ok_or_else(|| {
            UccError::NotFound("Could not determine home directory for ~/.claude/settings.json".to_string())
        })?;
        let settings_path = home.join(".claude").join("settings.json");
        let (base_url, api_key) = if self.config().mode == ucc_core::GatewayMode::BuiltIn {
            let url = format!("http://127.0.0.1:{}", self.config().builtin_server_port);
            let key = if let Some(store) = self.store() {
                let existing = store.list_app_api_keys()?;
                if let Some(first) = existing.into_iter().find(|k| k.enabled) {
                    store.reveal_app_api_key(&first.id)?
                } else {
                    store.create_app_api_key("Claude CLI Key")?.raw_key
                }
            } else {
                self.config()
                    .api_key_override
                    .clone()
                    .filter(|s| !s.trim().is_empty())
                    .ok_or_else(|| UccError::Gateway {
                        status: None,
                        code: Some("missing_api_key".to_string()),
                        message: "No AetherForge App API key available to write into ~/.claude/settings.json".to_string(),
                    })?
            };
            (url, key)
        } else {
            let url = resolve_freellmapi_base_url(self.config());
            let key = self.resolve_api_key().await?.ok_or_else(|| UccError::Gateway {
                status: None,
                code: Some("missing_api_key".to_string()),
                message: "No FreeLLMAPI unified API key found to write into ~/.claude/settings.json"
                    .to_string(),
            })?;
            (url, key)
        };

        let mut root: Value = if settings_path.exists() {
            let raw = std::fs::read_to_string(&settings_path)?;
            serde_json::from_str(&raw).map_err(|e| {
                UccError::InvalidInput(format!("Existing ~/.claude/settings.json is invalid JSON: {e}"))
            })?
        } else {
            json!({})
        };

        let root_obj = root.as_object_mut().ok_or_else(|| {
            UccError::InvalidInput("~/.claude/settings.json root must be a JSON object".to_string())
        })?;

        let env_val = root_obj
            .entry("env".to_string())
            .or_insert_with(|| Value::Object(Map::new()));
        let env_obj = env_val.as_object_mut().ok_or_else(|| {
            UccError::InvalidInput("~/.claude/settings.json `env` must be an object".to_string())
        })?;

        let chosen_model = model
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .or_else(|| env_obj.get("ANTHROPIC_MODEL").and_then(|v| v.as_str()))
            .unwrap_or("auto")
            .to_string();

        env_obj.insert("ANTHROPIC_BASE_URL".to_string(), json!(base_url));
        env_obj.insert("ANTHROPIC_AUTH_TOKEN".to_string(), json!(api_key));
        env_obj.insert("ANTHROPIC_MODEL".to_string(), json!(chosen_model));
        env_obj.insert("ANTHROPIC_DEFAULT_OPUS_MODEL".to_string(), json!(chosen_model));
        env_obj.insert("ANTHROPIC_DEFAULT_SONNET_MODEL".to_string(), json!(chosen_model));
        env_obj.insert("ANTHROPIC_DEFAULT_HAIKU_MODEL".to_string(), json!(chosen_model));
        env_obj.insert(
            "CLAUDE_CODE_AUTO_COMPACT_WINDOW".to_string(),
            json!(self.config().auto_compact_window.to_string()),
        );
        env_obj.insert(
            "CLAUDE_CODE_ENABLE_GATEWAY_MODEL_DISCOVERY".to_string(),
            json!("1"),
        );
        env_obj.insert("CLAUDE_CODE_AUTO_MODE_SERVER".to_string(), json!("0"));

        let _backup = backup_file(&settings_path)?;
        let pretty = serde_json::to_string_pretty(&root)?;
        write_atomic(&settings_path, &format!("{pretty}\n"))?;
        Ok(settings_path.to_string_lossy().to_string())
    }

    /// Launches `fcc-server` detached (falling back to `python -m free_claude_code.cli.entrypoints`)
    /// if the FCC `/health` endpoint is unreachable, polling up to 15s for readiness.
    pub async fn launch_fcc(&self) -> Result<FccStatus> {
        let initial = self.fcc_status().await?;
        if initial.running {
            return Ok(initial);
        }

        let mut cmd = if let Some(bin) = find_fcc_binary("fcc-server") {
            std::process::Command::new(bin)
        } else {
            let py = find_fcc_binary("python")
                .or_else(|| find_fcc_binary("python3"))
                .ok_or_else(|| UccError::NotFound(
                    "Neither `fcc-server` nor `python` was found on PATH".to_string(),
                ))?;
            let mut c = std::process::Command::new(py);
            c.args(["-m", "free_claude_code.cli.entrypoints"]);
            c
        };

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
            code: Some("fcc_launch_failed".to_string()),
            message: format!("Failed to spawn fcc-server: {e}"),
        })?;

        let deadline = Instant::now() + Duration::from_secs(15);
        while Instant::now() < deadline {
            tokio::time::sleep(Duration::from_millis(500)).await;
            let status = self.fcc_status().await?;
            if status.running {
                return Ok(status);
            }
        }
        self.fcc_status().await
    }

    /// Sends graceful `POST /stop` to a running `fcc-server`, waits briefly, and returns refreshed status.
    pub async fn stop_fcc(&self) -> Result<FccStatus> {
        let base_url = self
            .config()
            .fcc_base_url
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .map(normalize_anthropic_base_url)
            .unwrap_or_else(|| DEFAULT_FCC_BASE_URL.to_string());
        let stop_url = format!("{base_url}/stop");

        let _ = self
            .http()
            .post(&stop_url)
            .timeout(Duration::from_secs(3))
            .send()
            .await;

        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline {
            tokio::time::sleep(Duration::from_millis(250)).await;
            let status = self.fcc_status().await?;
            if !status.running {
                return Ok(status);
            }
        }
        self.fcc_status().await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn env_round_trip_upserts_freellmapi_idempotently() {
        let initial = "# existing comment\nPORT=8082\nMODEL=nvidia_nim/test\n";
        let cfg = FccSyncConfig {
            fcc_base_url: "http://127.0.0.1:8082".into(),
            freellmapi_base_url: "http://127.0.0.1:31415/v1/".into(),
            provider_name: "freellmapi".into(),
            sync_models: vec!["auto".into(), "claude-sonnet-4-5".into()],
            write_env_file: false,
        };

        let (once, info1) = upsert_freellmapi_provider_in_env(initial, &cfg, "freellmapi-abc").unwrap();
        assert_eq!(info1.base_url, "http://127.0.0.1:31415");
        assert!(once.contains("PORT=8082"));
        assert!(once.contains("CLAUDE_CODE_AUTO_MODE_SERVER=0"));

        let (twice, _) = upsert_freellmapi_provider_in_env(&once, &cfg, "freellmapi-xyz").unwrap();
        let entries = parse_env_entries(&twice);
        let raw_providers = entries
            .iter()
            .find(|(k, _)| k == "FCC_CUSTOM_PROVIDERS")
            .unwrap()
            .1
            .clone();
        let parsed = parse_fcc_custom_providers(&raw_providers);
        assert_eq!(parsed.len(), 1);
        assert_eq!(parsed[0]["api_format"], "anthropic_messages");
        assert_eq!(parsed[0]["base_url"], "http://127.0.0.1:31415");
        assert_eq!(parsed[0]["api_keys"][0], "freellmapi-xyz");
    }
}
