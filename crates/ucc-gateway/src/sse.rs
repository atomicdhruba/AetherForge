use futures_util::StreamExt;
use reqwest::header::{HeaderMap, HeaderValue, ACCEPT, AUTHORIZATION, CONTENT_TYPE};
use serde_json::Value;
use ucc_core::{
    AnthropicMessageRequest, AnthropicMessageResponse, AnthropicStreamEvent, ContentBlockStub,
    ContentDelta, GatewayConfig, GatewayMode, MessageDeltaPayload, Result, RoutingStrategy,
    StreamMetaHeaders, TokenUsage, UccError,
};

use crate::discovery::{
    http_status_error, normalize_anthropic_base_url, parse_api_error_body,
    resolve_freellmapi_base_url, resolve_inference_base_url, DEFAULT_FCC_BASE_URL,
};
use crate::GatewayClient;

pub const ANTHROPIC_VERSION: &str = "2023-06-01";

/// Maps a `RoutingStrategy` enum to FreeLLMAPI's wire string.
pub fn routing_strategy_header_value(strategy: RoutingStrategy) -> &'static str {
    match strategy {
        RoutingStrategy::Priority => "priority",
        RoutingStrategy::Balanced => "balanced",
        RoutingStrategy::Speed => "fastest",
        RoutingStrategy::Quality => "smartest",
        RoutingStrategy::Cost => "reliable",
        RoutingStrategy::Custom => "custom",
    }
}

/// Resolves the alternate gateway `(label, base_url_no_v1)` for cross-gateway cascading fallback.
pub fn alternate_gateway_target(cfg: &GatewayConfig) -> Option<(&'static str, String)> {
    let primary = resolve_inference_base_url(cfg);
    match cfg.mode {
        GatewayMode::BuiltIn | GatewayMode::Connect | GatewayMode::Launch => {
            let fcc_url = cfg
                .fcc_base_url
                .as_deref()
                .filter(|s| !s.trim().is_empty())
                .map(normalize_anthropic_base_url)
                .unwrap_or_else(|| DEFAULT_FCC_BASE_URL.to_string());
            if fcc_url != primary {
                Some(("fcc", fcc_url))
            } else {
                None
            }
        }
        GatewayMode::FccProxy => {
            let free_url = resolve_freellmapi_base_url(cfg);
            if free_url != primary {
                Some(("freellmapi", free_url))
            } else {
                None
            }
        }
        GatewayMode::DirectAnthropic => None,
    }
}

fn append_fallback_trail(existing: Option<String>, tag: &str) -> String {
    match existing.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        Some(prev) => format!("{prev}->{tag}"),
        None => tag.to_string(),
    }
}

/// Builds Anthropic `/v1/messages` request headers matching FreeLLMAPI & FCC expectations.
pub fn build_anthropic_headers(
    api_key: &str,
    session_id: Option<&str>,
    enable_compression: bool,
    streaming: bool,
) -> Result<HeaderMap> {
    build_anthropic_headers_with_options(api_key, session_id, enable_compression, streaming, None)
}

/// Builds Anthropic `/v1/messages` request headers including optional per-turn routing strategy.
pub fn build_anthropic_headers_with_options(
    api_key: &str,
    session_id: Option<&str>,
    enable_compression: bool,
    streaming: bool,
    routing_strategy: Option<RoutingStrategy>,
) -> Result<HeaderMap> {
    let mut headers = HeaderMap::new();
    headers.insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));
    headers.insert(
        ACCEPT,
        HeaderValue::from_static(if streaming {
            "text/event-stream"
        } else {
            "application/json"
        }),
    );
    headers.insert(
        "anthropic-version",
        HeaderValue::from_static(ANTHROPIC_VERSION),
    );
    if !api_key.trim().is_empty() {
        let trimmed = api_key.trim();
        let bearer = HeaderValue::from_str(&format!("Bearer {trimmed}")).map_err(|e| {
            UccError::InvalidInput(format!("Invalid API key header value: {e}"))
        })?;
        let x_key = HeaderValue::from_str(trimmed).map_err(|e| {
            UccError::InvalidInput(format!("Invalid x-api-key header value: {e}"))
        })?;
        headers.insert(AUTHORIZATION, bearer);
        headers.insert("x-api-key", x_key);
    }
    if let Some(sid) = session_id.map(str::trim).filter(|s| !s.is_empty()) {
        if let Ok(val) = HeaderValue::from_str(sid) {
            headers.insert("x-claude-code-session-id", val);
        }
    }
    if enable_compression {
        headers.insert("x-freellm-compress", HeaderValue::from_static("auto"));
    }
    if let Some(strategy) = routing_strategy {
        headers.insert(
            "x-freellm-routing-strategy",
            HeaderValue::from_static(routing_strategy_header_value(strategy)),
        );
    }
    Ok(headers)
}

/// Captures FreeLLMAPI routing/compression/rate-limit metadata headers from a response.
pub fn extract_stream_meta(headers: &HeaderMap) -> StreamMetaHeaders {
    let get = |name: &str| {
        headers
            .get(name)
            .and_then(|v| v.to_str().ok())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned)
    };
    StreamMetaHeaders {
        routed_via: get("x-routed-via"),
        routing_strategy: get("x-freellm-routing-strategy"),
        compression: get("x-freellm-compress"),
        fallback_trail: get("x-fallback-trail"),
        rate_limit_remaining: get("x-ratelimit-remaining"),
    }
}

/// Returns true for HTTP status codes eligible for fallback retry before stream commit.
pub fn is_retryable_status(status: u16) -> bool {
    matches!(status, 429 | 502 | 503 | 529)
}

/// Returns true for errors that should trigger trying the next fallback model.
fn is_retryable_error(err: &UccError) -> bool {
    match err {
        UccError::Gateway {
            status: Some(s), ..
        } => is_retryable_status(*s),
        UccError::Gateway {
            status: None,
            code: Some(c),
            ..
        } => c == "transport",
        _ => false,
    }
}

/// A raw SSE frame emitted by `SseFrameParser`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RawSseFrame {
    pub event: Option<String>,
    pub data: String,
}

/// Incremental SSE parser resilient to arbitrary TCP chunk splits, `\r\n` / `\n` / `\r`
/// line endings, comment lines (`:`), and multi-line `data:` payloads.
#[derive(Debug, Default)]
pub struct SseFrameParser {
    buffer: String,
    current_event: Option<String>,
    data_lines: Vec<String>,
}

impl SseFrameParser {
    pub fn new() -> Self {
        Self::default()
    }

    /// Feeds a chunk of UTF-8 text and returns all completed SSE frames.
    pub fn push_str(&mut self, chunk: &str) -> Vec<RawSseFrame> {
        self.buffer.push_str(chunk);
        let mut frames = Vec::new();
        while let Some(idx) = self.buffer.find(['\n', '\r']) {
            let line_end = idx;
            let delim = self.buffer.as_bytes()[idx];
            // Wait if chunk ends on '\r' so a split "\r\n" is handled as one newline.
            if delim == b'\r' && idx + 1 == self.buffer.len() {
                break;
            }
            let consume_len = if delim == b'\r' && self.buffer.as_bytes()[idx + 1] == b'\n' {
                2
            } else {
                1
            };
            let line = self.buffer[..line_end].to_string();
            self.buffer.drain(..line_end + consume_len);
            if let Some(frame) = self.process_line(&line) {
                frames.push(frame);
            }
        }
        frames
    }

    /// Flushes any trailing buffered line/frame at EOF.
    pub fn finish(&mut self) -> Vec<RawSseFrame> {
        let mut frames = Vec::new();
        if !self.buffer.is_empty() {
            let tail = std::mem::take(&mut self.buffer);
            let tail = tail.trim_end_matches(['\r', '\n']).to_string();
            if let Some(frame) = self.process_line(&tail) {
                frames.push(frame);
            }
        }
        if let Some(frame) = self.flush_frame() {
            frames.push(frame);
        }
        frames
    }

    fn process_line(&mut self, line: &str) -> Option<RawSseFrame> {
        if line.is_empty() {
            return self.flush_frame();
        }
        if line.starts_with(':') {
            return None;
        }
        let (field, value) = match line.split_once(':') {
            Some((f, v)) => (f, v.strip_prefix(' ').unwrap_or(v)),
            None => (line, ""),
        };
        match field {
            "event" => {
                self.current_event = Some(value.to_string());
            }
            "data" => {
                self.data_lines.push(value.to_string());
            }
            _ => {}
        }
        None
    }

    fn flush_frame(&mut self) -> Option<RawSseFrame> {
        let event = self.current_event.take();
        if self.data_lines.is_empty() {
            return None;
        }
        let data = self.data_lines.join("\n");
        self.data_lines.clear();
        Some(RawSseFrame { event, data })
    }
}

/// Parses one raw Anthropic SSE frame into a typed `AnthropicStreamEvent`.
pub fn parse_anthropic_sse_frame(frame: &RawSseFrame) -> Result<Option<AnthropicStreamEvent>> {
    let trimmed = frame.data.trim();
    if trimmed.is_empty() || trimmed == "[DONE]" {
        return Ok(None);
    }

    let val: Value = serde_json::from_str(trimmed).map_err(|e| UccError::Gateway {
        status: None,
        code: Some("sse_parse".to_string()),
        message: format!("Invalid SSE JSON payload: {e}"),
    })?;

    let event_type = val
        .get("type")
        .and_then(|v| v.as_str())
        .or(frame.event.as_deref())
        .unwrap_or("");

    let parsed = match event_type {
        "message_start" => AnthropicStreamEvent::MessageStart {
            message: val.get("message").cloned().unwrap_or(Value::Null),
        },
        "content_block_start" => {
            let index = val.get("index").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
            let raw_block = val.get("content_block").cloned().unwrap_or_else(|| {
                serde_json::json!({ "type": "text", "text": "" })
            });
            let content_block: ContentBlockStub =
                serde_json::from_value(raw_block).map_err(|e| UccError::Gateway {
                    status: None,
                    code: Some("sse_block_start".to_string()),
                    message: format!("Invalid content_block_start: {e}"),
                })?;
            AnthropicStreamEvent::ContentBlockStart {
                index,
                content_block,
            }
        }
        "content_block_delta" => {
            let index = val.get("index").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
            let raw_delta = val.get("delta").cloned().unwrap_or(Value::Null);
            let delta: ContentDelta =
                serde_json::from_value(raw_delta).map_err(|e| UccError::Gateway {
                    status: None,
                    code: Some("sse_block_delta".to_string()),
                    message: format!("Invalid content_block_delta: {e}"),
                })?;
            AnthropicStreamEvent::ContentBlockDelta { index, delta }
        }
        "content_block_stop" => {
            let index = val.get("index").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
            AnthropicStreamEvent::ContentBlockStop { index }
        }
        "message_delta" => {
            let raw_delta = val.get("delta").cloned().unwrap_or_else(|| serde_json::json!({}));
            let delta: MessageDeltaPayload =
                serde_json::from_value(raw_delta).map_err(|e| UccError::Gateway {
                    status: None,
                    code: Some("sse_message_delta".to_string()),
                    message: format!("Invalid message_delta: {e}"),
                })?;
            let usage: Option<TokenUsage> = val
                .get("usage")
                .filter(|v| !v.is_null())
                .cloned()
                .and_then(|v| serde_json::from_value(v).ok());
            AnthropicStreamEvent::MessageDelta { delta, usage }
        }
        "message_stop" => AnthropicStreamEvent::MessageStop,
        "ping" => AnthropicStreamEvent::Ping,
        "error" => AnthropicStreamEvent::Error {
            error: val.get("error").cloned().unwrap_or(val),
        },
        _ => return Ok(None),
    };
    Ok(Some(parsed))
}

fn candidate_models(primary: &str, client: &GatewayClient) -> Vec<String> {
    let mut out = vec![primary.to_string()];
    for entry in &client.config().fallbacks {
        if entry.enabled && !entry.model.trim().is_empty() && !out.contains(&entry.model) {
            out.push(entry.model.clone());
        }
    }
    out
}

pub(crate) fn messages_endpoint(base_url: &str) -> String {
    format!("{}/v1/messages", normalize_anthropic_base_url(base_url))
}

impl GatewayClient {
    pub async fn send_message_impl(
        &self,
        req: &AnthropicMessageRequest,
        session_id: Option<&str>,
        routing_strategy: Option<RoutingStrategy>,
        enable_compression_override: Option<bool>,
        cross_gateway_fallback: bool,
    ) -> Result<AnthropicMessageResponse> {
        if self.config().mode == GatewayMode::BuiltIn {
            if let Some(store) = self.store() {
                let strat = routing_strategy.unwrap_or(RoutingStrategy::Priority);
                return crate::router::dispatch_builtin_send(
                    self.http(),
                    store,
                    self.cooldowns(),
                    req,
                    strat,
                )
                .await;
            }
            return Err(UccError::Gateway {
                status: Some(503),
                code: Some("builtin_no_store".to_string()),
                message: "Built-in FreeLLM engine has no attached UccStore".to_string(),
            });
        }
        let api_key = self.resolve_api_key().await?.unwrap_or_default();
        let primary_base = resolve_inference_base_url(self.config());
        let enable_compression =
            enable_compression_override.unwrap_or(self.config().enable_compression_header);

        let mut gateways: Vec<(Option<&'static str>, String, String)> = vec![(
            None,
            primary_base,
            api_key.clone(),
        )];
        if cross_gateway_fallback {
            if let Some((label, alt_url)) = alternate_gateway_target(self.config()) {
                let alt_key = if label == "fcc" && api_key.is_empty() {
                    "freecc".to_string()
                } else {
                    api_key.clone()
                };
                gateways.push((Some(label), alt_url, alt_key));
            }
        }

        let models = candidate_models(&req.model, self);
        let mut last_err: Option<UccError> = None;

        for (gw_idx, (gw_label, base_url, gw_key)) in gateways.iter().enumerate() {
            let endpoint = messages_endpoint(base_url);
            let is_last_gateway = gw_idx + 1 == gateways.len();

            for (i, model) in models.iter().enumerate() {
                let is_last_attempt = is_last_gateway && i + 1 == models.len();
                let mut body = req.clone();
                body.model = model.clone();
                body.stream = false;

                let headers = build_anthropic_headers_with_options(
                    gw_key,
                    session_id,
                    enable_compression,
                    false,
                    routing_strategy,
                )?;

                let resp = match self
                    .http()
                    .post(&endpoint)
                    .headers(headers)
                    .json(&body)
                    .send()
                    .await
                {
                    Ok(r) => r,
                    Err(e) => {
                        let err = UccError::Gateway {
                            status: None,
                            code: Some("transport".to_string()),
                            message: format!("Request to {endpoint} failed: {e}"),
                        };
                        if !is_last_attempt {
                            tracing::warn!(model = %model, endpoint = %endpoint, error = %err, "Retrying with next fallback");
                            last_err = Some(err);
                            continue;
                        }
                        return Err(err);
                    }
                };

                let status = resp.status().as_u16();
                let mut meta = extract_stream_meta(resp.headers());
                let text = resp.text().await.map_err(|e| UccError::Gateway {
                    status: Some(status),
                    code: Some("transport".to_string()),
                    message: format!("Failed reading response body: {e}"),
                })?;

                if !(200..300).contains(&status) {
                    let (code, message) = parse_api_error_body(&text, status);
                    let err = http_status_error(status, code.as_deref(), message);
                    if !is_last_attempt && is_retryable_error(&err) {
                        tracing::warn!(model = %model, endpoint = %endpoint, status, "Retryable gateway status; trying fallback");
                        last_err = Some(err);
                        continue;
                    }
                    return Err(err);
                }

                if let Some(label) = gw_label {
                    meta.fallback_trail = Some(append_fallback_trail(
                        meta.fallback_trail,
                        &format!("cross_gateway:{label}"),
                    ));
                }

                let mut parsed: AnthropicMessageResponse =
                    serde_json::from_str(&text).map_err(|e| UccError::Gateway {
                        status: Some(status),
                        code: Some("invalid_json".to_string()),
                        message: format!("Failed decoding /v1/messages response: {e}"),
                    })?;
                if parsed.routed_via.is_none() {
                    parsed.routed_via = meta.routed_via;
                }
                if parsed.routing_strategy.is_none() {
                    parsed.routing_strategy = meta.routing_strategy;
                }
                if parsed.compression_header.is_none() {
                    parsed.compression_header = meta.compression;
                }
                return Ok(parsed);
            }
        }

        Err(last_err.unwrap_or_else(|| UccError::Gateway {
            status: None,
            code: Some("no_models".to_string()),
            message: "No model candidates available".to_string(),
        }))
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn stream_message_impl(
        &self,
        req: &AnthropicMessageRequest,
        session_id: Option<&str>,
        routing_strategy: Option<RoutingStrategy>,
        enable_compression_override: Option<bool>,
        cross_gateway_fallback: bool,
        mut on_meta: impl FnMut(StreamMetaHeaders) + Send,
        mut on_event: impl FnMut(AnthropicStreamEvent) + Send,
    ) -> Result<StreamMetaHeaders> {
        if self.config().mode == GatewayMode::BuiltIn {
            if let Some(store) = self.store() {
                let strat = routing_strategy.unwrap_or(RoutingStrategy::Priority);
                return crate::router::dispatch_builtin_stream(
                    self.http(),
                    store,
                    self.cooldowns(),
                    req,
                    strat,
                    on_meta,
                    on_event,
                )
                .await;
            }
            return Err(UccError::Gateway {
                status: Some(503),
                code: Some("builtin_no_store".to_string()),
                message: "Built-in FreeLLM engine has no attached UccStore".to_string(),
            });
        }
        let api_key = self.resolve_api_key().await?.unwrap_or_default();
        let primary_base = resolve_inference_base_url(self.config());
        let enable_compression =
            enable_compression_override.unwrap_or(self.config().enable_compression_header);

        let mut gateways: Vec<(Option<&'static str>, String, String)> = vec![(
            None,
            primary_base,
            api_key.clone(),
        )];
        if cross_gateway_fallback {
            if let Some((label, alt_url)) = alternate_gateway_target(self.config()) {
                let alt_key = if label == "fcc" && api_key.is_empty() {
                    "freecc".to_string()
                } else {
                    api_key.clone()
                };
                gateways.push((Some(label), alt_url, alt_key));
            }
        }

        let models = candidate_models(&req.model, self);
        let mut last_err: Option<UccError> = None;

        for (gw_idx, (gw_label, base_url, gw_key)) in gateways.iter().enumerate() {
            let endpoint = messages_endpoint(base_url);
            let is_last_gateway = gw_idx + 1 == gateways.len();

            for (i, model) in models.iter().enumerate() {
                let is_last_attempt = is_last_gateway && i + 1 == models.len();
                let mut body = req.clone();
                body.model = model.clone();
                body.stream = true;

                let headers = build_anthropic_headers_with_options(
                    gw_key,
                    session_id,
                    enable_compression,
                    true,
                    routing_strategy,
                )?;

                let resp = match self
                    .http()
                    .post(&endpoint)
                    .headers(headers)
                    .json(&body)
                    .send()
                    .await
                {
                    Ok(r) => r,
                    Err(e) => {
                        let err = UccError::Gateway {
                            status: None,
                            code: Some("transport".to_string()),
                            message: format!("Stream request to {endpoint} failed: {e}"),
                        };
                        if !is_last_attempt {
                            tracing::warn!(model = %model, endpoint = %endpoint, error = %err, "Stream transport failure; trying fallback");
                            last_err = Some(err);
                            continue;
                        }
                        return Err(err);
                    }
                };

                let status = resp.status().as_u16();
                let mut meta = extract_stream_meta(resp.headers());

                if !(200..300).contains(&status) {
                    let text = resp.text().await.unwrap_or_default();
                    let (code, message) = parse_api_error_body(&text, status);
                    let err = http_status_error(status, code.as_deref(), message);
                    if !is_last_attempt && is_retryable_error(&err) {
                        tracing::warn!(model = %model, endpoint = %endpoint, status, "Retryable stream status; trying fallback");
                        last_err = Some(err);
                        continue;
                    }
                    return Err(err);
                }

                if let Some(label) = gw_label {
                    meta.fallback_trail = Some(append_fallback_trail(
                        meta.fallback_trail,
                        &format!("cross_gateway:{label}"),
                    ));
                }

                on_meta(meta.clone());

                let mut parser = SseFrameParser::new();
                let mut byte_stream = resp.bytes_stream();
                let mut committed = false;
                let mut stream_err: Option<UccError> = None;
                let mut pending_utf8: Vec<u8> = Vec::new();

                while let Some(chunk_res) = byte_stream.next().await {
                    let bytes = match chunk_res {
                        Ok(b) => b,
                        Err(e) => {
                            stream_err = Some(UccError::Gateway {
                                status: None,
                                code: Some("transport".to_string()),
                                message: format!("SSE stream read error: {e}"),
                            });
                            break;
                        }
                    };
                    pending_utf8.extend_from_slice(&bytes);
                    let valid_chunk = match std::str::from_utf8(&pending_utf8) {
                        Ok(s) => {
                            let owned = s.to_string();
                            pending_utf8.clear();
                            owned
                        }
                        Err(err) => {
                            let valid_up_to = err.valid_up_to();
                            if err.error_len().is_none() && valid_up_to > 0 {
                                let valid = std::str::from_utf8(&pending_utf8[..valid_up_to])
                                    .unwrap_or_default()
                                    .to_string();
                                pending_utf8.drain(..valid_up_to);
                                valid
                            } else if err.error_len().is_none() {
                                continue;
                            } else {
                                let lossy = String::from_utf8_lossy(&pending_utf8).into_owned();
                                pending_utf8.clear();
                                lossy
                            }
                        }
                    };

                    for frame in parser.push_str(&valid_chunk) {
                        match parse_anthropic_sse_frame(&frame)? {
                            Some(ev) => {
                                if let AnthropicStreamEvent::Error { ref error } = ev {
                                    let msg = error
                                        .get("message")
                                        .and_then(|v| v.as_str())
                                        .map(ToOwned::to_owned)
                                        .unwrap_or_else(|| error.to_string());
                                    if !committed && !is_last_attempt {
                                        stream_err = Some(UccError::Gateway {
                                            status: None,
                                            code: Some("stream_error".to_string()),
                                            message: msg,
                                        });
                                        break;
                                    }
                                    on_event(ev);
                                    return Err(UccError::Gateway {
                                        status: None,
                                        code: Some("stream_error".to_string()),
                                        message: msg,
                                    });
                                }
                                if !matches!(ev, AnthropicStreamEvent::Ping) {
                                    committed = true;
                                }
                                on_event(ev);
                            }
                            None => {}
                        }
                    }
                    if stream_err.is_some() {
                        break;
                    }
                }

                if !pending_utf8.is_empty() {
                    let tail = String::from_utf8_lossy(&pending_utf8).into_owned();
                    for frame in parser.push_str(&tail) {
                        if let Some(ev) = parse_anthropic_sse_frame(&frame)? {
                            if !matches!(ev, AnthropicStreamEvent::Ping) {
                                committed = true;
                            }
                            on_event(ev);
                        }
                    }
                }

                if stream_err.is_none() {
                    for frame in parser.finish() {
                        if let Some(ev) = parse_anthropic_sse_frame(&frame)? {
                            on_event(ev);
                        }
                    }
                    return Ok(meta);
                }

                let err = stream_err.unwrap();
                if !committed && !is_last_attempt {
                    tracing::warn!(model = %model, endpoint = %endpoint, error = %err, "Retrying stream with next fallback");
                    last_err = Some(err);
                    continue;
                }
                return Err(err);
            }
        }

        Err(last_err.unwrap_or_else(|| UccError::Gateway {
            status: None,
            code: Some("no_models".to_string()),
            message: "No model candidates available".to_string(),
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_split_sse_chunks_with_crlf_and_multiline_data() {
        let mut parser = SseFrameParser::new();
        let part1 = ": comment\r\nevent: message_start\r";
        let part2 = "\ndata: {\"type\":\"message_start\",";
        let part3 = "\"message\":{\"id\":\"msg_1\"}}\r\n\r\n";
        let part4 = "event: content_block_delta\ndata: {\"type\":\"content_block_delta\",\ndata: \"index\":0,\"delta\":{\"type\":\"text_delta\",\"text\":\"hi\"}}\n\n";

        assert!(parser.push_str(part1).is_empty());
        assert!(parser.push_str(part2).is_empty());
        let f1 = parser.push_str(part3);
        assert_eq!(f1.len(), 1);
        assert_eq!(f1[0].event.as_deref(), Some("message_start"));

        let ev1 = parse_anthropic_sse_frame(&f1[0]).unwrap().unwrap();
        assert!(matches!(ev1, AnthropicStreamEvent::MessageStart { .. }));

        let f2 = parser.push_str(part4);
        assert_eq!(f2.len(), 1);
        let ev2 = parse_anthropic_sse_frame(&f2[0]).unwrap().unwrap();
        match ev2 {
            AnthropicStreamEvent::ContentBlockDelta { index, delta } => {
                assert_eq!(index, 0);
                assert!(matches!(delta, ContentDelta::TextDelta { text } if text == "hi"));
            }
            other => panic!("unexpected event: {other:?}"),
        }
        assert!(parser.finish().is_empty());
    }

    #[test]
    fn parses_all_anthropic_stream_event_variants() {
        let samples = vec![
            (
                Some("content_block_start"),
                r#"{"type":"content_block_start","index":1,"content_block":{"type":"tool_use","id":"toolu_1","name":"Read","input":{}}}"#,
            ),
            (
                Some("content_block_delta"),
                r#"{"type":"content_block_delta","index":1,"delta":{"type":"input_json_delta","partial_json":"{\"file_path\":\"a\"}"}}"#,
            ),
            (
                Some("content_block_delta"),
                r#"{"type":"content_block_delta","index":0,"delta":{"type":"thinking_delta","thinking":"hmm"}}"#,
            ),
            (
                Some("content_block_stop"),
                r#"{"type":"content_block_stop","index":1}"#,
            ),
            (
                Some("message_delta"),
                r#"{"type":"message_delta","delta":{"stop_reason":"tool_use","stop_sequence":null},"usage":{"output_tokens":42}}"#,
            ),
            (Some("message_stop"), r#"{"type":"message_stop"}"#),
            (Some("ping"), r#"{"type":"ping"}"#),
            (
                Some("error"),
                r#"{"type":"error","error":{"type":"api_error","message":"boom"}}"#,
            ),
        ];

        for (event, data) in samples {
            let parsed = parse_anthropic_sse_frame(&RawSseFrame {
                event: event.map(ToOwned::to_owned),
                data: data.to_string(),
            })
            .unwrap()
            .unwrap();
            match event.unwrap() {
                "content_block_start" => {
                    assert!(matches!(parsed, AnthropicStreamEvent::ContentBlockStart { .. }))
                }
                "content_block_delta" => {
                    assert!(matches!(parsed, AnthropicStreamEvent::ContentBlockDelta { .. }))
                }
                "content_block_stop" => {
                    assert!(matches!(parsed, AnthropicStreamEvent::ContentBlockStop { .. }))
                }
                "message_delta" => {
                    assert!(matches!(parsed, AnthropicStreamEvent::MessageDelta { .. }))
                }
                "message_stop" => assert!(matches!(parsed, AnthropicStreamEvent::MessageStop)),
                "ping" => assert!(matches!(parsed, AnthropicStreamEvent::Ping)),
                "error" => assert!(matches!(parsed, AnthropicStreamEvent::Error { .. })),
                _ => unreachable!(),
            }
        }
    }

    #[test]
    fn messages_endpoint_never_doubles_v1() {
        assert_eq!(
            messages_endpoint("http://127.0.0.1:31415"),
            "http://127.0.0.1:31415/v1/messages"
        );
        assert_eq!(
            messages_endpoint("http://127.0.0.1:31415/v1/"),
            "http://127.0.0.1:31415/v1/messages"
        );
    }

    #[test]
    fn extracts_freellmapi_headers() {
        let mut h = HeaderMap::new();
        h.insert("x-routed-via", HeaderValue::from_static("groq/llama-3.3"));
        h.insert("x-freellm-routing-strategy", HeaderValue::from_static("balanced"));
        h.insert("x-freellm-compress", HeaderValue::from_static("mode=standard;saved=120"));
        h.insert("x-fallback-trail", HeaderValue::from_static("gemini:429->groq:200"));
        h.insert("x-ratelimit-remaining", HeaderValue::from_static("119"));
        let meta = extract_stream_meta(&h);
        assert_eq!(meta.routed_via.as_deref(), Some("groq/llama-3.3"));
        assert_eq!(meta.routing_strategy.as_deref(), Some("balanced"));
        assert_eq!(meta.compression.as_deref(), Some("mode=standard;saved=120"));
        assert_eq!(meta.fallback_trail.as_deref(), Some("gemini:429->groq:200"));
        assert_eq!(meta.rate_limit_remaining.as_deref(), Some("119"));
    }

    #[test]
    fn injects_routing_strategy_and_compression_headers() {
        let h = build_anthropic_headers_with_options(
            "freellmapi-abc",
            Some("sess-1"),
            false,
            true,
            Some(RoutingStrategy::Speed),
        )
        .unwrap();
        assert_eq!(
            h.get("x-freellm-routing-strategy").and_then(|v| v.to_str().ok()),
            Some("fastest")
        );
        assert!(h.get("x-freellm-compress").is_none());
        assert_eq!(
            h.get("x-claude-code-session-id").and_then(|v| v.to_str().ok()),
            Some("sess-1")
        );
        assert_eq!(
            h.get("accept").and_then(|v| v.to_str().ok()),
            Some("text/event-stream")
        );
    }

    #[test]
    fn resolves_alternate_gateway_for_cross_gateway_fallback() {
        let mut cfg = ucc_core::settings::default_gateway_config();
        cfg.mode = GatewayMode::Connect;
        cfg.base_url = "http://127.0.0.1:31415".to_string();
        cfg.fcc_base_url = Some("http://127.0.0.1:8082/v1".to_string());
        cfg.freellmapi_data_dir = Some("/nonexistent-ucc-test-dir".to_string());

        let (label, url) = alternate_gateway_target(&cfg).unwrap();
        assert_eq!(label, "fcc");
        assert_eq!(url, "http://127.0.0.1:8082");

        cfg.mode = GatewayMode::FccProxy;
        let (label2, url2) = alternate_gateway_target(&cfg).unwrap();
        assert_eq!(label2, "freellmapi");
        assert_eq!(url2, "http://127.0.0.1:31415");

        cfg.mode = GatewayMode::DirectAnthropic;
        assert!(alternate_gateway_target(&cfg).is_none());
        assert_eq!(
            append_fallback_trail(Some("groq:429".into()), "cross_gateway:fcc"),
            "groq:429->cross_gateway:fcc"
        );
    }
}
