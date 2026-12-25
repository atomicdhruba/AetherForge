//! Built-in provider catalog for AetherForge's zero-external-app FreeLLM Engine.

use std::sync::OnceLock;

use regex::Regex;
use ucc_core::{ProviderAuthKind, ProviderCatalogEntry, VaultModelInput};

/// Returns the static catalog of built-in LLM, search, and custom providers.
pub fn provider_catalog() -> Vec<ProviderCatalogEntry> {
    let entry = |platform: &str,
                 name: &str,
                 category: &str,
                 auth_kind: ProviderAuthKind,
                 default_base_url: &str,
                 key_placeholder: &str,
                 docs_url: &str,
                 supports_streaming: bool,
                 supports_tools: bool| ProviderCatalogEntry {
        platform: platform.to_string(),
        name: name.to_string(),
        category: category.to_string(),
        auth_kind,
        default_base_url: default_base_url.to_string(),
        key_placeholder: key_placeholder.to_string(),
        docs_url: docs_url.to_string(),
        supports_streaming,
        supports_tools,
    };

    vec![
        entry("google", "Google Gemini", "llm", ProviderAuthKind::ApiKey, "https://generativelanguage.googleapis.com", "AIzaSy...", "https://aistudio.google.com/apikey", true, true),
        entry("groq", "Groq", "llm", ProviderAuthKind::ApiKey, "https://api.groq.com/openai/v1", "gsk_...", "https://console.groq.com/keys", true, true),
        entry("openrouter", "OpenRouter", "llm", ProviderAuthKind::ApiKey, "https://openrouter.ai/api/v1", "sk-or-v1-...", "https://openrouter.ai/keys", true, true),
        entry("nvidia", "NVIDIA NIM", "llm", ProviderAuthKind::ApiKey, "https://integrate.api.nvidia.com/v1", "nvapi-...", "https://build.nvidia.com/settings/api-keys", true, true),
        entry("mistral", "Mistral AI", "llm", ProviderAuthKind::ApiKey, "https://api.mistral.ai/v1", "...", "https://console.mistral.ai/api-keys/", true, true),
        entry("huggingface", "Hugging Face Router", "llm", ProviderAuthKind::ApiKey, "https://router.huggingface.co/v1", "hf_...", "https://huggingface.co/settings/tokens", true, true),
        entry("cloudflare", "Cloudflare Workers AI", "llm", ProviderAuthKind::ApiKey, "https://api.cloudflare.com/client/v4", "account_id:api_token", "https://dash.cloudflare.com/profile/api-tokens", true, true),
        entry("cohere", "Cohere", "llm", ProviderAuthKind::ApiKey, "https://api.cohere.com/compatibility/v1", "...", "https://dashboard.cohere.com/api-keys", true, true),
        entry("cerebras", "Cerebras", "llm", ProviderAuthKind::ApiKey, "https://api.cerebras.ai/v1", "csk-...", "https://cloud.cerebras.ai", true, true),
        entry("anthropic", "Anthropic", "llm", ProviderAuthKind::ApiKey, "https://api.anthropic.com", "sk-ant-...", "https://console.anthropic.com/settings/keys", true, true),
        entry("openai", "OpenAI", "llm", ProviderAuthKind::ApiKey, "https://api.openai.com/v1", "sk-...", "https://platform.openai.com/api-keys", true, true),
        entry("siliconflow", "SiliconFlow", "llm", ProviderAuthKind::ApiKey, "https://api.siliconflow.com/v1", "sk-...", "https://cloud.siliconflow.com/account/ak", true, true),
        entry("requesty", "Requesty", "llm", ProviderAuthKind::ApiKey, "https://router.requesty.ai/v1", "rqsty-...", "https://app.requesty.ai/api-keys", true, true),
        entry("electronhub", "ElectronHub", "llm", ProviderAuthKind::ApiKey, "https://api.electronhub.ai/v1", "ek-...", "https://app.electronhub.ai", true, true),
        entry("inferbase", "InferBase", "llm", ProviderAuthKind::ApiKey, "https://api.inferbase.ai/v1", "ib-...", "https://inferbase.ai", true, true),
        entry("puter", "Puter", "llm", ProviderAuthKind::AccountToken, "https://api.puter.com/puterai/openai/v1", "puter_token", "https://puter.com/", true, true),
        entry("ollama", "Ollama Cloud", "llm", ProviderAuthKind::ApiKey, "https://ollama.com/v1", "ollama_...", "https://ollama.com/settings/keys", true, true),
        entry("kilo", "Kilo Gateway (Keyless)", "llm", ProviderAuthKind::Keyless, "https://api.kilo.ai/api/gateway/v1", "(no key required)", "https://app.kilo.ai", true, true),
        entry("ovh", "OVH AI Endpoints (Keyless)", "llm", ProviderAuthKind::Keyless, "https://oai.endpoints.kepler.ai.cloud.ovh.net/v1", "(no key required)", "https://endpoints.ai.cloud.ovh.net", true, true),
        entry("aihorde", "AI Horde (Keyless)", "llm", ProviderAuthKind::Keyless, "https://aihorde.net/api/v2", "0000000000", "https://aihorde.net/register", false, false),
        entry("tavily", "Tavily Search", "search", ProviderAuthKind::ApiKey, "https://api.tavily.com", "tvly-...", "https://app.tavily.com/home", false, false),
        entry("exa", "Exa Search", "search", ProviderAuthKind::ApiKey, "https://api.exa.ai", "...", "https://dashboard.exa.ai/api-keys", false, false),
        entry("firecrawl", "Firecrawl", "search", ProviderAuthKind::ApiKey, "https://api.firecrawl.dev", "fc-...", "https://www.firecrawl.dev/app/api-keys", false, false),
        entry("brave", "Brave Search", "search", ProviderAuthKind::ApiKey, "https://api.search.brave.com", "BSA...", "https://api-dashboard.search.brave.com/app/keys", false, false),
        entry("custom_openai", "Custom OpenAI-Compatible", "custom", ProviderAuthKind::ApiKey, "http://127.0.0.1:11434/v1", "sk-...", "", true, true),
        entry("custom_anthropic", "Custom Anthropic-Compatible", "custom", ProviderAuthKind::ApiKey, "http://127.0.0.1:8082", "sk-ant-...", "", true, true),
    ]
}

/// Looks up a catalog entry by platform slug (normalizing aliases like `"custom"` -> `"custom_openai"`).
pub fn find_catalog_entry(platform: &str) -> Option<ProviderCatalogEntry> {
    let norm = platform.trim().to_ascii_lowercase();
    let target = if norm == "custom" { "custom_openai" } else { norm.as_str() };
    provider_catalog().into_iter().find(|e| e.platform == target)
}

/// Returns true if a platform requires no API key.
pub fn is_keyless_platform(platform: &str) -> bool {
    matches!(
        platform.trim().to_ascii_lowercase().as_str(),
        "kilo" | "ovh" | "aihorde"
    )
}

/// Returns the effective base URL (no trailing slash) for a provider key.
pub fn effective_base_url(platform: &str, custom_base_url: Option<&str>) -> Option<String> {
    if let Some(u) = custom_base_url.map(str::trim).filter(|s| !s.is_empty()) {
        return Some(u.trim_end_matches('/').to_string());
    }
    find_catalog_entry(platform)
        .map(|e| e.default_base_url.trim_end_matches('/').to_string())
        .filter(|s| !s.is_empty())
}

/// Splits a Cloudflare credential stored as `"account_id:api_token"` (or `"account_id/api_token"`).
pub fn split_cloudflare_credential(raw: &str) -> Option<(String, String)> {
    let trimmed = raw.trim();
    if let Some((acct, tok)) = trimmed.split_once(':') {
        let a = acct.trim();
        let t = tok.trim();
        if !a.is_empty() && !t.is_empty() {
            return Some((a.to_string(), t.to_string()));
        }
    }
    if let Some((acct, tok)) = trimmed.split_once('/') {
        let a = acct.trim();
        let t = tok.trim();
        if !a.is_empty() && !t.is_empty() {
            return Some((a.to_string(), t.to_string()));
        }
    }
    None
}

/// Built-in monthly token budget and rate-limit metadata derived from FreeLLMAPI's catalog.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BuiltinModelQuotaMetadata {
    pub monthly_token_budget: Option<&'static str>,
    pub monthly_token_budget_tokens: Option<u64>,
    pub rpm_limit: Option<u64>,
    pub rpd_limit: Option<u64>,
    pub tpm_limit: Option<u64>,
    pub tpd_limit: Option<u64>,
    pub intelligence_rank: Option<i32>,
    pub context_window: Option<u64>,
}

/// Parses a human-readable monthly token budget string (e.g. `"~50-100M"`, `"500K/day"`,
/// `"~2-3M (200/hr)"`) into single-key monthly tokens using FreeLLMAPI's exact formula
/// (high end of ranges, `per day`/`daily`/`24h` multiplied by 30, non-token units rejected).
pub fn parse_monthly_budget_tokens(label: &str) -> u64 {
    static PAREN_RE: OnceLock<Regex> = OnceLock::new();
    static NUM_RE: OnceLock<Regex> = OnceLock::new();
    static NON_TOKEN_UNIT_RE: OnceLock<Regex> = OnceLock::new();
    static PER_DAY_RE: OnceLock<Regex> = OnceLock::new();

    if label.trim().is_empty() {
        return 0;
    }

    let paren_re = PAREN_RE.get_or_init(|| Regex::new(r"\([^)]*\)").unwrap());
    let num_re = NUM_RE.get_or_init(|| Regex::new(r"~?([\d.]+)(?:-([\d.]+))?([mk])([a-z]?)").unwrap());
    let non_token_re = NON_TOKEN_UNIT_RE.get_or_init(|| {
        Regex::new(r"^\s*(?:rpd|rpm|rph|rps|req|requests?|calls?|messages?|prompts?|neurons?)\b")
            .unwrap()
    });
    let per_day_re =
        PER_DAY_RE.get_or_init(|| Regex::new(r"\b(?:per\s*)?days?\b|\bdaily\b|\b24\s*h(?:rs?|ours?)?\b").unwrap());

    let lower = label.to_ascii_lowercase();
    let head = paren_re.replace_all(&lower, "").trim().to_string();

    let Some(caps) = num_re.captures(&head) else {
        return 0;
    };
    // Match JS negative lookahead `(?![a-z])`.
    if caps.get(4).map(|m| !m.as_str().is_empty()).unwrap_or(false) {
        return 0;
    }
    let high_str = caps
        .get(2)
        .or_else(|| caps.get(1))
        .map(|m| m.as_str())
        .unwrap_or("");
    let Ok(high) = high_str.parse::<f64>() else {
        return 0;
    };
    if !high.is_finite() || high <= 0.0 {
        return 0;
    }

    let unit_match = caps.get(3).unwrap();
    let tail = &head[unit_match.end()..];
    if non_token_re.is_match(tail) {
        return 0;
    }

    let multiplier = if unit_match.as_str() == "m" {
        1_000_000.0
    } else {
        1_000.0
    };
    let tokens = high * multiplier;
    let period = tail.split(&[',', '·', ';'][..]).next().unwrap_or("");
    let monthly = if per_day_re.is_match(period) {
        tokens * 30.0
    } else {
        tokens
    };
    monthly.round().max(0.0) as u64
}

/// Resolves the effective single-key monthly token budget and whether it was derived from `tpd_limit * 30`.
/// Precedence: parsed `label > 0` -> `stored_tokens > 0` -> `tpd_limit * 30` (`derived = true`).
pub fn effective_monthly_budget_tokens(
    label: Option<&str>,
    stored_tokens: Option<u64>,
    tpd_limit: Option<u64>,
) -> (u64, bool) {
    if let Some(l) = label {
        let from_label = parse_monthly_budget_tokens(l);
        if from_label > 0 {
            return (from_label, false);
        }
    }
    if let Some(stored) = stored_tokens {
        if stored > 0 {
            return (stored, false);
        }
    }
    if let Some(tpd) = tpd_limit {
        if tpd > 0 {
            return (tpd.saturating_mul(30), true);
        }
    }
    (0, false)
}

fn meta_with_label(
    label: &'static str,
    rpm: Option<u64>,
    rpd: Option<u64>,
    tpm: Option<u64>,
    tpd: Option<u64>,
    intel: Option<i32>,
    ctx: Option<u64>,
) -> BuiltinModelQuotaMetadata {
    let parsed = parse_monthly_budget_tokens(label);
    BuiltinModelQuotaMetadata {
        monthly_token_budget: Some(label),
        monthly_token_budget_tokens: (parsed > 0).then_some(parsed),
        rpm_limit: rpm,
        rpd_limit: rpd,
        tpm_limit: tpm,
        tpd_limit: tpd,
        intelligence_rank: intel,
        context_window: ctx,
    }
}

/// Returns built-in quota/limit metadata for all 19 FreeLLMAPI catalog platforms.
pub fn builtin_model_quota_metadata(platform: &str, model_id: &str) -> BuiltinModelQuotaMetadata {
    let p = platform.trim().to_ascii_lowercase();
    let m = model_id.trim().to_ascii_lowercase();

    match p.as_str() {
        "google" => {
            if m.contains("gemma-4-31b") || m.contains("gemma-4-26b") {
                meta_with_label("~30M", Some(30), Some(14_400), Some(250_000), None, Some(18), Some(128_000))
            } else if m.contains("flash-lite") {
                if m.contains("2.5") || m.contains("2.0") || m.contains("3") {
                    meta_with_label("~120M", Some(15), Some(1_000), Some(250_000), None, Some(28), Some(1_048_576))
                } else {
                    meta_with_label("~30M", Some(15), Some(1_000), Some(250_000), None, Some(30), Some(1_048_576))
                }
            } else if m.contains("pro") {
                let (lbl, rpd, intel) = if m.contains("2.5-pro") {
                    ("~6M", Some(50), Some(4))
                } else {
                    ("~12M", Some(100), Some(6))
                };
                meta_with_label(lbl, Some(5), rpd, Some(250_000), None, intel, Some(1_048_576))
            } else if m.contains("flash") {
                meta_with_label("~3M", Some(10), Some(20), Some(250_000), None, Some(10), Some(1_048_576))
            } else if m.contains("gemma") {
                meta_with_label("~30M", Some(30), Some(14_400), Some(250_000), None, Some(35), Some(32_768))
            } else {
                meta_with_label("~3M", Some(10), Some(20), Some(250_000), None, Some(20), Some(1_048_576))
            }
        }
        "mistral" => meta_with_label("~50-100M", Some(2), None, Some(500_000), None, None, Some(128_000)),
        "cloudflare" => {
            if m.contains("gpt-oss") || m.contains("70b") {
                meta_with_label("~18-45M", None, None, None, None, Some(18), Some(131_072))
            } else if m.contains("llama-4-scout") || m.contains("32b") || m.contains("24b") {
                meta_with_label("~10-20M", None, None, None, None, Some(22), Some(131_072))
            } else if m.contains("micro") || m.contains("1b") || m.contains("3b") || m.contains("8b") || m.contains("tiny") {
                meta_with_label("~5-10M", None, None, None, None, Some(45), Some(32_768))
            } else {
                meta_with_label("~3-5M", None, None, None, None, Some(32), Some(32_768))
            }
        }
        "cerebras" => meta_with_label("~30M", Some(30), None, Some(60_000), Some(1_000_000), None, Some(131_072)),
        "groq" => {
            if m.contains("compound") || m.contains("gpt-oss-120b") || m.contains("gpt-oss") {
                meta_with_label("~6M", Some(30), Some(1_000), None, Some(200_000), Some(10), Some(131_072))
            } else if m.contains("llama-4-scout") || m.contains("scout") {
                meta_with_label("~30M", Some(30), Some(1_000), None, Some(1_000_000), Some(19), Some(131_072))
            } else if m.contains("70b") {
                meta_with_label("~15M", Some(30), Some(1_000), None, Some(500_000), Some(14), Some(131_072))
            } else {
                meta_with_label("~15M", Some(30), Some(1_000), None, Some(500_000), Some(25), Some(131_072))
            }
        }
        "minimax" => meta_with_label("~30M", Some(20), None, Some(1_000_000), None, Some(12), Some(1_000_000)),
        "zhipu" => meta_with_label("~30M", None, None, None, Some(1_000_000), Some(20), Some(128_000)),
        "ollama" => {
            if m.contains("671b") || m.contains("480b") || m.contains("235b") || m.contains("120b") || m.contains("70b") {
                meta_with_label("~5-10M", None, None, None, None, Some(12), Some(128_000))
            } else if m.contains("32b") || m.contains("27b") || m.contains("24b") || m.contains("coder") {
                meta_with_label("~10-20M", None, None, None, None, Some(20), Some(128_000))
            } else {
                meta_with_label("~20-30M", None, None, None, None, Some(30), Some(128_000))
            }
        }
        "github" => {
            if m.contains("gpt-5") || m.contains("o3") || m.contains("o1") || m.contains("o4") {
                meta_with_label("~18M", Some(10), Some(50), None, None, Some(5), Some(200_000))
            } else {
                meta_with_label("~9M", Some(10), Some(50), None, None, Some(11), Some(128_000))
            }
        }
        "moonshot" => meta_with_label("~15M", Some(60), None, None, Some(500_000), Some(15), Some(128_000)),
        "openrouter" => {
            if m.ends_with(":free") || m.contains(":free") {
                meta_with_label("~6M", Some(20), Some(200), None, None, None, Some(128_000))
            } else {
                BuiltinModelQuotaMetadata::default()
            }
        }
        "sambanova" => {
            if m.contains("deepseek") {
                meta_with_label("~3M", Some(20), None, None, Some(200_000), Some(10), Some(64_000))
            } else {
                meta_with_label("~6M", Some(20), None, None, Some(200_000), Some(16), Some(131_072))
            }
        }
        "huggingface" => meta_with_label("~1-3M", None, None, None, None, None, Some(128_000)),
        "nvidia" => {
            if m.contains("embed") || m.contains("rerank") {
                meta_with_label("credits-based", Some(40), None, None, None, Some(50), Some(8_192))
            } else if m.contains("70b") || m.contains("405b") || m.contains("671b") || m.contains("deepseek") {
                meta_with_label("~2M (credits)", Some(40), None, None, None, Some(12), Some(128_000))
            } else {
                meta_with_label("~3M (credits)", Some(40), None, None, None, Some(20), Some(128_000))
            }
        }
        "llm7" => meta_with_label("~2-3M (100/hr)", Some(100), None, None, None, None, Some(128_000)),
        "kilo" => {
            if m.ends_with(":free") || m.contains(":free") {
                meta_with_label("~2-3M (200/hr)", None, None, None, None, None, Some(128_000))
            } else {
                meta_with_label("free · 200/hr per IP", None, None, None, None, None, Some(128_000))
            }
        }
        "cohere" => meta_with_label("~1-2M", Some(20), Some(33), None, None, Some(22), Some(128_000)),
        "opencode" => meta_with_label("promo (trial)", Some(20), Some(200), None, None, None, Some(128_000)),
        "pollinations" => meta_with_label("~? (anon)", None, None, None, None, None, Some(32_768)),
        _ => BuiltinModelQuotaMetadata::default(),
    }
}

#[allow(clippy::too_many_arguments)]
fn starter_model(
    platform: &str,
    model_id: &str,
    display_name: &str,
    context_window: Option<u64>,
    supports_vision: bool,
    supports_thinking: bool,
    intelligence_rank: i32,
    speed_rank: i32,
    priority: i32,
) -> VaultModelInput {
    let q = builtin_model_quota_metadata(platform, model_id);
    VaultModelInput {
        platform: platform.to_string(),
        model_id: model_id.to_string(),
        display_name: display_name.to_string(),
        context_window: context_window.or(q.context_window),
        supports_vision,
        supports_tools: true,
        supports_thinking,
        intelligence_rank,
        speed_rank,
        enabled: true,
        priority,
        source: "catalog".to_string(),
        monthly_token_budget: q.monthly_token_budget.map(ToOwned::to_owned),
        monthly_token_budget_tokens: q.monthly_token_budget_tokens,
        rpm_limit: q.rpm_limit,
        rpd_limit: q.rpd_limit,
        tpm_limit: q.tpm_limit,
        tpd_limit: q.tpd_limit,
    }
}

/// Curated starter chat models for a platform, enriched with built-in monthly token budgets.
pub fn starter_models_for_platform(platform: &str) -> Vec<VaultModelInput> {
    match platform.trim().to_ascii_lowercase().as_str() {
        "google" => vec![
            starter_model("google", "gemini-2.5-flash", "Gemini 2.5 Flash", Some(1_048_576), true, true, 8, 12, 10),
            starter_model("google", "gemini-2.5-flash-lite", "Gemini 2.5 Flash-Lite", Some(1_048_576), true, false, 20, 6, 12),
            starter_model("google", "gemini-2.5-pro", "Gemini 2.5 Pro", Some(1_048_576), true, true, 3, 28, 14),
        ],
        "groq" => vec![
            starter_model("groq", "llama-3.3-70b-versatile", "Llama 3.3 70B (Groq)", Some(131_072), false, false, 14, 4, 15),
            starter_model("groq", "openai/gpt-oss-120b", "GPT-OSS 120B (Groq)", Some(131_072), false, true, 9, 8, 16),
            starter_model("groq", "meta-llama/llama-4-scout-17b-16e-instruct", "Llama 4 Scout (Groq)", Some(131_072), true, false, 19, 3, 18),
        ],
        "mistral" => vec![
            starter_model("mistral", "codestral-latest", "Codestral Latest", Some(256_000), false, false, 12, 14, 20),
            starter_model("mistral", "mistral-large-latest", "Mistral Large Latest", Some(128_000), false, false, 10, 20, 22),
            starter_model("mistral", "mistral-small-latest", "Mistral Small Latest", Some(128_000), false, false, 26, 10, 24),
        ],
        "openrouter" => vec![
            starter_model("openrouter", "deepseek/deepseek-chat-v3-0324:free", "DeepSeek V3 Free (OpenRouter)", Some(131_072), false, false, 15, 22, 25),
            starter_model("openrouter", "meta-llama/llama-3.3-70b-instruct:free", "Llama 3.3 70B Free (OpenRouter)", Some(131_072), false, false, 18, 20, 26),
            starter_model("openrouter", "qwen/qwen3-coder:free", "Qwen3 Coder Free (OpenRouter)", Some(262_144), false, false, 13, 18, 28),
        ],
        "nvidia" => vec![
            starter_model("nvidia", "meta/llama-3.3-70b-instruct", "Llama 3.3 70B (NVIDIA NIM)", Some(131_072), false, false, 14, 15, 30),
            starter_model("nvidia", "deepseek-ai/deepseek-r1", "DeepSeek R1 (NVIDIA NIM)", Some(128_000), false, true, 7, 30, 32),
        ],
        "huggingface" => vec![
            starter_model("huggingface", "Qwen/Qwen2.5-Coder-32B-Instruct", "Qwen 2.5 Coder 32B (HF)", Some(32_768), false, false, 16, 18, 34),
            starter_model("huggingface", "meta-llama/Llama-3.3-70B-Instruct", "Llama 3.3 70B (HF)", Some(131_072), false, false, 15, 22, 35),
            starter_model("huggingface", "deepseek-ai/DeepSeek-R1-Distill-Qwen-32B", "DeepSeek R1 Distill 32B (HF)", Some(65_536), false, true, 17, 20, 36),
        ],
        "cloudflare" => vec![
            starter_model("cloudflare", "@cf/openai/gpt-oss-120b", "GPT-OSS 120B (Cloudflare)", Some(131_072), false, true, 11, 16, 38),
            starter_model("cloudflare", "@cf/meta/llama-3.3-70b-instruct-fp8-fast", "Llama 3.3 70B Fast (Cloudflare)", Some(131_072), false, false, 16, 12, 39),
            starter_model("cloudflare", "@cf/meta/llama-4-scout-17b-16e-instruct", "Llama 4 Scout (Cloudflare)", Some(131_072), true, false, 21, 10, 40),
        ],
        "cerebras" => vec![
            starter_model("cerebras", "llama-3.3-70b", "Llama 3.3 70B (Cerebras)", Some(131_072), false, false, 14, 1, 12),
            starter_model("cerebras", "qwen-3-32b", "Qwen 3 32B (Cerebras)", Some(131_072), false, true, 16, 2, 13),
        ],
        "cohere" => vec![
            starter_model("cohere", "command-a-03-2025", "Command A (Cohere)", Some(256_000), false, false, 13, 18, 42),
            starter_model("cohere", "command-r-plus-08-2024", "Command R+ (Cohere)", Some(128_000), false, false, 22, 20, 44),
        ],
        "anthropic" => vec![
            starter_model("anthropic", "claude-sonnet-4-5", "Claude Sonnet 4.5", Some(200_000), true, true, 2, 14, 5),
            starter_model("anthropic", "claude-haiku-4-5", "Claude Haiku 4.5", Some(200_000), true, false, 12, 5, 6),
        ],
        "openai" => vec![
            starter_model("openai", "gpt-4.1", "GPT-4.1", Some(1_047_576), true, false, 4, 14, 7),
            starter_model("openai", "gpt-4.1-mini", "GPT-4.1 Mini", Some(1_047_576), true, false, 14, 8, 8),
        ],
        "ovh" => vec![
            starter_model("ovh", "Meta-Llama-3_3-70B-Instruct", "Llama 3.3 70B (OVH Keyless)", Some(131_072), false, false, 20, 15, 10),
            starter_model("ovh", "Qwen2.5-Coder-32B-Instruct", "Qwen 2.5 Coder 32B (OVH Keyless)", Some(32_768), false, false, 25, 12, 12),
            starter_model("ovh", "Mistral-Nemo-Instruct-2407", "Mistral Nemo 12B (OVH Keyless)", Some(128_000), false, false, 45, 10, 18),
        ],
        "kilo" => vec![
            starter_model("kilo", "z-ai/glm-4.5-air:free", "GLM 4.5 Air Free (Kilo Keyless)", Some(128_000), false, false, 30, 20, 20),
            starter_model("kilo", "deepseek/deepseek-chat-v3-0324:free", "DeepSeek V3 Free (Kilo Keyless)", Some(64_000), false, false, 22, 25, 22),
        ],
        "zhipu" => vec![
            starter_model("zhipu", "glm-4.5-flash", "GLM-4.5 Flash (Zhipu)", Some(128_000), false, true, 18, 12, 46),
        ],
        "moonshot" => vec![
            starter_model("moonshot", "kimi-k2-0711-preview", "Kimi K2 (Moonshot)", Some(128_000), false, false, 9, 18, 48),
        ],
        "minimax" => vec![
            starter_model("minimax", "MiniMax-M1", "MiniMax M1", Some(1_000_000), false, true, 11, 20, 50),
        ],
        "github" => vec![
            starter_model("github", "openai/gpt-5", "GPT-5 (GitHub Models)", Some(200_000), true, true, 2, 16, 11),
            starter_model("github", "openai/gpt-4.1", "GPT-4.1 (GitHub Models)", Some(128_000), true, false, 8, 14, 13),
        ],
        "sambanova" => vec![
            starter_model("sambanova", "Meta-Llama-3.3-70B-Instruct", "Llama 3.3 70B (SambaNova)", Some(131_072), false, false, 14, 3, 52),
            starter_model("sambanova", "DeepSeek-R1", "DeepSeek R1 (SambaNova)", Some(64_000), false, true, 7, 15, 54),
        ],
        _ => Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catalog_has_valid_api_key_portal_urls() {
        let catalog = provider_catalog();
        assert!(!catalog.is_empty());
        for entry in catalog {
            if entry.category == "custom" {
                continue;
            }
            assert!(
                entry.docs_url.starts_with("https://"),
                "provider `{}` missing https:// docs_url: {:?}",
                entry.platform,
                entry.docs_url
            );
        }
    }

    #[test]
    fn parses_monthly_budget_labels_accurately() {
        assert_eq!(parse_monthly_budget_tokens("~50-100M"), 100_000_000);
        assert_eq!(parse_monthly_budget_tokens("~18-45M"), 45_000_000);
        assert_eq!(parse_monthly_budget_tokens("~1-3M"), 3_000_000);
        assert_eq!(parse_monthly_budget_tokens("~2-3M (200/hr)"), 3_000_000);
        assert_eq!(parse_monthly_budget_tokens("~3M (credits)"), 3_000_000);
        assert_eq!(parse_monthly_budget_tokens("500K/day"), 15_000_000);
        assert_eq!(parse_monthly_budget_tokens("1.5M per day"), 45_000_000);
        assert_eq!(parse_monthly_budget_tokens("200K daily, free"), 6_000_000);
        assert_eq!(parse_monthly_budget_tokens("100k 24h"), 3_000_000);
        // Non-token units and non-numeric labels return 0.
        assert_eq!(parse_monthly_budget_tokens("100k rpd"), 0);
        assert_eq!(parse_monthly_budget_tokens("10k rpm"), 0);
        assert_eq!(parse_monthly_budget_tokens("50k requests"), 0);
        assert_eq!(parse_monthly_budget_tokens("10k neurons"), 0);
        assert_eq!(parse_monthly_budget_tokens("credits-based"), 0);
        assert_eq!(parse_monthly_budget_tokens("promo (trial)"), 0);
        assert_eq!(parse_monthly_budget_tokens("free · 200/hr per IP"), 0);
        assert_eq!(parse_monthly_budget_tokens("~? (anon)"), 0);
        assert_eq!(parse_monthly_budget_tokens(""), 0);
        assert_eq!(parse_monthly_budget_tokens("50ms latency"), 0);
    }

    #[test]
    fn effective_budget_precedence_and_derived_flag() {
        assert_eq!(effective_monthly_budget_tokens(Some("~30M"), Some(5_000_000), Some(100_000)), (30_000_000, false));
        assert_eq!(effective_monthly_budget_tokens(Some("credits-based"), Some(7_000_000), Some(100_000)), (7_000_000, false));
        assert_eq!(effective_monthly_budget_tokens(Some("credits-based"), None, Some(500_000)), (15_000_000, true));
        assert_eq!(effective_monthly_budget_tokens(None, Some(0), Some(200_000)), (6_000_000, true));
        assert_eq!(effective_monthly_budget_tokens(Some("promo (trial)"), None, None), (0, false));
    }
}
