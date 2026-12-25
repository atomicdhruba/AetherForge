//! Direct Rust multi-provider translator & intelligent router for AetherForge's
//! built-in FreeLLM Engine. Translates `AnthropicMessageRequest` to/from:
//! - OpenAI Chat Completions JSON/SSE (`groq`, `openrouter`, `nvidia`, `mistral`,
//!   `huggingface`, `cloudflare`, `cohere`, `cerebras`, `openai`, `kilo`, `ovh`, etc.)
//! - Google Gemini native `/v1beta` (`google`)
//! - Native Anthropic `/v1/messages` (`anthropic`, `custom_anthropic`)

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant};

use futures_util::StreamExt;
use reqwest::header::{HeaderMap, HeaderValue, ACCEPT, AUTHORIZATION, CONTENT_TYPE};
use serde_json::{json, Value};
use ucc_core::{
    AnthropicMessageRequest, AnthropicMessageResponse, AnthropicStreamEvent, AnthropicToolChoice,
    ContentBlock, ContentBlockStub, ContentDelta, MessageDeltaPayload, MonthlyModelBudgetRow,
    MonthlyPlatformBudgetRow, MonthlyTokenBudgetSummary, Result, RoutingStrategy, StopReason,
    StreamMetaHeaders, SystemPrompt, TokenUsage, ToolResultContent, UccError, UccStore,
    VaultKeyInfo, VaultModelInfo,
};

use crate::discovery::{http_status_error, normalize_anthropic_base_url, parse_api_error_body};
use crate::sse::{
    is_retryable_status, parse_anthropic_sse_frame, SseFrameParser, ANTHROPIC_VERSION,
};
use crate::vault_providers::{
    effective_base_url, effective_monthly_budget_tokens, is_keyless_platform,
    split_cloudflare_credential,
};

const DEFAULT_COOLDOWN_SECS: u64 = 60;
const KEY_AUTH_COOLDOWN_SECS: u64 = 300;
const MODEL_ERROR_COOLDOWN_SECS: u64 = 120;
const MAX_FALLBACK_ATTEMPTS: usize = 24;
const MAX_PER_PLATFORM_PRIMARY: usize = 3;

fn model_cooldown_key(key_id: &str, model_id: &str) -> String {
    format!("{key_id}::{model_id}")
}

/// Classifies a dispatch error for multi-provider fallback:
/// - `Some((true, secs))`  -> cool down the entire `key_id` (auth/billing/subscription errors)
/// - `Some((false, secs))` -> cool down only `(key_id, model_id)` (model/payload/rate/upstream errors)
/// - `None`                -> non-fallback error
fn classify_fallback_error(err: &UccError) -> Option<(bool, u64)> {
    match err {
        UccError::Gateway {
            status: Some(401 | 402 | 403 | 407),
            ..
        } => Some((true, KEY_AUTH_COOLDOWN_SECS)),
        UccError::Gateway {
            status: Some(400 | 404 | 413 | 422),
            ..
        } => Some((false, MODEL_ERROR_COOLDOWN_SECS)),
        UccError::Gateway {
            status: Some(408 | 429 | 500..=599),
            ..
        } => Some((false, DEFAULT_COOLDOWN_SECS)),
        UccError::Gateway {
            status: Some(s), ..
        } if is_retryable_status(*s) => Some((false, DEFAULT_COOLDOWN_SECS)),
        UccError::Gateway { status: None, .. } => Some((false, DEFAULT_COOLDOWN_SECS)),
        _ => None,
    }
}

fn is_candidate_cooling(cooldowns: &CooldownTracker, candidate: &RouteCandidate) -> bool {
    cooldowns.is_cooling(&candidate.key_id)
        || cooldowns.is_cooling(&model_cooldown_key(&candidate.key_id, &candidate.model_id))
}

fn record_fallback_failure(
    cooldowns: &CooldownTracker,
    candidate: &RouteCandidate,
    err: &UccError,
    trail: &mut Vec<String>,
) -> bool {
    let Some((key_level, secs)) = classify_fallback_error(err) else {
        return false;
    };
    if key_level {
        cooldowns.mark_cooldown(&candidate.key_id, secs);
    } else {
        cooldowns.mark_cooldown(&model_cooldown_key(&candidate.key_id, &candidate.model_id), secs);
    }
    let tag = match err {
        UccError::Gateway {
            status: Some(s), ..
        } => format!("{}:{s}", candidate.platform),
        _ => format!("{}:err", candidate.platform),
    };
    trail.push(tag);
    true
}

struct FallbackScheduler {
    primary: VecDeque<RouteCandidate>,
    deferred: VecDeque<RouteCandidate>,
    has_multiple_platforms: bool,
    attempts_by_platform: HashMap<String, usize>,
    total_attempts: usize,
}

impl FallbackScheduler {
    fn new(candidates: Vec<RouteCandidate>) -> Self {
        let distinct_platforms: HashSet<&str> =
            candidates.iter().map(|c| c.platform.as_str()).collect();
        let has_multiple_platforms = distinct_platforms.len() > 1;
        Self {
            primary: VecDeque::from(candidates),
            deferred: VecDeque::new(),
            has_multiple_platforms,
            attempts_by_platform: HashMap::new(),
            total_attempts: 0,
        }
    }

    fn next_candidate(&mut self, cooldowns: &CooldownTracker) -> Option<RouteCandidate> {
        if self.total_attempts >= MAX_FALLBACK_ATTEMPTS {
            return None;
        }
        while let Some(cand) = self.primary.pop_front() {
            if is_candidate_cooling(cooldowns, &cand) {
                continue;
            }
            if self.has_multiple_platforms
                && self
                    .attempts_by_platform
                    .get(&cand.platform)
                    .copied()
                    .unwrap_or(0)
                    >= MAX_PER_PLATFORM_PRIMARY
            {
                self.deferred.push_back(cand);
                continue;
            }
            *self
                .attempts_by_platform
                .entry(cand.platform.clone())
                .or_insert(0) += 1;
            self.total_attempts += 1;
            return Some(cand);
        }
        while let Some(cand) = self.deferred.pop_front() {
            if is_candidate_cooling(cooldowns, &cand) {
                continue;
            }
            *self
                .attempts_by_platform
                .entry(cand.platform.clone())
                .or_insert(0) += 1;
            self.total_attempts += 1;
            return Some(cand);
        }
        None
    }
}

/// Per-key and per-model cooldown registry for retryable upstream failures.
#[derive(Debug, Default, Clone)]
pub struct CooldownTracker {
    until: Arc<RwLock<HashMap<String, Instant>>>,
}

impl CooldownTracker {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn is_cooling(&self, key_id: &str) -> bool {
        let now = Instant::now();
        let guard = self.until.read().unwrap_or_else(|e| e.into_inner());
        guard.get(key_id).map(|&exp| exp > now).unwrap_or(false)
    }

    pub fn mark_cooldown(&self, key_id: &str, secs: u64) {
        let exp = Instant::now() + Duration::from_secs(secs.max(1));
        let mut guard = self.until.write().unwrap_or_else(|e| e.into_inner());
        guard.insert(key_id.to_string(), exp);
    }

    pub fn clear(&self, key_id: &str) {
        let mut guard = self.until.write().unwrap_or_else(|e| e.into_inner());
        guard.remove(key_id);
    }
}

#[derive(Clone)]
pub struct RouteCandidate {
    pub platform: String,
    pub model_id: String,
    pub base_url: String,
    pub key_id: String,
    pub secret: String,
    pub priority: i32,
    pub intelligence_rank: i32,
    pub speed_rank: i32,
    pub score: i64,
}

impl std::fmt::Debug for RouteCandidate {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RouteCandidate")
            .field("platform", &self.platform)
            .field("model_id", &self.model_id)
            .field("base_url", &self.base_url)
            .field("key_id", &self.key_id)
            .field("secret", &"<redacted>")
            .field("score", &self.score)
            .finish()
    }
}

fn score_candidate(model: &VaultModelInfo, strategy: RoutingStrategy) -> i64 {
    match strategy {
        RoutingStrategy::Priority => model.priority as i64,
        RoutingStrategy::Quality => (model.intelligence_rank as i64) * 10 + model.priority as i64,
        RoutingStrategy::Speed => (model.speed_rank as i64) * 10 + model.priority as i64,
        RoutingStrategy::Cost => {
            let keyless_bonus = if is_keyless_platform(&model.platform) { 0 } else { 50 };
            keyless_bonus + model.priority as i64
        }
        RoutingStrategy::Balanced | RoutingStrategy::Custom => {
            (model.intelligence_rank as i64) * 4
                + (model.speed_rank as i64) * 4
                + (model.priority as i64) * 2
        }
    }
}

/// Resolves ordered provider/model route candidates from `store`'s enabled `vault_models`
/// and `vault_keys`, honoring `strategy` and skipping keys currently in cooldown.
pub fn resolve_candidates(
    store: &UccStore,
    requested_model: &str,
    strategy: RoutingStrategy,
    cooldowns: &CooldownTracker,
) -> Result<Vec<RouteCandidate>> {
    let all_vault_keys = store.list_vault_keys()?;
    let mut platforms_with_any_key: std::collections::HashSet<String> =
        std::collections::HashSet::new();
    for k in &all_vault_keys {
        platforms_with_any_key.insert(k.platform.trim().to_ascii_lowercase());
    }

    let keys = store.list_decrypted_enabled_keys_for_routing()?;
    let mut keys_by_platform: HashMap<String, Vec<(VaultKeyInfo, String)>> = HashMap::new();
    for (info, secret) in keys {
        if cooldowns.is_cooling(&info.id) {
            continue;
        }
        keys_by_platform
            .entry(info.platform.trim().to_ascii_lowercase())
            .or_default()
            .push((info, secret));
    }
    for list in keys_by_platform.values_mut() {
        list.sort_by_key(|(k, _)| k.priority);
    }

    // Apply user's built-in Anthropic tier map (`builtin_anthropic_map`) if configured.
    let mut effective_req = requested_model.trim().to_string();
    let orig_lower = effective_req.to_ascii_lowercase();
    let eff_strategy = if strategy == RoutingStrategy::Priority {
        if orig_lower == "opus" || orig_lower == "fusion" || orig_lower.contains("opus") {
            RoutingStrategy::Quality
        } else if orig_lower == "haiku" || orig_lower.contains("haiku") {
            RoutingStrategy::Speed
        } else {
            strategy
        }
    } else {
        strategy
    };

    if let Ok(Some(map_val)) = store.get_setting_raw("builtin_anthropic_map") {
        if let Ok(map) = serde_json::from_value::<ucc_core::AnthropicModelMap>(map_val) {
            let mapped = if orig_lower.is_empty()
                || orig_lower == "default"
                || orig_lower == "freellmapi-auto"
            {
                Some(map.default.as_str())
            } else if orig_lower.contains("opus") {
                Some(map.opus.as_str())
            } else if orig_lower.contains("sonnet") {
                Some(map.sonnet.as_str())
            } else if orig_lower.contains("haiku") {
                Some(map.haiku.as_str())
            } else {
                None
            };
            if let Some(target) = mapped.map(str::trim).filter(|s| !s.is_empty()) {
                if !target.eq_ignore_ascii_case("auto") {
                    effective_req = target.to_string();
                }
            }
        }
    }

    let models = store.list_vault_models()?;
    let req = effective_req.trim();
    let lower = req.to_ascii_lowercase();
    let is_auto = req.is_empty()
        || lower == "auto"
        || lower.starts_with("auto:")
        || lower == "default"
        || lower == "freellmapi-auto"
        || lower == "opus"
        || lower == "sonnet"
        || lower == "haiku"
        || lower == "fusion"
        || lower.starts_with("claude");

    let (explicit_platform, explicit_model) = if !is_auto {
        if let Some((p, m)) = req.split_once(':') {
            (Some(p.trim().to_ascii_lowercase()), Some(m.trim().to_string()))
        } else {
            (None, Some(req.to_string()))
        }
    } else {
        (None, None)
    };

    let push_matching = |out: &mut Vec<RouteCandidate>,
                         filter_plat: Option<&str>,
                         filter_model: Option<&str>| {
        for model in models.iter().filter(|m| m.enabled) {
            let mplat = model.platform.trim().to_ascii_lowercase();
            // AI Horde is an async queue (`/v2/generate/text/async`), not OpenAI chat completions.
            // Never select it in automatic chat routing; only allow explicit `aihorde:...`.
            if is_auto && mplat == "aihorde" {
                continue;
            }
            if let Some(ep) = filter_plat {
                if mplat != ep {
                    continue;
                }
            }
            if let Some(em) = filter_model {
                if model.model_id != em && !model.model_id.eq_ignore_ascii_case(em) {
                    continue;
                }
            }
            let score = score_candidate(model, eff_strategy);
            if let Some(key_list) = keys_by_platform.get(&mplat) {
                for (info, secret) in key_list {
                    if cooldowns.is_cooling(&model_cooldown_key(&info.id, &model.model_id)) {
                        continue;
                    }
                    let Some(base_url) = effective_base_url(&mplat, info.base_url.as_deref()) else {
                        continue;
                    };
                    out.push(RouteCandidate {
                        platform: mplat.clone(),
                        model_id: model.model_id.clone(),
                        base_url,
                        key_id: info.id.clone(),
                        secret: secret.clone(),
                        priority: model.priority,
                        intelligence_rank: model.intelligence_rank,
                        speed_rank: model.speed_rank,
                        score,
                    });
                }
            } else if is_keyless_platform(&mplat) && !platforms_with_any_key.contains(&mplat) {
                let virtual_id = format!("keyless:{mplat}");
                if !cooldowns.is_cooling(&virtual_id)
                    && !cooldowns.is_cooling(&model_cooldown_key(&virtual_id, &model.model_id))
                {
                    if let Some(base_url) = effective_base_url(&mplat, None) {
                        out.push(RouteCandidate {
                            platform: mplat.clone(),
                            model_id: model.model_id.clone(),
                            base_url,
                            key_id: virtual_id,
                            secret: String::new(),
                            priority: model.priority,
                            intelligence_rank: model.intelligence_rank,
                            speed_rank: model.speed_rank,
                            score,
                        });
                    }
                }
            }
        }
    };

    let mut out = Vec::new();
    push_matching(
        &mut out,
        explicit_platform.as_deref(),
        explicit_model.as_deref(),
    );

    // Support `platform/model` prefix when exact `model_id` yields no candidates (e.g. `mistral/codestral-latest`).
    if out.is_empty() && explicit_platform.is_none() {
        if let Some(ref em) = explicit_model {
            if let Some((prefix, rest)) = em.split_once('/') {
                let p_norm = prefix.trim().to_ascii_lowercase();
                let r_norm = rest.trim();
                let plat_available = keys_by_platform.contains_key(&p_norm)
                    || (is_keyless_platform(&p_norm) && !platforms_with_any_key.contains(&p_norm));
                if plat_available && !r_norm.is_empty() {
                    push_matching(&mut out, Some(&p_norm), Some(r_norm));
                }
            }
        }
    }

    // If user pinned `platform:model_id` directly and it isn't in `vault_models`, allow direct dispatch.
    if out.is_empty() {
        if let (Some(ep), Some(em)) = (explicit_platform, explicit_model) {
            if let Some(key_list) = keys_by_platform.get(&ep) {
                for (info, secret) in key_list {
                    if cooldowns.is_cooling(&model_cooldown_key(&info.id, &em)) {
                        continue;
                    }
                    if let Some(base_url) = effective_base_url(&ep, info.base_url.as_deref()) {
                        out.push(RouteCandidate {
                            platform: ep.clone(),
                            model_id: em.clone(),
                            base_url,
                            key_id: info.id.clone(),
                            secret: secret.clone(),
                            priority: info.priority,
                            intelligence_rank: 50,
                            speed_rank: 50,
                            score: info.priority as i64,
                        });
                    }
                }
            } else if is_keyless_platform(&ep) && !platforms_with_any_key.contains(&ep) {
                let virtual_id = format!("keyless:{ep}");
                if !cooldowns.is_cooling(&virtual_id)
                    && !cooldowns.is_cooling(&model_cooldown_key(&virtual_id, &em))
                {
                    if let Some(base_url) = effective_base_url(&ep, None) {
                        out.push(RouteCandidate {
                            platform: ep,
                            model_id: em,
                            base_url,
                            key_id: virtual_id,
                            secret: String::new(),
                            priority: 100,
                            intelligence_rank: 50,
                            speed_rank: 50,
                            score: 100,
                        });
                    }
                }
            }
        }
    }

    out.sort_by_key(|c| (c.score, c.priority));
    Ok(out)
}

/// Computes the calendar UTC month provider token budget pool across active models/keys.
pub fn compute_monthly_token_budget(store: &UccStore) -> Result<MonthlyTokenBudgetSummary> {
    let month = store.current_utc_month()?;
    let usage_rows = store.list_model_monthly_usage(Some(&month))?;
    let mut usage_map: HashMap<(String, String), u64> = HashMap::new();
    for (platform, model_id, tokens) in usage_rows {
        let key = (
            platform.trim().to_ascii_lowercase(),
            model_id.trim().to_ascii_lowercase(),
        );
        *usage_map.entry(key).or_insert(0) += tokens;
    }

    let vault_keys = store.list_vault_keys()?;
    let mut platforms_with_any_key: std::collections::HashSet<String> =
        std::collections::HashSet::new();
    let mut key_counts: HashMap<String, usize> = HashMap::new();
    for k in &vault_keys {
        let p = k.platform.trim().to_ascii_lowercase();
        platforms_with_any_key.insert(p.clone());
        if k.enabled && k.status != "error" {
            *key_counts.entry(p).or_insert(0) += 1;
        }
    }
    // Virtual keyless platforms get key_count = 1 if no key row exists (0 if user added & disabled all).
    for plat in ["ovh", "kilo", "aihorde"] {
        if !platforms_with_any_key.contains(plat) {
            key_counts.insert(plat.to_string(), 1);
        }
    }

    let mut active_models: Vec<VaultModelInfo> = store
        .list_vault_models()?
        .into_iter()
        .filter(|m| m.enabled)
        .filter(|m| {
            let p = m.platform.trim().to_ascii_lowercase();
            key_counts.get(&p).copied().unwrap_or(0) > 0
        })
        .collect();

    // Sort by intelligence_rank ASC (lower rank = smartest first), tie-break model_id ASC.
    active_models.sort_by(|a, b| {
        a.intelligence_rank
            .cmp(&b.intelligence_rank)
            .then_with(|| a.model_id.cmp(&b.model_id))
    });

    let mut models_out = Vec::with_capacity(active_models.len());
    let mut platform_map: HashMap<String, MonthlyPlatformBudgetRow> = HashMap::new();
    let mut unpublished_count = 0usize;
    let mut total_budget = 0u64;
    let mut total_remaining = 0u64;
    let mut all_models_used = 0u64;
    let mut active_platforms_seen: std::collections::HashSet<String> =
        std::collections::HashSet::new();

    for m in active_models {
        let p = m.platform.trim().to_ascii_lowercase();
        let key_count = key_counts.get(&p).copied().unwrap_or(0);
        active_platforms_seen.insert(p.clone());

        let (per_key_budget, derived) = effective_monthly_budget_tokens(
            m.monthly_token_budget.as_deref(),
            m.monthly_token_budget_tokens,
            m.tpd_limit,
        );
        let budget = per_key_budget.saturating_mul(key_count as u64);
        let used = usage_map
            .get(&(p.clone(), m.model_id.trim().to_ascii_lowercase()))
            .copied()
            .unwrap_or(0);
        let remaining = budget.saturating_sub(used);
        all_models_used = all_models_used.saturating_add(used);

        if budget == 0 {
            unpublished_count += 1;
        } else {
            total_budget = total_budget.saturating_add(budget);
            total_remaining = total_remaining.saturating_add(remaining);
            let entry = platform_map
                .entry(p.clone())
                .or_insert_with(|| MonthlyPlatformBudgetRow {
                    platform: p.clone(),
                    key_count,
                    ..Default::default()
                });
            entry.budget = entry.budget.saturating_add(budget);
            entry.used = entry.used.saturating_add(used);
            entry.remaining = entry.remaining.saturating_add(remaining);
            entry.model_count += 1;
        }

        models_out.push(MonthlyModelBudgetRow {
            id: m.id,
            platform: p,
            model_id: m.model_id,
            display_name: m.display_name,
            intelligence_rank: m.intelligence_rank,
            key_count,
            monthly_token_budget_label: m.monthly_token_budget,
            monthly_token_budget_derived: derived,
            budget,
            used,
            remaining,
            width_pct: 0.0,
            rpm_limit: m.rpm_limit,
            rpd_limit: m.rpd_limit,
            tpm_limit: m.tpm_limit,
            tpd_limit: m.tpd_limit,
            enabled: m.enabled,
        });
    }

    if total_budget > 0 {
        for row in &mut models_out {
            if row.budget > 0 {
                row.width_pct = (row.remaining as f64 * 100.0) / total_budget as f64;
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
    let active_model_count = models_out.len();
    let active_key_count: usize = active_platforms_seen
        .iter()
        .map(|p| key_counts.get(p).copied().unwrap_or(0))
        .sum();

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
        models: models_out,
    })
}

#[derive(Debug, Default)]
struct StreamUsageTracker {
    input_tokens: u64,
    output_tokens: u64,
}

impl StreamUsageTracker {
    fn observe(&mut self, ev: &AnthropicStreamEvent) {
        match ev {
            AnthropicStreamEvent::MessageStart { message } => {
                if let Some(u) = message.get("usage") {
                    if let Some(inp) = u.get("input_tokens").and_then(|v| v.as_u64()) {
                        self.input_tokens = self.input_tokens.max(inp);
                    }
                    if let Some(out) = u.get("output_tokens").and_then(|v| v.as_u64()) {
                        self.output_tokens = self.output_tokens.max(out);
                    }
                }
            }
            AnthropicStreamEvent::MessageDelta { usage: Some(u), .. } => {
                if u.input_tokens > 0 {
                    self.input_tokens = u.input_tokens;
                }
                if u.output_tokens > 0 {
                    self.output_tokens = u.output_tokens;
                }
            }
            _ => {}
        }
    }

    fn total(&self) -> u64 {
        self.input_tokens.saturating_add(self.output_tokens)
    }
}

// ============================================================================
// Anthropic <-> OpenAI Translation
// ============================================================================

fn system_prompt_text(system: Option<&SystemPrompt>) -> Option<String> {
    match system {
        None => None,
        Some(SystemPrompt::Text(s)) => {
            let t = s.trim();
            (!t.is_empty()).then(|| t.to_string())
        }
        Some(SystemPrompt::Blocks(blocks)) => {
            let joined = blocks
                .iter()
                .filter_map(|b| match b {
                    ContentBlock::Text { text, .. } => Some(text.as_str()),
                    _ => None,
                })
                .collect::<Vec<_>>()
                .join("\n");
            let t = joined.trim();
            (!t.is_empty()).then(|| t.to_string())
        }
    }
}

/// Converts an `AnthropicMessageRequest` into an OpenAI `/v1/chat/completions` JSON body.
pub fn anthropic_to_openai_request(
    req: &AnthropicMessageRequest,
    model_id: &str,
    stream: bool,
) -> Value {
    let mut messages: Vec<Value> = Vec::new();
    if let Some(sys) = system_prompt_text(req.system.as_ref()) {
        messages.push(json!({ "role": "system", "content": sys }));
    }

    for msg in &req.messages {
        if msg.role == "system" {
            let sys_txt = msg
                .content
                .iter()
                .filter_map(|b| match b {
                    ContentBlock::Text { text, .. } => Some(text.as_str()),
                    _ => None,
                })
                .collect::<Vec<_>>()
                .join("\n");
            if !sys_txt.is_empty() {
                messages.push(json!({ "role": "system", "content": sys_txt }));
            }
            continue;
        }

        let mut text_parts: Vec<String> = Vec::new();
        let mut image_parts: Vec<Value> = Vec::new();
        let mut tool_calls: Vec<Value> = Vec::new();
        let mut tool_results: Vec<Value> = Vec::new();

        for block in &msg.content {
            match block {
                ContentBlock::Text { text, .. } => {
                    if !text.is_empty() {
                        text_parts.push(text.clone());
                    }
                }
                ContentBlock::Image { source } => {
                    let url_opt = if source.kind == "base64" {
                        match (&source.media_type, &source.data) {
                            (Some(mt), Some(data)) => Some(format!("data:{mt};base64,{data}")),
                            _ => None,
                        }
                    } else {
                        source.url.clone()
                    };
                    if let Some(u) = url_opt {
                        image_parts.push(json!({ "type": "image_url", "image_url": { "url": u } }));
                    }
                }
                ContentBlock::Document { source, title, .. } => {
                    if let Some(data) = source.data.as_deref() {
                        let label = title.as_deref().unwrap_or("document");
                        text_parts.push(format!("<document title=\"{label}\">\n{data}\n</document>"));
                    }
                }
                ContentBlock::ToolUse {
                    id, name, input, ..
                } => {
                    tool_calls.push(json!({
                        "id": id,
                        "type": "function",
                        "function": {
                            "name": name,
                            "arguments": serde_json::to_string(input).unwrap_or_else(|_| "{}".to_string()),
                        }
                    }));
                }
                ContentBlock::ToolResult {
                    tool_use_id,
                    content,
                    ..
                } => {
                    let txt = content.as_text();
                    if let ToolResultContent::Blocks(blocks) = content {
                        for b in blocks {
                            if let ContentBlock::Image { source } = b {
                                if source.kind == "base64" {
                                    if let (Some(mt), Some(data)) = (&source.media_type, &source.data) {
                                        image_parts.push(json!({
                                            "type": "image_url",
                                            "image_url": { "url": format!("data:{mt};base64,{data}") }
                                        }));
                                    }
                                } else if let Some(u) = &source.url {
                                    image_parts.push(json!({ "type": "image_url", "image_url": { "url": u } }));
                                }
                            }
                        }
                    }
                    tool_results.push(json!({
                        "role": "tool",
                        "tool_call_id": tool_use_id,
                        "content": if txt.is_empty() && !image_parts.is_empty() {
                            "Image attached in next user turn.".to_string()
                        } else {
                            txt
                        }
                    }));
                }
                ContentBlock::Thinking { .. }
                | ContentBlock::ServerToolUse { .. }
                | ContentBlock::WebSearchToolResult { .. } => {}
            }
        }

        if msg.role == "assistant" {
            let content_val = if text_parts.is_empty() {
                Value::Null
            } else {
                Value::String(text_parts.join("\n"))
            };
            let mut m = json!({ "role": "assistant", "content": content_val });
            if !tool_calls.is_empty() {
                m["tool_calls"] = Value::Array(tool_calls);
            }
            messages.push(m);
        } else {
            messages.extend(tool_results);
            if !image_parts.is_empty() {
                let mut arr = Vec::new();
                if !text_parts.is_empty() {
                    arr.push(json!({ "type": "text", "text": text_parts.join("\n") }));
                }
                arr.extend(image_parts);
                messages.push(json!({ "role": "user", "content": arr }));
            } else if !text_parts.is_empty() {
                messages.push(json!({ "role": "user", "content": text_parts.join("\n") }));
            }
        }
    }

    let mut body = json!({
        "model": model_id,
        "messages": messages,
        "stream": stream,
    });
    if stream {
        body["stream_options"] = json!({ "include_usage": true });
    }
    if let Some(max_t) = req.max_tokens {
        body["max_tokens"] = json!(max_t);
    }
    if let Some(temp) = req.temperature {
        body["temperature"] = json!(temp);
    }
    if let Some(tp) = req.top_p {
        body["top_p"] = json!(tp);
    }
    if let Some(stops) = &req.stop_sequences {
        if !stops.is_empty() {
            body["stop"] = json!(stops);
        }
    }
    if let Some(tools) = &req.tools {
        let oa_tools: Vec<Value> = tools
            .iter()
            .filter(|t| t.kind.as_deref().map(|k| !k.starts_with("web_search_")).unwrap_or(true))
            .map(|t| {
                json!({
                    "type": "function",
                    "function": {
                        "name": t.name,
                        "description": t.description.clone().unwrap_or_default(),
                        "parameters": t.input_schema.clone().unwrap_or_else(|| json!({ "type": "object", "properties": {} })),
                    }
                })
            })
            .collect();
        if !oa_tools.is_empty() {
            body["tools"] = Value::Array(oa_tools);
        }
    }
    if let Some(choice) = &req.tool_choice {
        match choice {
            AnthropicToolChoice::Auto { .. } => body["tool_choice"] = json!("auto"),
            AnthropicToolChoice::Any { .. } => body["tool_choice"] = json!("required"),
            AnthropicToolChoice::None => body["tool_choice"] = json!("none"),
            AnthropicToolChoice::Tool { name, .. } => {
                body["tool_choice"] = json!({ "type": "function", "function": { "name": name } });
            }
        }
    }
    body
}

fn map_openai_finish_reason(reason: Option<&str>, has_tools: bool) -> StopReason {
    if has_tools || reason == Some("tool_calls") {
        StopReason::ToolUse
    } else if reason == Some("length") {
        StopReason::MaxTokens
    } else {
        StopReason::EndTurn
    }
}

/// Converts a non-streaming OpenAI Chat Completions JSON response into `AnthropicMessageResponse`.
pub fn openai_to_anthropic_response(
    val: &Value,
    model_id: &str,
    platform: &str,
) -> Result<AnthropicMessageResponse> {
    let choice = val
        .get("choices")
        .and_then(|v| v.as_array())
        .and_then(|a| a.first())
        .ok_or_else(|| UccError::Gateway {
            status: None,
            code: Some("invalid_upstream".to_string()),
            message: "OpenAI response missing choices[0]".to_string(),
        })?;
    let msg = choice.get("message").cloned().unwrap_or(Value::Null);
    let mut blocks = Vec::new();

    if let Some(reasoning) = msg
        .get("reasoning_content")
        .or_else(|| msg.get("reasoning"))
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
    {
        blocks.push(ContentBlock::Thinking {
            thinking: reasoning.to_string(),
            signature: None,
        });
    }
    if let Some(txt) = msg.get("content").and_then(|v| v.as_str()).filter(|s| !s.is_empty()) {
        blocks.push(ContentBlock::text(txt));
    }

    let mut had_tools = false;
    if let Some(calls) = msg.get("tool_calls").and_then(|v| v.as_array()) {
        for call in calls {
            had_tools = true;
            let id = call
                .get("id")
                .and_then(|v| v.as_str())
                .filter(|s| !s.is_empty())
                .map(ToOwned::to_owned)
                .unwrap_or_else(|| format!("toolu_{}", uuid::Uuid::new_v4().simple()));
            let func = call.get("function").unwrap_or(&Value::Null);
            let name = func
                .get("name")
                .and_then(|v| v.as_str())
                .unwrap_or("tool")
                .to_string();
            let raw_args = func.get("arguments").and_then(|v| v.as_str()).unwrap_or("{}");
            let input: Value = serde_json::from_str(raw_args).unwrap_or_else(|_| json!({}));
            blocks.push(ContentBlock::ToolUse {
                id,
                name,
                input,
                thought_signature: None,
            });
        }
    }

    let usage = TokenUsage {
        input_tokens: val
            .get("usage")
            .and_then(|u| u.get("prompt_tokens"))
            .and_then(|v| v.as_u64())
            .unwrap_or(0),
        output_tokens: val
            .get("usage")
            .and_then(|u| u.get("completion_tokens"))
            .and_then(|v| v.as_u64())
            .unwrap_or(0),
        ..Default::default()
    };
    let finish = choice.get("finish_reason").and_then(|v| v.as_str());

    Ok(AnthropicMessageResponse {
        id: format!("msg_{}", uuid::Uuid::new_v4().simple()),
        kind: "message".to_string(),
        role: "assistant".to_string(),
        model: model_id.to_string(),
        content: blocks,
        stop_reason: Some(map_openai_finish_reason(finish, had_tools)),
        stop_sequence: None,
        usage,
        safeguard_results: None,
        routed_via: Some(format!("{platform}/{model_id}")),
        routing_strategy: None,
        compression_header: None,
    })
}

/// Stateful OpenAI SSE chunk -> Anthropic `AnthropicStreamEvent` translator.
#[derive(Debug, Default)]
pub struct OpenAiSseTranslator {
    model: String,
    started: bool,
    next_index: usize,
    text_idx: Option<usize>,
    thinking_idx: Option<usize>,
    tool_indices: BTreeMap<usize, usize>,
    finish_reason: Option<String>,
    usage: TokenUsage,
    had_tools: bool,
}

impl OpenAiSseTranslator {
    pub fn new(model: impl Into<String>) -> Self {
        Self {
            model: model.into(),
            ..Default::default()
        }
    }

    pub fn push_json(&mut self, val: &Value) -> Vec<AnthropicStreamEvent> {
        let mut out = Vec::new();
        if let Some(u) = val.get("usage").filter(|u| !u.is_null()) {
            if let Some(pt) = u.get("prompt_tokens").and_then(|v| v.as_u64()) {
                self.usage.input_tokens = pt;
            }
            if let Some(ct) = u.get("completion_tokens").and_then(|v| v.as_u64()) {
                self.usage.output_tokens = ct;
            }
        }

        let Some(choice) = val
            .get("choices")
            .and_then(|v| v.as_array())
            .and_then(|a| a.first())
        else {
            return out;
        };

        if let Some(fr) = choice.get("finish_reason").and_then(|v| v.as_str()) {
            self.finish_reason = Some(fr.to_string());
        }

        let delta = choice.get("delta").unwrap_or(&Value::Null);
        let reasoning = delta
            .get("reasoning_content")
            .or_else(|| delta.get("reasoning"))
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty());
        let text = delta
            .get("content")
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty());
        let tcs = delta.get("tool_calls").and_then(|v| v.as_array());

        if (reasoning.is_some() || text.is_some() || tcs.map(|a| !a.is_empty()).unwrap_or(false))
            && !self.started
        {
            self.started = true;
            out.push(AnthropicStreamEvent::MessageStart {
                message: json!({
                    "id": format!("msg_{}", uuid::Uuid::new_v4().simple()),
                    "type": "message",
                    "role": "assistant",
                    "model": self.model,
                    "content": [],
                    "stop_reason": null,
                    "stop_sequence": null,
                    "usage": { "input_tokens": self.usage.input_tokens, "output_tokens": 0 }
                }),
            });
        }

        if let Some(r) = reasoning {
            let idx = *self.thinking_idx.get_or_insert_with(|| {
                let i = self.next_index;
                self.next_index += 1;
                out.push(AnthropicStreamEvent::ContentBlockStart {
                    index: i,
                    content_block: ContentBlockStub::Thinking {
                        thinking: String::new(),
                        signature: None,
                    },
                });
                i
            });
            out.push(AnthropicStreamEvent::ContentBlockDelta {
                index: idx,
                delta: ContentDelta::ThinkingDelta {
                    thinking: r.to_string(),
                },
            });
        }

        if let Some(t) = text {
            if let Some(ti) = self.thinking_idx.take() {
                out.push(AnthropicStreamEvent::ContentBlockStop { index: ti });
            }
            let idx = *self.text_idx.get_or_insert_with(|| {
                let i = self.next_index;
                self.next_index += 1;
                out.push(AnthropicStreamEvent::ContentBlockStart {
                    index: i,
                    content_block: ContentBlockStub::Text {
                        text: String::new(),
                    },
                });
                i
            });
            out.push(AnthropicStreamEvent::ContentBlockDelta {
                index: idx,
                delta: ContentDelta::TextDelta {
                    text: t.to_string(),
                },
            });
        }

        if let Some(calls) = tcs {
            if let Some(ti) = self.thinking_idx.take() {
                out.push(AnthropicStreamEvent::ContentBlockStop { index: ti });
            }
            if let Some(tx) = self.text_idx.take() {
                out.push(AnthropicStreamEvent::ContentBlockStop { index: tx });
            }
            for call in calls {
                self.had_tools = true;
                let oa_idx = call.get("index").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
                let block_idx = if let Some(&existing) = self.tool_indices.get(&oa_idx) {
                    existing
                } else {
                    let i = self.next_index;
                    self.next_index += 1;
                    let id = call
                        .get("id")
                        .and_then(|v| v.as_str())
                        .filter(|s| !s.is_empty())
                        .map(ToOwned::to_owned)
                        .unwrap_or_else(|| format!("toolu_{}", uuid::Uuid::new_v4().simple()));
                    let name = call
                        .get("function")
                        .and_then(|f| f.get("name"))
                        .and_then(|v| v.as_str())
                        .unwrap_or("tool")
                        .to_string();
                    out.push(AnthropicStreamEvent::ContentBlockStart {
                        index: i,
                        content_block: ContentBlockStub::ToolUse {
                            id,
                            name,
                            input: json!({}),
                            thought_signature: None,
                        },
                    });
                    self.tool_indices.insert(oa_idx, i);
                    i
                };
                if let Some(args) = call
                    .get("function")
                    .and_then(|f| f.get("arguments"))
                    .and_then(|v| v.as_str())
                    .filter(|s| !s.is_empty())
                {
                    out.push(AnthropicStreamEvent::ContentBlockDelta {
                        index: block_idx,
                        delta: ContentDelta::InputJsonDelta {
                            partial_json: args.to_string(),
                        },
                    });
                }
            }
        }
        out
    }

    pub fn finish(&mut self) -> Vec<AnthropicStreamEvent> {
        let mut out = Vec::new();
        if !self.started {
            return out;
        }
        if let Some(ti) = self.thinking_idx.take() {
            out.push(AnthropicStreamEvent::ContentBlockStop { index: ti });
        }
        if let Some(tx) = self.text_idx.take() {
            out.push(AnthropicStreamEvent::ContentBlockStop { index: tx });
        }
        let open_tools: Vec<usize> = self.tool_indices.values().copied().collect();
        self.tool_indices.clear();
        for idx in open_tools {
            out.push(AnthropicStreamEvent::ContentBlockStop { index: idx });
        }
        out.push(AnthropicStreamEvent::MessageDelta {
            delta: MessageDeltaPayload {
                stop_reason: Some(map_openai_finish_reason(
                    self.finish_reason.as_deref(),
                    self.had_tools,
                )),
                stop_sequence: None,
                safeguard_results: None,
            },
            usage: Some(self.usage.clone()),
        });
        out.push(AnthropicStreamEvent::MessageStop);
        out
    }
}

// ============================================================================
// Anthropic <-> Google Gemini Native `/v1beta` Translation
// ============================================================================

/// Converts an `AnthropicMessageRequest` into a Google Gemini `generateContent` JSON body.
pub fn anthropic_to_gemini_request(req: &AnthropicMessageRequest) -> Value {
    let mut contents: Vec<Value> = Vec::new();
    let mut tool_names_by_id: HashMap<String, String> = HashMap::new();

    for msg in &req.messages {
        if msg.role == "system" {
            continue;
        }
        let role = if msg.role == "assistant" { "model" } else { "user" };
        let mut parts: Vec<Value> = Vec::new();
        for block in &msg.content {
            match block {
                ContentBlock::Text { text, .. } => {
                    if !text.is_empty() {
                        parts.push(json!({ "text": text }));
                    }
                }
                ContentBlock::Image { source } => {
                    if source.kind == "base64" {
                        if let (Some(mt), Some(data)) = (&source.media_type, &source.data) {
                            parts.push(json!({
                                "inlineData": { "mimeType": mt, "data": data }
                            }));
                        }
                    }
                }
                ContentBlock::ToolUse {
                    id,
                    name,
                    input,
                    thought_signature,
                } => {
                    tool_names_by_id.insert(id.clone(), name.clone());
                    let mut part = json!({
                        "functionCall": { "name": name, "args": input }
                    });
                    if let Some(sig) = thought_signature.as_deref().filter(|s| !s.is_empty()) {
                        part["thoughtSignature"] = json!(sig);
                    }
                    parts.push(part);
                }
                ContentBlock::ToolResult {
                    tool_use_id,
                    content,
                    ..
                } => {
                    let name = tool_names_by_id
                        .get(tool_use_id)
                        .cloned()
                        .unwrap_or_else(|| "tool".to_string());
                    parts.push(json!({
                        "functionResponse": {
                            "name": name,
                            "response": { "result": content.as_text() }
                        }
                    }));
                }
                _ => {}
            }
        }
        if !parts.is_empty() {
            contents.push(json!({ "role": role, "parts": parts }));
        }
    }

    let mut body = json!({ "contents": contents });
    if let Some(sys) = system_prompt_text(req.system.as_ref()) {
        body["systemInstruction"] = json!({ "parts": [{ "text": sys }] });
    }
    let mut gen_cfg = serde_json::Map::new();
    if let Some(max_t) = req.max_tokens {
        gen_cfg.insert("maxOutputTokens".to_string(), json!(max_t));
    }
    if let Some(temp) = req.temperature {
        gen_cfg.insert("temperature".to_string(), json!(temp));
    }
    if let Some(tp) = req.top_p {
        gen_cfg.insert("topP".to_string(), json!(tp));
    }
    if !gen_cfg.is_empty() {
        body["generationConfig"] = Value::Object(gen_cfg);
    }
    if let Some(tools) = &req.tools {
        let decls: Vec<Value> = tools
            .iter()
            .filter(|t| t.kind.as_deref().map(|k| !k.starts_with("web_search_")).unwrap_or(true))
            .map(|t| {
                json!({
                    "name": t.name,
                    "description": t.description.clone().unwrap_or_default(),
                    "parameters": t.input_schema.clone().unwrap_or_else(|| json!({ "type": "object", "properties": {} })),
                })
            })
            .collect();
        if !decls.is_empty() {
            body["tools"] = json!([{ "functionDeclarations": decls }]);
        }
    }
    body
}

/// Converts a Gemini `generateContent` JSON response into `AnthropicMessageResponse`.
pub fn gemini_to_anthropic_response(
    val: &Value,
    model_id: &str,
) -> Result<AnthropicMessageResponse> {
    let cand = val
        .get("candidates")
        .and_then(|v| v.as_array())
        .and_then(|a| a.first())
        .ok_or_else(|| UccError::Gateway {
            status: None,
            code: Some("invalid_upstream".to_string()),
            message: "Gemini response missing candidates[0]".to_string(),
        })?;
    let mut blocks = Vec::new();
    let mut had_tools = false;
    if let Some(parts) = cand
        .get("content")
        .and_then(|c| c.get("parts"))
        .and_then(|p| p.as_array())
    {
        for p in parts {
            if let Some(txt) = p.get("text").and_then(|v| v.as_str()).filter(|s| !s.is_empty()) {
                blocks.push(ContentBlock::text(txt));
            }
            if let Some(fc) = p.get("functionCall") {
                had_tools = true;
                let name = fc.get("name").and_then(|v| v.as_str()).unwrap_or("tool").to_string();
                let input = fc.get("args").cloned().unwrap_or_else(|| json!({}));
                let thought_signature = p
                    .get("thoughtSignature")
                    .and_then(|v| v.as_str())
                    .filter(|s| !s.is_empty())
                    .map(ToOwned::to_owned);
                blocks.push(ContentBlock::ToolUse {
                    id: format!("toolu_{}", uuid::Uuid::new_v4().simple()),
                    name,
                    input,
                    thought_signature,
                });
            }
        }
    }
    let um = val.get("usageMetadata").unwrap_or(&Value::Null);
    let usage = TokenUsage {
        input_tokens: um.get("promptTokenCount").and_then(|v| v.as_u64()).unwrap_or(0),
        output_tokens: um.get("candidatesTokenCount").and_then(|v| v.as_u64()).unwrap_or(0),
        ..Default::default()
    };
    let stop_reason = if had_tools {
        StopReason::ToolUse
    } else if cand.get("finishReason").and_then(|v| v.as_str()) == Some("MAX_TOKENS") {
        StopReason::MaxTokens
    } else {
        StopReason::EndTurn
    };

    Ok(AnthropicMessageResponse {
        id: format!("msg_{}", uuid::Uuid::new_v4().simple()),
        kind: "message".to_string(),
        role: "assistant".to_string(),
        model: model_id.to_string(),
        content: blocks,
        stop_reason: Some(stop_reason),
        stop_sequence: None,
        usage,
        safeguard_results: None,
        routed_via: Some(format!("google/{model_id}")),
        routing_strategy: None,
        compression_header: None,
    })
}

// ============================================================================
// Multi-Provider Dispatch with Pre-Commit Fallback
// ============================================================================

fn endpoint_for_openai_compat(candidate: &RouteCandidate) -> Result<(String, HeaderMap)> {
    let mut headers = HeaderMap::new();
    headers.insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));

    if candidate.platform == "cloudflare" {
        let (acct, tok) = split_cloudflare_credential(&candidate.secret).ok_or_else(|| {
            UccError::InvalidInput("Cloudflare key must be formatted as `account_id:api_token`".into())
        })?;
        headers.insert(
            AUTHORIZATION,
            HeaderValue::from_str(&format!("Bearer {tok}"))
                .map_err(|e| UccError::InvalidInput(e.to_string()))?,
        );
        return Ok((
            format!("https://api.cloudflare.com/client/v4/accounts/{acct}/ai/v1/chat/completions"),
            headers,
        ));
    }

    let root = candidate.base_url.trim_end_matches('/');
    let url = if root.ends_with("/chat/completions") {
        root.to_string()
    } else if root.ends_with("/v1") || root.contains("/api/gateway/") {
        format!("{root}/chat/completions")
    } else {
        format!("{root}/v1/chat/completions")
    };
    if !candidate.secret.trim().is_empty() {
        let bearer = HeaderValue::from_str(&format!("Bearer {}", candidate.secret.trim()))
            .map_err(|e| UccError::InvalidInput(e.to_string()))?;
        headers.insert(AUTHORIZATION, bearer);
    }
    Ok((url, headers))
}

fn is_anthropic_native(platform: &str) -> bool {
    matches!(platform, "anthropic" | "custom_anthropic")
}

/// Dispatches a non-streaming request directly across the built-in vault router.
fn no_candidates_error(store: &UccStore, requested_model: &str) -> UccError {
    let trimmed = requested_model.trim();
    let lower = trimmed.to_ascii_lowercase();
    let is_auto = trimmed.is_empty()
        || lower == "auto"
        || lower.starts_with("auto:")
        || lower == "default"
        || lower == "freellmapi-auto"
        || lower == "opus"
        || lower == "sonnet"
        || lower == "haiku"
        || lower == "fusion"
        || lower.starts_with("claude");

    let mut matched_providers: Vec<String> = Vec::new();
    if !is_auto {
        let colon_split = trimmed
            .split_once(':')
            .map(|(p, m)| (p.trim().to_ascii_lowercase(), m.trim().to_string()));
        let slash_split = if colon_split.is_none() {
            trimmed
                .split_once('/')
                .map(|(p, m)| (p.trim().to_ascii_lowercase(), m.trim().to_string()))
        } else {
            None
        };

        if let Ok(models) = store.list_vault_models() {
            for m in models {
                let mplat = m.platform.trim().to_ascii_lowercase();
                let matches = if let Some((ref ep, ref em)) = colon_split {
                    mplat == *ep && m.model_id.eq_ignore_ascii_case(em)
                } else if m.model_id.eq_ignore_ascii_case(trimmed) {
                    true
                } else if let Some((ref ep, ref em)) = slash_split {
                    mplat == *ep && m.model_id.eq_ignore_ascii_case(em)
                } else {
                    false
                };
                if matches && !matched_providers.contains(&mplat) {
                    matched_providers.push(mplat);
                }
            }
        }
        if matched_providers.is_empty() {
            if let Some((ep, _)) = colon_split {
                if !ep.is_empty() {
                    matched_providers.push(ep);
                }
            }
        }
    }

    let message = if !matched_providers.is_empty() {
        format!(
            "API key required for '{}' (provider: {}). Open FreeLLM Hub to add an enabled API key before sending.",
            trimmed,
            matched_providers.join(", ")
        )
    } else {
        "No enabled provider keys/models match this request. Open FreeLLM Hub to add or import keys."
            .to_string()
    };

    UccError::Gateway {
        status: Some(503),
        code: Some("no_providers".to_string()),
        message,
    }
}

pub async fn dispatch_builtin_send(
    http: &reqwest::Client,
    store: &UccStore,
    cooldowns: &CooldownTracker,
    req: &AnthropicMessageRequest,
    strategy: RoutingStrategy,
) -> Result<AnthropicMessageResponse> {
    let candidates = resolve_candidates(store, &req.model, strategy, cooldowns)?;
    if candidates.is_empty() {
        return Err(no_candidates_error(store, &req.model));
    }

    let mut scheduler = FallbackScheduler::new(candidates);
    let mut trail = Vec::new();
    let mut last_err = None;
    while let Some(candidate) = scheduler.next_candidate(cooldowns) {
        let res = send_single_candidate(http, &candidate, req).await;
        match res {
            Ok(mut resp) => {
                let total_tokens = resp
                    .usage
                    .input_tokens
                    .saturating_add(resp.usage.output_tokens);
                if total_tokens > 0 {
                    let _ = store.record_model_monthly_usage(
                        &candidate.platform,
                        &candidate.model_id,
                        None,
                        total_tokens,
                    );
                }
                if !trail.is_empty() {
                    resp.routing_strategy = Some(format!("{strategy:?}").to_ascii_lowercase());
                }
                return Ok(resp);
            }
            Err(err) => {
                if record_fallback_failure(cooldowns, &candidate, &err, &mut trail) {
                    last_err = Some(err);
                    continue;
                }
                return Err(err);
            }
        }
    }
    Err(last_err.unwrap_or_else(|| UccError::Gateway {
        status: Some(503),
        code: Some("exhausted".to_string()),
        message: "All built-in provider candidates failed".to_string(),
    }))
}

async fn send_single_candidate(
    http: &reqwest::Client,
    candidate: &RouteCandidate,
    req: &AnthropicMessageRequest,
) -> Result<AnthropicMessageResponse> {
    if is_anthropic_native(&candidate.platform) {
        let root = normalize_anthropic_base_url(&candidate.base_url);
        let url = format!("{root}/v1/messages");
        let mut body = req.clone();
        body.model = candidate.model_id.clone();
        body.stream = false;
        let resp = http
            .post(&url)
            .header(CONTENT_TYPE, "application/json")
            .header("anthropic-version", ANTHROPIC_VERSION)
            .header("x-api-key", candidate.secret.trim())
            .header(AUTHORIZATION, format!("Bearer {}", candidate.secret.trim()))
            .timeout(Duration::from_secs(120))
            .json(&body)
            .send()
            .await
            .map_err(|e| UccError::Gateway {
                status: None,
                code: Some("transport".to_string()),
                message: format!("{url}: {e}"),
            })?;
        let status = resp.status().as_u16();
        let text = resp.text().await.unwrap_or_default();
        if !(200..300).contains(&status) {
            let (code, msg) = parse_api_error_body(&text, status);
            return Err(http_status_error(status, code.as_deref(), msg));
        }
        let mut parsed: AnthropicMessageResponse = serde_json::from_str(&text)?;
        parsed.routed_via = Some(format!("{}/{}", candidate.platform, candidate.model_id));
        return Ok(parsed);
    }

    if candidate.platform == "google" {
        let root = candidate.base_url.trim_end_matches('/');
        let url = format!("{root}/v1beta/models/{}:generateContent", candidate.model_id);
        let body = anthropic_to_gemini_request(req);
        let resp = http
            .post(&url)
            .header(CONTENT_TYPE, "application/json")
            .header("x-goog-api-key", candidate.secret.trim())
            .timeout(Duration::from_secs(120))
            .json(&body)
            .send()
            .await
            .map_err(|e| UccError::Gateway {
                status: None,
                code: Some("transport".to_string()),
                message: format!("Gemini request failed: {e}"),
            })?;
        let status = resp.status().as_u16();
        let text = resp.text().await.unwrap_or_default();
        if !(200..300).contains(&status) {
            let (code, msg) = parse_api_error_body(&text, status);
            return Err(http_status_error(status, code.as_deref(), msg));
        }
        let val: Value = serde_json::from_str(&text)?;
        return gemini_to_anthropic_response(&val, &candidate.model_id);
    }

    let (url, headers) = endpoint_for_openai_compat(candidate)?;
    let body = anthropic_to_openai_request(req, &candidate.model_id, false);
    let resp = http
        .post(&url)
        .headers(headers)
        .timeout(Duration::from_secs(120))
        .json(&body)
        .send()
        .await
        .map_err(|e| UccError::Gateway {
            status: None,
            code: Some("transport".to_string()),
            message: format!("{url}: {e}"),
        })?;
    let status = resp.status().as_u16();
    let text = resp.text().await.unwrap_or_default();
    if !(200..300).contains(&status) {
        let (code, msg) = parse_api_error_body(&text, status);
        return Err(http_status_error(status, code.as_deref(), msg));
    }
    let val: Value = serde_json::from_str(&text)?;
    openai_to_anthropic_response(&val, &candidate.model_id, &candidate.platform)
}

/// Dispatches a streaming request directly across the built-in vault router, translating
/// upstream SSE chunks into canonical `AnthropicStreamEvent`s with pre-commit fallback.
pub async fn dispatch_builtin_stream(
    http: &reqwest::Client,
    store: &UccStore,
    cooldowns: &CooldownTracker,
    req: &AnthropicMessageRequest,
    strategy: RoutingStrategy,
    mut on_meta: impl FnMut(StreamMetaHeaders) + Send,
    mut on_event: impl FnMut(AnthropicStreamEvent) + Send,
) -> Result<StreamMetaHeaders> {
    let candidates = resolve_candidates(store, &req.model, strategy, cooldowns)?;
    if candidates.is_empty() {
        return Err(no_candidates_error(store, &req.model));
    }

    let mut scheduler = FallbackScheduler::new(candidates);
    let mut trail: Vec<String> = Vec::new();
    let mut last_err: Option<UccError> = None;

    while let Some(candidate) = scheduler.next_candidate(cooldowns) {
        let meta = StreamMetaHeaders {
            routed_via: Some(format!("{}/{}", candidate.platform, candidate.model_id)),
            routing_strategy: Some(format!("{strategy:?}").to_ascii_lowercase()),
            compression: None,
            fallback_trail: (!trail.is_empty()).then(|| trail.join("->")),
            rate_limit_remaining: None,
        };

        let mut usage_tracker = StreamUsageTracker::default();
        let result = {
            let mut tracking_on_event = |ev: AnthropicStreamEvent| {
                usage_tracker.observe(&ev);
                on_event(ev);
            };
            stream_single_candidate(
                http,
                &candidate,
                req,
                &meta,
                &mut on_meta,
                &mut tracking_on_event,
            )
            .await
        };

        match result {
            Ok(_) => {
                let total_tokens = usage_tracker.total();
                if total_tokens > 0 {
                    let _ = store.record_model_monthly_usage(
                        &candidate.platform,
                        &candidate.model_id,
                        None,
                        total_tokens,
                    );
                }
                return Ok(meta);
            }
            Err((err, committed)) => {
                if !committed && record_fallback_failure(cooldowns, &candidate, &err, &mut trail) {
                    last_err = Some(err);
                    continue;
                }
                return Err(err);
            }
        }
    }

    Err(last_err.unwrap_or_else(|| UccError::Gateway {
        status: Some(503),
        code: Some("exhausted".to_string()),
        message: "All built-in provider candidates failed".to_string(),
    }))
}

async fn stream_single_candidate(
    http: &reqwest::Client,
    candidate: &RouteCandidate,
    req: &AnthropicMessageRequest,
    meta: &StreamMetaHeaders,
    on_meta: &mut (impl FnMut(StreamMetaHeaders) + Send),
    on_event: &mut (impl FnMut(AnthropicStreamEvent) + Send),
) -> std::result::Result<(), (UccError, bool)> {
    if is_anthropic_native(&candidate.platform) {
        let root = normalize_anthropic_base_url(&candidate.base_url);
        let url = format!("{root}/v1/messages");
        let mut body = req.clone();
        body.model = candidate.model_id.clone();
        body.stream = true;
        let resp = http
            .post(&url)
            .header(CONTENT_TYPE, "application/json")
            .header(ACCEPT, "text/event-stream")
            .header("anthropic-version", ANTHROPIC_VERSION)
            .header("x-api-key", candidate.secret.trim())
            .header(AUTHORIZATION, format!("Bearer {}", candidate.secret.trim()))
            .timeout(Duration::from_secs(180))
            .json(&body)
            .send()
            .await
            .map_err(|e| (UccError::Gateway { status: None, code: Some("transport".into()), message: format!("{url}: {e}") }, false))?;
        let status = resp.status().as_u16();
        if !(200..300).contains(&status) {
            let text = resp.text().await.unwrap_or_default();
            let (code, msg) = parse_api_error_body(&text, status);
            return Err((http_status_error(status, code.as_deref(), msg), false));
        }
        on_meta(meta.clone());
        let mut parser = SseFrameParser::new();
        let mut stream = resp.bytes_stream();
        let mut committed = false;
        while let Some(chunk_res) = stream.next().await {
            let bytes = chunk_res.map_err(|e| (UccError::Gateway { status: None, code: Some("transport".into()), message: e.to_string() }, committed))?;
            let chunk = String::from_utf8_lossy(&bytes);
            for frame in parser.push_str(&chunk) {
                if let Ok(Some(ev)) = parse_anthropic_sse_frame(&frame) {
                    if !matches!(ev, AnthropicStreamEvent::Ping) {
                        committed = true;
                    }
                    on_event(ev);
                }
            }
        }
        for frame in parser.finish() {
            if let Ok(Some(ev)) = parse_anthropic_sse_frame(&frame) {
                on_event(ev);
            }
        }
        return Ok(());
    }

    if candidate.platform == "google" {
        let root = candidate.base_url.trim_end_matches('/');
        let url = format!("{root}/v1beta/models/{}:streamGenerateContent?alt=sse", candidate.model_id);
        let body = anthropic_to_gemini_request(req);
        let resp = http
            .post(&url)
            .header(CONTENT_TYPE, "application/json")
            .header(ACCEPT, "text/event-stream")
            .header("x-goog-api-key", candidate.secret.trim())
            .timeout(Duration::from_secs(180))
            .json(&body)
            .send()
            .await
            .map_err(|e| (UccError::Gateway { status: None, code: Some("transport".into()), message: format!("Gemini stream failed: {e}") }, false))?;
        let status = resp.status().as_u16();
        if !(200..300).contains(&status) {
            let text = resp.text().await.unwrap_or_default();
            let (code, msg) = parse_api_error_body(&text, status);
            return Err((http_status_error(status, code.as_deref(), msg), false));
        }
        let mut parser = SseFrameParser::new();
        let mut stream = resp.bytes_stream();
        let mut committed = false;
        let mut meta_sent = false;
        let mut next_idx = 0usize;
        let mut text_idx: Option<usize> = None;
        let mut had_tools = false;
        let mut usage = TokenUsage::default();
        while let Some(chunk_res) = stream.next().await {
            let bytes = chunk_res.map_err(|e| (UccError::Gateway { status: None, code: Some("transport".into()), message: e.to_string() }, committed))?;
            let chunk = String::from_utf8_lossy(&bytes);
            for frame in parser.push_str(&chunk) {
                let Ok(val) = serde_json::from_str::<Value>(frame.data.trim()) else {
                    continue;
                };
                if let Some(um) = val.get("usageMetadata") {
                    usage.input_tokens = um.get("promptTokenCount").and_then(|v| v.as_u64()).unwrap_or(usage.input_tokens);
                    usage.output_tokens = um.get("candidatesTokenCount").and_then(|v| v.as_u64()).unwrap_or(usage.output_tokens);
                }
                let Some(parts) = val.get("candidates").and_then(|v| v.as_array()).and_then(|a| a.first()).and_then(|c| c.get("content")).and_then(|c| c.get("parts")).and_then(|p| p.as_array()) else {
                    continue;
                };
                if !committed {
                    committed = true;
                    if !meta_sent {
                        meta_sent = true;
                        on_meta(meta.clone());
                    }
                    on_event(AnthropicStreamEvent::MessageStart {
                        message: json!({
                            "id": format!("msg_{}", uuid::Uuid::new_v4().simple()),
                            "type": "message",
                            "role": "assistant",
                            "model": candidate.model_id,
                            "content": [],
                            "usage": { "input_tokens": usage.input_tokens, "output_tokens": 0 }
                        }),
                    });
                }
                for p in parts {
                    if let Some(t) = p.get("text").and_then(|v| v.as_str()).filter(|s| !s.is_empty()) {
                        let idx = *text_idx.get_or_insert_with(|| {
                            let i = next_idx;
                            next_idx += 1;
                            on_event(AnthropicStreamEvent::ContentBlockStart {
                                index: i,
                                content_block: ContentBlockStub::Text { text: String::new() },
                            });
                            i
                        });
                        on_event(AnthropicStreamEvent::ContentBlockDelta {
                            index: idx,
                            delta: ContentDelta::TextDelta { text: t.to_string() },
                        });
                    }
                    if let Some(fc) = p.get("functionCall") {
                        had_tools = true;
                        if let Some(ti) = text_idx.take() {
                            on_event(AnthropicStreamEvent::ContentBlockStop { index: ti });
                        }
                        let i = next_idx;
                        next_idx += 1;
                        let name = fc.get("name").and_then(|v| v.as_str()).unwrap_or("tool").to_string();
                        let args = fc.get("args").cloned().unwrap_or_else(|| json!({}));
                        let thought_signature = p
                            .get("thoughtSignature")
                            .and_then(|v| v.as_str())
                            .filter(|s| !s.is_empty())
                            .map(ToOwned::to_owned);
                        on_event(AnthropicStreamEvent::ContentBlockStart {
                            index: i,
                            content_block: ContentBlockStub::ToolUse {
                                id: format!("toolu_{}", uuid::Uuid::new_v4().simple()),
                                name,
                                input: json!({}),
                                thought_signature,
                            },
                        });
                        on_event(AnthropicStreamEvent::ContentBlockDelta {
                            index: i,
                            delta: ContentDelta::InputJsonDelta {
                                partial_json: serde_json::to_string(&args).unwrap_or_else(|_| "{}".to_string()),
                            },
                        });
                        on_event(AnthropicStreamEvent::ContentBlockStop { index: i });
                    }
                }
            }
        }
        if !committed {
            return Err((
                UccError::Gateway {
                    status: Some(502),
                    code: Some("empty_stream".into()),
                    message: "Upstream closed stream without emitting content".into(),
                },
                false,
            ));
        }
        if let Some(ti) = text_idx.take() {
            on_event(AnthropicStreamEvent::ContentBlockStop { index: ti });
        }
        on_event(AnthropicStreamEvent::MessageDelta {
            delta: MessageDeltaPayload {
                stop_reason: Some(if had_tools { StopReason::ToolUse } else { StopReason::EndTurn }),
                stop_sequence: None,
                safeguard_results: None,
            },
            usage: Some(usage),
        });
        on_event(AnthropicStreamEvent::MessageStop);
        return Ok(());
    }

    // OpenAI-compatible streaming
    let (url, mut headers) = endpoint_for_openai_compat(candidate).map_err(|e| (e, false))?;
    headers.insert(ACCEPT, HeaderValue::from_static("text/event-stream"));
    let body = anthropic_to_openai_request(req, &candidate.model_id, true);
    let resp = http
        .post(&url)
        .headers(headers)
        .timeout(Duration::from_secs(180))
        .json(&body)
        .send()
        .await
        .map_err(|e| (UccError::Gateway { status: None, code: Some("transport".into()), message: format!("{url}: {e}") }, false))?;
    let status = resp.status().as_u16();
    if !(200..300).contains(&status) {
        let text = resp.text().await.unwrap_or_default();
        let (code, msg) = parse_api_error_body(&text, status);
        return Err((http_status_error(status, code.as_deref(), msg), false));
    }
    let mut parser = SseFrameParser::new();
    let mut translator = OpenAiSseTranslator::new(&candidate.model_id);
    let mut stream = resp.bytes_stream();
    let mut committed = false;
    let mut meta_sent = false;

    let parse_in_stream_error = |val: &Value| -> Option<UccError> {
        let err = val.get("error").filter(|e| !e.is_null())?;
        let code_opt = err.get("code").and_then(|v| {
            v.as_str()
                .map(ToOwned::to_owned)
                .or_else(|| v.as_u64().map(|n| n.to_string()))
        });
        let err_status = code_opt
            .as_deref()
            .and_then(|s| s.parse::<u16>().ok())
            .filter(|n| (400..=599).contains(n))
            .unwrap_or(502);
        let msg = err
            .get("message")
            .and_then(|v| v.as_str())
            .or_else(|| err.as_str())
            .unwrap_or("Upstream SSE error")
            .to_string();
        Some(http_status_error(err_status, code_opt.as_deref(), msg))
    };

    while let Some(chunk_res) = stream.next().await {
        let bytes = chunk_res.map_err(|e| (UccError::Gateway { status: None, code: Some("transport".into()), message: e.to_string() }, committed))?;
        let chunk = String::from_utf8_lossy(&bytes);
        for frame in parser.push_str(&chunk) {
            let trimmed = frame.data.trim();
            if trimmed.is_empty() || trimmed == "[DONE]" {
                continue;
            }
            if let Ok(val) = serde_json::from_str::<Value>(trimmed) {
                if !committed {
                    if let Some(err) = parse_in_stream_error(&val) {
                        return Err((err, false));
                    }
                }
                for ev in translator.push_json(&val) {
                    if !meta_sent {
                        meta_sent = true;
                        on_meta(meta.clone());
                    }
                    committed = true;
                    on_event(ev);
                }
            }
        }
    }
    for frame in parser.finish() {
        let trimmed = frame.data.trim();
        if trimmed.is_empty() || trimmed == "[DONE]" {
            continue;
        }
        if let Ok(val) = serde_json::from_str::<Value>(trimmed) {
            if !committed {
                if let Some(err) = parse_in_stream_error(&val) {
                    return Err((err, false));
                }
            }
            for ev in translator.push_json(&val) {
                if !meta_sent {
                    meta_sent = true;
                    on_meta(meta.clone());
                }
                committed = true;
                on_event(ev);
            }
        }
    }
    if !committed {
        return Err((
            UccError::Gateway {
                status: Some(502),
                code: Some("empty_stream".into()),
                message: "Upstream closed stream without emitting content".into(),
            },
            false,
        ));
    }
    for ev in translator.finish() {
        on_event(ev);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use ucc_core::{AnthropicMessage, AnthropicToolDef, UpsertVaultKeyRequest, VaultModelInput};

    #[test]
    fn translates_anthropic_and_openai_messages_tools_and_sse() {
        let req = AnthropicMessageRequest {
            model: "auto".into(),
            max_tokens: Some(512),
            messages: vec![
                AnthropicMessage {
                    role: "user".into(),
                    content: vec![ContentBlock::text("Read foo.rs")],
                },
                AnthropicMessage {
                    role: "assistant".into(),
                    content: vec![ContentBlock::ToolUse {
                        id: "tu_1".into(),
                        name: "Read".into(),
                        input: json!({ "file_path": "foo.rs" }),
                        thought_signature: None,
                    }],
                },
                AnthropicMessage {
                    role: "user".into(),
                    content: vec![ContentBlock::tool_result_text("tu_1", "fn main() {}", false)],
                },
            ],
            system: Some(SystemPrompt::Text("Be concise.".into())),
            temperature: Some(0.2),
            top_p: None,
            top_k: None,
            stream: true,
            stop_sequences: None,
            tools: Some(vec![AnthropicToolDef {
                kind: None,
                name: "Read".into(),
                description: Some("Read file".into()),
                input_schema: Some(json!({ "type": "object" })),
                max_uses: None,
                allowed_domains: None,
                blocked_domains: None,
            }]),
            tool_choice: Some(AnthropicToolChoice::Auto {
                disable_parallel_tool_use: None,
            }),
            thinking: None,
            safeguards: None,
        };
        let oa = anthropic_to_openai_request(&req, "llama-3.3", true);
        assert_eq!(oa["model"], "llama-3.3");
        assert_eq!(oa["messages"][0]["role"], "system");
        assert_eq!(oa["messages"][2]["tool_calls"][0]["function"]["name"], "Read");
        assert_eq!(oa["messages"][3]["role"], "tool");
        assert_eq!(oa["tools"][0]["function"]["name"], "Read");

        let mut tr = OpenAiSseTranslator::new("llama-3.3");
        let e1 = tr.push_json(&json!({ "choices": [{ "delta": { "content": "Hi " } }] }));
        assert!(matches!(e1[0], AnthropicStreamEvent::MessageStart { .. }));
        assert!(matches!(e1[1], AnthropicStreamEvent::ContentBlockStart { .. }));
        assert!(matches!(e1[2], AnthropicStreamEvent::ContentBlockDelta { .. }));
        let e2 = tr.push_json(&json!({
            "choices": [{ "delta": { "tool_calls": [{ "index": 0, "id": "c1", "function": { "name": "Read", "arguments": "{\"a\":" } }] } }]
        }));
        assert!(e2.iter().any(|e| matches!(e, AnthropicStreamEvent::ContentBlockStart { content_block: ContentBlockStub::ToolUse { .. }, .. })));
        let e3 = tr.finish();
        assert!(e3.iter().any(|e| matches!(e, AnthropicStreamEvent::MessageStop)));
    }

    #[test]
    fn translates_gemini_request_and_response() {
        let req = AnthropicMessageRequest {
            model: "gemini-2.5-flash".into(),
            max_tokens: Some(256),
            messages: vec![AnthropicMessage {
                role: "user".into(),
                content: vec![ContentBlock::text("Hello Gemini")],
            }],
            system: Some(SystemPrompt::Text("System".into())),
            temperature: None,
            top_p: None,
            top_k: None,
            stream: false,
            stop_sequences: None,
            tools: None,
            tool_choice: None,
            thinking: None,
            safeguards: None,
        };
        let gem = anthropic_to_gemini_request(&req);
        assert_eq!(gem["systemInstruction"]["parts"][0]["text"], "System");
        assert_eq!(gem["contents"][0]["parts"][0]["text"], "Hello Gemini");

        let resp = gemini_to_anthropic_response(
            &json!({
                "candidates": [{ "content": { "parts": [{ "text": "Hi!" }] }, "finishReason": "STOP" }],
                "usageMetadata": { "promptTokenCount": 5, "candidatesTokenCount": 2 }
            }),
            "gemini-2.5-flash",
        )
        .unwrap();
        assert_eq!(resp.usage.input_tokens, 5);
        assert_eq!(resp.usage.output_tokens, 2);
        assert_eq!(resp.routed_via.as_deref(), Some("google/gemini-2.5-flash"));
    }

    #[tokio::test]
    async fn router_falls_back_on_429_and_marks_cooldown() {
        use http_body_util::Full;
        use hyper::body::Bytes;
        use hyper::server::conn::http1;
        use hyper::service::service_fn;
        use hyper::{Response, StatusCode};
        use hyper_util::rt::TokioIo;
        use tokio::net::TcpListener;

        let bad_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let bad_addr = bad_listener.local_addr().unwrap();
        tokio::spawn(async move {
            if let Ok((stream, _)) = bad_listener.accept().await {
                let _ = http1::Builder::new()
                    .serve_connection(
                        TokioIo::new(stream),
                        service_fn(|_| async {
                            Ok::<_, std::convert::Infallible>(
                                Response::builder()
                                    .status(StatusCode::TOO_MANY_REQUESTS)
                                    .body(Full::new(Bytes::from(r#"{"error":{"message":"rate limited"}}"#)))
                                    .unwrap(),
                            )
                        }),
                    )
                    .await;
            }
        });

        let ok_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let ok_addr = ok_listener.local_addr().unwrap();
        tokio::spawn(async move {
            if let Ok((stream, _)) = ok_listener.accept().await {
                let _ = http1::Builder::new()
                    .serve_connection(
                        TokioIo::new(stream),
                        service_fn(|_| async {
                            Ok::<_, std::convert::Infallible>(
                                Response::builder()
                                    .status(StatusCode::OK)
                                    .header("content-type", "application/json")
                                    .body(Full::new(Bytes::from(
                                        r#"{"choices":[{"message":{"role":"assistant","content":"fallback worked"},"finish_reason":"stop"}],"usage":{"prompt_tokens":3,"completion_tokens":2}}"#,
                                    )))
                                    .unwrap(),
                            )
                        }),
                    )
                    .await;
            }
        });

        let store = UccStore::open_in_memory().unwrap();
        let k1 = store
            .upsert_vault_key(UpsertVaultKeyRequest {
                id: None,
                platform: "groq".into(),
                label: Some("bad".into()),
                api_key: Some("k1".into()),
                base_url: Some(format!("http://{bad_addr}/v1")),
                enabled: Some(true),
                priority: Some(1),
            })
            .unwrap();
        store
            .upsert_vault_key(UpsertVaultKeyRequest {
                id: None,
                platform: "openrouter".into(),
                label: Some("good".into()),
                api_key: Some("k2".into()),
                base_url: Some(format!("http://{ok_addr}/v1")),
                enabled: Some(true),
                priority: Some(2),
            })
            .unwrap();
        store
            .upsert_vault_models(&[
                VaultModelInput {
                    platform: "groq".into(),
                    model_id: "m1".into(),
                    display_name: "M1".into(),
                    context_window: None,
                    supports_vision: false,
                    supports_tools: true,
                    supports_thinking: false,
                    intelligence_rank: 10,
                    speed_rank: 10,
                    enabled: true,
                    priority: 1,
                    source: "custom".into(),
                    ..Default::default()
                },
                VaultModelInput {
                    platform: "openrouter".into(),
                    model_id: "m2".into(),
                    display_name: "M2".into(),
                    context_window: None,
                    supports_vision: false,
                    supports_tools: true,
                    supports_thinking: false,
                    intelligence_rank: 20,
                    speed_rank: 20,
                    enabled: true,
                    priority: 2,
                    source: "custom".into(),
                    ..Default::default()
                },
            ])
            .unwrap();

        let cooldowns = CooldownTracker::new();
        let http = reqwest::Client::new();
        let req = AnthropicMessageRequest {
            model: "auto".into(),
            max_tokens: Some(64),
            messages: vec![AnthropicMessage {
                role: "user".into(),
                content: vec![ContentBlock::text("hi")],
            }],
            system: None,
            temperature: None,
            top_p: None,
            top_k: None,
            stream: false,
            stop_sequences: None,
            tools: None,
            tool_choice: None,
            thinking: None,
            safeguards: None,
        };
        let resp = dispatch_builtin_send(&http, &store, &cooldowns, &req, RoutingStrategy::Priority)
            .await
            .unwrap();
        assert_eq!(resp.routed_via.as_deref(), Some("openrouter/m2"));
        assert!(!cooldowns.is_cooling(&k1.id));
        assert!(cooldowns.is_cooling(&model_cooldown_key(&k1.id, "m1")));

        // Verify monthly usage was recorded automatically for openrouter/m2 (3 + 2 = 5 tokens).
        let usage_rows = store.list_model_monthly_usage(None).unwrap();
        assert_eq!(usage_rows.len(), 1);
        assert_eq!(usage_rows[0].0, "openrouter");
        assert_eq!(usage_rows[0].1, "m2");
        assert_eq!(usage_rows[0].2, 5);
    }

    #[test]
    fn resolve_candidates_supports_aliases_tiers_aihorde_exclusion_and_slash_prefix() {
        let store = UccStore::open_in_memory().unwrap();
        store
            .upsert_vault_key(UpsertVaultKeyRequest {
                id: None,
                platform: "mistral".into(),
                label: Some("m1".into()),
                api_key: Some("mk".into()),
                base_url: None,
                enabled: Some(true),
                priority: Some(2),
            })
            .unwrap();
        store
            .upsert_vault_key(UpsertVaultKeyRequest {
                id: None,
                platform: "groq".into(),
                label: Some("g1".into()),
                api_key: Some("gk".into()),
                base_url: None,
                enabled: Some(true),
                priority: Some(1),
            })
            .unwrap();
        store
            .upsert_vault_models(&[
                VaultModelInput {
                    platform: "mistral".into(),
                    model_id: "codestral-latest".into(),
                    display_name: "Codestral".into(),
                    intelligence_rank: 5,
                    speed_rank: 30,
                    priority: 20,
                    ..Default::default()
                },
                VaultModelInput {
                    platform: "groq".into(),
                    model_id: "llama-fast".into(),
                    display_name: "Llama Fast".into(),
                    intelligence_rank: 25,
                    speed_rank: 2,
                    priority: 10,
                    ..Default::default()
                },
                VaultModelInput {
                    platform: "aihorde".into(),
                    model_id: "aphrodite/mythomax".into(),
                    display_name: "AI Horde".into(),
                    intelligence_rank: 1,
                    speed_rank: 1,
                    priority: 1,
                    ..Default::default()
                },
            ])
            .unwrap();

        let cooldowns = CooldownTracker::new();

        for alias in ["auto", "opus", "sonnet", "haiku", "fusion"] {
            let cands = resolve_candidates(&store, alias, RoutingStrategy::Priority, &cooldowns).unwrap();
            assert!(!cands.is_empty(), "alias `{alias}` returned 0 candidates");
            assert!(
                cands.iter().all(|c| c.platform != "aihorde"),
                "alias `{alias}` must exclude aihorde"
            );
        }

        // opus & fusion pick smartest (codestral, intel=5); haiku picks fastest (llama-fast, speed=2).
        let opus = resolve_candidates(&store, "opus", RoutingStrategy::Priority, &cooldowns).unwrap();
        assert_eq!(opus[0].model_id, "codestral-latest");
        let fusion = resolve_candidates(&store, "fusion", RoutingStrategy::Priority, &cooldowns).unwrap();
        assert_eq!(fusion[0].model_id, "codestral-latest");
        let haiku = resolve_candidates(&store, "haiku", RoutingStrategy::Priority, &cooldowns).unwrap();
        assert_eq!(haiku[0].model_id, "llama-fast");

        // Explicit aihorde: still works.
        let horde = resolve_candidates(&store, "aihorde:aphrodite/mythomax", RoutingStrategy::Priority, &cooldowns).unwrap();
        assert_eq!(horde.len(), 1);
        assert_eq!(horde[0].platform, "aihorde");

        // platform/model slash prefix fallback.
        let slash = resolve_candidates(&store, "mistral/codestral-latest", RoutingStrategy::Priority, &cooldowns).unwrap();
        assert_eq!(slash.len(), 1);
        assert_eq!(slash[0].platform, "mistral");
        assert_eq!(slash[0].model_id, "codestral-latest");
    }

    #[test]
    fn compute_monthly_token_budget_scales_keys_clamps_remaining_and_counts_unpublished() {
        let store = UccStore::open_in_memory().unwrap();
        // 2 enabled healthy groq keys + 1 error groq key (should not count).
        for (lbl, st) in [("k1", "healthy"), ("k2", "untested"), ("k3", "error")] {
            let saved = store
                .upsert_vault_key(UpsertVaultKeyRequest {
                    id: None,
                    platform: "groq".into(),
                    label: Some(lbl.into()),
                    api_key: Some(format!("secret-{lbl}")),
                    base_url: None,
                    enabled: Some(true),
                    priority: Some(1),
                })
                .unwrap();
            store.update_vault_key_status(&saved.id, st, None).unwrap();
        }
        // Explicitly add & disable kilo key so virtual keyless kilo is NOT counted.
        store
            .upsert_vault_key(UpsertVaultKeyRequest {
                id: None,
                platform: "kilo".into(),
                label: Some("disabled".into()),
                api_key: None,
                base_url: None,
                enabled: Some(false),
                priority: Some(99),
            })
            .unwrap();

        store
            .upsert_vault_models(&[
                VaultModelInput {
                    platform: "groq".into(),
                    model_id: "smart-model".into(),
                    display_name: "Smart".into(),
                    intelligence_rank: 5,
                    monthly_token_budget: Some("~10M".into()),
                    ..Default::default()
                },
                VaultModelInput {
                    platform: "groq".into(),
                    model_id: "derived-model".into(),
                    display_name: "Derived".into(),
                    intelligence_rank: 15,
                    tpd_limit: Some(500_000), // 15M/key -> 30M with 2 keys
                    ..Default::default()
                },
                VaultModelInput {
                    platform: "groq".into(),
                    model_id: "unpub-model".into(),
                    display_name: "Unpublished".into(),
                    intelligence_rank: 30,
                    monthly_token_budget: Some("promo (trial)".into()),
                    ..Default::default()
                },
                VaultModelInput {
                    platform: "ovh".into(),
                    model_id: "ovh-keyless".into(),
                    display_name: "OVH Keyless".into(),
                    intelligence_rank: 10,
                    monthly_token_budget: Some("~5M".into()),
                    ..Default::default()
                },
                VaultModelInput {
                    platform: "kilo".into(),
                    model_id: "kilo-disabled".into(),
                    display_name: "Kilo Disabled".into(),
                    intelligence_rank: 2,
                    monthly_token_budget: Some("~3M".into()),
                    ..Default::default()
                },
            ])
            .unwrap();

        // Record over-budget usage on smart-model (25M used vs 20M budget -> remaining clamped to 0),
        // plus 2M used on unpublished model (included in all_models_used, NOT in clamped used).
        store.record_model_monthly_usage("groq", "smart-model", None, 25_000_000).unwrap();
        store.record_model_monthly_usage("groq", "derived-model", None, 5_000_000).unwrap();
        store.record_model_monthly_usage("groq", "unpub-model", None, 2_000_000).unwrap();

        let summary = compute_monthly_token_budget(&store).unwrap();
        assert_eq!(summary.active_model_count, 4); // kilo excluded
        assert_eq!(summary.active_key_count, 3); // 2 groq + 1 virtual ovh
        assert_eq!(summary.unpublished_count, 1);

        // total_budget = 20M (groq smart) + 30M (groq derived) + 5M (ovh) = 55M
        assert_eq!(summary.total_budget, 55_000_000);
        // remaining = 0 (smart clamped) + 25M (derived) + 5M (ovh) = 30M
        assert_eq!(summary.remaining, 30_000_000);
        // used = total_budget - remaining = 25M
        assert_eq!(summary.used, 25_000_000);
        // all_models_used = 25M + 5M + 2M = 32M
        assert_eq!(summary.all_models_used, 32_000_000);

        // Sorted by intelligence_rank ASC: smart (5), ovh-keyless (10), derived (15), unpub (30).
        let ids: Vec<&str> = summary.models.iter().map(|m| m.model_id.as_str()).collect();
        assert_eq!(ids, vec!["smart-model", "ovh-keyless", "derived-model", "unpub-model"]);
        assert!(summary.models[2].monthly_token_budget_derived);

        // Platforms sorted by budget DESC: groq (50M), ovh (5M).
        assert_eq!(summary.platforms.len(), 2);
        assert_eq!(summary.platforms[0].platform, "groq");
        assert_eq!(summary.platforms[0].budget, 50_000_000);
        assert_eq!(summary.platforms[0].key_count, 2);
        assert_eq!(summary.platforms[1].platform, "ovh");
        assert_eq!(summary.platforms[1].budget, 5_000_000);
    }

    async fn spawn_mock_http_server(
        handler: impl Fn(String) -> (u16, &'static str, String) + Send + Sync + 'static,
    ) -> (std::net::SocketAddr, Arc<std::sync::atomic::AtomicUsize>) {
        use http_body_util::{BodyExt, Full};
        use hyper::body::Bytes;
        use hyper::server::conn::http1;
        use hyper::service::service_fn;
        use hyper::Response;
        use hyper_util::rt::TokioIo;
        use std::sync::atomic::{AtomicUsize, Ordering};
        use tokio::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let hits = Arc::new(AtomicUsize::new(0));
        let hits_clone = hits.clone();
        let handler = Arc::new(handler);

        tokio::spawn(async move {
            loop {
                let Ok((stream, _)) = listener.accept().await else {
                    break;
                };
                let hits_inner = hits_clone.clone();
                let handler_inner = handler.clone();
                tokio::spawn(async move {
                    let _ = http1::Builder::new()
                        .serve_connection(
                            TokioIo::new(stream),
                            service_fn(move |req| {
                                let hits_req = hits_inner.clone();
                                let handler_req = handler_inner.clone();
                                async move {
                                    hits_req.fetch_add(1, Ordering::SeqCst);
                                    let body_bytes = req
                                        .collect()
                                        .await
                                        .map(|c| c.to_bytes())
                                        .unwrap_or_default();
                                    let body_str = String::from_utf8_lossy(&body_bytes).to_string();
                                    let (code, ct, resp_body) = handler_req(body_str);
                                    Ok::<_, std::convert::Infallible>(
                                        Response::builder()
                                            .status(code)
                                            .header("content-type", ct)
                                            .body(Full::new(Bytes::from(resp_body)))
                                            .unwrap(),
                                    )
                                }
                            }),
                        )
                        .await;
                });
            }
        });
        (addr, hits)
    }

    fn simple_req(stream: bool) -> AnthropicMessageRequest {
        AnthropicMessageRequest {
            model: "auto".into(),
            max_tokens: Some(64),
            messages: vec![AnthropicMessage {
                role: "user".into(),
                content: vec![ContentBlock::text("hi")],
            }],
            system: None,
            temperature: None,
            top_p: None,
            top_k: None,
            stream,
            stop_sequences: None,
            tools: None,
            tool_choice: None,
            thinking: None,
            safeguards: None,
        }
    }

    #[tokio::test]
    async fn router_falls_back_on_402_and_cools_entire_key_for_send_and_stream() {
        use std::sync::atomic::Ordering;

        let (mistral_addr, mistral_hits) = spawn_mock_http_server(|_| {
            (
                402,
                "application/json",
                r#"{"error":{"message":"You need a subscription to access this API."}}"#.to_string(),
            )
        })
        .await;
        let (groq_addr, groq_hits) = spawn_mock_http_server(|body| {
            if body.contains(r#""stream":true"#) {
                (
                    200,
                    "text/event-stream",
                    "data: {\"choices\":[{\"delta\":{\"content\":\"groq stream ok\"},\"finish_reason\":\"stop\"}]}\n\ndata: [DONE]\n\n".to_string(),
                )
            } else {
                (
                    200,
                    "application/json",
                    r#"{"choices":[{"message":{"role":"assistant","content":"groq send ok"},"finish_reason":"stop"}],"usage":{"prompt_tokens":2,"completion_tokens":3}}"#.to_string(),
                )
            }
        })
        .await;

        let store = UccStore::open_in_memory().unwrap();
        let mistral_key = store
            .upsert_vault_key(UpsertVaultKeyRequest {
                id: None,
                platform: "mistral".into(),
                label: Some("m-sub".into()),
                api_key: Some("mk".into()),
                base_url: Some(format!("http://{mistral_addr}/v1")),
                enabled: Some(true),
                priority: Some(1),
            })
            .unwrap();
        store
            .upsert_vault_key(UpsertVaultKeyRequest {
                id: None,
                platform: "groq".into(),
                label: Some("g-ok".into()),
                api_key: Some("gk".into()),
                base_url: Some(format!("http://{groq_addr}/v1")),
                enabled: Some(true),
                priority: Some(2),
            })
            .unwrap();
        store
            .upsert_vault_models(&[
                VaultModelInput {
                    platform: "mistral".into(),
                    model_id: "codestral-latest".into(),
                    display_name: "Codestral".into(),
                    priority: 1,
                    ..Default::default()
                },
                VaultModelInput {
                    platform: "mistral".into(),
                    model_id: "mistral-large-latest".into(),
                    display_name: "Mistral Large".into(),
                    priority: 2,
                    ..Default::default()
                },
                VaultModelInput {
                    platform: "groq".into(),
                    model_id: "llama-3.3-70b-versatile".into(),
                    display_name: "Llama 3.3".into(),
                    priority: 3,
                    ..Default::default()
                },
            ])
            .unwrap();

        let http = reqwest::Client::new();
        // Non-streaming: mistral #1 returns 402 -> key cools -> mistral #2 skipped -> groq succeeds.
        let cd_send = CooldownTracker::new();
        let resp = dispatch_builtin_send(&http, &store, &cd_send, &simple_req(false), RoutingStrategy::Priority)
            .await
            .unwrap();
        assert_eq!(resp.routed_via.as_deref(), Some("groq/llama-3.3-70b-versatile"));
        assert!(cd_send.is_cooling(&mistral_key.id));
        assert_eq!(mistral_hits.load(Ordering::SeqCst), 1);
        assert_eq!(groq_hits.load(Ordering::SeqCst), 1);

        // Streaming: same behavior with fallback_trail populated and mistral #2 skipped.
        let cd_stream = CooldownTracker::new();
        let mut saw_text = String::new();
        let mut seen_meta = None;
        let meta = dispatch_builtin_stream(
            &http,
            &store,
            &cd_stream,
            &simple_req(true),
            RoutingStrategy::Priority,
            |m| seen_meta = Some(m),
            |ev| {
                if let AnthropicStreamEvent::ContentBlockDelta {
                    delta: ContentDelta::TextDelta { text },
                    ..
                } = ev
                {
                    saw_text.push_str(&text);
                }
            },
        )
        .await
        .unwrap();
        assert_eq!(meta.routed_via.as_deref(), Some("groq/llama-3.3-70b-versatile"));
        assert_eq!(meta.fallback_trail.as_deref(), Some("mistral:402"));
        assert_eq!(seen_meta.and_then(|m| m.routed_via).as_deref(), Some("groq/llama-3.3-70b-versatile"));
        assert_eq!(saw_text, "groq stream ok");
        assert!(cd_stream.is_cooling(&mistral_key.id));
        assert_eq!(mistral_hits.load(Ordering::SeqCst), 2);
        assert_eq!(groq_hits.load(Ordering::SeqCst), 2);
    }

    #[tokio::test]
    async fn router_400_cools_only_model_not_entire_key() {
        let (gem_addr, _hits) = spawn_mock_http_server(|body| {
            if body.contains("model-a") {
                (
                    400,
                    "application/json",
                    r#"{"error":{"message":"bad model payload"}}"#.to_string(),
                )
            } else {
                (
                    200,
                    "application/json",
                    r#"{"choices":[{"message":{"role":"assistant","content":"model-b worked"},"finish_reason":"stop"}],"usage":{"prompt_tokens":1,"completion_tokens":2}}"#.to_string(),
                )
            }
        })
        .await;

        let store = UccStore::open_in_memory().unwrap();
        let key = store
            .upsert_vault_key(UpsertVaultKeyRequest {
                id: None,
                platform: "openrouter".into(),
                label: Some("shared".into()),
                api_key: Some("k".into()),
                base_url: Some(format!("http://{gem_addr}/v1")),
                enabled: Some(true),
                priority: Some(1),
            })
            .unwrap();
        store
            .upsert_vault_models(&[
                VaultModelInput {
                    platform: "openrouter".into(),
                    model_id: "model-a".into(),
                    display_name: "Model A".into(),
                    priority: 1,
                    ..Default::default()
                },
                VaultModelInput {
                    platform: "openrouter".into(),
                    model_id: "model-b".into(),
                    display_name: "Model B".into(),
                    priority: 2,
                    ..Default::default()
                },
            ])
            .unwrap();

        let cd = CooldownTracker::new();
        let http = reqwest::Client::new();
        let resp = dispatch_builtin_send(&http, &store, &cd, &simple_req(false), RoutingStrategy::Priority)
            .await
            .unwrap();
        assert_eq!(resp.routed_via.as_deref(), Some("openrouter/model-b"));
        assert!(!cd.is_cooling(&key.id));
        assert!(cd.is_cooling(&model_cooldown_key(&key.id, "model-a")));
        assert!(!cd.is_cooling(&model_cooldown_key(&key.id, "model-b")));
    }

    #[tokio::test]
    async fn router_diversifies_platforms_and_falls_back_on_empty_and_in_stream_error_sse() {
        use std::sync::atomic::Ordering;

        let (a_addr, a_hits) = spawn_mock_http_server(|body| {
            if body.contains("m1") {
                (200, "text/event-stream", "data: [DONE]\n\n".to_string())
            } else if body.contains("m2") {
                (
                    200,
                    "text/event-stream",
                    "data: {\"error\":{\"code\":429,\"message\":\"overloaded\"}}\n\n".to_string(),
                )
            } else {
                (400, "application/json", r#"{"error":{"message":"bad"}}"#.to_string())
            }
        })
        .await;
        let (b_addr, b_hits) = spawn_mock_http_server(|_| {
            (
                200,
                "text/event-stream",
                "data: {\"choices\":[{\"delta\":{\"content\":\"platform b ok\"},\"finish_reason\":\"stop\"}]}\n\ndata: [DONE]\n\n".to_string(),
            )
        })
        .await;

        let store = UccStore::open_in_memory().unwrap();
        store
            .upsert_vault_key(UpsertVaultKeyRequest {
                id: None,
                platform: "nvidia".into(),
                label: Some("pa".into()),
                api_key: Some("ka".into()),
                base_url: Some(format!("http://{a_addr}/v1")),
                enabled: Some(true),
                priority: Some(1),
            })
            .unwrap();
        store
            .upsert_vault_key(UpsertVaultKeyRequest {
                id: None,
                platform: "groq".into(),
                label: Some("pb".into()),
                api_key: Some("kb".into()),
                base_url: Some(format!("http://{b_addr}/v1")),
                enabled: Some(true),
                priority: Some(2),
            })
            .unwrap();
        store
            .upsert_vault_models(&[
                VaultModelInput { platform: "nvidia".into(), model_id: "m1".into(), display_name: "M1".into(), priority: 1, ..Default::default() },
                VaultModelInput { platform: "nvidia".into(), model_id: "m2".into(), display_name: "M2".into(), priority: 2, ..Default::default() },
                VaultModelInput { platform: "nvidia".into(), model_id: "m3".into(), display_name: "M3".into(), priority: 3, ..Default::default() },
                VaultModelInput { platform: "nvidia".into(), model_id: "m4".into(), display_name: "M4".into(), priority: 4, ..Default::default() },
                VaultModelInput { platform: "groq".into(), model_id: "b1".into(), display_name: "B1".into(), priority: 5, ..Default::default() },
            ])
            .unwrap();

        let cd = CooldownTracker::new();
        let http = reqwest::Client::new();
        let mut saw_text = String::new();
        let mut meta_count = 0usize;
        let meta = dispatch_builtin_stream(
            &http,
            &store,
            &cd,
            &simple_req(true),
            RoutingStrategy::Priority,
            |_| meta_count += 1,
            |ev| {
                if let AnthropicStreamEvent::ContentBlockDelta {
                    delta: ContentDelta::TextDelta { text },
                    ..
                } = ev
                {
                    saw_text.push_str(&text);
                }
            },
        )
        .await
        .unwrap();

        // Platform A capped at 3 primary attempts (m1 empty stream, m2 SSE error 429, m3 400); m4 deferred so B1 wins on attempt 4.
        assert_eq!(a_hits.load(Ordering::SeqCst), 3);
        assert_eq!(b_hits.load(Ordering::SeqCst), 1);
        assert_eq!(meta_count, 1);
        assert_eq!(meta.routed_via.as_deref(), Some("groq/b1"));
        assert_eq!(meta.fallback_trail.as_deref(), Some("nvidia:502->nvidia:429->nvidia:400"));
        assert_eq!(saw_text, "platform b ok");
    }

    #[test]
    fn gemini_preserves_thought_signature_roundtrip() {
        let resp = gemini_to_anthropic_response(
            &json!({
                "candidates": [{
                    "content": {
                        "parts": [{
                            "functionCall": { "name": "Read", "args": { "file_path": "a.rs" } },
                            "thoughtSignature": "sig_abc_123"
                        }]
                    },
                    "finishReason": "STOP"
                }]
            }),
            "gemini-2.5-flash",
        )
        .unwrap();
        let ContentBlock::ToolUse { thought_signature, .. } = &resp.content[0] else {
            panic!("expected ToolUse block");
        };
        assert_eq!(thought_signature.as_deref(), Some("sig_abc_123"));

        let req = AnthropicMessageRequest {
            model: "gemini-2.5-flash".into(),
            max_tokens: Some(128),
            messages: vec![AnthropicMessage {
                role: "assistant".into(),
                content: resp.content,
            }],
            system: None,
            temperature: None,
            top_p: None,
            top_k: None,
            stream: false,
            stop_sequences: None,
            tools: None,
            tool_choice: None,
            thinking: None,
            safeguards: None,
        };
        let gem_req = anthropic_to_gemini_request(&req);
        assert_eq!(
            gem_req["contents"][0]["parts"][0]["thoughtSignature"],
            "sig_abc_123"
        );
    }

    #[tokio::test]
    async fn no_candidates_error_names_unkeyed_provider_and_falls_back_for_auto() {
        let store = UccStore::open_in_memory().unwrap();
        store
            .upsert_vault_models(&[VaultModelInput {
                platform: "nvidia".into(),
                model_id: "meta/llama-3.1-405b-instruct".into(),
                display_name: "Llama 405B".into(),
                enabled: true,
                priority: 1,
                source: "catalog".into(),
                ..Default::default()
            }])
            .unwrap();

        let http = reqwest::Client::new();
        let cooldowns = CooldownTracker::default();
        let make_req = |model: &str| AnthropicMessageRequest {
            model: model.into(),
            max_tokens: Some(64),
            messages: vec![AnthropicMessage {
                role: "user".into(),
                content: vec![ContentBlock::text("hi")],
            }],
            system: None,
            temperature: None,
            top_p: None,
            top_k: None,
            stream: false,
            stop_sequences: None,
            tools: None,
            tool_choice: None,
            thinking: None,
            safeguards: None,
        };

        // Exact model ID with missing key names exact provider.
        let err = dispatch_builtin_send(
            &http,
            &store,
            &cooldowns,
            &make_req("meta/llama-3.1-405b-instruct"),
            RoutingStrategy::Priority,
        )
        .await
        .unwrap_err();
        let msg = err.to_string();
        assert!(msg.contains("API key required for 'meta/llama-3.1-405b-instruct'"), "got: {msg}");
        assert!(msg.contains("provider: nvidia"), "got: {msg}");

        // Slash prefix form (`platform/model`) also names provider.
        let err_slash = no_candidates_error(&store, "nvidia/meta/llama-3.1-405b-instruct");
        assert!(err_slash.to_string().contains("provider: nvidia"));

        // `auto` with zero enabled keys returns the generic FreeLLM Hub error.
        let err_auto = dispatch_builtin_send(
            &http,
            &store,
            &cooldowns,
            &make_req("auto"),
            RoutingStrategy::Priority,
        )
        .await
        .unwrap_err();
        assert!(err_auto
            .to_string()
            .contains("No enabled provider keys/models match this request"));

        // Disabled keyless key row makes list_models_impl mark model & auto unavailable.
        let store_k = UccStore::open_in_memory().unwrap();
        store_k
            .upsert_vault_key(UpsertVaultKeyRequest {
                id: None,
                platform: "ovh".into(),
                label: Some("OVH disabled".into()),
                api_key: None,
                base_url: None,
                enabled: Some(false),
                priority: Some(1),
            })
            .unwrap();
        store_k
            .upsert_vault_models(&[VaultModelInput {
                platform: "ovh".into(),
                model_id: "ovh-test".into(),
                display_name: "OVH Test".into(),
                enabled: true,
                priority: 1,
                source: "catalog".into(),
                ..Default::default()
            }])
            .unwrap();
        let gw = crate::GatewayClient::with_store(
            ucc_core::settings::default_gateway_config(),
            store_k,
        )
        .unwrap();
        let listed = gw.list_models_impl().await.unwrap();
        assert_eq!(listed[0].id, "auto");
        assert!(!listed[0].available);
        assert_eq!(listed[1].id, "ovh-test");
        assert!(!listed[1].available);
    }
}
