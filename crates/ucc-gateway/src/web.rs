use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::sync::OnceLock;
use std::time::Duration;

use regex::Regex;
use reqwest::redirect::Policy;
use ucc_core::{
    Result, UccError, WebFetchRequest, WebFetchResponse, WebSearchRequest, WebSearchResponse,
    WebSearchResultItem,
};
use url::Url;

use crate::GatewayClient;

const DEFAULT_MAX_FETCH_CHARS: usize = 24_000;
const MAX_REDIRECTS: usize = 5;

/// Returns `true` if `ip` belongs to loopback, private, link-local, CGNAT, metadata,
/// multicast, documentation, or unspecified ranges (SSRF guard).
pub fn is_blocked_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => is_blocked_ipv4(v4),
        IpAddr::V6(v6) => is_blocked_ipv6(v6),
    }
}

fn is_blocked_ipv4(ip: Ipv4Addr) -> bool {
    let [a, b, c, _] = ip.octets();
    // 0.0.0.0/8 (this-network / unspecified)
    a == 0
        // 10.0.0.0/8 (RFC1918)
        || a == 10
        // 100.64.0.0/10 (CGNAT RFC6598)
        || (a == 100 && (64..=127).contains(&b))
        // 127.0.0.0/8 (loopback)
        || a == 127
        // 169.254.0.0/16 (link-local + cloud metadata 169.254.169.254)
        || (a == 169 && b == 254)
        // 172.16.0.0/12 (RFC1918)
        || (a == 172 && (16..=31).contains(&b))
        // 192.0.0.0/24 (IETF protocol assignments)
        || (a == 192 && b == 0 && c == 0)
        // 192.0.2.0/24 (TEST-NET-1)
        || (a == 192 && b == 0 && c == 2)
        // 192.168.0.0/16 (RFC1918)
        || (a == 192 && b == 168)
        // 198.18.0.0/15 (benchmarking)
        || (a == 198 && (18..=19).contains(&b))
        // 198.51.100.0/24 (TEST-NET-2)
        || (a == 198 && b == 51 && c == 100)
        // 203.0.113.0/24 (TEST-NET-3)
        || (a == 203 && b == 0 && c == 113)
        // 224.0.0.0/4 (multicast) & 240.0.0.0/4 (reserved/broadcast)
        || a >= 224
}

fn is_blocked_ipv6(ip: Ipv6Addr) -> bool {
    if ip.is_unspecified() || ip.is_loopback() || ip.is_multicast() {
        return true;
    }
    if let Some(mapped) = ip.to_ipv4_mapped() {
        return is_blocked_ipv4(mapped);
    }
    let seg = ip.segments();
    // fc00::/7 (Unique Local Address)
    (seg[0] & 0xfe00) == 0xfc00
        // fe80::/10 (Link-local)
        || (seg[0] & 0xffc0) == 0xfe80
        // 2001:db8::/32 (Documentation)
        || (seg[0] == 0x2001 && seg[1] == 0x0db8)
}

/// Validates that `raw_url` uses `http`/`https` and does not target a blocked literal host/IP.
pub fn validate_public_url(raw_url: &str) -> Result<Url> {
    let url = Url::parse(raw_url.trim())
        .map_err(|e| UccError::InvalidInput(format!("Invalid URL '{raw_url}': {e}")))?;
    match url.scheme() {
        "http" | "https" => {}
        other => {
            return Err(UccError::InvalidInput(format!(
                "Blocked URL scheme '{other}'; only http and https are allowed"
            )));
        }
    }
    let host = url
        .host_str()
        .ok_or_else(|| UccError::InvalidInput("URL is missing a host".to_string()))?;
    let host_clean = host.trim_matches(['[', ']']).to_ascii_lowercase();
    if host_clean == "localhost"
        || host_clean.ends_with(".localhost")
        || host_clean.ends_with(".local")
        || host_clean.ends_with(".internal")
    {
        return Err(UccError::InvalidInput(format!(
            "Blocked internal hostname '{host_clean}'"
        )));
    }
    if let Ok(ip) = host_clean.parse::<IpAddr>() {
        if is_blocked_ip(ip) {
            return Err(UccError::InvalidInput(format!(
                "Blocked non-public IP address '{ip}'"
            )));
        }
    }
    Ok(url)
}

async fn resolve_and_validate(url: &Url) -> Result<Vec<SocketAddr>> {
    let host = url
        .host_str()
        .ok_or_else(|| UccError::InvalidInput("URL is missing a host".to_string()))?
        .trim_matches(['[', ']']);
    let port = url.port_or_known_default().unwrap_or(80);

    let addrs: Vec<SocketAddr> = tokio::net::lookup_host((host, port))
        .await
        .map_err(|e| UccError::Gateway {
            status: None,
            code: Some("dns".to_string()),
            message: format!("DNS resolution failed for '{host}': {e}"),
        })?
        .collect();

    if addrs.is_empty() {
        return Err(UccError::Gateway {
            status: None,
            code: Some("dns".to_string()),
            message: format!("No IP addresses resolved for '{host}'"),
        });
    }
    for addr in &addrs {
        if is_blocked_ip(addr.ip()) {
            return Err(UccError::InvalidInput(format!(
                "Blocked SSRF target: '{host}' resolved to non-public IP {}",
                addr.ip()
            )));
        }
    }
    Ok(addrs)
}

/// Fetches a public HTTP(S) URL with DNS-pinned SSRF protection and manual redirect validation.
pub async fn fetch_with_ssrf_guard(req: &WebFetchRequest) -> Result<WebFetchResponse> {
    let max_chars = req.max_chars.unwrap_or(DEFAULT_MAX_FETCH_CHARS).max(1);
    let mut current = validate_public_url(&req.url)?;

    for hop in 0..=MAX_REDIRECTS {
        let addrs = resolve_and_validate(&current).await?;
        let host = current
            .host_str()
            .ok_or_else(|| UccError::InvalidInput("URL missing host".to_string()))?
            .trim_matches(['[', ']'])
            .to_string();

        let client = reqwest::Client::builder()
            .redirect(Policy::none())
            .timeout(Duration::from_secs(20))
            .user_agent("AetherForge/0.1")
            .resolve_to_addrs(&host, &addrs)
            .build()
            .map_err(|e| UccError::Gateway {
                status: None,
                code: Some("http_init".to_string()),
                message: e.to_string(),
            })?;

        let resp = client
            .get(current.clone())
            .send()
            .await
            .map_err(|e| UccError::Gateway {
                status: None,
                code: Some("fetch_failed".to_string()),
                message: format!("Failed to fetch '{}': {e}", current),
            })?;

        let status = resp.status();
        if status.is_redirection() {
            if hop >= MAX_REDIRECTS {
                return Err(UccError::Gateway {
                    status: Some(status.as_u16()),
                    code: Some("too_many_redirects".to_string()),
                    message: format!("Too many redirects fetching '{}'", req.url),
                });
            }
            let loc = resp
                .headers()
                .get(reqwest::header::LOCATION)
                .and_then(|v| v.to_str().ok())
                .ok_or_else(|| UccError::Gateway {
                    status: Some(status.as_u16()),
                    code: Some("invalid_redirect".to_string()),
                    message: "Redirect response missing Location header".to_string(),
                })?;
            let next = current
                .join(loc)
                .map_err(|e| UccError::InvalidInput(format!("Invalid redirect URL '{loc}': {e}")))?;
            current = validate_public_url(next.as_str())?;
            continue;
        }

        let content_type = resp
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .map(ToOwned::to_owned);
        let raw_body = resp.text().await.map_err(|e| UccError::Gateway {
            status: Some(status.as_u16()),
            code: Some("fetch_body".to_string()),
            message: e.to_string(),
        })?;

        let is_html = content_type
            .as_deref()
            .map(|ct| ct.to_ascii_lowercase().contains("html"))
            .unwrap_or_else(|| raw_body.trim_start().starts_with('<'));

        let (title, cleaned) = if is_html {
            html_to_text(&raw_body)
        } else {
            (None, raw_body)
        };

        let char_count = cleaned.chars().count();
        let truncated = char_count > max_chars;
        let content = if truncated {
            cleaned.chars().take(max_chars).collect()
        } else {
            cleaned
        };

        return Ok(WebFetchResponse {
            url: current.to_string(),
            status: status.as_u16(),
            content_type,
            title,
            content,
            truncated,
        });
    }

    Err(UccError::Gateway {
        status: None,
        code: Some("fetch_exhausted".to_string()),
        message: "Redirect limit reached".to_string(),
    })
}

fn re_title() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"(?is)<title[^>]*>(.*?)</title>").unwrap())
}

fn re_comments() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"(?s)<!--.*?-->").unwrap())
}

fn re_skip_blocks() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"(?is)<(script|style|noscript|svg|head)\b[^>]*>.*?</(script|style|noscript|svg|head)>")
            .unwrap()
    })
}

fn re_block_breaks() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"(?i)</?(?:br|p|div|li|tr|h[1-6]|section|article|header|footer|pre|blockquote)\b[^>]*>")
            .unwrap()
    })
}

fn re_tags() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"(?s)<[^>]+>").unwrap())
}

fn re_ws() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"[ \t\r\f\v]+").unwrap())
}

fn re_newlines() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"\n{3,}").unwrap())
}

fn re_num_entity() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"&#(x?[0-9a-fA-F]+);").unwrap())
}

fn re_ddg_link() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r#"(?is)<a[^>]*class="[^"]*result__a[^"]*"[^>]*href="([^"]+)"[^>]*>(.*?)</a>"#)
            .unwrap()
    })
}

fn re_ddg_snippet() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r#"(?is)<(?:a|div)[^>]*class="[^"]*result__snippet[^"]*"[^>]*>(.*?)</(?:a|div)>"#)
            .unwrap()
    })
}

fn ddg_base_url() -> &'static Url {
    static URL: OnceLock<Url> = OnceLock::new();
    URL.get_or_init(|| Url::parse("https://html.duckduckgo.com/html/").unwrap())
}

/// Converts HTML into readable plain text while extracting `<title>`.
pub fn html_to_text(html: &str) -> (Option<String>, String) {
    let title = re_title()
        .captures(html)
        .and_then(|c| c.get(1))
        .map(|m| decode_html_entities(m.as_str()).trim().to_string())
        .filter(|s| !s.is_empty());

    let s = re_comments().replace_all(html, " ");
    let s = re_skip_blocks().replace_all(&s, " ");
    let s = re_block_breaks().replace_all(&s, "\n");
    let s = re_tags().replace_all(&s, "");
    let s = decode_html_entities(&s);
    let s = re_ws().replace_all(&s, " ");
    let s = s
        .lines()
        .map(str::trim)
        .collect::<Vec<_>>()
        .join("\n");
    let s = re_newlines().replace_all(&s, "\n\n").trim().to_string();

    (title, s)
}

fn decode_html_entities(input: &str) -> String {
    let out = input
        .replace("&nbsp;", " ")
        .replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&apos;", "'");

    re_num_entity()
        .replace_all(&out, |caps: &regex::Captures| {
            let token = &caps[1];
            let code = if let Some(hex) = token.strip_prefix('x').or_else(|| token.strip_prefix('X')) {
                u32::from_str_radix(hex, 16).ok()
            } else {
                token.parse::<u32>().ok()
            };
            code.and_then(char::from_u32)
                .map(|c| c.to_string())
                .unwrap_or_else(|| caps[0].to_string())
        })
        .into_owned()
}

/// Filters search results by `allowed_domains` and `blocked_domains`.
pub fn filter_by_domains(
    items: Vec<WebSearchResultItem>,
    allowed: &[String],
    blocked: &[String],
) -> Vec<WebSearchResultItem> {
    let allow_norm: Vec<String> = allowed
        .iter()
        .map(|d| d.trim().to_ascii_lowercase().trim_start_matches('.').to_string())
        .filter(|d| !d.is_empty())
        .collect();
    let block_norm: Vec<String> = blocked
        .iter()
        .map(|d| d.trim().to_ascii_lowercase().trim_start_matches('.').to_string())
        .filter(|d| !d.is_empty())
        .collect();

    let matches_domain = |host: &str, domain: &str| {
        host == domain || host.ends_with(&format!(".{domain}"))
    };

    items
        .into_iter()
        .filter(|item| {
            let Some(host) = Url::parse(&item.url)
                .ok()
                .and_then(|u| u.host_str().map(|h| h.to_ascii_lowercase()))
            else {
                return allow_norm.is_empty();
            };
            if block_norm.iter().any(|d| matches_domain(&host, d)) {
                return false;
            }
            if !allow_norm.is_empty() && !allow_norm.iter().any(|d| matches_domain(&host, d)) {
                return false;
            }
            true
        })
        .collect()
}

fn unwrap_ddg_url(raw_href: &str) -> String {
    let decoded = decode_html_entities(raw_href);
    let candidate = if decoded.starts_with("//") {
        format!("https:{decoded}")
    } else {
        decoded
    };
    if let Ok(url) = Url::parse(&candidate) {
        if let Some((_, target)) = url.query_pairs().find(|(k, _)| k == "uddg") {
            return target.into_owned();
        }
    }
    candidate
}

fn parse_duckduckgo_html(html: &str) -> Vec<WebSearchResultItem> {
    let snippets: Vec<String> = re_ddg_snippet()
        .captures_iter(html)
        .filter_map(|c| c.get(1))
        .map(|m| {
            let plain = re_tags().replace_all(m.as_str(), "");
            decode_html_entities(&plain).trim().to_string()
        })
        .collect();

    re_ddg_link()
        .captures_iter(html)
        .enumerate()
        .filter_map(|(i, caps)| {
            let href = caps.get(1)?.as_str();
            let raw_title = caps.get(2)?.as_str();
            let url = unwrap_ddg_url(href);
            if !(url.starts_with("http://") || url.starts_with("https://")) {
                return None;
            }
            let title = decode_html_entities(&re_tags().replace_all(raw_title, ""))
                .trim()
                .to_string();
            let snippet = snippets.get(i).cloned().filter(|s| !s.is_empty());
            Some(WebSearchResultItem {
                kind: "web_search_result".to_string(),
                url,
                title,
                encrypted_content: None,
                page_age: None,
                snippet,
            })
        })
        .collect()
}

impl GatewayClient {
    pub async fn web_search_impl(&self, req: &WebSearchRequest) -> Result<WebSearchResponse> {
        let query = req.query.trim();
        if query.is_empty() {
            return Err(UccError::InvalidInput("Search query cannot be empty".to_string()));
        }
        let max_results = req.max_results.clamp(1, 20) as usize;

        // 1. Prefer enabled vault search provider keys (Tavily / Exa / Brave / Firecrawl).
        if let Some(store) = self.store() {
            if let Ok(keys) = store.list_decrypted_enabled_keys_for_routing() {
                for (info, secret) in keys {
                    if secret.trim().is_empty() {
                        continue;
                    }
                    let plat = info.platform.trim().to_ascii_lowercase();
                    let found = match plat.as_str() {
                        "tavily" => search_via_tavily(self.http(), &secret, query, max_results).await.ok(),
                        "exa" => search_via_exa(self.http(), &secret, query, max_results).await.ok(),
                        "brave" => search_via_brave(self.http(), &secret, query, max_results).await.ok(),
                        "firecrawl" => search_via_firecrawl(self.http(), &secret, query, max_results).await.ok(),
                        _ => None,
                    };
                    if let Some(items) = found {
                        let mut filtered = filter_by_domains(items, &req.allowed_domains, &req.blocked_domains);
                        filtered.truncate(max_results);
                        if !filtered.is_empty() {
                            return Ok(WebSearchResponse {
                                query: query.to_string(),
                                source: format!("vault:{plat}"),
                                results: filtered,
                            });
                        }
                    }
                }
            }
        }

        // 2. Prefer FreeLLMAPI /mcp web_search tool when in external Connect/Launch mode.
        if !matches!(self.config().mode, ucc_core::GatewayMode::BuiltIn) {
            let mcp_args = serde_json::json!({
                "query": query,
                "max_results": (max_results.max(5)).min(20),
                "topic": "general"
            });
            if let Ok(val) = self.call_gateway_mcp_tool("web_search", mcp_args).await {
                if let Some(arr) = val.get("results").and_then(|v| v.as_array()) {
                    let items: Vec<WebSearchResultItem> = arr
                        .iter()
                        .filter_map(|r| {
                            let url = r.get("url")?.as_str()?.to_string();
                            let title = r
                                .get("title")
                                .and_then(|v| v.as_str())
                                .unwrap_or(&url)
                                .to_string();
                            let snippet = r
                                .get("content")
                                .or_else(|| r.get("snippet"))
                                .and_then(|v| v.as_str())
                                .map(ToOwned::to_owned);
                            Some(WebSearchResultItem {
                                kind: "web_search_result".to_string(),
                                url,
                                title,
                                encrypted_content: None,
                                page_age: None,
                                snippet,
                            })
                        })
                        .collect();
                    let mut filtered = filter_by_domains(items, &req.allowed_domains, &req.blocked_domains);
                    filtered.truncate(max_results);
                    return Ok(WebSearchResponse {
                        query: query.to_string(),
                        source: "freellmapi_mcp".to_string(),
                        results: filtered,
                    });
                }
            }
        }

        // 3. Fallback: DuckDuckGo HTML search.
        let mut ddg_url = ddg_base_url().clone();
        ddg_url.query_pairs_mut().append_pair("q", query);

        let resp = self
            .http()
            .get(ddg_url)
            .header(
                reqwest::header::USER_AGENT,
                "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AetherForge/0.1",
            )
            .timeout(Duration::from_secs(15))
            .send()
            .await
            .map_err(|e| UccError::Gateway {
                status: None,
                code: Some("search_failed".to_string()),
                message: format!("DuckDuckGo search failed: {e}"),
            })?;

        let html = resp.text().await.map_err(|e| UccError::Gateway {
            status: None,
            code: Some("search_body".to_string()),
            message: e.to_string(),
        })?;
        let raw_items = parse_duckduckgo_html(&html);
        let mut filtered = filter_by_domains(raw_items, &req.allowed_domains, &req.blocked_domains);
        filtered.truncate(max_results);

        Ok(WebSearchResponse {
            query: query.to_string(),
            source: "duckduckgo".to_string(),
            results: filtered,
        })
    }

    pub async fn web_fetch_impl(&self, req: &WebFetchRequest) -> Result<WebFetchResponse> {
        fetch_with_ssrf_guard(req).await
    }
}

async fn search_via_tavily(
    http: &reqwest::Client,
    api_key: &str,
    query: &str,
    max_results: usize,
) -> Result<Vec<WebSearchResultItem>> {
    let resp = http
        .post("https://api.tavily.com/search")
        .header(reqwest::header::CONTENT_TYPE, "application/json")
        .timeout(Duration::from_secs(12))
        .json(&serde_json::json!({
            "api_key": api_key.trim(),
            "query": query,
            "max_results": max_results.clamp(1, 20)
        }))
        .send()
        .await
        .map_err(|e| UccError::Gateway { status: None, code: Some("tavily".into()), message: e.to_string() })?;
    if !resp.status().is_success() {
        return Err(UccError::Gateway { status: Some(resp.status().as_u16()), code: Some("tavily".into()), message: "Tavily search failed".into() });
    }
    let val: serde_json::Value = resp.json().await.map_err(|e| UccError::Gateway { status: None, code: Some("tavily".into()), message: e.to_string() })?;
    Ok(val
        .get("results")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|r| {
                    let url = r.get("url")?.as_str()?.to_string();
                    let title = r.get("title").and_then(|v| v.as_str()).unwrap_or(&url).to_string();
                    let snippet = r.get("content").and_then(|v| v.as_str()).map(ToOwned::to_owned);
                    Some(WebSearchResultItem { kind: "web_search_result".into(), url, title, encrypted_content: None, page_age: None, snippet })
                })
                .collect()
        })
        .unwrap_or_default())
}

async fn search_via_exa(
    http: &reqwest::Client,
    api_key: &str,
    query: &str,
    max_results: usize,
) -> Result<Vec<WebSearchResultItem>> {
    let resp = http
        .post("https://api.exa.ai/search")
        .header("x-api-key", api_key.trim())
        .header(reqwest::header::CONTENT_TYPE, "application/json")
        .timeout(Duration::from_secs(12))
        .json(&serde_json::json!({
            "query": query,
            "numResults": max_results.clamp(1, 20),
            "contents": { "text": { "maxCharacters": 400 } }
        }))
        .send()
        .await
        .map_err(|e| UccError::Gateway { status: None, code: Some("exa".into()), message: e.to_string() })?;
    if !resp.status().is_success() {
        return Err(UccError::Gateway { status: Some(resp.status().as_u16()), code: Some("exa".into()), message: "Exa search failed".into() });
    }
    let val: serde_json::Value = resp.json().await.map_err(|e| UccError::Gateway { status: None, code: Some("exa".into()), message: e.to_string() })?;
    Ok(val
        .get("results")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|r| {
                    let url = r.get("url")?.as_str()?.to_string();
                    let title = r.get("title").and_then(|v| v.as_str()).unwrap_or(&url).to_string();
                    let snippet = r.get("text").and_then(|v| v.as_str()).map(ToOwned::to_owned);
                    Some(WebSearchResultItem { kind: "web_search_result".into(), url, title, encrypted_content: None, page_age: None, snippet })
                })
                .collect()
        })
        .unwrap_or_default())
}

async fn search_via_brave(
    http: &reqwest::Client,
    api_key: &str,
    query: &str,
    max_results: usize,
) -> Result<Vec<WebSearchResultItem>> {
    let mut url = Url::parse("https://api.search.brave.com/res/v1/web/search").unwrap();
    url.query_pairs_mut()
        .append_pair("q", query)
        .append_pair("count", &max_results.clamp(1, 20).to_string());
    let resp = http
        .get(url)
        .header("X-Subscription-Token", api_key.trim())
        .timeout(Duration::from_secs(12))
        .send()
        .await
        .map_err(|e| UccError::Gateway { status: None, code: Some("brave".into()), message: e.to_string() })?;
    if !resp.status().is_success() {
        return Err(UccError::Gateway { status: Some(resp.status().as_u16()), code: Some("brave".into()), message: "Brave search failed".into() });
    }
    let val: serde_json::Value = resp.json().await.map_err(|e| UccError::Gateway { status: None, code: Some("brave".into()), message: e.to_string() })?;
    Ok(val
        .get("web")
        .and_then(|w| w.get("results"))
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|r| {
                    let url = r.get("url")?.as_str()?.to_string();
                    let title = r.get("title").and_then(|v| v.as_str()).unwrap_or(&url).to_string();
                    let snippet = r.get("description").and_then(|v| v.as_str()).map(ToOwned::to_owned);
                    Some(WebSearchResultItem { kind: "web_search_result".into(), url, title, encrypted_content: None, page_age: None, snippet })
                })
                .collect()
        })
        .unwrap_or_default())
}

async fn search_via_firecrawl(
    http: &reqwest::Client,
    api_key: &str,
    query: &str,
    max_results: usize,
) -> Result<Vec<WebSearchResultItem>> {
    let resp = http
        .post("https://api.firecrawl.dev/v1/search")
        .header(reqwest::header::AUTHORIZATION, format!("Bearer {}", api_key.trim()))
        .header(reqwest::header::CONTENT_TYPE, "application/json")
        .timeout(Duration::from_secs(12))
        .json(&serde_json::json!({ "query": query, "limit": max_results.clamp(1, 20) }))
        .send()
        .await
        .map_err(|e| UccError::Gateway { status: None, code: Some("firecrawl".into()), message: e.to_string() })?;
    if !resp.status().is_success() {
        return Err(UccError::Gateway { status: Some(resp.status().as_u16()), code: Some("firecrawl".into()), message: "Firecrawl search failed".into() });
    }
    let val: serde_json::Value = resp.json().await.map_err(|e| UccError::Gateway { status: None, code: Some("firecrawl".into()), message: e.to_string() })?;
    Ok(val
        .get("data")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|r| {
                    let url = r.get("url")?.as_str()?.to_string();
                    let title = r.get("title").and_then(|v| v.as_str()).unwrap_or(&url).to_string();
                    let snippet = r.get("description").and_then(|v| v.as_str()).map(ToOwned::to_owned);
                    Some(WebSearchResultItem { kind: "web_search_result".into(), url, title, encrypted_content: None, page_age: None, snippet })
                })
                .collect()
        })
        .unwrap_or_default())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blocks_non_public_ips() {
        assert!(is_blocked_ip("127.0.0.1".parse().unwrap()));
        assert!(is_blocked_ip("10.0.0.5".parse().unwrap()));
        assert!(is_blocked_ip("172.16.0.1".parse().unwrap()));
        assert!(is_blocked_ip("192.168.1.1".parse().unwrap()));
        assert!(is_blocked_ip("169.254.169.254".parse().unwrap()));
        assert!(is_blocked_ip("100.64.0.10".parse().unwrap()));
        assert!(is_blocked_ip("0.0.0.0".parse().unwrap()));
        assert!(is_blocked_ip("::1".parse().unwrap()));
        assert!(is_blocked_ip("fc00::1".parse().unwrap()));
        assert!(is_blocked_ip("fe80::1".parse().unwrap()));
        assert!(is_blocked_ip("::ffff:127.0.0.1".parse().unwrap()));

        assert!(!is_blocked_ip("1.1.1.1".parse().unwrap()));
        assert!(!is_blocked_ip("8.8.8.8".parse().unwrap()));
        assert!(!is_blocked_ip("2606:4700:4700::1111".parse().unwrap()));
    }

    #[test]
    fn validates_public_urls() {
        assert!(validate_public_url("https://example.com/docs").is_ok());
        assert!(validate_public_url("file:///etc/passwd").is_err());
        assert!(validate_public_url("http://127.0.0.1:31415/api/ping").is_err());
        assert!(validate_public_url("http://localhost:8082/health").is_err());
        assert!(validate_public_url("http://169.254.169.254/latest/meta-data").is_err());
        assert!(validate_public_url("http://service.internal/secret").is_err());
    }

    #[test]
    fn strips_html_cleanly() {
        let html = r#"
            <html><head><title>Hello &amp; World</title><style>.x{color:red}</style></head>
            <body><script>alert(1)</script><h1>Heading</h1><p>Line 1<br>Line 2 &lt;ok&gt;</p></body></html>
        "#;
        let (title, text) = html_to_text(html);
        assert_eq!(title.as_deref(), Some("Hello & World"));
        assert!(text.contains("Heading"));
        assert!(text.contains("Line 1"));
        assert!(text.contains("Line 2 <ok>"));
        assert!(!text.contains("alert(1)"));
        assert!(!text.contains("color:red"));
    }

    #[test]
    fn filters_domains() {
        let items = vec![
            WebSearchResultItem {
                kind: "web_search_result".into(),
                url: "https://docs.rs/tokio".into(),
                title: "docs.rs".into(),
                encrypted_content: None,
                page_age: None,
                snippet: None,
            },
            WebSearchResultItem {
                kind: "web_search_result".into(),
                url: "https://spam.example/x".into(),
                title: "spam".into(),
                encrypted_content: None,
                page_age: None,
                snippet: None,
            },
        ];
        let res = filter_by_domains(items, &["docs.rs".into()], &["spam.example".into()]);
        assert_eq!(res.len(), 1);
        assert_eq!(res[0].url, "https://docs.rs/tokio");
    }
}
