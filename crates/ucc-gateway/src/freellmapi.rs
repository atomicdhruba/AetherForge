use std::collections::HashMap;
use std::time::{Duration, Instant};

use base64::Engine as _;
use reqwest::header::{AUTHORIZATION, CONTENT_TYPE};
use serde_json::{json, Value};
use ucc_core::{
    AnthropicMessageRequest, AnthropicModelMap, AudioSpeechRequest, AudioSpeechResponse,
    CacheStats, ClientProfile, CompressionConfig, CompressionStats, FusionConfig,
    GatewayAnalyticsSummary, GatewayHealth, GatewayMcpStatus, GatewayMode, GatewayStatus,
    ImageGenRequest, ImageGenResponse, ModelInfo, ModelTier, MonthlyModelBudgetRow,
    MonthlyPlatformBudgetRow, MonthlyTokenBudgetSummary, ProviderHealth, ProviderInfo,
    ProviderQuota, QuotaOutlook, Result, RoutingConfig, RoutingStrategy, UccError, UsageSummary,
};

use crate::discovery::{
    discover_freellmapi_exe, extract_port, http_status_error, parse_api_error_body,
    read_claude_settings_token, read_unified_key_from_db, resolve_freellmapi_base_url,
    resolve_freellmapi_data_dir, resolve_inference_base_url, spawn_freellmapi_detached,
};
use crate::sse::{build_anthropic_headers, ANTHROPIC_VERSION};
use crate::GatewayClient;

const KNOWN_GATEWAY_MCP_TOOLS: &[&str] = &[
    "ask_freellmapi",
    "healthcheck",
    "list_models",
    "provider_health",
    "usage_summary",
    "routing_info",
    "set_routing_strategy",
    "cache_stats",
    "web_search",
    "compression_stats",
    "provider_list",
    "clear_cache",
    "quota_outlook",
];

fn strategy_to_freellmapi(strategy: RoutingStrategy) -> &'static str {
    match strategy {
        RoutingStrategy::Priority => "priority",
        RoutingStrategy::Balanced => "balanced",
        RoutingStrategy::Speed => "fastest",
        RoutingStrategy::Quality => "smartest",
        RoutingStrategy::Cost => "reliable",
        RoutingStrategy::Custom => "custom",
    }
}

fn strategy_from_str(raw: &str) -> RoutingStrategy {
    match raw.trim().to_ascii_lowercase().as_str() {
        "balanced" => RoutingStrategy::Balanced,
        "fastest" | "speed" => RoutingStrategy::Speed,
        "smartest" | "quality" => RoutingStrategy::Quality,
        "reliable" | "cost" => RoutingStrategy::Cost,
        "custom" => RoutingStrategy::Custom,
        _ => RoutingStrategy::Priority,
    }
}

fn infer_tier(model_id: &str, size_label: Option<&str>) -> Option<ModelTier> {
    if model_id == "auto" {
        return Some(ModelTier::Auto);
    }
    if let Some(label) = size_label {
        return match label.to_ascii_lowercase().as_str() {
            "frontier" | "pro" => Some(ModelTier::Pro),
            "large" | "mid" => Some(ModelTier::Mid),
            "medium" | "small" | "normal" => Some(ModelTier::Normal),
            _ => None,
        };
    }
    let lower = model_id.to_ascii_lowercase();
    if lower.contains("opus") {
        Some(ModelTier::Pro)
    } else if lower.contains("sonnet") {
        Some(ModelTier::Mid)
    } else if lower.contains("haiku") {
        Some(ModelTier::Normal)
    } else {
        None
    }
}

const VALID_COMPRESSION_MODES: &[&str] = &["off", "lossless", "standard", "aggressive"];

/// Builds a strict `compressionUpdateSchema`-compliant JSON body for `PUT /api/settings/compression`.
/// Allowed keys: `mode`, `engines`, `autoTriggerEstTokens`, `targetTokens`, `trustProjectFilters`, `prefixFreeze`.
pub(crate) fn build_compression_update_payload(cfg: &CompressionConfig) -> Value {
    let mut obj = serde_json::Map::new();

    if let Some(raw_obj) = cfg.raw.as_ref().and_then(|v| v.as_object()) {
        for key in [
            "engines",
            "autoTriggerEstTokens",
            "targetTokens",
            "trustProjectFilters",
            "prefixFreeze",
        ] {
            if let Some(val) = raw_obj.get(key) {
                obj.insert(key.to_string(), val.clone());
            }
        }
    }

    let mode = if !cfg.enabled {
        "off"
    } else {
        match cfg.mode.as_deref().map(|m| m.trim().to_ascii_lowercase()) {
            Some(ref m) if VALID_COMPRESSION_MODES.contains(&m.as_str()) && m != "off" => {
                match m.as_str() {
                    "lossless" => "lossless",
                    "aggressive" => "aggressive",
                    _ => "standard",
                }
            }
            _ => "standard",
        }
    };
    obj.insert("mode".to_string(), json!(mode));
    Value::Object(obj)
}

/// Builds a valid `savedFusionConfigSchema` JSON body for `PUT /api/settings/fusion`:
/// `{ mode: "auto"|"explicit", models: string[], judge: string|null, k: int>=1, strategy: "synthesize"|"best_of", expose_panel: bool }`.
pub(crate) fn build_fusion_update_payload(cfg: &FusionConfig) -> Value {
    let raw_cfg = cfg
        .raw
        .as_ref()
        .and_then(|v| v.get("config").or(Some(v)))
        .and_then(|v| v.as_object());

    let mut models: Vec<String> = Vec::new();
    for m in &cfg.models {
        let trimmed = m.trim();
        if !trimmed.is_empty() && !models.iter().any(|existing| existing == trimmed) {
            models.push(trimmed.to_string());
        }
    }

    let effective_mode = if !models.is_empty() {
        "explicit"
    } else {
        "auto"
    };

    let judge: Option<String> = cfg
        .judge_model
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned);

    let k = raw_cfg
        .and_then(|r| r.get("k"))
        .and_then(|v| v.as_u64())
        .filter(|&n| n >= 1)
        .unwrap_or(if models.is_empty() { 4 } else { models.len() as u64 });

    let strategy = raw_cfg
        .and_then(|r| r.get("strategy"))
        .and_then(|v| v.as_str())
        .filter(|s| *s == "synthesize" || *s == "best_of")
        .unwrap_or("synthesize");

    let expose_panel = raw_cfg
        .and_then(|r| r.get("expose_panel"))
        .and_then(|v| v.as_bool())
        .unwrap_or(false);

    json!({
        "mode": effective_mode,
        "models": models,
        "judge": judge,
        "k": k,
        "strategy": strategy,
        "expose_panel": expose_panel,
    })
}

fn normalize_openai_v1_root(base_url: &str) -> String {
    let trimmed = base_url.trim().trim_end_matches('/');
    if trimmed.to_ascii_lowercase().ends_with("/v1")
        || trimmed.to_ascii_lowercase().contains("/api/gateway/")
    {
        trimmed.to_string()
    } else {
        format!("{trimmed}/v1")
    }
}

impl GatewayClient {
    fn find_builtin_openai_endpoint(&self, preferred_platforms: &[&str]) -> Option<(String, String)> {
        let store = self.store()?;
        let keys = store.list_decrypted_enabled_keys_for_routing().ok()?;
        for target in preferred_platforms {
            for (info, secret) in &keys {
                if info.platform.trim().eq_ignore_ascii_case(target) && !secret.trim().is_empty() {
                    if let Some(url) = crate::vault_providers::effective_base_url(
                        &info.platform,
                        info.base_url.as_deref(),
                    ) {
                        return Some((url, secret.clone()));
                    }
                }
            }
        }
        None
    }

    /// Obtains or refreshes a cached loopback desktop session token (`POST /api/auth/desktop-session`).
    pub async fn desktop_session_token(&self) -> Result<String> {
        if let Some(tok) = self.cached_desktop_token().await {
            return Ok(tok);
        }
        self.refresh_desktop_session_token().await
    }

    async fn refresh_desktop_session_token(&self) -> Result<String> {
        let base = resolve_freellmapi_base_url(self.config());
        let url = format!("{base}/api/auth/desktop-session");
        let resp = self
            .http()
            .post(&url)
            .timeout(Duration::from_secs(5))
            .send()
            .await
            .map_err(|e| UccError::Gateway {
                status: None,
                code: Some("desktop_session_failed".to_string()),
                message: format!("Failed requesting {url}: {e}"),
            })?;
        let status = resp.status().as_u16();
        let text = resp.text().await.unwrap_or_default();
        if !(200..300).contains(&status) {
            let (code, msg) = parse_api_error_body(&text, status);
            return Err(http_status_error(status, code.as_deref(), msg));
        }
        let val: Value = serde_json::from_str(&text)?;
        let token = val
            .get("token")
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
            .ok_or_else(|| UccError::Gateway {
                status: Some(status),
                code: Some("missing_token".to_string()),
                message: "desktop-session response omitted token".to_string(),
            })?
            .to_string();
        self.set_cached_desktop_token(Some(token.clone())).await;
        Ok(token)
    }

    async fn admin_json(
        &self,
        method: reqwest::Method,
        path: &str,
        body: Option<Value>,
    ) -> Result<Value> {
        let base = resolve_freellmapi_base_url(self.config());
        let url = format!("{base}{path}");

        for attempt in 0..2 {
            let token = if attempt == 0 {
                self.desktop_session_token().await?
            } else {
                self.set_cached_desktop_token(None).await;
                self.refresh_desktop_session_token().await?
            };

            let mut req = self
                .http()
                .request(method.clone(), &url)
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .timeout(Duration::from_secs(10));
            if let Some(ref b) = body {
                req = req.header(CONTENT_TYPE, "application/json").json(b);
            }

            let resp = req.send().await.map_err(|e| UccError::Gateway {
                status: None,
                code: Some("transport".to_string()),
                message: format!("Admin request {method} {url} failed: {e}"),
            })?;
            let status = resp.status().as_u16();
            if status == 401 && attempt == 0 {
                continue;
            }
            let text = resp.text().await.unwrap_or_default();
            if !(200..300).contains(&status) {
                let (code, msg) = parse_api_error_body(&text, status);
                return Err(http_status_error(status, code.as_deref(), msg));
            }
            if text.trim().is_empty() {
                return Ok(Value::Null);
            }
            return Ok(serde_json::from_str(&text)?);
        }

        Err(UccError::Gateway {
            status: Some(401),
            code: Some("auth_failed".to_string()),
            message: "Desktop admin session rejected twice".to_string(),
        })
    }

    /// Resolves the inference API key in priority order:
    /// (a) `config.api_key_override`
    /// (b) `POST /api/auth/desktop-session` -> `GET /api/settings/api-key`
    /// (c) read-only `freeapi.db` `settings.unified_api_key`
    /// (d) `~/.claude/settings.json` `env.ANTHROPIC_AUTH_TOKEN`
    /// (e) `"freecc"` when mode is `FccProxy`
    pub async fn resolve_api_key(&self) -> Result<Option<String>> {
        if let Some(k) = self
            .config()
            .api_key_override
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            return Ok(Some(k.to_string()));
        }

        if self.config().mode == GatewayMode::BuiltIn {
            if let Some(store) = self.store() {
                if let Ok(keys) = store.list_app_api_keys() {
                    if let Some(first) = keys.into_iter().find(|k| k.enabled) {
                        if let Ok(secret) = store.reveal_app_api_key(&first.id) {
                            return Ok(Some(secret));
                        }
                    }
                }
            }
            return Ok(None);
        }

        if let Some(k) = self.cached_api_key().await {
            return Ok(Some(k));
        }

        if matches!(self.config().mode, GatewayMode::Connect | GatewayMode::Launch) {
            if let Ok(val) = self
                .admin_json(reqwest::Method::GET, "/api/settings/api-key", None)
                .await
            {
                if let Some(k) = val
                    .get("apiKey")
                    .and_then(|v| v.as_str())
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                {
                    self.set_cached_api_key(Some(k.to_string())).await;
                    return Ok(Some(k.to_string()));
                }
            }
        }

        let data_dir = resolve_freellmapi_data_dir(self.config());
        if let Ok(Some(k)) = read_unified_key_from_db(&data_dir) {
            self.set_cached_api_key(Some(k.clone())).await;
            return Ok(Some(k));
        }

        if let Some(k) = read_claude_settings_token() {
            return Ok(Some(k));
        }

        if self.config().mode == GatewayMode::FccProxy {
            return Ok(Some("freecc".to_string()));
        }

        Ok(None)
    }

    /// Probes the active gateway and reports connectivity, latency, version, key & MCP state.
    pub async fn health_impl(&self) -> Result<GatewayHealth> {
        if self.config().mode == GatewayMode::BuiltIn {
            let active_keys = self
                .store()
                .and_then(|s| s.list_vault_keys().ok())
                .map(|ks| ks.into_iter().filter(|k| k.enabled).count())
                .unwrap_or(0);
            let enabled_models = self
                .store()
                .and_then(|s| s.list_vault_models().ok())
                .map(|ms| ms.into_iter().filter(|m| m.enabled).count())
                .unwrap_or(0);
            return Ok(GatewayHealth {
                reachable: true,
                mode: GatewayMode::BuiltIn,
                base_url: format!("http://127.0.0.1:{}", self.config().builtin_server_port),
                port: Some(self.config().builtin_server_port),
                latency_ms: Some(0),
                version: Some(format!("AetherForge Built-in ({active_keys} keys, {enabled_models} models)")),
                has_unified_key: active_keys > 0,
                mcp_enabled: false,
                desktop_exe_found: discover_freellmapi_exe(self.config())
                    .map(|p| p.to_string_lossy().to_string()),
                error: None,
                checked_at: chrono::Utc::now().to_rfc3339(),
            });
        }
        let base_url = resolve_inference_base_url(self.config());
        let port = extract_port(&base_url);
        let exe_found = discover_freellmapi_exe(self.config()).map(|p| p.to_string_lossy().to_string());
        let has_key = self.resolve_api_key().await.ok().flatten().is_some();

        let ping_path = match self.config().mode {
            GatewayMode::FccProxy => "/health",
            GatewayMode::DirectAnthropic => "/v1/models",
            GatewayMode::BuiltIn | GatewayMode::Connect | GatewayMode::Launch => "/api/ping",
        };
        let ping_url = format!("{base_url}{ping_path}");
        let start = Instant::now();
        let probe = self
            .http()
            .get(&ping_url)
            .timeout(Duration::from_secs(3))
            .send()
            .await;

        let checked_at = chrono::Utc::now().to_rfc3339();
        let (reachable, latency_ms, error) = match probe {
            Ok(resp) => {
                let lat = start.elapsed().as_millis() as u64;
                let ok = resp.status().is_success()
                    || (self.config().mode == GatewayMode::DirectAnthropic
                        && resp.status().as_u16() == 401);
                let err = if ok {
                    None
                } else {
                    Some(format!("HTTP {}", resp.status().as_u16()))
                };
                (ok, Some(lat), err)
            }
            Err(e) => (false, None, Some(e.to_string())),
        };

        let mut version = None;
        let mut mcp_enabled = false;
        if reachable && matches!(self.config().mode, GatewayMode::Connect | GatewayMode::Launch) {
            if let Ok(v) = self
                .admin_json(reqwest::Method::GET, "/api/settings/version", None)
                .await
            {
                version = v
                    .get("version")
                    .and_then(|s| s.as_str())
                    .map(ToOwned::to_owned);
            }
            if let Ok(v) = self
                .admin_json(reqwest::Method::GET, "/api/settings/enable-mcp", None)
                .await
            {
                mcp_enabled = v.get("enabled").and_then(|b| b.as_bool()).unwrap_or(false);
            } else {
                // Fallback: probe /mcp without spending tokens (403 means disabled, 400/401/405 means enabled).
                if let Ok(r) = self
                    .http()
                    .post(format!("{base_url}/mcp"))
                    .timeout(Duration::from_secs(2))
                    .json(&json!({}))
                    .send()
                    .await
                {
                    mcp_enabled = r.status().as_u16() != 403;
                }
            }
        }

        Ok(GatewayHealth {
            reachable,
            mode: self.config().mode,
            base_url,
            port,
            latency_ms,
            version,
            has_unified_key: has_key,
            mcp_enabled,
            desktop_exe_found: exe_found,
            error,
            checked_at,
        })
    }

    /// Probes `/api/ping`; if down and `auto_launch_freellmapi` is enabled, spawns
    /// `FreeLLMAPI.exe` detached and polls up to 15s (re-reading `config.json` port).
    /// In `GatewayMode::BuiltIn`, returns local health immediately without launching any external app.
    pub async fn ensure_freellmapi_running(&self) -> Result<GatewayHealth> {
        if self.config().mode == GatewayMode::BuiltIn {
            return self.health_impl().await;
        }
        let initial = self.health_impl().await?;
        if initial.reachable {
            return Ok(initial);
        }
        if !self.config().auto_launch_freellmapi {
            return Ok(initial);
        }
        let Some(exe) = discover_freellmapi_exe(self.config()) else {
            return Ok(initial);
        };

        spawn_freellmapi_detached(&exe)?;

        let deadline = Instant::now() + Duration::from_secs(15);
        while Instant::now() < deadline {
            tokio::time::sleep(Duration::from_millis(500)).await;
            let status = self.health_impl().await?;
            if status.reachable {
                return Ok(status);
            }
        }
        self.health_impl().await
    }

    pub async fn gateway_status(&self) -> Result<GatewayStatus> {
        let health = self.health_impl().await?;
        let models = if health.reachable {
            self.list_models_impl().await.unwrap_or_default()
        } else {
            Vec::new()
        };
        let providers = if health.reachable {
            self.provider_health().await.ok()
        } else {
            None
        };
        let enabled_provider_count = providers
            .as_ref()
            .map(|p| p.providers.iter().filter(|x| x.enabled).count())
            .unwrap_or(0);
        let healthy_provider_count = providers
            .as_ref()
            .map(|p| p.providers.iter().filter(|x| x.status == "healthy").count())
            .unwrap_or(0);
        let routing = if health.reachable {
            self.routing_config().await.unwrap_or_default()
        } else {
            RoutingConfig::default()
        };
        let fcc = self.fcc_status().await.unwrap_or_default();

        Ok(GatewayStatus {
            health,
            model_count: models.len(),
            enabled_provider_count,
            healthy_provider_count,
            routing,
            fcc,
        })
    }

    pub async fn list_models_impl(&self) -> Result<Vec<ModelInfo>> {
        if self.config().mode == GatewayMode::BuiltIn {
            let mut out = vec![ModelInfo {
                id: "auto".to_string(),
                display_name: "Auto (AetherForge Router)".to_string(),
                provider: Some("builtin".to_string()),
                tier: Some(ModelTier::Auto),
                available: false,
                supports_vision: true,
                supports_tools: true,
                supports_thinking: true,
                context_window: Some(128_000),
                created_at: None,
            }];
            if let Some(store) = self.store() {
                let all_keys = store.list_vault_keys().unwrap_or_default();
                let platforms_with_any_key: std::collections::HashSet<String> = all_keys
                    .iter()
                    .map(|k| k.platform.trim().to_ascii_lowercase())
                    .collect();
                let enabled_platforms: std::collections::HashSet<String> = all_keys
                    .into_iter()
                    .filter(|k| k.enabled)
                    .map(|k| k.platform.trim().to_ascii_lowercase())
                    .collect();
                for m in store.list_vault_models().unwrap_or_default() {
                    if !m.enabled {
                        continue;
                    }
                    let p = m.platform.trim().to_ascii_lowercase();
                    let has_key = enabled_platforms.contains(&p)
                        || (crate::vault_providers::is_keyless_platform(&p)
                            && !platforms_with_any_key.contains(&p));
                    out.push(ModelInfo {
                        id: m.model_id.clone(),
                        display_name: m.display_name,
                        provider: Some(m.platform),
                        tier: infer_tier(&m.model_id, None),
                        available: has_key,
                        supports_vision: m.supports_vision,
                        supports_tools: m.supports_tools,
                        supports_thinking: m.supports_thinking,
                        context_window: m.context_window,
                        created_at: Some(m.created_at),
                    });
                }
                let any_available = out.iter().skip(1).any(|m| m.available);
                if let Some(auto_entry) = out.first_mut() {
                    auto_entry.available = any_available;
                }
            }
            return Ok(out);
        }
        let base_url = resolve_inference_base_url(self.config());
        let api_key = self.resolve_api_key().await?.unwrap_or_default();

        let models_url = match self.config().mode {
            GatewayMode::FccProxy => format!("{base_url}/v1/models?view=claude"),
            _ => format!("{base_url}/v1/models"),
        };

        let mut req = self
            .http()
            .get(&models_url)
            .header("anthropic-version", ANTHROPIC_VERSION)
            .timeout(Duration::from_secs(10));
        if !api_key.is_empty() {
            req = req
                .header(AUTHORIZATION, format!("Bearer {api_key}"))
                .header("x-api-key", &api_key);
        }

        let resp = req.send().await.map_err(|e| UccError::Gateway {
            status: None,
            code: Some("transport".to_string()),
            message: format!("GET {models_url} failed: {e}"),
        })?;
        let status = resp.status().as_u16();
        let text = resp.text().await.unwrap_or_default();
        if !(200..300).contains(&status) {
            let (code, msg) = parse_api_error_body(&text, status);
            return Err(http_status_error(status, code.as_deref(), msg));
        }

        let payload: Value = serde_json::from_str(&text)?;
        let rows = payload
            .get("data")
            .and_then(|v| v.as_array())
            .cloned()
            .unwrap_or_default();

        // Enrich with admin /api/models metadata when connected to FreeLLMAPI.
        let mut rich_by_id: HashMap<String, Value> = HashMap::new();
        if matches!(self.config().mode, GatewayMode::Connect | GatewayMode::Launch) {
            if let Ok(Value::Array(admin_rows)) = self
                .admin_json(reqwest::Method::GET, "/api/models", None)
                .await
            {
                for row in admin_rows {
                    if let Some(mid) = row.get("modelId").and_then(|v| v.as_str()) {
                        rich_by_id.insert(mid.to_string(), row);
                    }
                }
            }
        }

        let mut out = Vec::with_capacity(rows.len());
        for row in rows {
            let Some(id) = row.get("id").and_then(|v| v.as_str()).map(ToOwned::to_owned) else {
                continue;
            };
            let rich = rich_by_id.get(&id);
            let display_name = row
                .get("display_name")
                .or_else(|| rich.and_then(|r| r.get("displayName")))
                .and_then(|v| v.as_str())
                .unwrap_or(&id)
                .to_string();
            let size_label = rich.and_then(|r| r.get("sizeLabel")).and_then(|v| v.as_str());
            let provider = rich
                .and_then(|r| r.get("platform"))
                .and_then(|v| v.as_str())
                .map(ToOwned::to_owned)
                .or_else(|| id.split_once('/').map(|(p, _)| p.to_string()));
            let supports_vision = rich
                .and_then(|r| r.get("supportsVision"))
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let supports_tools = rich
                .and_then(|r| r.get("supportsTools"))
                .and_then(|v| v.as_bool())
                .unwrap_or(true);
            let context_window = rich
                .and_then(|r| r.get("contextWindow"))
                .and_then(|v| v.as_u64())
                .or_else(|| row.get("context_window").and_then(|v| v.as_u64()));
            let available = rich
                .and_then(|r| r.get("enabled"))
                .and_then(|v| v.as_bool())
                .unwrap_or(true);
            let created_at = row
                .get("created_at")
                .and_then(|v| v.as_str())
                .map(ToOwned::to_owned);

            out.push(ModelInfo {
                tier: infer_tier(&id, size_label),
                supports_thinking: id.to_ascii_lowercase().contains("think")
                    || id.to_ascii_lowercase().contains("reason")
                    || id.to_ascii_lowercase().contains("r1"),
                id,
                display_name,
                provider,
                available,
                supports_vision,
                supports_tools,
                context_window,
                created_at,
            });
        }
        Ok(out)
    }

    pub async fn mcp_status(&self) -> Result<GatewayMcpStatus> {
        if self.config().mode == GatewayMode::BuiltIn {
            return Ok(GatewayMcpStatus {
                enabled: false,
                endpoint: "builtin://self-contained".to_string(),
                tools: Vec::new(),
            });
        }
        let base = resolve_freellmapi_base_url(self.config());
        let endpoint = format!("{base}/mcp");
        let enabled = self
            .admin_json(reqwest::Method::GET, "/api/settings/enable-mcp", None)
            .await
            .ok()
            .and_then(|v| v.get("enabled").and_then(|b| b.as_bool()))
            .unwrap_or(false);
        Ok(GatewayMcpStatus {
            enabled,
            endpoint,
            tools: KNOWN_GATEWAY_MCP_TOOLS
                .iter()
                .map(|s| (*s).to_string())
                .collect(),
        })
    }

    pub async fn set_mcp_enabled(&self, enabled: bool) -> Result<GatewayMcpStatus> {
        if self.config().mode == GatewayMode::BuiltIn {
            return self.mcp_status().await;
        }
        self.admin_json(
            reqwest::Method::PUT,
            "/api/settings/enable-mcp",
            Some(json!({ "enabled": enabled })),
        )
        .await?;
        self.mcp_status().await
    }

    /// Calls a FreeLLMAPI stateless MCP JSON-RPC 2.0 tool (`tools/call` on `/mcp`).
    /// If `/mcp` returns 403 and `auto_enable_mcp` is enabled, automatically enables it and retries once.
    pub async fn call_gateway_mcp_tool(&self, tool_name: &str, args: Value) -> Result<Value> {
        let base = resolve_freellmapi_base_url(self.config());
        let endpoint = format!("{base}/mcp");
        let api_key = self.resolve_api_key().await?.ok_or_else(|| UccError::Gateway {
            status: None,
            code: Some("missing_api_key".to_string()),
            message: "No unified API key available for FreeLLMAPI /mcp".to_string(),
        })?;

        for attempt in 0..2 {
            let rpc_body = json!({
                "jsonrpc": "2.0",
                "id": 1,
                "method": "tools/call",
                "params": {
                    "name": tool_name,
                    "arguments": args
                }
            });
            let resp = self
                .http()
                .post(&endpoint)
                .header(AUTHORIZATION, format!("Bearer {api_key}"))
                .header("x-api-key", &api_key)
                .header(CONTENT_TYPE, "application/json")
                .timeout(Duration::from_secs(20))
                .json(&rpc_body)
                .send()
                .await
                .map_err(|e| UccError::Gateway {
                    status: None,
                    code: Some("mcp_transport".to_string()),
                    message: format!("POST {endpoint} failed: {e}"),
                })?;

            let status = resp.status().as_u16();
            if status == 403
                && attempt == 0
                && self.config().auto_enable_mcp
                && self.set_mcp_enabled(true).await.is_ok()
            {
                continue;
            }
            let text = resp.text().await.unwrap_or_default();
            if !(200..300).contains(&status) {
                let (code, msg) = parse_api_error_body(&text, status);
                return Err(http_status_error(status, code.as_deref(), msg));
            }

            let rpc: Value = serde_json::from_str(&text)?;
            if let Some(err) = rpc.get("error") {
                let msg = err
                    .get("message")
                    .and_then(|v| v.as_str())
                    .unwrap_or("MCP RPC error");
                return Err(UccError::Mcp {
                    server: "freellmapi".to_string(),
                    message: msg.to_string(),
                });
            }
            let result = rpc.get("result").cloned().unwrap_or(Value::Null);
            if result.get("isError").and_then(|v| v.as_bool()) == Some(true) {
                let msg = result
                    .get("content")
                    .and_then(|c| c.as_array())
                    .and_then(|a| a.first())
                    .and_then(|b| b.get("text"))
                    .and_then(|t| t.as_str())
                    .unwrap_or("MCP tool returned error");
                return Err(UccError::Mcp {
                    server: "freellmapi".to_string(),
                    message: msg.to_string(),
                });
            }
            if let Some(sc) = result.get("structuredContent").filter(|v| !v.is_null()) {
                return Ok(sc.clone());
            }
            if let Some(text_json) = result
                .get("content")
                .and_then(|c| c.as_array())
                .and_then(|a| a.first())
                .and_then(|b| b.get("text"))
                .and_then(|t| t.as_str())
            {
                if let Ok(parsed) = serde_json::from_str::<Value>(text_json) {
                    return Ok(parsed);
                }
                return Ok(json!({ "text": text_json }));
            }
            return Ok(result);
        }

        Err(UccError::Mcp {
            server: "freellmapi".to_string(),
            message: format!("MCP tool '{tool_name}' failed after retry"),
        })
    }

    pub async fn provider_health(&self) -> Result<ProviderHealth> {
        let checked_at = chrono::Utc::now().to_rfc3339();
        if self.config().mode == GatewayMode::BuiltIn {
            let mut by_platform: HashMap<String, ProviderInfo> = HashMap::new();
            if let Some(store) = self.store() {
                let models = store.list_vault_models().unwrap_or_default();
                let mut counts: HashMap<String, usize> = HashMap::new();
                for m in models.into_iter().filter(|m| m.enabled) {
                    *counts.entry(m.platform.to_ascii_lowercase()).or_default() += 1;
                }
                for k in store.list_vault_keys().unwrap_or_default() {
                    let key_plat = k.platform.to_ascii_lowercase();
                    let entry = by_platform.entry(key_plat.clone()).or_insert_with(|| ProviderInfo {
                        id: key_plat.clone(),
                        name: k.platform.clone(),
                        enabled: false,
                        status: "disabled".to_string(),
                        model_count: counts.get(&key_plat).copied().unwrap_or(0),
                        cooldown_until: None,
                        latency_ms: None,
                        last_error: None,
                    });
                    if k.enabled {
                        entry.enabled = true;
                        let cooling = self.cooldowns().is_cooling(&k.id);
                        if cooling {
                            entry.status = "cooldown".to_string();
                        } else if k.status == "healthy" || entry.status == "disabled" {
                            entry.status = k.status;
                        }
                    }
                    if entry.last_error.is_none() {
                        entry.last_error = k.last_error;
                    }
                }
            }
            let mut providers: Vec<ProviderInfo> = by_platform.into_values().collect();
            providers.sort_by(|a, b| a.id.cmp(&b.id));
            return Ok(ProviderHealth {
                providers,
                checked_at,
            });
        }
        let mut by_platform: HashMap<String, ProviderInfo> = HashMap::new();

        // Rich key/cooldown list from admin /api/keys.
        if let Ok(Value::Array(keys)) = self.admin_json(reqwest::Method::GET, "/api/keys", None).await {
            for k in keys {
                let Some(platform) = k.get("platform").and_then(|v| v.as_str()) else {
                    continue;
                };
                let enabled = k.get("enabled").and_then(|v| v.as_bool()).unwrap_or(true);
                let status = k
                    .get("status")
                    .and_then(|v| v.as_str())
                    .unwrap_or("unknown")
                    .to_string();
                let cooldown_until = k
                    .get("cooldowns")
                    .and_then(|v| v.as_array())
                    .and_then(|a| a.first())
                    .and_then(|c| c.get("expiresAtMs"))
                    .and_then(|v| v.as_i64())
                    .and_then(chrono::DateTime::from_timestamp_millis)
                    .map(|dt| dt.to_rfc3339());
                let last_error = k
                    .get("lastHealthError")
                    .and_then(|v| v.as_str())
                    .map(ToOwned::to_owned);

                let entry = by_platform
                    .entry(platform.to_string())
                    .or_insert_with(|| ProviderInfo {
                        id: platform.to_string(),
                        name: platform.to_string(),
                        enabled: false,
                        status: "disabled".to_string(),
                        model_count: 0,
                        cooldown_until: None,
                        latency_ms: None,
                        last_error: None,
                    });
                if enabled {
                    entry.enabled = true;
                    if status == "healthy" || entry.status == "disabled" {
                        entry.status = status;
                    }
                }
                if entry.cooldown_until.is_none() {
                    entry.cooldown_until = cooldown_until;
                }
                if entry.last_error.is_none() {
                    entry.last_error = last_error;
                }
            }
        }

        // Supplement with MCP provider_health counts (available_models & active_cooldowns).
        if let Ok(Value::Object(map)) = self.call_gateway_mcp_tool("provider_health", json!({})).await {
            for (platform, info) in map {
                let model_count = info
                    .get("available_models")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(0) as usize;
                let active_cooldowns = info
                    .get("active_cooldowns")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(0);
                let healthy_keys = info
                    .get("keys")
                    .and_then(|k| k.get("healthy"))
                    .and_then(|v| v.as_u64())
                    .unwrap_or(0);

                let entry = by_platform
                    .entry(platform.clone())
                    .or_insert_with(|| ProviderInfo {
                        id: platform.clone(),
                        name: platform,
                        enabled: true,
                        status: if healthy_keys > 0 {
                            "healthy".to_string()
                        } else if active_cooldowns > 0 {
                            "cooldown".to_string()
                        } else {
                            "unknown".to_string()
                        },
                        model_count,
                        cooldown_until: None,
                        latency_ms: None,
                        last_error: None,
                    });
                entry.model_count = model_count;
                if active_cooldowns > 0 && entry.status != "healthy" {
                    entry.status = "cooldown".to_string();
                }
            }
        }

        let mut providers: Vec<ProviderInfo> = by_platform.into_values().collect();
        providers.sort_by(|a, b| a.id.cmp(&b.id));
        Ok(ProviderHealth {
            providers,
            checked_at,
        })
    }

    pub async fn quota_outlook(&self) -> Result<QuotaOutlook> {
        if self.config().mode == GatewayMode::BuiltIn {
            let mut providers = Vec::new();
            if let Some(store) = self.store() {
                for k in store.list_vault_keys().unwrap_or_default() {
                    let status = if !k.enabled {
                        "disabled"
                    } else if self.cooldowns().is_cooling(&k.id) {
                        "cooldown"
                    } else {
                        &k.status
                    };
                    providers.push(ProviderQuota {
                        provider: k.platform,
                        remaining_requests: None,
                        limit_requests: None,
                        remaining_tokens: None,
                        resets_at: None,
                        status: Some(status.to_string()),
                    });
                }
            }
            return Ok(QuotaOutlook {
                summary: Some(format!("{} built-in vault key(s) configured", providers.len())),
                providers,
                raw: None,
            });
        }
        let raw = self.call_gateway_mcp_tool("quota_outlook", json!({})).await?;
        let mut providers = Vec::new();
        if let Some(arr) = raw
            .get("pools")
            .or_else(|| raw.get("providers"))
            .and_then(|v| v.as_array())
        {
            for item in arr {
                let name = item
                    .get("platform")
                    .or_else(|| item.get("provider"))
                    .or_else(|| item.get("pool"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("unknown")
                    .to_string();
                providers.push(ProviderQuota {
                    provider: name,
                    remaining_requests: item.get("remaining_requests").and_then(|v| v.as_u64()),
                    limit_requests: item.get("limit_requests").and_then(|v| v.as_u64()),
                    remaining_tokens: item.get("remaining_tokens").and_then(|v| v.as_u64()),
                    resets_at: item
                        .get("resets_at")
                        .or_else(|| item.get("estimated_exhaustion_at"))
                        .and_then(|v| v.as_str())
                        .map(ToOwned::to_owned),
                    status: item
                        .get("status")
                        .or_else(|| item.get("warning"))
                        .and_then(|v| v.as_str())
                        .map(ToOwned::to_owned),
                });
            }
        }
        Ok(QuotaOutlook {
            providers,
            summary: raw.get("summary").and_then(|v| v.as_str()).map(ToOwned::to_owned),
            raw: Some(raw),
        })
    }

    /// Returns the calendar UTC month provider token budget pool across active models/keys.
    pub async fn monthly_token_budget(&self) -> Result<MonthlyTokenBudgetSummary> {
        if self.config().mode == GatewayMode::BuiltIn {
            if let Some(store) = self.store() {
                return crate::router::compute_monthly_token_budget(store);
            }
            return Ok(MonthlyTokenBudgetSummary {
                month: chrono::Utc::now().format("%Y-%m").to_string(),
                ..Default::default()
            });
        }

        let resp = match self
            .admin_json(reqwest::Method::GET, "/api/fallback/token-usage", None)
            .await
        {
            Ok(v) => v,
            Err(err) => {
                if let Some(store) = self.store() {
                    if let Ok(summary) = crate::router::compute_monthly_token_budget(store) {
                        return Ok(summary);
                    }
                }
                return Err(err);
            }
        };

        let month = chrono::Utc::now().format("%Y-%m").to_string();
        let mut models = Vec::new();
        let mut platform_map: HashMap<String, MonthlyPlatformBudgetRow> = HashMap::new();
        let mut unpublished_count = 0usize;
        let mut total_budget = 0u64;
        let mut total_remaining = 0u64;
        let mut all_models_used = 0u64;

        if let Some(arr) = resp.get("models").and_then(|v| v.as_array()) {
            for item in arr {
                let platform = item
                    .get("platform")
                    .and_then(|v| v.as_str())
                    .unwrap_or("unknown")
                    .to_ascii_lowercase();
                let model_id = item
                    .get("modelId")
                    .or_else(|| item.get("model_id"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string();
                let display_name = item
                    .get("displayName")
                    .or_else(|| item.get("display_name"))
                    .and_then(|v| v.as_str())
                    .unwrap_or(&model_id)
                    .to_string();
                let intelligence_rank = item
                    .get("intelligenceRank")
                    .or_else(|| item.get("intelligence_rank"))
                    .and_then(|v| v.as_i64())
                    .unwrap_or(50) as i32;
                let budget = item.get("budget").and_then(|v| v.as_u64()).unwrap_or(0);
                let used = item.get("used").and_then(|v| v.as_u64()).unwrap_or(0);
                let remaining = budget.saturating_sub(used);
                let enabled = item.get("enabled").and_then(|v| v.as_bool()).unwrap_or(true);
                let key_count = item
                    .get("keyCount")
                    .or_else(|| item.get("key_count"))
                    .and_then(|v| v.as_u64())
                    .unwrap_or(1) as usize;
                all_models_used = all_models_used.saturating_add(used);

                if budget == 0 {
                    unpublished_count += 1;
                } else {
                    total_budget = total_budget.saturating_add(budget);
                    total_remaining = total_remaining.saturating_add(remaining);
                    let entry = platform_map
                        .entry(platform.clone())
                        .or_insert_with(|| MonthlyPlatformBudgetRow {
                            platform: platform.clone(),
                            key_count,
                            ..Default::default()
                        });
                    entry.budget = entry.budget.saturating_add(budget);
                    entry.used = entry.used.saturating_add(used);
                    entry.remaining = entry.remaining.saturating_add(remaining);
                    entry.model_count += 1;
                    entry.key_count = entry.key_count.max(key_count);
                }

                models.push(MonthlyModelBudgetRow {
                    id: format!("{platform}:{model_id}"),
                    platform,
                    model_id,
                    display_name,
                    intelligence_rank,
                    key_count,
                    monthly_token_budget_label: item
                        .get("monthlyTokenBudget")
                        .and_then(|v| v.as_str())
                        .filter(|s| !s.trim().is_empty())
                        .map(ToOwned::to_owned),
                    monthly_token_budget_derived: item
                        .get("monthlyTokenBudgetDerived")
                        .and_then(|v| v.as_bool())
                        .unwrap_or(false),
                    budget,
                    used,
                    remaining,
                    width_pct: 0.0,
                    rpm_limit: item.get("rpmLimit").and_then(|v| v.as_u64()),
                    rpd_limit: item.get("rpdLimit").and_then(|v| v.as_u64()),
                    tpm_limit: item.get("tpmLimit").and_then(|v| v.as_u64()),
                    tpd_limit: item.get("tpdLimit").and_then(|v| v.as_u64()),
                    enabled,
                });
            }
        }

        models.sort_by(|a, b| {
            a.intelligence_rank
                .cmp(&b.intelligence_rank)
                .then_with(|| a.model_id.cmp(&b.model_id))
        });
        if total_budget > 0 {
            for m in &mut models {
                if m.budget > 0 {
                    m.width_pct = (m.remaining as f64 * 100.0) / total_budget as f64;
                }
            }
        }
        let mut platforms: Vec<MonthlyPlatformBudgetRow> = platform_map.into_values().collect();
        platforms.sort_by(|a, b| b.budget.cmp(&a.budget).then_with(|| b.used.cmp(&a.used)));

        let used = total_budget.saturating_sub(total_remaining);
        let remaining_pct = if total_budget > 0 {
            (total_remaining as f64 * 100.0) / total_budget as f64
        } else {
            0.0
        };
        let active_model_count = models.len();
        let active_key_count: usize = platforms.iter().map(|p| p.key_count).sum();
        if let Some(raw_used) = resp.get("totalUsed").and_then(|v| v.as_u64()) {
            all_models_used = all_models_used.max(raw_used);
        }

        Ok(MonthlyTokenBudgetSummary {
            month,
            total_budget,
            remaining: total_remaining,
            used,
            all_models_used,
            remaining_pct,
            unpublished_count,
            active_model_count,
            active_key_count,
            platforms,
            models,
        })
    }

    pub async fn routing_config(&self) -> Result<RoutingConfig> {
        if self.config().mode == GatewayMode::BuiltIn {
            let strategy = self
                .store()
                .and_then(|s| s.get_setting_raw("builtin_routing_strategy").ok().flatten())
                .and_then(|v| v.as_str().map(strategy_from_str))
                .unwrap_or(RoutingStrategy::Priority);
            let model_map = self.get_anthropic_map().await.ok();
            return Ok(RoutingConfig {
                strategy,
                model_map,
                fallbacks: self.config().fallbacks.clone(),
                raw: None,
            });
        }
        let mcp_info = self.call_gateway_mcp_tool("routing_info", json!({})).await.ok();
        let strategy = mcp_info
            .as_ref()
            .and_then(|v| v.get("strategy"))
            .and_then(|v| v.as_str())
            .map(strategy_from_str)
            .unwrap_or_default();
        let model_map = self.get_anthropic_map().await.ok();
        Ok(RoutingConfig {
            strategy,
            model_map,
            fallbacks: self.config().fallbacks.clone(),
            raw: mcp_info,
        })
    }

    pub async fn set_routing_strategy(&self, strategy: RoutingStrategy) -> Result<RoutingConfig> {
        if self.config().mode == GatewayMode::BuiltIn {
            if let Some(store) = self.store() {
                store.set_setting_raw(
                    "builtin_routing_strategy",
                    &json!(strategy_to_freellmapi(strategy)),
                )?;
            }
            return self.routing_config().await;
        }
        self.call_gateway_mcp_tool(
            "set_routing_strategy",
            json!({ "strategy": strategy_to_freellmapi(strategy) }),
        )
        .await?;
        self.routing_config().await
    }

    pub async fn get_anthropic_map(&self) -> Result<AnthropicModelMap> {
        if self.config().mode == GatewayMode::BuiltIn {
            if let Some(val) = self
                .store()
                .and_then(|s| s.get_setting_raw("builtin_anthropic_map").ok().flatten())
            {
                if let Ok(map) = serde_json::from_value::<AnthropicModelMap>(val) {
                    return Ok(map);
                }
            }
            return Ok(AnthropicModelMap {
                default: "auto".to_string(),
                opus: "auto".to_string(),
                sonnet: "auto".to_string(),
                haiku: "auto".to_string(),
            });
        }
        let val = self
            .admin_json(reqwest::Method::GET, "/api/settings/anthropic-map", None)
            .await?;
        let map_obj = val.get("map").unwrap_or(&val);
        Ok(AnthropicModelMap {
            default: map_obj
                .get("default")
                .and_then(|v| v.as_str())
                .unwrap_or("auto")
                .to_string(),
            opus: map_obj
                .get("opus")
                .and_then(|v| v.as_str())
                .unwrap_or("auto")
                .to_string(),
            sonnet: map_obj
                .get("sonnet")
                .and_then(|v| v.as_str())
                .unwrap_or("auto")
                .to_string(),
            haiku: map_obj
                .get("haiku")
                .and_then(|v| v.as_str())
                .unwrap_or("auto")
                .to_string(),
        })
    }

    pub async fn set_anthropic_map(&self, map: AnthropicModelMap) -> Result<AnthropicModelMap> {
        if self.config().mode == GatewayMode::BuiltIn {
            if let Some(store) = self.store() {
                store.set_setting_raw("builtin_anthropic_map", &serde_json::to_value(&map)?)?;
            }
            return Ok(map);
        }
        let val = self
            .admin_json(
                reqwest::Method::PUT,
                "/api/settings/anthropic-map",
                Some(serde_json::to_value(&map)?),
            )
            .await?;
        let map_obj = val.get("map").unwrap_or(&val);
        Ok(AnthropicModelMap {
            default: map_obj
                .get("default")
                .and_then(|v| v.as_str())
                .unwrap_or(&map.default)
                .to_string(),
            opus: map_obj
                .get("opus")
                .and_then(|v| v.as_str())
                .unwrap_or(&map.opus)
                .to_string(),
            sonnet: map_obj
                .get("sonnet")
                .and_then(|v| v.as_str())
                .unwrap_or(&map.sonnet)
                .to_string(),
            haiku: map_obj
                .get("haiku")
                .and_then(|v| v.as_str())
                .unwrap_or(&map.haiku)
                .to_string(),
        })
    }

    pub async fn get_compression_config(&self) -> Result<CompressionConfig> {
        if self.config().mode == GatewayMode::BuiltIn {
            if let Some(val) = self
                .store()
                .and_then(|s| s.get_setting_raw("builtin_compression_config").ok().flatten())
            {
                if let Ok(cfg) = serde_json::from_value::<CompressionConfig>(val) {
                    return Ok(cfg);
                }
            }
            return Ok(CompressionConfig {
                enabled: true,
                mode: Some("standard".to_string()),
                target_ratio: None,
                raw: None,
            });
        }
        let val = self
            .admin_json(reqwest::Method::GET, "/api/settings/compression", None)
            .await?;
        let mode = val
            .get("mode")
            .and_then(|v| v.as_str())
            .map(ToOwned::to_owned);
        let enabled = val
            .get("enabled")
            .and_then(|v| v.as_bool())
            .unwrap_or_else(|| mode.as_deref() != Some("off"));
        let target_ratio = val
            .get("targetRatio")
            .or_else(|| val.get("target_ratio"))
            .and_then(|v| v.as_f64())
            .map(|n| n as f32);
        Ok(CompressionConfig {
            enabled,
            mode,
            target_ratio,
            raw: Some(val),
        })
    }

    pub async fn set_compression_config(&self, cfg: CompressionConfig) -> Result<CompressionConfig> {
        if self.config().mode == GatewayMode::BuiltIn {
            if let Some(store) = self.store() {
                store.set_setting_raw("builtin_compression_config", &serde_json::to_value(&cfg)?)?;
            }
            return Ok(cfg);
        }
        let payload = build_compression_update_payload(&cfg);
        self.admin_json(
            reqwest::Method::PUT,
            "/api/settings/compression",
            Some(payload),
        )
        .await?;
        self.get_compression_config().await
    }

    pub async fn compression_stats(&self) -> Result<CompressionStats> {
        if self.config().mode == GatewayMode::BuiltIn {
            let total_requests = self
                .store()
                .and_then(|s| s.list_sessions(true).ok())
                .map(|sessions| sessions.into_iter().map(|s| s.turn_count).sum())
                .unwrap_or(0);
            return Ok(CompressionStats {
                total_requests,
                original_tokens: 0,
                compressed_tokens: 0,
                saved_tokens: 0,
                raw: None,
            });
        }
        let val = match self
            .call_gateway_mcp_tool("compression_stats", json!({}))
            .await
        {
            Ok(v) => v,
            Err(_) => {
                self.admin_json(reqwest::Method::GET, "/api/compression/stats", None)
                    .await?
            }
        };
        Ok(CompressionStats {
            total_requests: val
                .get("total_requests")
                .or_else(|| val.get("requestsCompressed"))
                .or_else(|| val.get("requests"))
                .and_then(|v| v.as_u64())
                .unwrap_or(0),
            original_tokens: val
                .get("original_tokens")
                .or_else(|| val.get("originalTokens"))
                .and_then(|v| v.as_u64())
                .unwrap_or(0),
            compressed_tokens: val
                .get("compressed_tokens")
                .or_else(|| val.get("compressedTokens"))
                .and_then(|v| v.as_u64())
                .unwrap_or(0),
            saved_tokens: val
                .get("saved_tokens")
                .or_else(|| val.get("tokens_saved"))
                .or_else(|| val.get("estimatedTokensSaved"))
                .and_then(|v| v.as_u64())
                .unwrap_or(0),
            raw: Some(val),
        })
    }

    pub async fn get_fusion_config(&self) -> Result<FusionConfig> {
        if self.config().mode == GatewayMode::BuiltIn {
            if let Some(val) = self
                .store()
                .and_then(|s| s.get_setting_raw("builtin_fusion_config").ok().flatten())
            {
                if let Ok(cfg) = serde_json::from_value::<FusionConfig>(val) {
                    return Ok(cfg);
                }
            }
            return Ok(FusionConfig::default());
        }
        let val = self
            .admin_json(reqwest::Method::GET, "/api/settings/fusion", None)
            .await?;
        let cfg = val.get("config").unwrap_or(&val);
        let enabled = cfg
            .get("enabled")
            .and_then(|v| v.as_bool())
            .unwrap_or_else(|| {
                cfg.get("models")
                    .and_then(|v| v.as_array())
                    .map(|a| !a.is_empty())
                    .unwrap_or(false)
                    || cfg.get("mode").and_then(|v| v.as_str()) == Some("explicit")
            });
        let models = cfg
            .get("models")
            .or_else(|| cfg.get("panel"))
            .and_then(|v| v.as_array())
            .map(|a| {
                a.iter()
                    .filter_map(|m| m.as_str().map(ToOwned::to_owned))
                    .collect()
            })
            .unwrap_or_default();
        let judge_model = cfg
            .get("judge")
            .or_else(|| cfg.get("judgeModel"))
            .or_else(|| cfg.get("judge_model"))
            .and_then(|v| v.as_str())
            .map(ToOwned::to_owned);
        Ok(FusionConfig {
            enabled,
            models,
            judge_model,
            raw: Some(val),
        })
    }

    pub async fn set_fusion_config(&self, cfg: FusionConfig) -> Result<FusionConfig> {
        if self.config().mode == GatewayMode::BuiltIn {
            if let Some(store) = self.store() {
                store.set_setting_raw("builtin_fusion_config", &serde_json::to_value(&cfg)?)?;
            }
            return Ok(cfg);
        }
        let payload = build_fusion_update_payload(&cfg);
        self.admin_json(reqwest::Method::PUT, "/api/settings/fusion", Some(payload))
            .await?;
        self.get_fusion_config().await
    }

    pub async fn usage_summary(&self) -> Result<UsageSummary> {
        if self.config().mode == GatewayMode::BuiltIn {
            let (mut total_requests, mut input_tokens, mut output_tokens) = (0u64, 0u64, 0u64);
            if let Some(store) = self.store() {
                if let Ok(sessions) = store.list_sessions(true) {
                    for s in sessions {
                        total_requests += s.turn_count;
                        input_tokens += s.total_input_tokens;
                        output_tokens += s.total_output_tokens;
                    }
                }
            }
            return Ok(UsageSummary {
                total_requests,
                input_tokens,
                output_tokens,
                cached_tokens: 0,
                raw: None,
            });
        }
        let val = match self
            .call_gateway_mcp_tool("usage_summary", json!({ "range": "24h" }))
            .await
        {
            Ok(v) => v,
            Err(_) => {
                self.admin_json(reqwest::Method::GET, "/api/analytics/summary", None)
                    .await?
            }
        };
        Ok(UsageSummary {
            total_requests: val
                .get("requests")
                .or_else(|| val.get("totalRequests"))
                .or_else(|| val.get("total_requests"))
                .and_then(|v| v.as_u64())
                .unwrap_or(0),
            input_tokens: val
                .get("input_tokens")
                .or_else(|| val.get("inputTokens"))
                .and_then(|v| v.as_u64())
                .unwrap_or(0),
            output_tokens: val
                .get("output_tokens")
                .or_else(|| val.get("outputTokens"))
                .and_then(|v| v.as_u64())
                .unwrap_or(0),
            cached_tokens: val
                .get("cached_tokens")
                .or_else(|| val.get("cachedTokens"))
                .and_then(|v| v.as_u64())
                .unwrap_or(0),
            raw: Some(val),
        })
    }

    pub async fn cache_stats(&self) -> Result<CacheStats> {
        if self.config().mode == GatewayMode::BuiltIn {
            return Ok(CacheStats::default());
        }
        let val = match self.call_gateway_mcp_tool("cache_stats", json!({})).await {
            Ok(v) => v,
            Err(_) => {
                self.admin_json(reqwest::Method::GET, "/api/cache/stats", None)
                    .await?
            }
        };
        Ok(CacheStats {
            hits: val
                .get("hits")
                .or_else(|| val.get("totalHits"))
                .or_else(|| val.get("total_hits"))
                .and_then(|v| v.as_u64())
                .unwrap_or(0),
            misses: val
                .get("misses")
                .or_else(|| val.get("totalMisses"))
                .and_then(|v| v.as_u64())
                .unwrap_or(0),
            entries: val
                .get("entries")
                .or_else(|| val.get("size"))
                .and_then(|v| v.as_u64())
                .unwrap_or(0),
            raw: Some(val),
        })
    }

    pub async fn clear_cache(&self) -> Result<u64> {
        if self.config().mode == GatewayMode::BuiltIn {
            return Ok(0);
        }
        if let Ok(val) = self.call_gateway_mcp_tool("clear_cache", json!({})).await {
            return Ok(val
                .get("cleared_entries")
                .and_then(|v| v.as_u64())
                .unwrap_or(0));
        }
        let val = self
            .admin_json(reqwest::Method::DELETE, "/api/cache", None)
            .await?;
        Ok(val
            .get("cleared")
            .or_else(|| val.get("cleared_entries"))
            .and_then(|v| v.as_u64())
            .unwrap_or(0))
    }

    pub async fn list_client_profiles(&self) -> Result<Vec<ClientProfile>> {
        if self.config().mode == GatewayMode::BuiltIn {
            let mut out = Vec::new();
            if let Some(store) = self.store() {
                for k in store.list_app_api_keys()? {
                    out.push(ClientProfile {
                        id: k.id,
                        name: k.name,
                        system_prompt: None,
                        enabled: k.enabled,
                        token_preview: Some(k.masked_key),
                        created_at: Some(k.created_at),
                    });
                }
            }
            return Ok(out);
        }
        let val = self
            .admin_json(reqwest::Method::GET, "/api/client-profiles", None)
            .await?;
        let rows = val.as_array().cloned().unwrap_or_default();
        Ok(rows
            .into_iter()
            .map(|r| ClientProfile {
                id: r
                    .get("id")
                    .map(|v| match v {
                        Value::String(s) => s.clone(),
                        other => other.to_string(),
                    })
                    .unwrap_or_default(),
                name: r
                    .get("name")
                    .and_then(|v| v.as_str())
                    .unwrap_or("profile")
                    .to_string(),
                system_prompt: r
                    .get("systemPrompt")
                    .and_then(|v| v.as_str())
                    .map(ToOwned::to_owned),
                enabled: r.get("enabled").and_then(|v| v.as_bool()).unwrap_or(true),
                token_preview: r
                    .get("maskedKey")
                    .or_else(|| r.get("apiKey"))
                    .and_then(|v| v.as_str())
                    .map(ToOwned::to_owned),
                created_at: r
                    .get("createdAt")
                    .and_then(|v| v.as_str())
                    .map(ToOwned::to_owned),
            })
            .collect())
    }

    pub async fn create_client_profile(
        &self,
        name: &str,
        system_prompt: Option<&str>,
    ) -> Result<ClientProfile> {
        if self.config().mode == GatewayMode::BuiltIn {
            let store = self.store().ok_or_else(|| UccError::Gateway {
                status: Some(503),
                code: Some("builtin_no_store".to_string()),
                message: "Built-in engine has no attached UccStore".to_string(),
            })?;
            let created = store.create_app_api_key(name.trim())?;
            return Ok(ClientProfile {
                id: created.info.id,
                name: created.info.name,
                system_prompt: system_prompt.map(ToOwned::to_owned),
                enabled: created.info.enabled,
                token_preview: Some(created.raw_key),
                created_at: Some(created.info.created_at),
            });
        }
        let mut payload = json!({ "name": name.trim() });
        if let Some(sp) = system_prompt {
            payload["systemPrompt"] = json!(sp);
        }
        let r = self
            .admin_json(reqwest::Method::POST, "/api/client-profiles", Some(payload))
            .await?;
        let profile = r.get("profile").unwrap_or(&r);
        let token_preview = r
            .get("apiKey")
            .or_else(|| profile.get("maskedKey"))
            .and_then(|v| v.as_str())
            .map(ToOwned::to_owned);
        Ok(ClientProfile {
            id: profile
                .get("id")
                .map(|v| match v {
                    Value::String(s) => s.clone(),
                    other => other.to_string(),
                })
                .unwrap_or_default(),
            name: profile
                .get("name")
                .and_then(|v| v.as_str())
                .unwrap_or(name)
                .to_string(),
            system_prompt: profile
                .get("systemPrompt")
                .and_then(|v| v.as_str())
                .map(ToOwned::to_owned),
            enabled: profile
                .get("enabled")
                .and_then(|v| v.as_bool())
                .unwrap_or(true),
            token_preview,
            created_at: profile
                .get("createdAt")
                .and_then(|v| v.as_str())
                .map(ToOwned::to_owned),
        })
    }

    pub async fn count_tokens(&self, req: &AnthropicMessageRequest) -> Result<u64> {
        let base_url = resolve_inference_base_url(self.config());
        let api_key = self.resolve_api_key().await?.unwrap_or_default();
        let headers = build_anthropic_headers(
            &api_key,
            None,
            self.config().enable_compression_header,
            false,
        )?;
        let url = format!("{base_url}/v1/messages/count_tokens");
        let resp = self
            .http()
            .post(&url)
            .headers(headers)
            .json(req)
            .timeout(Duration::from_secs(10))
            .send()
            .await
            .map_err(|e| UccError::Gateway {
                status: None,
                code: Some("transport".to_string()),
                message: format!("POST {url} failed: {e}"),
            })?;
        let status = resp.status().as_u16();
        let text = resp.text().await.unwrap_or_default();
        if !(200..300).contains(&status) {
            let (code, msg) = parse_api_error_body(&text, status);
            return Err(http_status_error(status, code.as_deref(), msg));
        }
        let val: Value = serde_json::from_str(&text)?;
        Ok(val.get("input_tokens").and_then(|v| v.as_u64()).unwrap_or(0))
    }

    /// Generates embeddings via FreeLLMAPI `POST /v1/embeddings`.
    pub async fn create_embeddings(
        &self,
        model: Option<&str>,
        input: Vec<String>,
    ) -> Result<Vec<Vec<f32>>> {
        if input.is_empty() {
            return Ok(Vec::new());
        }
        let (base_url, api_key) = if self.config().mode == GatewayMode::BuiltIn {
            self.find_builtin_openai_endpoint(&[
                "openai",
                "nvidia",
                "mistral",
                "huggingface",
                "ollama",
                "openrouter",
                "custom_openai",
                "custom",
            ])
            .ok_or_else(|| UccError::Gateway {
                status: Some(503),
                code: Some("no_embedding_provider".to_string()),
                message: "No embedding-capable provider key configured in FreeLLM Hub (using offline local hash embeddings)".to_string(),
            })?
        } else {
            (
                resolve_freellmapi_base_url(self.config()),
                self.resolve_api_key().await?.unwrap_or_default(),
            )
        };
        let url = format!("{}/embeddings", normalize_openai_v1_root(&base_url));
        let mut payload = json!({ "input": input });
        if let Some(m) = model.map(str::trim).filter(|s| !s.is_empty()) {
            payload["model"] = json!(m);
        }

        let mut req = self
            .http()
            .post(&url)
            .header(CONTENT_TYPE, "application/json")
            .timeout(Duration::from_secs(30))
            .json(&payload);
        if !api_key.is_empty() {
            req = req
                .header(AUTHORIZATION, format!("Bearer {api_key}"))
                .header("x-api-key", &api_key);
        }
        let resp = req.send().await.map_err(|e| UccError::Gateway {
            status: None,
            code: Some("transport".to_string()),
            message: format!("POST {url} failed: {e}"),
        })?;
        let status = resp.status().as_u16();
        let text = resp.text().await.unwrap_or_default();
        if !(200..300).contains(&status) {
            let (code, msg) = parse_api_error_body(&text, status);
            return Err(http_status_error(status, code.as_deref(), msg));
        }
        let val: Value = serde_json::from_str(&text)?;
        parse_embeddings_response(&val)
    }

    /// Reranks documents via FreeLLMAPI `POST /v1/rerank`, returning `(index, relevance_score)`.
    pub async fn rerank(
        &self,
        query: &str,
        documents: Vec<String>,
        model: Option<&str>,
        top_n: Option<usize>,
    ) -> Result<Vec<(usize, f32)>> {
        if documents.is_empty() {
            return Ok(Vec::new());
        }
        let base_url = resolve_freellmapi_base_url(self.config());
        let api_key = self.resolve_api_key().await?.unwrap_or_default();
        let url = format!("{base_url}/v1/rerank");
        let mut payload = json!({
            "query": query,
            "documents": documents,
        });
        if let Some(m) = model.map(str::trim).filter(|s| !s.is_empty()) {
            payload["model"] = json!(m);
        }
        if let Some(n) = top_n {
            payload["top_n"] = json!(n.max(1));
        }

        let mut req = self
            .http()
            .post(&url)
            .header(CONTENT_TYPE, "application/json")
            .timeout(Duration::from_secs(30))
            .json(&payload);
        if !api_key.is_empty() {
            req = req
                .header(AUTHORIZATION, format!("Bearer {api_key}"))
                .header("x-api-key", &api_key);
        }
        let resp = req.send().await.map_err(|e| UccError::Gateway {
            status: None,
            code: Some("transport".to_string()),
            message: format!("POST {url} failed: {e}"),
        })?;
        let status = resp.status().as_u16();
        let text = resp.text().await.unwrap_or_default();
        if !(200..300).contains(&status) {
            let (code, msg) = parse_api_error_body(&text, status);
            return Err(http_status_error(status, code.as_deref(), msg));
        }
        let val: Value = serde_json::from_str(&text)?;
        parse_rerank_response(&val)
    }

    /// Generates images via FreeLLMAPI `POST /v1/images/generations` or directly via an enabled vault key.
    pub async fn generate_image(&self, req: &ImageGenRequest) -> Result<ImageGenResponse> {
        let (base_url, api_key) = if self.config().mode == GatewayMode::BuiltIn {
            self.find_builtin_openai_endpoint(&[
                "openai",
                "nvidia",
                "huggingface",
                "openrouter",
                "custom_openai",
                "custom",
            ])
            .ok_or_else(|| UccError::Gateway {
                status: Some(503),
                code: Some("no_image_provider".to_string()),
                message: "Add an OpenAI-compatible provider key in FreeLLM Hub to generate images".to_string(),
            })?
        } else {
            (
                resolve_freellmapi_base_url(self.config()),
                self.resolve_api_key().await?.unwrap_or_default(),
            )
        };
        let url = format!("{}/images/generations", normalize_openai_v1_root(&base_url));
        let mut payload = json!({ "prompt": req.prompt });
        if let Some(ref m) = req.model.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            payload["model"] = json!(m);
        }
        if let Some(ref s) = req.size.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            payload["size"] = json!(s);
        }
        if let Some(n) = req.n {
            payload["n"] = json!(n.max(1));
        }

        let mut http_req = self
            .http()
            .post(&url)
            .header(CONTENT_TYPE, "application/json")
            .timeout(Duration::from_secs(90))
            .json(&payload);
        if !api_key.is_empty() {
            http_req = http_req
                .header(AUTHORIZATION, format!("Bearer {api_key}"))
                .header("x-api-key", &api_key);
        }
        let resp = http_req.send().await.map_err(|e| UccError::Gateway {
            status: None,
            code: Some("transport".to_string()),
            message: format!("POST {url} failed: {e}"),
        })?;
        let status = resp.status().as_u16();
        let text = resp.text().await.unwrap_or_default();
        if !(200..300).contains(&status) {
            let (code, msg) = parse_api_error_body(&text, status);
            return Err(http_status_error(status, code.as_deref(), msg));
        }
        let val: Value = serde_json::from_str(&text)?;
        parse_image_gen_response(&val, req.model.as_deref())
    }

    /// Synthesizes speech via FreeLLMAPI `POST /v1/audio/speech` or directly via an enabled vault key.
    pub async fn generate_speech(&self, req: &AudioSpeechRequest) -> Result<AudioSpeechResponse> {
        let (base_url, api_key) = if self.config().mode == GatewayMode::BuiltIn {
            self.find_builtin_openai_endpoint(&[
                "openai",
                "nvidia",
                "huggingface",
                "openrouter",
                "custom_openai",
                "custom",
            ])
            .ok_or_else(|| UccError::Gateway {
                status: Some(503),
                code: Some("no_speech_provider".to_string()),
                message: "Add an OpenAI-compatible provider key in FreeLLM Hub to generate speech".to_string(),
            })?
        } else {
            (
                resolve_freellmapi_base_url(self.config()),
                self.resolve_api_key().await?.unwrap_or_default(),
            )
        };
        let url = format!("{}/audio/speech", normalize_openai_v1_root(&base_url));
        let mut payload = json!({ "input": req.text });
        if let Some(ref m) = req.model.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            payload["model"] = json!(m);
        }
        if let Some(ref v) = req.voice.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            payload["voice"] = json!(v);
        }
        if let Some(ref f) = req.format.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            payload["response_format"] = json!(f);
        }

        let mut http_req = self
            .http()
            .post(&url)
            .header(CONTENT_TYPE, "application/json")
            .timeout(Duration::from_secs(60))
            .json(&payload);
        if !api_key.is_empty() {
            http_req = http_req
                .header(AUTHORIZATION, format!("Bearer {api_key}"))
                .header("x-api-key", &api_key);
        }
        let resp = http_req.send().await.map_err(|e| UccError::Gateway {
            status: None,
            code: Some("transport".to_string()),
            message: format!("POST {url} failed: {e}"),
        })?;
        let status = resp.status().as_u16();
        let mime_type = resp
            .headers()
            .get(CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .map(|s| s.split(';').next().unwrap_or(s).trim().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "audio/mpeg".to_string());
        let model = resp
            .headers()
            .get("x-model")
            .and_then(|v| v.to_str().ok())
            .map(ToOwned::to_owned)
            .or_else(|| req.model.clone())
            .unwrap_or_else(|| "auto".to_string());
        let bytes = resp.bytes().await.map_err(|e| UccError::Gateway {
            status: Some(status),
            code: Some("transport".to_string()),
            message: format!("Failed reading speech audio bytes: {e}"),
        })?;
        if !(200..300).contains(&status) {
            let text = String::from_utf8_lossy(&bytes);
            let (code, msg) = parse_api_error_body(&text, status);
            return Err(http_status_error(status, code.as_deref(), msg));
        }
        let audio_base64 = base64::engine::general_purpose::STANDARD.encode(&bytes);
        Ok(AudioSpeechResponse {
            model,
            mime_type,
            audio_base64,
            bytes: bytes.len(),
        })
    }

    /// Fetches combined analytics from FreeLLMAPI `/api/analytics/{summary,by-platform,by-model}`.
    pub async fn analytics_summary(&self) -> Result<GatewayAnalyticsSummary> {
        if self.config().mode == GatewayMode::BuiltIn {
            let mut by_provider = Vec::new();
            let mut total_input = 0u64;
            let mut total_output = 0u64;
            let mut total_requests = 0u64;
            if let Some(store) = self.store() {
                if let Ok(sessions) = store.list_sessions(true) {
                    for s in sessions {
                        total_input += s.total_input_tokens;
                        total_output += s.total_output_tokens;
                        total_requests += s.turn_count;
                    }
                }
                for k in store.list_vault_keys().unwrap_or_default() {
                    by_provider.push(json!({
                        "platform": k.platform,
                        "status": k.status,
                        "enabled": k.enabled
                    }));
                }
            }
            return Ok(GatewayAnalyticsSummary {
                total_requests,
                total_input_tokens: total_input,
                total_output_tokens: total_output,
                total_cost_usd: 0.0,
                avg_latency_ms: 0.0,
                by_provider,
                by_model: Vec::new(),
                raw: None,
            });
        }
        let summary = self
            .admin_json(reqwest::Method::GET, "/api/analytics/summary", None)
            .await?;
        let by_platform = self
            .admin_json(reqwest::Method::GET, "/api/analytics/by-platform", None)
            .await
            .ok();
        let by_model = self
            .admin_json(reqwest::Method::GET, "/api/analytics/by-model", None)
            .await
            .ok();
        Ok(parse_analytics_summary(
            &summary,
            by_platform.as_ref(),
            by_model.as_ref(),
        ))
    }
}

pub(crate) fn parse_embeddings_response(val: &Value) -> Result<Vec<Vec<f32>>> {
    let arr = val
        .get("data")
        .and_then(|v| v.as_array())
        .ok_or_else(|| UccError::Gateway {
            status: None,
            code: Some("invalid_json".to_string()),
            message: "Embeddings response missing `data` array".to_string(),
        })?;
    let mut indexed: Vec<(usize, Vec<f32>)> = Vec::with_capacity(arr.len());
    for (fallback_idx, item) in arr.iter().enumerate() {
        let idx = item
            .get("index")
            .and_then(|v| v.as_u64())
            .map(|n| n as usize)
            .unwrap_or(fallback_idx);
        let vec_vals: Vec<f32> = item
            .get("embedding")
            .and_then(|v| v.as_array())
            .ok_or_else(|| UccError::Gateway {
                status: None,
                code: Some("invalid_json".to_string()),
                message: format!("Embedding item {idx} missing numeric `embedding` array"),
            })?
            .iter()
            .filter_map(|x| x.as_f64().map(|f| f as f32))
            .collect();
        indexed.push((idx, vec_vals));
    }
    indexed.sort_by_key(|(i, _)| *i);
    Ok(indexed.into_iter().map(|(_, v)| v).collect())
}

pub(crate) fn parse_rerank_response(val: &Value) -> Result<Vec<(usize, f32)>> {
    let arr = val
        .get("results")
        .and_then(|v| v.as_array())
        .ok_or_else(|| UccError::Gateway {
            status: None,
            code: Some("invalid_json".to_string()),
            message: "Rerank response missing `results` array".to_string(),
        })?;
    Ok(arr
        .iter()
        .filter_map(|item| {
            let idx = item.get("index")?.as_u64()? as usize;
            let score = item
                .get("relevance_score")
                .or_else(|| item.get("score"))?
                .as_f64()? as f32;
            Some((idx, score))
        })
        .collect())
}

pub(crate) fn parse_image_gen_response(
    val: &Value,
    fallback_model: Option<&str>,
) -> Result<ImageGenResponse> {
    let model = val
        .get("model")
        .and_then(|v| v.as_str())
        .or(fallback_model)
        .unwrap_or("auto")
        .to_string();
    let mut data_urls = Vec::new();
    let mut urls = Vec::new();
    let mut revised_prompt = None;
    if let Some(arr) = val.get("data").and_then(|v| v.as_array()) {
        for item in arr {
            if let Some(b64) = item.get("b64_json").and_then(|v| v.as_str()) {
                let trimmed = b64.trim();
                if !trimmed.is_empty() {
                    if trimmed.starts_with("data:") {
                        data_urls.push(trimmed.to_string());
                    } else {
                        data_urls.push(format!("data:image/png;base64,{trimmed}"));
                    }
                }
            }
            if let Some(u) = item.get("url").and_then(|v| v.as_str()) {
                let trimmed = u.trim();
                if !trimmed.is_empty() {
                    urls.push(trimmed.to_string());
                }
            }
            if revised_prompt.is_none() {
                revised_prompt = item
                    .get("revised_prompt")
                    .and_then(|v| v.as_str())
                    .map(ToOwned::to_owned);
            }
        }
    }
    Ok(ImageGenResponse {
        model,
        data_urls,
        urls,
        revised_prompt,
    })
}

pub(crate) fn parse_analytics_summary(
    summary: &Value,
    by_platform: Option<&Value>,
    by_model: Option<&Value>,
) -> GatewayAnalyticsSummary {
    let total_requests = summary
        .get("totalRequests")
        .or_else(|| summary.get("total_requests"))
        .and_then(|v| v.as_u64())
        .unwrap_or(0);
    let total_input_tokens = summary
        .get("totalInputTokens")
        .or_else(|| summary.get("total_input_tokens"))
        .and_then(|v| v.as_u64())
        .unwrap_or(0);
    let total_output_tokens = summary
        .get("totalOutputTokens")
        .or_else(|| summary.get("total_output_tokens"))
        .and_then(|v| v.as_u64())
        .unwrap_or(0);
    let total_cost_usd = summary
        .get("estimatedCostSavings")
        .or_else(|| summary.get("totalCostUsd"))
        .and_then(|v| v.as_f64())
        .unwrap_or(0.0);
    let avg_latency_ms = summary
        .get("avgLatencyMs")
        .or_else(|| summary.get("avg_latency_ms"))
        .and_then(|v| v.as_f64())
        .unwrap_or(0.0);
    let by_provider = by_platform
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    let by_model_vec = by_model
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();

    GatewayAnalyticsSummary {
        total_requests,
        total_input_tokens,
        total_output_tokens,
        total_cost_usd,
        avg_latency_ms,
        by_provider,
        by_model: by_model_vec,
        raw: Some(summary.clone()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_strict_compression_update_payload() {
        let cfg = CompressionConfig {
            enabled: false,
            mode: Some("aggressive".to_string()),
            target_ratio: Some(0.5),
            raw: Some(json!({
                "mode": "standard",
                "engines": { "dedup": { "enabled": true } },
                "autoTriggerEstTokens": 8000,
                "targetTokens": 4000,
                "trustProjectFilters": true,
                "prefixFreeze": false,
                "enabled": true,
                "unknownExtra": "must-be-stripped"
            })),
        };
        let payload = build_compression_update_payload(&cfg);
        let obj = payload.as_object().unwrap();
        assert_eq!(obj.get("mode").and_then(|v| v.as_str()), Some("off"));
        assert_eq!(obj.get("autoTriggerEstTokens").and_then(|v| v.as_u64()), Some(8000));
        assert_eq!(obj.get("targetTokens").and_then(|v| v.as_u64()), Some(4000));
        assert_eq!(obj.get("trustProjectFilters").and_then(|v| v.as_bool()), Some(true));
        assert_eq!(obj.get("prefixFreeze").and_then(|v| v.as_bool()), Some(false));
        assert!(obj.contains_key("engines"));
        assert!(!obj.contains_key("enabled"));
        assert!(!obj.contains_key("unknownExtra"));
        assert!(!obj.contains_key("targetRatio"));

        let enabled_cfg = CompressionConfig {
            enabled: true,
            mode: Some("off".to_string()),
            target_ratio: None,
            raw: None,
        };
        assert_eq!(
            build_compression_update_payload(&enabled_cfg)["mode"],
            json!("standard")
        );
    }

    #[test]
    fn builds_valid_fusion_update_payload_preserving_ui_edits() {
        let cfg = FusionConfig {
            enabled: true,
            models: vec!["groq/llama".into(), "gemini/flash".into(), "groq/llama".into()],
            judge_model: Some("mistral/large".into()),
            raw: Some(json!({
                "config": {
                    "mode": "auto",
                    "models": [],
                    "judge": null,
                    "k": 3,
                    "strategy": "best_of",
                    "expose_panel": true
                },
                "maxK": 8
            })),
        };
        let payload = build_fusion_update_payload(&cfg);
        let obj = payload.as_object().unwrap();
        assert_eq!(obj.get("mode").and_then(|v| v.as_str()), Some("explicit"));
        assert_eq!(
            obj.get("models").unwrap(),
            &json!(["groq/llama", "gemini/flash"])
        );
        assert_eq!(obj.get("judge").and_then(|v| v.as_str()), Some("mistral/large"));
        assert_eq!(obj.get("k").and_then(|v| v.as_u64()), Some(3));
        assert_eq!(obj.get("strategy").and_then(|v| v.as_str()), Some("best_of"));
        assert_eq!(obj.get("expose_panel").and_then(|v| v.as_bool()), Some(true));
        assert!(!obj.contains_key("enabled"));
        assert!(!obj.contains_key("judgeModel"));

        let auto_cfg = FusionConfig {
            enabled: false,
            models: vec![],
            judge_model: None,
            raw: None,
        };
        let auto_payload = build_fusion_update_payload(&auto_cfg);
        assert_eq!(auto_payload["mode"], json!("auto"));
        assert_eq!(auto_payload["judge"], Value::Null);
        assert_eq!(auto_payload["k"], json!(4));
        assert_eq!(auto_payload["strategy"], json!("synthesize"));
        assert_eq!(auto_payload["expose_panel"], json!(false));
    }

    #[test]
    fn parses_embeddings_rerank_images_and_analytics() {
        let emb_val = json!({
            "object": "list",
            "data": [
                { "index": 1, "embedding": [0.4, 0.5] },
                { "index": 0, "embedding": [0.1, 0.2, 0.3] }
            ]
        });
        let vecs = parse_embeddings_response(&emb_val).unwrap();
        assert_eq!(vecs.len(), 2);
        assert_eq!(vecs[0].len(), 3);
        assert!((vecs[1][0] - 0.4).abs() < 1e-6);

        let rerank_val = json!({
            "results": [
                { "index": 2, "relevance_score": 0.91 },
                { "index": 0, "relevance_score": 0.42 }
            ]
        });
        let ranked = parse_rerank_response(&rerank_val).unwrap();
        assert_eq!(ranked.len(), 2);
        assert_eq!(ranked[0].0, 2);

        let img_val = json!({
            "model": "flux",
            "data": [
                { "b64_json": "AAAA", "revised_prompt": "a cat" },
                { "url": "https://example.com/img.png" }
            ]
        });
        let img = parse_image_gen_response(&img_val, None).unwrap();
        assert_eq!(img.model, "flux");
        assert_eq!(img.data_urls, vec!["data:image/png;base64,AAAA"]);
        assert_eq!(img.urls, vec!["https://example.com/img.png"]);
        assert_eq!(img.revised_prompt.as_deref(), Some("a cat"));

        let summary_val = json!({
            "totalRequests": 42,
            "totalInputTokens": 1000,
            "totalOutputTokens": 500,
            "estimatedCostSavings": 1.25,
            "avgLatencyMs": 320
        });
        let analytics = parse_analytics_summary(
            &summary_val,
            Some(&json!([{ "platform": "groq", "requests": 42 }])),
            Some(&json!([{ "modelId": "llama", "requests": 42 }])),
        );
        assert_eq!(analytics.total_requests, 42);
        assert_eq!(analytics.total_input_tokens, 1000);
        assert_eq!(analytics.total_output_tokens, 500);
        assert!((analytics.total_cost_usd - 1.25).abs() < 1e-6);
        assert_eq!(analytics.by_provider.len(), 1);
        assert_eq!(analytics.by_model.len(), 1);
    }

    #[tokio::test]
    async fn builtin_mode_works_locally_with_zero_network_listeners() {
        let store = ucc_core::UccStore::open_in_memory().unwrap();
        let seeded = crate::seed_builtin_defaults(&store).unwrap();
        assert!(seeded >= 4);

        // Keyless routes synthesize without any API key, and disabling all keys suppresses them.
        let cooldowns = crate::CooldownTracker::new();
        let candidates = crate::router::resolve_candidates(
            &store,
            "auto",
            RoutingStrategy::Priority,
            &cooldowns,
        )
        .unwrap();
        assert!(!candidates.is_empty());

        let mut cfg = ucc_core::settings::default_gateway_config();
        cfg.mode = GatewayMode::BuiltIn;
        cfg.builtin_server_port = 1; // unreachable port proves zero network calls
        let client = GatewayClient::with_store(cfg, store.clone()).unwrap();

        let health = client.ensure_freellmapi_running().await.unwrap();
        assert!(health.reachable);
        assert_eq!(health.mode, GatewayMode::BuiltIn);

        let r0 = client.routing_config().await.unwrap();
        assert_eq!(r0.strategy, RoutingStrategy::Priority);
        let r1 = client.set_routing_strategy(RoutingStrategy::Speed).await.unwrap();
        assert_eq!(r1.strategy, RoutingStrategy::Speed);

        let map = AnthropicModelMap {
            default: "ovh:Meta-Llama-3_3-70B-Instruct".into(),
            opus: "auto".into(),
            sonnet: "ovh:Qwen2.5-Coder-32B-Instruct".into(),
            haiku: "auto".into(),
        };
        client.set_anthropic_map(map.clone()).await.unwrap();
        assert_eq!(client.get_anthropic_map().await.unwrap().sonnet, map.sonnet);

        // Verify tier mapping in router.
        let sonnet_routes = crate::router::resolve_candidates(
            &store,
            "claude-sonnet-4-5",
            RoutingStrategy::Priority,
            &cooldowns,
        )
        .unwrap();
        assert!(!sonnet_routes.is_empty());
        assert_eq!(sonnet_routes[0].model_id, "Qwen2.5-Coder-32B-Instruct");

        let usage = client.usage_summary().await.unwrap();
        assert_eq!(usage.total_requests, 0);
        let ph = client.provider_health().await.unwrap();
        assert!(ph.providers.iter().any(|p| p.id == "ovh"));
        let analytics = client.analytics_summary().await.unwrap();
        assert!(!analytics.by_provider.is_empty());
        let profiles = client.list_client_profiles().await.unwrap();
        assert!(!profiles.is_empty());
        let quota = client.quota_outlook().await.unwrap();
        assert!(!quota.providers.is_empty());
        let mcp = client.mcp_status().await.unwrap();
        assert_eq!(mcp.endpoint, "builtin://self-contained");
        assert!(!mcp.enabled);

        // Also test virtual keyless synthesis on a fresh store with models only (no vault_keys rows).
        let bare = ucc_core::UccStore::open_in_memory().unwrap();
        bare.upsert_vault_models(&[ucc_core::VaultModelInput {
            platform: "ovh".into(),
            model_id: "Meta-Llama-3_3-70B-Instruct".into(),
            display_name: "Llama".into(),
            context_window: None,
            supports_vision: false,
            supports_tools: true,
            supports_thinking: false,
            intelligence_rank: 20,
            speed_rank: 20,
            enabled: true,
            priority: 1,
            source: "catalog".into(),
            ..Default::default()
        }])
        .unwrap();
        let virtual_cands = crate::router::resolve_candidates(
            &bare,
            "auto",
            RoutingStrategy::Priority,
            &cooldowns,
        )
        .unwrap();
        assert_eq!(virtual_cands.len(), 1);
        assert_eq!(virtual_cands[0].key_id, "keyless:ovh");
    }
}
