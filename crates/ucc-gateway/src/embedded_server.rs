//! In-process loopback HTTP gateway powered by `hyper` `http1` so Claude CLI,
//! OpenAI SDKs, and Anthropic SDKs connect straight to AetherForge with zero
//! external `FreeLLMAPI.exe` or `fcc-server` process.

use std::convert::Infallible;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, RwLock};

use bytes::Bytes;
use http_body_util::{combinators::BoxBody, BodyExt, Full, StreamBody};
use hyper::body::{Frame, Incoming};
use hyper::server::conn::http1;
use hyper::service::service_fn;
use hyper::{Method, Request, Response, StatusCode};
use hyper_util::rt::TokioIo;
use serde_json::{json, Value};
use tokio::net::TcpListener;
use tokio::sync::oneshot;
use ucc_core::{
    AnthropicMessage, AnthropicMessageRequest, AnthropicStreamEvent, BuiltinServerStatus,
    ContentBlock, GatewayConfig, Result, RoutingStrategy, UccError, UccStore,
};

use crate::router::{dispatch_builtin_send, dispatch_builtin_stream, CooldownTracker};

type RespBody = BoxBody<Bytes, Infallible>;

#[derive(Clone)]
struct ServerContext {
    store: Arc<RwLock<UccStore>>,
    config: Arc<RwLock<GatewayConfig>>,
    http: reqwest::Client,
    cooldowns: CooldownTracker,
    requests_served: Arc<AtomicU64>,
}

struct RunningServer {
    port: u16,
    shutdown: oneshot::Sender<()>,
    requests_served: Arc<AtomicU64>,
    ctx: ServerContext,
}

/// Manages AetherForge's optional in-process loopback API server.
#[derive(Clone, Default)]
pub struct BuiltinServerManager {
    inner: Arc<tokio::sync::Mutex<Option<RunningServer>>>,
    cooldowns: CooldownTracker,
}

impl std::fmt::Debug for BuiltinServerManager {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("BuiltinServerManager").finish()
    }
}

impl BuiltinServerManager {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn cooldowns(&self) -> &CooldownTracker {
        &self.cooldowns
    }

    /// Starts the embedded HTTP server on `127.0.0.1:<config.builtin_server_port>`,
    /// falling back to `127.0.0.1:0` if the preferred port is occupied.
    pub async fn start(
        &self,
        store: UccStore,
        config: GatewayConfig,
    ) -> Result<BuiltinServerStatus> {
        let mut guard = self.inner.lock().await;
        if let Some(ref running) = *guard {
            *running.ctx.store.write().unwrap_or_else(|e| e.into_inner()) = store.clone();
            *running.ctx.config.write().unwrap_or_else(|e| e.into_inner()) = config.clone();
            return Ok(build_status(
                true,
                config.builtin_server_enabled,
                running.port,
                running.requests_served.load(Ordering::Relaxed),
                Some(&store),
                None,
            ));
        }

        let preferred = format!("127.0.0.1:{}", config.builtin_server_port);
        let listener = match TcpListener::bind(&preferred).await {
            Ok(l) => l,
            Err(_) => TcpListener::bind("127.0.0.1:0").await.map_err(|e| UccError::Gateway {
                status: None,
                code: Some("bind_failed".to_string()),
                message: format!("Failed to bind built-in server: {e}"),
            })?,
        };
        let port = listener.local_addr()?.port();
        let (shutdown_tx, mut shutdown_rx) = oneshot::channel::<()>();
        let requests_served = Arc::new(AtomicU64::new(0));
        let ctx = ServerContext {
            store: Arc::new(RwLock::new(store.clone())),
            config: Arc::new(RwLock::new(config.clone())),
            http: reqwest::Client::new(),
            cooldowns: self.cooldowns.clone(),
            requests_served: Arc::clone(&requests_served),
        };
        let serve_ctx = ctx.clone();

        tokio::spawn(async move {
            loop {
                tokio::select! {
                    _ = &mut shutdown_rx => break,
                    accept_res = listener.accept() => {
                        let Ok((tcp, _)) = accept_res else {
                            continue;
                        };
                        let conn_ctx = serve_ctx.clone();
                        tokio::spawn(async move {
                            let io = TokioIo::new(tcp);
                            let svc = service_fn(move |req| handle_request(req, conn_ctx.clone()));
                            let _ = http1::Builder::new().serve_connection(io, svc).await;
                        });
                    }
                }
            }
        });

        *guard = Some(RunningServer {
            port,
            shutdown: shutdown_tx,
            requests_served: Arc::clone(&requests_served),
            ctx,
        });

        Ok(build_status(
            true,
            config.builtin_server_enabled,
            port,
            0,
            Some(&store),
            None,
        ))
    }

    pub async fn update_store_and_config(&self, store: UccStore, config: GatewayConfig) {
        let guard = self.inner.lock().await;
        if let Some(ref running) = *guard {
            *running.ctx.store.write().unwrap_or_else(|e| e.into_inner()) = store;
            *running.ctx.config.write().unwrap_or_else(|e| e.into_inner()) = config;
        }
    }

    pub async fn stop(&self, store: Option<&UccStore>, config: &GatewayConfig) -> BuiltinServerStatus {
        let mut guard = self.inner.lock().await;
        if let Some(running) = guard.take() {
            let _ = running.shutdown.send(());
            return build_status(
                false,
                config.builtin_server_enabled,
                config.builtin_server_port,
                running.requests_served.load(Ordering::Relaxed),
                store,
                None,
            );
        }
        build_status(
            false,
            config.builtin_server_enabled,
            config.builtin_server_port,
            0,
            store,
            None,
        )
    }

    pub async fn status(&self, store: Option<&UccStore>, config: &GatewayConfig) -> BuiltinServerStatus {
        let guard = self.inner.lock().await;
        if let Some(ref running) = *guard {
            build_status(
                true,
                config.builtin_server_enabled,
                running.port,
                running.requests_served.load(Ordering::Relaxed),
                store,
                None,
            )
        } else {
            build_status(
                false,
                config.builtin_server_enabled,
                config.builtin_server_port,
                0,
                store,
                None,
            )
        }
    }

    pub async fn bound_base_url(&self) -> Option<String> {
        let guard = self.inner.lock().await;
        guard.as_ref().map(|r| format!("http://127.0.0.1:{}", r.port))
    }
}

fn build_status(
    running: bool,
    enabled: bool,
    port: u16,
    requests_served: u64,
    store: Option<&UccStore>,
    error: Option<String>,
) -> BuiltinServerStatus {
    let active_key_count = store
        .and_then(|s| s.list_vault_keys().ok())
        .map(|ks| ks.into_iter().filter(|k| k.enabled).count())
        .unwrap_or(0);
    let enabled_model_count = store
        .and_then(|s| s.list_vault_models().ok())
        .map(|ms| ms.into_iter().filter(|m| m.enabled).count())
        .unwrap_or(0);
    BuiltinServerStatus {
        running,
        enabled,
        port,
        base_url: format!("http://127.0.0.1:{port}"),
        requests_served,
        active_key_count,
        enabled_model_count,
        error,
    }
}

fn allowed_cors_origin(req: &Request<Incoming>) -> Option<String> {
    let origin = req.headers().get("origin")?.to_str().ok()?.trim();
    let parsed = url::Url::parse(origin).ok()?;
    if !matches!(parsed.scheme(), "http" | "https" | "tauri") {
        return None;
    }
    if matches!(
        parsed.host_str(),
        Some("localhost") | Some("127.0.0.1") | Some("tauri.localhost")
    ) {
        Some(origin.to_string())
    } else {
        None
    }
}

fn attach_cors(mut resp: Response<RespBody>, cors_origin: Option<&str>) -> Response<RespBody> {
    if let Some(origin) = cors_origin {
        if let Ok(val) = origin.parse() {
            resp.headers_mut().insert("access-control-allow-origin", val);
            resp.headers_mut().insert("vary", "origin".parse().unwrap());
        }
    }
    resp
}

fn json_resp(status: StatusCode, body: Value) -> Response<RespBody> {
    let bytes = Bytes::from(serde_json::to_vec(&body).unwrap_or_else(|_| b"{}".to_vec()));
    Response::builder()
        .status(status)
        .header("content-type", "application/json")
        .body(Full::new(bytes).boxed())
        .unwrap()
}

fn extract_bearer_or_api_key(req: &Request<Incoming>) -> Option<String> {
    if let Some(auth) = req.headers().get("authorization").and_then(|v| v.to_str().ok()) {
        if let Some(tok) = auth.strip_prefix("Bearer ").or_else(|| auth.strip_prefix("bearer ")) {
            let t = tok.trim();
            if !t.is_empty() {
                return Some(t.to_string());
            }
        }
    }
    if let Some(k) = req.headers().get("x-api-key").and_then(|v| v.to_str().ok()) {
        let t = k.trim();
        if !t.is_empty() {
            return Some(t.to_string());
        }
    }
    None
}

fn check_app_auth(store: &UccStore, req: &Request<Incoming>) -> bool {
    let keys = match store.list_app_api_keys() {
        Ok(k) => k,
        Err(_) => return false,
    };
    let has_enabled = keys.iter().any(|k| k.enabled);
    if !has_enabled {
        // Fail closed when all app API keys are disabled/revoked.
        return false;
    }
    let Some(token) = extract_bearer_or_api_key(req) else {
        return false;
    };
    matches!(store.verify_app_api_key(&token), Ok(Some(_)))
}

async fn handle_request(
    req: Request<Incoming>,
    ctx: ServerContext,
) -> std::result::Result<Response<RespBody>, Infallible> {
    let cors_origin = allowed_cors_origin(&req);
    let resp = handle_request_inner(req, ctx).await?;
    Ok(attach_cors(resp, cors_origin.as_deref()))
}

async fn handle_request_inner(
    req: Request<Incoming>,
    ctx: ServerContext,
) -> std::result::Result<Response<RespBody>, Infallible> {
    let method = req.method().clone();
    let path = req.uri().path().to_string();

    if method == Method::OPTIONS {
        return Ok(Response::builder()
            .status(StatusCode::NO_CONTENT)
            .header("access-control-allow-methods", "GET, POST, OPTIONS")
            .header("access-control-allow-headers", "authorization, x-api-key, content-type, anthropic-version")
            .body(Full::new(Bytes::new()).boxed())
            .unwrap());
    }

    if method == Method::GET && (path == "/api/ping" || path == "/health") {
        return Ok(json_resp(
            StatusCode::OK,
            json!({ "status": "ok", "engine": "aetherforge-builtin" }),
        ));
    }

    let store = ctx.store.read().unwrap_or_else(|e| e.into_inner()).clone();
    if method == Method::GET && path == "/api/health" {
        let st = build_status(true, true, 0, ctx.requests_served.load(Ordering::Relaxed), Some(&store), None);
        return Ok(json_resp(
            StatusCode::OK,
            json!({
                "status": "ok",
                "engine": "aetherforge-builtin",
                "activeKeys": st.active_key_count,
                "enabledModels": st.enabled_model_count,
                "requestsServed": st.requests_served
            }),
        ));
    }

    // All /v1/* endpoints require an enabled App API key when any exist.
    if path.starts_with("/v1/") && !check_app_auth(&store, &req) {
        return Ok(json_resp(
            StatusCode::UNAUTHORIZED,
            json!({ "type": "error", "error": { "type": "authentication_error", "message": "Invalid or missing AetherForge API key" } }),
        ));
    }

    if method == Method::GET && path == "/v1/models" {
        let models = store.list_vault_models().unwrap_or_default();
        let mut data = vec![json!({ "id": "auto", "type": "model", "object": "model", "display_name": "Auto (AetherForge Router)" })];
        for m in models.into_iter().filter(|m| m.enabled) {
            data.push(json!({
                "id": m.model_id,
                "type": "model",
                "object": "model",
                "display_name": m.display_name,
                "owned_by": m.platform,
                "context_window": m.context_window,
            }));
        }
        return Ok(json_resp(
            StatusCode::OK,
            json!({ "object": "list", "data": data, "has_more": false }),
        ));
    }

    if method == Method::POST && (path == "/v1/messages" || path == "/v1/v1/messages") {
        ctx.requests_served.fetch_add(1, Ordering::Relaxed);
        let body_bytes = match req.into_body().collect().await {
            Ok(c) => c.to_bytes(),
            Err(e) => {
                return Ok(json_resp(
                    StatusCode::BAD_REQUEST,
                    json!({ "type": "error", "error": { "type": "invalid_request_error", "message": e.to_string() } }),
                ));
            }
        };
        let parsed: AnthropicMessageRequest = match serde_json::from_slice(&body_bytes) {
            Ok(r) => r,
            Err(e) => {
                return Ok(json_resp(
                    StatusCode::BAD_REQUEST,
                    json!({ "type": "error", "error": { "type": "invalid_request_error", "message": format!("Invalid /v1/messages JSON: {e}") } }),
                ));
            }
        };

        if parsed.stream {
            let (tx, rx) = tokio::sync::mpsc::channel::<std::result::Result<Frame<Bytes>, Infallible>>(64);
            let http = ctx.http.clone();
            let cooldowns = ctx.cooldowns.clone();
            tokio::spawn(async move {
                let res = dispatch_builtin_stream(
                    &http,
                    &store,
                    &cooldowns,
                    &parsed,
                    RoutingStrategy::Priority,
                    |_| {},
                    |ev| {
                        let ev_name = match &ev {
                            AnthropicStreamEvent::MessageStart { .. } => "message_start",
                            AnthropicStreamEvent::ContentBlockStart { .. } => "content_block_start",
                            AnthropicStreamEvent::ContentBlockDelta { .. } => "content_block_delta",
                            AnthropicStreamEvent::ContentBlockStop { .. } => "content_block_stop",
                            AnthropicStreamEvent::MessageDelta { .. } => "message_delta",
                            AnthropicStreamEvent::MessageStop => "message_stop",
                            AnthropicStreamEvent::Ping => "ping",
                            AnthropicStreamEvent::Error { .. } => "error",
                        };
                        let data = serde_json::to_string(&ev).unwrap_or_else(|_| "{}".to_string());
                        let frame = format!("event: {ev_name}\ndata: {data}\n\n");
                        let _ = tx.try_send(Ok(Frame::data(Bytes::from(frame))));
                    },
                )
                .await;
                if let Err(err) = res {
                    let payload = json!({ "type": "error", "error": { "type": "api_error", "message": err.to_string() } });
                    let frame = format!("event: error\ndata: {}\n\n", payload);
                    let _ = tx.try_send(Ok(Frame::data(Bytes::from(frame))));
                }
            });

            let stream = futures_util::stream::unfold(rx, |mut r| async {
                r.recv().await.map(|item| (item, r))
            });
            return Ok(Response::builder()
                .status(StatusCode::OK)
                .header("content-type", "text/event-stream")
                .header("cache-control", "no-cache")
                .body(StreamBody::new(stream).boxed())
                .unwrap());
        }

        return match dispatch_builtin_send(&ctx.http, &store, &ctx.cooldowns, &parsed, RoutingStrategy::Priority).await {
            Ok(resp) => Ok(json_resp(StatusCode::OK, serde_json::to_value(resp).unwrap_or(Value::Null))),
            Err(err) => {
                let status = match err {
                    UccError::Gateway { status: Some(s), .. } => StatusCode::from_u16(s).unwrap_or(StatusCode::BAD_GATEWAY),
                    _ => StatusCode::BAD_GATEWAY,
                };
                Ok(json_resp(status, json!({ "type": "error", "error": { "type": "api_error", "message": err.to_string() } })))
            }
        };
    }

    if method == Method::POST && path == "/v1/chat/completions" {
        ctx.requests_served.fetch_add(1, Ordering::Relaxed);
        let body_bytes = match req.into_body().collect().await {
            Ok(c) => c.to_bytes(),
            Err(e) => return Ok(json_resp(StatusCode::BAD_REQUEST, json!({ "error": { "message": e.to_string() } }))),
        };
        let oa_val: Value = match serde_json::from_slice(&body_bytes) {
            Ok(v) => v,
            Err(e) => return Ok(json_resp(StatusCode::BAD_REQUEST, json!({ "error": { "message": e.to_string() } }))),
        };
        let model = oa_val.get("model").and_then(|v| v.as_str()).unwrap_or("auto").to_string();
        let messages: Vec<AnthropicMessage> = oa_val
            .get("messages")
            .and_then(|v| v.as_array())
            .map(|arr| {
                arr.iter()
                    .filter_map(|m| {
                        let role = m.get("role")?.as_str()?.to_string();
                        let content_text = m.get("content").and_then(|v| v.as_str()).unwrap_or("").to_string();
                        Some(AnthropicMessage {
                            role,
                            content: vec![ContentBlock::text(content_text)],
                        })
                    })
                    .collect()
            })
            .unwrap_or_default();
        let ant_req = AnthropicMessageRequest {
            model,
            max_tokens: oa_val.get("max_tokens").and_then(|v| v.as_u64()).map(|n| n as u32),
            messages,
            system: None,
            temperature: oa_val.get("temperature").and_then(|v| v.as_f64()).map(|f| f as f32),
            top_p: None,
            top_k: None,
            stream: false,
            stop_sequences: None,
            tools: None,
            tool_choice: None,
            thinking: None,
            safeguards: None,
        };
        return match dispatch_builtin_send(&ctx.http, &store, &ctx.cooldowns, &ant_req, RoutingStrategy::Priority).await {
            Ok(resp) => {
                let text = resp
                    .content
                    .iter()
                    .filter_map(|b| match b {
                        ContentBlock::Text { text, .. } => Some(text.as_str()),
                        _ => None,
                    })
                    .collect::<Vec<_>>()
                    .join("");
                Ok(json_resp(
                    StatusCode::OK,
                    json!({
                        "id": resp.id,
                        "object": "chat.completion",
                        "model": resp.model,
                        "choices": [{
                            "index": 0,
                            "message": { "role": "assistant", "content": text },
                            "finish_reason": "stop"
                        }],
                        "usage": {
                            "prompt_tokens": resp.usage.input_tokens,
                            "completion_tokens": resp.usage.output_tokens,
                            "total_tokens": resp.usage.input_tokens + resp.usage.output_tokens
                        }
                    }),
                ))
            }
            Err(err) => Ok(json_resp(StatusCode::BAD_GATEWAY, json!({ "error": { "message": err.to_string() } }))),
        };
    }

    Ok(json_resp(
        StatusCode::NOT_FOUND,
        json!({ "error": { "message": format!("Unknown endpoint {method} {path}") } }),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use ucc_core::settings::default_gateway_config;
    use ucc_core::{UpsertVaultKeyRequest, VaultModelInput};

    #[tokio::test]
    async fn embedded_server_enforces_auth_and_streams_sse() {
        // Start mock upstream OpenAI SSE server.
        let up_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let up_addr = up_listener.local_addr().unwrap();
        tokio::spawn(async move {
            while let Ok((stream, _)) = up_listener.accept().await {
                tokio::spawn(async move {
                    let _ = http1::Builder::new()
                        .serve_connection(
                            TokioIo::new(stream),
                            service_fn(|_| async {
                                let sse = "data: {\"choices\":[{\"delta\":{\"content\":\"Hello \"}}]}\n\ndata: {\"choices\":[{\"delta\":{\"content\":\"world\"},\"finish_reason\":\"stop\"}],\"usage\":{\"prompt_tokens\":4,\"completion_tokens\":2}}\n\ndata: [DONE]\n\n";
                                Ok::<_, Infallible>(
                                    Response::builder()
                                        .status(StatusCode::OK)
                                        .header("content-type", "text/event-stream")
                                        .body(Full::new(Bytes::from(sse)))
                                        .unwrap(),
                                )
                            }),
                        )
                        .await;
                });
            }
        });

        let store = UccStore::open_in_memory().unwrap();
        store
            .upsert_vault_key(UpsertVaultKeyRequest {
                id: None,
                platform: "groq".into(),
                label: Some("mock".into()),
                api_key: Some("mock-secret".into()),
                base_url: Some(format!("http://{up_addr}/v1")),
                enabled: Some(true),
                priority: Some(1),
            })
            .unwrap();
        store
            .upsert_vault_models(&[VaultModelInput {
                platform: "groq".into(),
                model_id: "mock-llama".into(),
                display_name: "Mock Llama".into(),
                context_window: Some(8192),
                supports_vision: false,
                supports_tools: true,
                supports_thinking: false,
                intelligence_rank: 10,
                speed_rank: 10,
                enabled: true,
                priority: 1,
                source: "custom".into(),
                ..Default::default()
            }])
            .unwrap();
        let app_key = store.create_app_api_key("Test Client").unwrap();

        let mut cfg = default_gateway_config();
        cfg.builtin_server_port = 0; // ephemeral
        let mgr = BuiltinServerManager::new();
        let status = mgr.start(store.clone(), cfg.clone()).await.unwrap();
        assert!(status.running);
        assert!(status.port > 0);

        let http = reqwest::Client::new();
        // Unauthenticated /v1/models rejected
        let r_unauth = http
            .get(format!("{}/v1/models", status.base_url))
            .header("origin", "https://evil.example")
            .send()
            .await
            .unwrap();
        assert_eq!(r_unauth.status().as_u16(), 401);
        assert!(r_unauth.headers().get("access-control-allow-origin").is_none());

        // Authenticated /v1/models succeeds and reflects allowed local origin
        let r_models = http
            .get(format!("{}/v1/models", status.base_url))
            .header("origin", "http://tauri.localhost")
            .header("x-api-key", &app_key.raw_key)
            .send()
            .await
            .unwrap();
        assert_eq!(r_models.status().as_u16(), 200);
        assert_eq!(
            r_models
                .headers()
                .get("access-control-allow-origin")
                .and_then(|v| v.to_str().ok()),
            Some("http://tauri.localhost")
        );
        let models_json: Value = r_models.json().await.unwrap();
        assert_eq!(models_json["data"][0]["id"], "auto");
        assert_eq!(models_json["data"][1]["id"], "mock-llama");

        // Streaming /v1/messages returns Anthropic SSE
        let r_stream = http
            .post(format!("{}/v1/messages", status.base_url))
            .header("authorization", format!("Bearer {}", app_key.raw_key))
            .json(&json!({
                "model": "auto",
                "stream": true,
                "messages": [{ "role": "user", "content": [{ "type": "text", "text": "hi" }] }]
            }))
            .send()
            .await
            .unwrap();
        assert_eq!(r_stream.status().as_u16(), 200);
        let sse_body = r_stream.text().await.unwrap();
        assert!(sse_body.contains("event: message_start"));
        assert!(sse_body.contains("Hello "));
        assert!(sse_body.contains("world"));
        assert!(sse_body.contains("event: message_stop"));

        // Revoking all app API keys fails closed (401, not open access).
        store.revoke_app_api_key(&app_key.info.id).unwrap();
        let r_revoked = http
            .get(format!("{}/v1/models", status.base_url))
            .send()
            .await
            .unwrap();
        assert_eq!(r_revoked.status().as_u16(), 401);

        let stopped = mgr.stop(Some(&store), &cfg).await;
        assert!(!stopped.running);
    }
}
