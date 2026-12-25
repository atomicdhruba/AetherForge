//! Gateway crate for FreeLLMAPI discovery/launcher/auth/MCP/REST,
//! optional `free-claude-code` detection & custom-provider linking,
//! Anthropic `/v1/messages` SSE streaming client, fallback routing,
//! and SSRF-safe web search/fetch.

pub mod discovery;
pub mod embedded_server;
pub mod fcc;
pub mod freellmapi;
pub mod importer;
pub mod router;
pub mod sse;
pub mod vault_providers;
pub mod web;

use std::sync::Arc;
use tokio::sync::RwLock;

use ucc_core::{
    AnthropicMessageRequest, AnthropicMessageResponse, AnthropicStreamEvent, BuiltinServerStatus,
    GatewayConfig, GatewayHealth, ModelInfo, Result, RoutingStrategy, StreamMetaHeaders, UccError,
    UccStore, WebFetchRequest, WebFetchResponse, WebSearchRequest, WebSearchResponse,
};

pub use embedded_server::BuiltinServerManager;
pub use importer::{
    backfill_model_budgets, import_freellmapi_vault, seed_builtin_defaults,
    seed_missing_provider_models, test_vault_key,
};
pub use router::{compute_monthly_token_budget, CooldownTracker};
pub use vault_providers::provider_catalog;

#[derive(Debug, Default)]
struct CachedAuth {
    desktop_session_token: Option<String>,
    api_key: Option<String>,
}

/// Gateway client facade covering the built-in Rust FreeLLM Engine, external FreeLLMAPI,
/// `free-claude-code`, Anthropic SSE, and web tools.
#[derive(Clone)]
pub struct GatewayClient {
    config: GatewayConfig,
    http: reqwest::Client,
    store: Option<UccStore>,
    cooldowns: CooldownTracker,
    auth_cache: Arc<RwLock<CachedAuth>>,
}

impl std::fmt::Debug for GatewayClient {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GatewayClient")
            .field("mode", &self.config.mode)
            .field("base_url", &self.config.base_url)
            .field("has_store", &self.store.is_some())
            .finish()
    }
}

impl GatewayClient {
    pub fn new(config: GatewayConfig) -> Result<Self> {
        let http = reqwest::Client::builder()
            .build()
            .map_err(|e| UccError::Gateway {
                status: None,
                code: Some("http_init".to_string()),
                message: e.to_string(),
            })?;
        Ok(Self {
            config,
            http,
            store: None,
            cooldowns: CooldownTracker::new(),
            auth_cache: Arc::new(RwLock::new(CachedAuth::default())),
        })
    }

    pub fn with_store(config: GatewayConfig, store: UccStore) -> Result<Self> {
        let mut client = Self::new(config)?;
        client.store = Some(store);
        Ok(client)
    }

    pub fn config(&self) -> &GatewayConfig {
        &self.config
    }

    pub fn http(&self) -> &reqwest::Client {
        &self.http
    }

    pub fn store(&self) -> Option<&UccStore> {
        self.store.as_ref()
    }

    pub fn cooldowns(&self) -> &CooldownTracker {
        &self.cooldowns
    }

    /// Returns a snapshot of the built-in engine counts (used by `BuiltIn` health/status views).
    pub fn builtin_engine_snapshot(&self, server_running: bool, server_port: u16) -> BuiltinServerStatus {
        let active_key_count = self
            .store
            .as_ref()
            .and_then(|s| s.list_vault_keys().ok())
            .map(|ks| ks.into_iter().filter(|k| k.enabled).count())
            .unwrap_or(0);
        let enabled_model_count = self
            .store
            .as_ref()
            .and_then(|s| s.list_vault_models().ok())
            .map(|ms| ms.into_iter().filter(|m| m.enabled).count())
            .unwrap_or(0);
        BuiltinServerStatus {
            running: server_running,
            enabled: self.config.builtin_server_enabled,
            port: server_port,
            base_url: format!("http://127.0.0.1:{server_port}"),
            requests_served: 0,
            active_key_count,
            enabled_model_count,
            error: None,
        }
    }

    pub(crate) async fn cached_desktop_token(&self) -> Option<String> {
        self.auth_cache.read().await.desktop_session_token.clone()
    }

    pub(crate) async fn set_cached_desktop_token(&self, token: Option<String>) {
        self.auth_cache.write().await.desktop_session_token = token;
    }

    pub(crate) async fn cached_api_key(&self) -> Option<String> {
        self.auth_cache.read().await.api_key.clone()
    }

    pub(crate) async fn set_cached_api_key(&self, key: Option<String>) {
        self.auth_cache.write().await.api_key = key;
    }

    /// Probes the active gateway (`GET /api/ping` for FreeLLMAPI, `/health` for FCC).
    pub async fn health(&self) -> Result<GatewayHealth> {
        self.health_impl().await
    }

    /// Lists available models enriched with FreeLLMAPI admin metadata when reachable.
    pub async fn list_models(&self) -> Result<Vec<ModelInfo>> {
        self.list_models_impl().await
    }

    /// Sends a non-streaming Anthropic `/v1/messages` request with ordered fallback retries.
    pub async fn send_message(
        &self,
        req: &AnthropicMessageRequest,
        session_id: Option<&str>,
    ) -> Result<AnthropicMessageResponse> {
        self.send_message_impl(req, session_id, None, None, false).await
    }

    /// Sends a non-streaming Anthropic `/v1/messages` request with optional per-turn routing strategy,
    /// compression header override, and cross-gateway cascading fallback.
    pub async fn send_message_with_options(
        &self,
        req: &AnthropicMessageRequest,
        session_id: Option<&str>,
        routing_strategy: Option<RoutingStrategy>,
        enable_compression_override: Option<bool>,
        cross_gateway_fallback: bool,
    ) -> Result<AnthropicMessageResponse> {
        self.send_message_impl(
            req,
            session_id,
            routing_strategy,
            enable_compression_override,
            cross_gateway_fallback,
        )
        .await
    }

    /// Streams an Anthropic `/v1/messages` SSE request with ordered pre-commit fallback retries.
    pub async fn stream_message(
        &self,
        req: &AnthropicMessageRequest,
        session_id: Option<&str>,
        on_event: impl FnMut(AnthropicStreamEvent) + Send,
    ) -> Result<StreamMetaHeaders> {
        self.stream_message_impl(req, session_id, None, None, false, |_| {}, on_event)
            .await
    }

    /// Streams an Anthropic `/v1/messages` SSE request, invoking `on_meta` as soon as the
    /// winning HTTP 2xx response headers arrive (before reading the SSE body).
    pub async fn stream_message_with_meta(
        &self,
        req: &AnthropicMessageRequest,
        session_id: Option<&str>,
        on_meta: impl FnMut(StreamMetaHeaders) + Send,
        on_event: impl FnMut(AnthropicStreamEvent) + Send,
    ) -> Result<StreamMetaHeaders> {
        self.stream_message_impl(req, session_id, None, None, false, on_meta, on_event)
            .await
    }

    /// Streams an Anthropic `/v1/messages` SSE request with optional per-turn routing strategy,
    /// compression header override, cross-gateway cascading fallback, and live response metadata.
    #[allow(clippy::too_many_arguments)]
    pub async fn stream_message_with_options(
        &self,
        req: &AnthropicMessageRequest,
        session_id: Option<&str>,
        routing_strategy: Option<RoutingStrategy>,
        enable_compression_override: Option<bool>,
        cross_gateway_fallback: bool,
        on_meta: impl FnMut(StreamMetaHeaders) + Send,
        on_event: impl FnMut(AnthropicStreamEvent) + Send,
    ) -> Result<StreamMetaHeaders> {
        self.stream_message_impl(
            req,
            session_id,
            routing_strategy,
            enable_compression_override,
            cross_gateway_fallback,
            on_meta,
            on_event,
        )
        .await
    }

    /// Searches the web via FreeLLMAPI `/mcp` `web_search` with DuckDuckGo HTML fallback.
    pub async fn web_search(&self, req: &WebSearchRequest) -> Result<WebSearchResponse> {
        self.web_search_impl(req).await
    }

    /// Fetches a public URL with DNS-pinned SSRF protection and HTML-to-text conversion.
    pub async fn web_fetch(&self, req: &WebFetchRequest) -> Result<WebFetchResponse> {
        self.web_fetch_impl(req).await
    }
}
