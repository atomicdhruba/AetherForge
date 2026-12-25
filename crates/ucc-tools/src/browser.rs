//! Obscura-inspired built-in agent browser manager (CDP via Chromium/Edge or external Obscura endpoint).

use std::net::TcpListener;
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use serde_json::{json, Value};
use tokio::process::{Child, Command};
use tokio::sync::Mutex;
use tokio_tungstenite::tungstenite::Message;
use ucc_core::{
    BrowserActionRequest, BrowserActionResult, BrowserRefElement, BrowserSessionInfo, Result,
    UccError,
};
use uuid::Uuid;

const ENGINE_BUILTIN: &str = "builtin_chromium";
const ENGINE_OBSCURA_CDP: &str = "obscura_cdp";
const MAX_STORED_ERRORS: usize = 50;
const MAX_REFS: usize = 80;
const MAX_LINKS: usize = 100;

const STEALTH_INIT_SCRIPT: &str = r#"
(() => {
  try {
    Object.defineProperty(navigator, 'webdriver', { get: () => undefined, configurable: true });
  } catch (_) {}
  try {
    if (!window.chrome) {
      window.chrome = { runtime: {} };
    }
  } catch (_) {}
  try {
    Object.defineProperty(navigator, 'languages', { get: () => ['en-US', 'en'], configurable: true });
  } catch (_) {}
})();
"#;

const SNAPSHOT_REFS_JS: &str = r#"
(() => {
  const MAX_REFS = 80;
  const selector = [
    'a[href]',
    'button',
    'input:not([type="hidden"])',
    'textarea',
    'select',
    '[role="button"]',
    '[role="link"]',
    '[role="tab"]',
    '[role="menuitem"]',
    '[role="checkbox"]',
    '[role="radio"]',
    '[role="textbox"]',
    '[tabindex]:not([tabindex="-1"])'
  ].join(',');

  // Clear stale markers
  for (const prev of document.querySelectorAll('[data-af-ref]')) {
    prev.removeAttribute('data-af-ref');
  }
  const refMap = {};
  const refs = [];
  let idx = 0;

  const isVisible = (el) => {
    const style = window.getComputedStyle(el);
    if (!style || style.display === 'none' || style.visibility === 'hidden' || Number(style.opacity) === 0) {
      return false;
    }
    const r = el.getBoundingClientRect();
    return r.width > 0 && r.height > 0;
  };

  const clean = (s) => (s || '').replace(/\s+/g, ' ').trim().slice(0, 120);

  const labelFor = (el) => {
    const aria = el.getAttribute('aria-label');
    if (aria && aria.trim()) return clean(aria);
    if (el.id) {
      const lbl = document.querySelector(`label[for="${CSS.escape(el.id)}"]`);
      if (lbl && lbl.innerText) return clean(lbl.innerText);
    }
    const tag = el.tagName.toLowerCase();
    if (tag === 'input' || tag === 'textarea') {
      return clean(el.getAttribute('placeholder') || el.getAttribute('name') || el.getAttribute('title') || el.type || tag);
    }
    return clean(el.innerText || el.textContent || el.getAttribute('title') || el.getAttribute('name') || '');
  };

  for (const el of document.querySelectorAll(selector)) {
    if (idx >= MAX_REFS) break;
    if (!isVisible(el)) continue;
    idx += 1;
    const key = `e${idx}`;
    const refId = `@${key}`;
    el.setAttribute('data-af-ref', key);
    refMap[key] = el;

    const tag = el.tagName.toLowerCase();
    const role = el.getAttribute('role') || undefined;
    const href = tag === 'a' ? (el.getAttribute('href') || undefined) : undefined;
    const value = (tag === 'input' || tag === 'textarea' || tag === 'select')
      ? (typeof el.value === 'string' && el.value.length > 0 ? el.value.slice(0, 120) : undefined)
      : undefined;
    const placeholder = el.getAttribute('placeholder') || undefined;
    const disabled = Boolean(el.disabled || el.getAttribute('aria-disabled') === 'true');
    refs.push({ refId, tag, role, label: labelFor(el), href, value, placeholder, disabled });
  }
  window.__afRefs = refMap;

  const text = (document.body?.innerText || '').replace(/\n{3,}/g, '\n\n').trim().slice(0, 6000);
  return JSON.stringify({
    url: location.href,
    title: document.title || '',
    refs,
    text
  });
})()
"#;

const MARKDOWN_EXTRACT_JS: &str = r#"
(() => {
  const MAX_CHARS = 16000;
  const skipTags = new Set(['SCRIPT', 'STYLE', 'NOSCRIPT', 'SVG', 'PATH', 'IFRAME', 'TEMPLATE']);
  const root = document.querySelector('main, article, [role="main"]') || document.body;
  if (!root) return JSON.stringify({ url: location.href, title: document.title || '', markdown: '' });

  const cleanInline = (s) => (s || '').replace(/\s+/g, ' ');
  const render = (node, depth = 0) => {
    if (!node) return '';
    if (node.nodeType === Node.TEXT_NODE) {
      return cleanInline(node.textContent || '');
    }
    if (node.nodeType !== Node.ELEMENT_NODE) return '';
    const tag = node.tagName;
    if (skipTags.has(tag)) return '';
    const style = window.getComputedStyle(node);
    if (style && (style.display === 'none' || style.visibility === 'hidden')) return '';

    const children = () => Array.from(node.childNodes).map((c) => render(c, depth + 1)).join('');

    switch (tag) {
      case 'H1': return `\n\n# ${children().trim()}\n\n`;
      case 'H2': return `\n\n## ${children().trim()}\n\n`;
      case 'H3': return `\n\n### ${children().trim()}\n\n`;
      case 'H4': return `\n\n#### ${children().trim()}\n\n`;
      case 'H5': return `\n\n##### ${children().trim()}\n\n`;
      case 'H6': return `\n\n###### ${children().trim()}\n\n`;
      case 'P': {
        const t = children().trim();
        return t ? `\n\n${t}\n\n` : '';
      }
      case 'BR': return '\n';
      case 'HR': return '\n\n---\n\n';
      case 'STRONG':
      case 'B': {
        const t = children().trim();
        return t ? `**${t}**` : '';
      }
      case 'EM':
      case 'I': {
        const t = children().trim();
        return t ? `*${t}*` : '';
      }
      case 'PRE': return `\n\n\`\`\`\n${(node.innerText || node.textContent || '').trim()}\n\`\`\`\n\n`;
      case 'CODE': {
        if (node.parentElement && node.parentElement.tagName === 'PRE') return node.textContent || '';
        const t = (node.textContent || '').trim();
        return t ? `\`${t}\`` : '';
      }
      case 'A': {
        const text = children().trim();
        const href = node.href || node.getAttribute('href') || '';
        if (!href) return text;
        if (!text) return href;
        return `[${text}](${href})`;
      }
      case 'LI': {
        const t = children().trim().replace(/\n+/g, ' ');
        return t ? `\n- ${t}` : '';
      }
      case 'UL':
      case 'OL': return `\n${children()}\n\n`;
      case 'BLOCKQUOTE': {
        const t = children().trim().split('\n').map((l) => `> ${l}`).join('\n');
        return t ? `\n\n${t}\n\n` : '';
      }
      case 'TABLE': {
        const rows = Array.from(node.querySelectorAll('tr'));
        if (!rows.length) return '';
        const lines = [];
        rows.forEach((tr, ri) => {
          const cells = Array.from(tr.querySelectorAll('th, td')).map((c) => cleanInline(c.innerText || c.textContent || '').trim().replace(/\|/g, '\\|'));
          if (!cells.length) return;
          lines.push(`| ${cells.join(' | ')} |`);
          if (ri === 0) lines.push(`| ${cells.map(() => '---').join(' | ')} |`);
        });
        return lines.length ? `\n\n${lines.join('\n')}\n\n` : '';
      }
      default:
        return children();
    }
  };

  let md = render(root)
    .replace(/[ \t]+\n/g, '\n')
    .replace(/\n{3,}/g, '\n\n')
    .trim();
  if (md.length > MAX_CHARS) {
    md = md.slice(0, MAX_CHARS) + '\n\n… (truncated)';
  }
  return JSON.stringify({ url: location.href, title: document.title || '', markdown: md });
})()
"#;

const EXTRACT_LINKS_JS: &str = r#"
(() => {
  const MAX_LINKS = 100;
  const seen = new Set();
  const links = [];
  for (const a of document.querySelectorAll('a[href]')) {
    if (links.length >= MAX_LINKS) break;
    const style = window.getComputedStyle(a);
    if (!style || style.display === 'none' || style.visibility === 'hidden') continue;
    const r = a.getBoundingClientRect();
    if (r.width === 0 && r.height === 0) continue;
    const href = a.href || a.getAttribute('href') || '';
    if (!href || href.startsWith('javascript:') || seen.has(href)) continue;
    seen.add(href);
    const label = (a.innerText || a.textContent || a.getAttribute('aria-label') || '').replace(/\s+/g, ' ').trim().slice(0, 100);
    links.push(label ? `${label} -> ${href}` : href);
  }
  return JSON.stringify({ url: location.href, title: document.title || '', links });
})()
"#;

struct BrowserState {
    child: Option<Child>,
    engine: String,
    binary_path: Option<String>,
    debug_port: Option<u16>,
    cdp_url: Option<String>,
    user_data_dir: Option<PathBuf>,
    current_url: Option<String>,
    ws_url: String,
    stealth: bool,
    next_id: AtomicU64,
    console_errors: Vec<String>,
    network_errors: Vec<String>,
}

/// Manages either a lazily launched headless Chromium/Edge instance or an attached external
/// Obscura / CDP WebSocket endpoint.
#[derive(Clone, Default)]
pub struct BrowserManager {
    state: Arc<Mutex<Option<BrowserState>>>,
    http: reqwest::Client,
}

impl std::fmt::Debug for BrowserManager {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("BrowserManager").finish()
    }
}

impl BrowserManager {
    pub fn new() -> Self {
        Self {
            state: Arc::new(Mutex::new(None)),
            http: reqwest::Client::builder()
                .timeout(Duration::from_secs(10))
                .build()
                .unwrap_or_default(),
        }
    }

    pub async fn status(&self) -> BrowserSessionInfo {
        let obscura_detected = find_obscura_binary().is_some();
        let guard = self.state.lock().await;
        if let Some(ref s) = *guard {
            return BrowserSessionInfo {
                active: true,
                binary_path: s.binary_path.clone(),
                current_url: s.current_url.clone(),
                debug_port: s.debug_port,
                error: None,
                engine: Some(s.engine.clone()),
                obscura_detected,
                stealth: s.stealth,
                cdp_url: s.cdp_url.clone(),
            };
        }
        let bin = find_browser_binary();
        BrowserSessionInfo {
            active: false,
            binary_path: bin.as_ref().map(|p| p.to_string_lossy().to_string()),
            current_url: None,
            debug_port: None,
            error: if bin.is_none() && !obscura_detected {
                Some("No Chromium/Edge/Chrome or Obscura binary found".into())
            } else {
                None
            },
            engine: None,
            obscura_detected,
            stealth: true,
            cdp_url: None,
        }
    }

    pub async fn action(&self, req: BrowserActionRequest) -> Result<BrowserActionResult> {
        let act = req.action.trim().to_ascii_lowercase();
        let stealth = req.stealth.unwrap_or(true);
        let requested_cdp = req
            .cdp_url
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned);

        if act == "close" {
            self.close().await;
            return Ok(BrowserActionResult {
                success: true,
                action: req.action,
                text: Some("Browser session closed.".into()),
                ..Default::default()
            });
        }

        // Validate navigation URL before launching any browser process.
        if act == "navigate" {
            let url = req
                .url
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| UccError::InvalidInput("browser navigate requires 'url'".into()))?;
            if let Err(err) = validate_navigation_url(url) {
                return Ok(BrowserActionResult {
                    success: false,
                    action: req.action,
                    url: Some(url.to_string()),
                    error: Some(err),
                    ..Default::default()
                });
            }
        }

        if let Err(e) = self.ensure_connected(requested_cdp.as_deref(), stealth).await {
            return Ok(BrowserActionResult {
                success: false,
                action: req.action,
                error: Some(e.to_string()),
                ..Default::default()
            });
        }

        let (ws_url, cmd_id, engine) = {
            let guard = self.state.lock().await;
            let s = guard.as_ref().unwrap();
            (
                s.ws_url.clone(),
                s.next_id.fetch_add(1, Ordering::Relaxed) * 10,
                s.engine.clone(),
            )
        };

        let mut console_errors = Vec::new();
        let mut network_errors = Vec::new();

        let res: Result<ActionPayload> = match act.as_str() {
            "navigate" => {
                let url = req.url.clone().unwrap_or_default();
                let r = cdp_call(
                    &ws_url,
                    cmd_id,
                    "Page.navigate",
                    json!({ "url": url }),
                    true,
                    &mut console_errors,
                    &mut network_errors,
                )
                .await;
                if r.is_ok() {
                    let settle_ms = req.timeout_ms.unwrap_or(450).min(10_000);
                    wait_for_load_and_settle(&ws_url, cmd_id + 1, settle_ms).await;
                    if let Some(ref mut s) = *self.state.lock().await {
                        s.current_url = Some(url.clone());
                    }
                    let mut snap = collect_snapshot(&ws_url, cmd_id + 2).await?;
                    if snap.url.is_none() {
                        snap.url = Some(url);
                    }
                    Ok(snap)
                } else {
                    Err(r.unwrap_err())
                }
            }
            "snapshot" => collect_snapshot(&ws_url, cmd_id).await,
            "markdown" => {
                let val = cdp_eval(&ws_url, cmd_id, MARKDOWN_EXTRACT_JS).await?;
                let parsed: Value = serde_json::from_str(val.as_str().unwrap_or("{}")).unwrap_or(json!({}));
                let md = parsed
                    .get("markdown")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string();
                Ok(ActionPayload {
                    url: parsed.get("url").and_then(Value::as_str).map(ToOwned::to_owned),
                    title: parsed.get("title").and_then(Value::as_str).map(ToOwned::to_owned),
                    text: Some(md.clone()),
                    markdown: Some(md),
                    ..Default::default()
                })
            }
            "links" => {
                let val = cdp_eval(&ws_url, cmd_id, EXTRACT_LINKS_JS).await?;
                let parsed: Value = serde_json::from_str(val.as_str().unwrap_or("{}")).unwrap_or(json!({}));
                let links: Vec<String> = parsed
                    .get("links")
                    .and_then(Value::as_array)
                    .map(|arr| {
                        arr.iter()
                            .filter_map(Value::as_str)
                            .take(MAX_LINKS)
                            .map(ToOwned::to_owned)
                            .collect()
                    })
                    .unwrap_or_default();
                let text = if links.is_empty() {
                    "No visible links found.".to_string()
                } else {
                    links.join("\n")
                };
                Ok(ActionPayload {
                    url: parsed.get("url").and_then(Value::as_str).map(ToOwned::to_owned),
                    title: parsed.get("title").and_then(Value::as_str).map(ToOwned::to_owned),
                    text: Some(text),
                    links,
                    ..Default::default()
                })
            }
            "click" => {
                let sel = req.selector.clone().unwrap_or_default();
                let js = build_click_js(&sel);
                cdp_eval(&ws_url, cmd_id, &js).await.map(|v| ActionPayload {
                    text: Some(v.as_str().unwrap_or("done").to_string()),
                    ..Default::default()
                })
            }
            "fill" | "type" => {
                let sel = req.selector.clone().unwrap_or_default();
                let txt = req.text.clone().unwrap_or_default();
                let js = build_fill_js(&sel, &txt);
                cdp_eval(&ws_url, cmd_id, &js).await.map(|v| ActionPayload {
                    text: Some(v.as_str().unwrap_or("done").to_string()),
                    ..Default::default()
                })
            }
            "select" => {
                let sel = req.selector.clone().unwrap_or_default();
                let txt = req.text.clone().unwrap_or_default();
                let js = build_select_js(&sel, &txt);
                cdp_eval(&ws_url, cmd_id, &js).await.map(|v| ActionPayload {
                    text: Some(v.as_str().unwrap_or("done").to_string()),
                    ..Default::default()
                })
            }
            "press_key" => {
                let key = req
                    .key
                    .as_deref()
                    .or(req.text.as_deref())
                    .unwrap_or("Enter");
                dispatch_key_press(
                    &ws_url,
                    cmd_id,
                    key,
                    &mut console_errors,
                    &mut network_errors,
                )
                .await?;
                Ok(ActionPayload {
                    text: Some(format!("Pressed key: {key}")),
                    ..Default::default()
                })
            }
            "scroll" => {
                let js = build_scroll_js(req.selector.as_deref(), req.scroll_y);
                cdp_eval(&ws_url, cmd_id, &js).await.map(|v| ActionPayload {
                    text: Some(v.as_str().unwrap_or("scrolled").to_string()),
                    ..Default::default()
                })
            }
            "back" | "forward" => {
                let delta = if act == "back" { -1 } else { 1 };
                let js = format!("window.history.go({delta}); 'ok'");
                cdp_eval(&ws_url, cmd_id, &js).await?;
                tokio::time::sleep(Duration::from_millis(350)).await;
                collect_snapshot(&ws_url, cmd_id + 1).await
            }
            "reload" => {
                cdp_call(
                    &ws_url,
                    cmd_id,
                    "Page.reload",
                    json!({ "ignoreCache": false }),
                    true,
                    &mut console_errors,
                    &mut network_errors,
                )
                .await?;
                wait_for_load_and_settle(&ws_url, cmd_id + 1, 450).await;
                collect_snapshot(&ws_url, cmd_id + 2).await
            }
            "wait_for" => {
                let timeout_ms = req.timeout_ms.unwrap_or(8_000).clamp(100, 30_000);
                let deadline = tokio::time::Instant::now() + Duration::from_millis(timeout_ms);
                let sel = req.selector.as_deref().map(str::trim).filter(|s| !s.is_empty());
                let txt = req.text.as_deref().map(str::trim).filter(|s| !s.is_empty());
                if sel.is_none() && txt.is_none() {
                    return Err(UccError::InvalidInput(
                        "browser wait_for requires 'selector' or 'text'".into(),
                    ));
                }
                let check_js = build_wait_for_js(sel, txt);
                let mut matched = false;
                loop {
                    if let Ok(v) = cdp_eval(&ws_url, cmd_id, &check_js).await {
                        if v.as_bool() == Some(true) {
                            matched = true;
                            break;
                        }
                    }
                    if tokio::time::Instant::now() >= deadline {
                        break;
                    }
                    tokio::time::sleep(Duration::from_millis(150)).await;
                }
                if matched {
                    Ok(ActionPayload {
                        text: Some("wait_for matched.".into()),
                        ..Default::default()
                    })
                } else {
                    Err(UccError::Tool {
                        tool: "Browser".into(),
                        message: format!("wait_for timed out after {timeout_ms}ms"),
                    })
                }
            }
            "screenshot" => {
                if let (Some(w), Some(h)) = (req.viewport_width, req.viewport_height) {
                    let _ = cdp_call(
                        &ws_url,
                        cmd_id,
                        "Emulation.setDeviceMetricsOverride",
                        json!({ "width": w, "height": h, "deviceScaleFactor": 1, "mobile": false }),
                        false,
                        &mut console_errors,
                        &mut network_errors,
                    )
                    .await;
                }
                let mut params = json!({ "format": "png" });
                if req.full_page == Some(true) {
                    params["captureBeyondViewport"] = json!(true);
                }
                let r = cdp_call(
                    &ws_url,
                    cmd_id + 1,
                    "Page.captureScreenshot",
                    params,
                    false,
                    &mut console_errors,
                    &mut network_errors,
                )
                .await;
                r.map(|v| ActionPayload {
                    text: Some("Screenshot captured.".into()),
                    screenshot_base64: v.get("data").and_then(Value::as_str).map(ToOwned::to_owned),
                    ..Default::default()
                })
            }
            "eval" => {
                let script = req.script.clone().unwrap_or_default();
                cdp_eval(&ws_url, cmd_id, &script).await.map(|v| {
                    let text = match v {
                        Value::String(s) => s,
                        other => other.to_string(),
                    };
                    ActionPayload {
                        text: Some(text),
                        ..Default::default()
                    }
                })
            }
            _ => Err(UccError::InvalidInput(format!(
                "Unsupported browser action: {}",
                req.action
            ))),
        };

        // Append newly captured console & network errors into session logs.
        if !console_errors.is_empty() || !network_errors.is_empty() {
            if let Some(ref mut s) = *self.state.lock().await {
                append_capped(&mut s.console_errors, &console_errors, MAX_STORED_ERRORS);
                append_capped(&mut s.network_errors, &network_errors, MAX_STORED_ERRORS);
            }
        }

        let current_url = self
            .state
            .lock()
            .await
            .as_ref()
            .and_then(|s| s.current_url.clone());

        match res {
            Ok(payload) => {
                if let Some(ref u) = payload.url {
                    if let Some(ref mut s) = *self.state.lock().await {
                        s.current_url = Some(u.clone());
                    }
                }
                Ok(BrowserActionResult {
                    success: true,
                    action: req.action,
                    url: payload.url.or(current_url),
                    title: payload.title,
                    text: payload.text,
                    screenshot_base64: payload.screenshot_base64,
                    console_errors,
                    error: None,
                    markdown: payload.markdown,
                    links: payload.links,
                    refs: payload.refs,
                    network_errors,
                    engine: Some(engine),
                })
            }
            Err(e) => Ok(BrowserActionResult {
                success: false,
                action: req.action,
                url: current_url,
                console_errors,
                error: Some(e.to_string()),
                network_errors,
                engine: Some(engine),
                ..Default::default()
            }),
        }
    }

    /// Closes a spawned Chromium child (or detaches cleanly from an external Obscura/CDP session).
    pub async fn close(&self) {
        if let Some(mut s) = self.state.lock().await.take() {
            if let Some(mut child) = s.child.take() {
                let _ = child.kill().await;
            }
            if let Some(dir) = s.user_data_dir.take() {
                let _ = std::fs::remove_dir_all(&dir);
            }
        }
    }

    async fn ensure_connected(&self, cdp_url: Option<&str>, stealth: bool) -> Result<()> {
        // Re-attach if caller explicitly switches between built-in and external CDP URLs.
        let need_replace = {
            let guard = self.state.lock().await;
            match (&*guard, cdp_url) {
                (Some(s), Some(target)) => s.cdp_url.as_deref() != Some(target),
                (Some(_), None) => false,
                (None, _) => true,
            }
        };
        if !need_replace {
            return Ok(());
        }
        self.close().await;

        if let Some(target_cdp) = cdp_url {
            let ws_url = resolve_cdp_ws_url(&self.http, target_cdp).await?;
            if stealth {
                inject_stealth_script(&ws_url).await;
            }
            let port = extract_port_from_url(target_cdp);
            let mut guard = self.state.lock().await;
            *guard = Some(BrowserState {
                child: None,
                engine: ENGINE_OBSCURA_CDP.to_string(),
                binary_path: find_obscura_binary().map(|p| p.to_string_lossy().to_string()),
                debug_port: port,
                cdp_url: Some(target_cdp.to_string()),
                user_data_dir: None,
                current_url: None,
                ws_url,
                stealth,
                next_id: AtomicU64::new(1),
                console_errors: Vec::new(),
                network_errors: Vec::new(),
            });
            return Ok(());
        }

        let bin = find_browser_binary().ok_or_else(|| {
            UccError::NotFound("No Edge/Chrome/Chromium binary found for headless browser".into())
        })?;
        let port = pick_free_port()?;
        let user_data_dir = std::env::temp_dir().join(format!("ucc_browser_{}", Uuid::new_v4()));
        std::fs::create_dir_all(&user_data_dir)?;

        let mut args = vec![
            "--headless=new".to_string(),
            "--disable-gpu".to_string(),
            "--no-first-run".to_string(),
            "--no-default-browser-check".to_string(),
            format!("--remote-debugging-port={port}"),
            format!("--user-data-dir={}", user_data_dir.to_string_lossy()),
        ];
        if stealth {
            args.push("--disable-blink-features=AutomationControlled".to_string());
        }
        args.push("about:blank".to_string());

        let mut cmd = Command::new(&bin);
        cmd.args(&args)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .kill_on_drop(true);
        #[cfg(windows)]
        {
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            cmd.creation_flags(CREATE_NO_WINDOW);
        }

        let mut child = cmd.spawn().map_err(|e| UccError::Tool {
            tool: "Browser".into(),
            message: format!("Failed to spawn browser: {e}"),
        })?;

        let list_url = format!("http://127.0.0.1:{port}/json/list");
        let mut ws_url = None;
        for _ in 0..40 {
            if let Ok(found) = discover_page_ws_from_json_list(&self.http, &list_url).await {
                ws_url = Some(found);
                break;
            }
            tokio::time::sleep(Duration::from_millis(150)).await;
        }

        let Some(ws_url) = ws_url else {
            let _ = child.kill().await;
            let _ = std::fs::remove_dir_all(&user_data_dir);
            return Err(UccError::Tool {
                tool: "Browser".into(),
                message: "Timed out waiting for CDP debugging endpoint".into(),
            });
        };

        if stealth {
            inject_stealth_script(&ws_url).await;
        }

        let mut guard = self.state.lock().await;
        *guard = Some(BrowserState {
            child: Some(child),
            engine: ENGINE_BUILTIN.to_string(),
            binary_path: Some(bin.to_string_lossy().to_string()),
            debug_port: Some(port),
            cdp_url: None,
            user_data_dir: Some(user_data_dir),
            current_url: Some("about:blank".into()),
            ws_url,
            stealth,
            next_id: AtomicU64::new(1),
            console_errors: Vec::new(),
            network_errors: Vec::new(),
        });
        Ok(())
    }
}

#[derive(Default)]
struct ActionPayload {
    url: Option<String>,
    title: Option<String>,
    text: Option<String>,
    screenshot_base64: Option<String>,
    markdown: Option<String>,
    links: Vec<String>,
    refs: Vec<BrowserRefElement>,
}

fn append_capped(target: &mut Vec<String>, incoming: &[String], max: usize) {
    target.extend(incoming.iter().cloned());
    if target.len() > max {
        let drop_n = target.len() - max;
        target.drain(..drop_n);
    }
}

pub(crate) fn validate_navigation_url(url: &str) -> std::result::Result<(), String> {
    let trimmed = url.trim();
    if trimmed.starts_with("http://")
        || trimmed.starts_with("https://")
        || trimmed.starts_with("about:")
    {
        Ok(())
    } else {
        Err("Only http://, https://, and about: URLs are permitted".into())
    }
}

pub(crate) fn resolve_ref_js_expr(selector: &str) -> String {
    let trimmed = selector.trim();
    if let Some(rest) = trimmed.strip_prefix('@') {
        let key_json = serde_json::to_string(rest).unwrap_or_else(|_| "\"\"".into());
        format!(
            "(() => {{ const k = {key_json}; const m = window.__afRefs || {{}}; return m[k] || document.querySelector(`[data-af-ref=\"${{CSS.escape(k)}}\"]`); }})()"
        )
    } else {
        let sel_json = serde_json::to_string(trimmed).unwrap_or_else(|_| "\"\"".into());
        format!("document.querySelector({sel_json})")
    }
}

fn build_click_js(selector: &str) -> String {
    let resolver = resolve_ref_js_expr(selector);
    format!(
        "(() => {{ const el = {resolver}; if (!el) return 'not_found'; el.scrollIntoView({{ block: 'center', inline: 'nearest' }}); el.click(); return 'clicked'; }})()"
    )
}

fn build_fill_js(selector: &str, text: &str) -> String {
    let resolver = resolve_ref_js_expr(selector);
    let txt_json = serde_json::to_string(text).unwrap_or_else(|_| "\"\"".into());
    format!(
        r#"(() => {{
  const el = {resolver};
  if (!el) return 'not_found';
  el.scrollIntoView({{ block: 'center', inline: 'nearest' }});
  el.focus();
  const value = {txt_json};
  const tag = (el.tagName || '').toLowerCase();
  if (el.isContentEditable) {{
    el.textContent = value;
  }} else if (tag === 'textarea') {{
    const setter = Object.getOwnPropertyDescriptor(window.HTMLTextAreaElement.prototype, 'value')?.set;
    if (setter) setter.call(el, value); else el.value = value;
  }} else if (tag === 'input') {{
    const setter = Object.getOwnPropertyDescriptor(window.HTMLInputElement.prototype, 'value')?.set;
    if (setter) setter.call(el, value); else el.value = value;
  }} else {{
    el.value = value;
  }}
  el.dispatchEvent(new Event('input', {{ bubbles: true }}));
  el.dispatchEvent(new Event('change', {{ bubbles: true }}));
  return 'filled';
}})()"#
    )
}

fn build_select_js(selector: &str, value: &str) -> String {
    let resolver = resolve_ref_js_expr(selector);
    let val_json = serde_json::to_string(value).unwrap_or_else(|_| "\"\"".into());
    format!(
        r#"(() => {{
  const el = {resolver};
  if (!el) return 'not_found';
  if ((el.tagName || '').toLowerCase() !== 'select') return 'not_a_select';
  el.scrollIntoView({{ block: 'center', inline: 'nearest' }});
  const target = {val_json};
  let matched = false;
  for (const opt of Array.from(el.options || [])) {{
    if (opt.value === target || (opt.textContent || '').trim() === target) {{
      el.value = opt.value;
      matched = true;
      break;
    }}
  }}
  if (!matched) el.value = target;
  el.dispatchEvent(new Event('input', {{ bubbles: true }}));
  el.dispatchEvent(new Event('change', {{ bubbles: true }}));
  return matched ? 'selected' : 'option_not_found';
}})()"#
    )
}

fn build_scroll_js(selector: Option<&str>, scroll_y: Option<i32>) -> String {
    if let Some(sel) = selector.map(str::trim).filter(|s| !s.is_empty()) {
        let resolver = resolve_ref_js_expr(sel);
        return format!(
            "(() => {{ const el = {resolver}; if (!el) return 'not_found'; el.scrollIntoView({{ block: 'center', inline: 'nearest' }}); return 'scrolled_to_element'; }})()"
        );
    }
    let dy = scroll_y.unwrap_or(600);
    format!("(() => {{ window.scrollBy(0, {dy}); return 'scrolled:' + window.scrollY; }})()")
}

fn build_wait_for_js(selector: Option<&str>, text: Option<&str>) -> String {
    let mut checks = Vec::new();
    if let Some(sel) = selector {
        checks.push(format!("Boolean({})", resolve_ref_js_expr(sel)));
    }
    if let Some(t) = text {
        let t_json = serde_json::to_string(t).unwrap_or_else(|_| "\"\"".into());
        checks.push(format!(
            "(document.body?.innerText || '').includes({t_json})"
        ));
    }
    format!("(() => ({}))()", checks.join(" && "))
}

pub(crate) fn format_refs_output(refs: &[BrowserRefElement], page_text: &str) -> String {
    let mut out = String::new();
    if !refs.is_empty() {
        out.push_str(&format!("Interactive elements ({}):\n", refs.len()));
        for r in refs {
            let role_part = r
                .role
                .as_deref()
                .map(|role| format!(" role={role}"))
                .unwrap_or_default();
            let href_part = r
                .href
                .as_deref()
                .map(|h| format!(" -> {h}"))
                .unwrap_or_default();
            let val_part = r
                .value
                .as_deref()
                .map(|v| format!(" value=\"{v}\""))
                .unwrap_or_default();
            let dis_part = if r.disabled { " [disabled]" } else { "" };
            out.push_str(&format!(
                "{} [{}]{} \"{}\"{}{}{}\n",
                r.ref_id, r.tag, role_part, r.label, href_part, val_part, dis_part
            ));
        }
    }
    if !page_text.is_empty() {
        if !out.is_empty() {
            out.push('\n');
        }
        out.push_str(page_text);
    }
    if out.is_empty() {
        "Page snapshot empty.".to_string()
    } else {
        out
    }
}

async fn collect_snapshot(ws_url: &str, cmd_id: u64) -> Result<ActionPayload> {
    let val = cdp_eval(ws_url, cmd_id, SNAPSHOT_REFS_JS).await?;
    let parsed: Value = serde_json::from_str(val.as_str().unwrap_or("{}")).unwrap_or(json!({}));
    let refs: Vec<BrowserRefElement> = parsed
        .get("refs")
        .and_then(|v| serde_json::from_value::<Vec<BrowserRefElement>>(v.clone()).ok())
        .unwrap_or_default()
        .into_iter()
        .take(MAX_REFS)
        .collect();
    let page_text = parsed
        .get("text")
        .and_then(Value::as_str)
        .unwrap_or_default();
    Ok(ActionPayload {
        url: parsed.get("url").and_then(Value::as_str).map(ToOwned::to_owned),
        title: parsed.get("title").and_then(Value::as_str).map(ToOwned::to_owned),
        text: Some(format_refs_output(&refs, page_text)),
        refs,
        ..Default::default()
    })
}

async fn wait_for_load_and_settle(ws_url: &str, cmd_id: u64, settle_ms: u64) {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(6);
    while tokio::time::Instant::now() < deadline {
        if let Ok(v) = cdp_eval(ws_url, cmd_id, "document.readyState").await {
            if matches!(v.as_str(), Some("interactive") | Some("complete")) {
                break;
            }
        }
        tokio::time::sleep(Duration::from_millis(120)).await;
    }
    if settle_ms > 0 {
        tokio::time::sleep(Duration::from_millis(settle_ms)).await;
    }
}

async fn inject_stealth_script(ws_url: &str) {
    let mut c_errs = Vec::new();
    let mut n_errs = Vec::new();
    let _ = cdp_call(
        ws_url,
        900_001,
        "Page.addScriptToEvaluateOnNewDocument",
        json!({ "source": STEALTH_INIT_SCRIPT }),
        false,
        &mut c_errs,
        &mut n_errs,
    )
    .await;
}

async fn dispatch_key_press(
    ws_url: &str,
    id: u64,
    key: &str,
    console_errors: &mut Vec<String>,
    network_errors: &mut Vec<String>,
) -> Result<()> {
    let (code, vk, text) = match key {
        "Enter" => ("Enter", 13, Some("\r")),
        "Tab" => ("Tab", 9, None),
        "Escape" | "Esc" => ("Escape", 27, None),
        "Backspace" => ("Backspace", 8, None),
        "Delete" => ("Delete", 46, None),
        "ArrowUp" => ("ArrowUp", 38, None),
        "ArrowDown" => ("ArrowDown", 40, None),
        "ArrowLeft" => ("ArrowLeft", 37, None),
        "ArrowRight" => ("ArrowRight", 39, None),
        "Space" | " " => ("Space", 32, Some(" ")),
        other => (other, 0, if other.len() == 1 { Some(other) } else { None }),
    };

    let mut down = json!({
        "type": "keyDown",
        "key": key,
        "code": code,
        "windowsVirtualKeyCode": vk,
        "nativeVirtualKeyCode": vk,
    });
    if let Some(t) = text {
        down["text"] = json!(t);
        down["unmodifiedText"] = json!(t);
    }
    cdp_call(
        ws_url,
        id,
        "Input.dispatchKeyEvent",
        down,
        false,
        console_errors,
        network_errors,
    )
    .await?;

    cdp_call(
        ws_url,
        id + 1,
        "Input.dispatchKeyEvent",
        json!({
            "type": "keyUp",
            "key": key,
            "code": code,
            "windowsVirtualKeyCode": vk,
            "nativeVirtualKeyCode": vk,
        }),
        false,
        console_errors,
        network_errors,
    )
    .await?;
    Ok(())
}

pub(crate) async fn resolve_cdp_ws_url(http: &reqwest::Client, cdp_url: &str) -> Result<String> {
    let trimmed = cdp_url.trim().trim_end_matches('/');
    if trimmed.starts_with("ws://") || trimmed.starts_with("wss://") {
        return Ok(trimmed.to_string());
    }
    if !trimmed.starts_with("http://") && !trimmed.starts_with("https://") {
        return Err(UccError::InvalidInput(format!(
            "Unsupported CDP URL scheme: {trimmed}"
        )));
    }
    let list_url = format!("{trimmed}/json/list");
    if let Ok(ws) = discover_page_ws_from_json_list(http, &list_url).await {
        return Ok(ws);
    }
    let ver_url = format!("{trimmed}/json/version");
    let resp = http.get(&ver_url).send().await.map_err(|e| UccError::Tool {
        tool: "Browser".into(),
        message: format!("Failed connecting to CDP endpoint {ver_url}: {e}"),
    })?;
    let val: Value = resp.json().await.map_err(|e| UccError::Tool {
        tool: "Browser".into(),
        message: format!("Invalid CDP /json/version payload: {e}"),
    })?;
    val.get("webSocketDebuggerUrl")
        .and_then(Value::as_str)
        .map(ToOwned::to_owned)
        .ok_or_else(|| UccError::Tool {
            tool: "Browser".into(),
            message: format!("CDP endpoint {trimmed} returned no webSocketDebuggerUrl"),
        })
}

async fn discover_page_ws_from_json_list(http: &reqwest::Client, list_url: &str) -> Result<String> {
    let resp = http.get(list_url).send().await.map_err(|e| UccError::Tool {
        tool: "Browser".into(),
        message: format!("Failed querying CDP {list_url}: {e}"),
    })?;
    let arr: Value = resp.json().await.map_err(|e| UccError::Tool {
        tool: "Browser".into(),
        message: format!("Invalid CDP /json/list JSON: {e}"),
    })?;
    arr.as_array()
        .and_then(|list| {
            list.iter().find_map(|t| {
                if t.get("type").and_then(Value::as_str) == Some("page") {
                    t.get("webSocketDebuggerUrl")
                        .and_then(Value::as_str)
                        .map(ToOwned::to_owned)
                } else {
                    None
                }
            })
        })
        .ok_or_else(|| UccError::Tool {
            tool: "Browser".into(),
            message: "No page target found in CDP /json/list".into(),
        })
}

fn extract_port_from_url(url: &str) -> Option<u16> {
    let rest = url
        .split_once("://")
        .map(|(_, r)| r)
        .unwrap_or(url);
    let authority = rest.split('/').next().unwrap_or(rest);
    authority
        .rsplit_once(':')
        .and_then(|(_, p)| p.parse::<u16>().ok())
}

async fn cdp_eval(ws_url: &str, id: u64, expression: &str) -> Result<Value> {
    let mut c_errs = Vec::new();
    let mut n_errs = Vec::new();
    let res = cdp_call(
        ws_url,
        id,
        "Runtime.evaluate",
        json!({ "expression": expression, "returnByValue": true, "awaitPromise": true }),
        false,
        &mut c_errs,
        &mut n_errs,
    )
    .await?;
    Ok(res
        .get("result")
        .and_then(|r| r.get("value"))
        .cloned()
        .unwrap_or(Value::Null))
}

async fn cdp_call(
    ws_url: &str,
    id: u64,
    method: &str,
    params: Value,
    enable_events: bool,
    console_errors: &mut Vec<String>,
    network_errors: &mut Vec<String>,
) -> Result<Value> {
    let (mut ws, _) = tokio_tungstenite::connect_async(ws_url)
        .await
        .map_err(|e| UccError::Tool {
            tool: "Browser".into(),
            message: format!("CDP WebSocket connect failed: {e}"),
        })?;

    if enable_events {
        let rt_en = json!({ "id": id + 10_000, "method": "Runtime.enable", "params": {} });
        let _ = ws.send(Message::Text(rt_en.to_string().into())).await;
        let net_en = json!({ "id": id + 20_000, "method": "Network.enable", "params": {} });
        let _ = ws.send(Message::Text(net_en.to_string().into())).await;
    }

    let req = json!({
        "id": id,
        "method": method,
        "params": params,
    });
    ws.send(Message::Text(req.to_string().into()))
        .await
        .map_err(|e| UccError::Tool {
            tool: "Browser".into(),
            message: format!("CDP send failed: {e}"),
        })?;

    let deadline = tokio::time::Instant::now() + Duration::from_secs(15);
    loop {
        let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
        if remaining.is_zero() {
            return Err(UccError::Tool {
                tool: "Browser".into(),
                message: format!("CDP call timed out: {method}"),
            });
        }
        let next = tokio::time::timeout(remaining, ws.next()).await;
        match next {
            Ok(Some(Ok(Message::Text(txt)))) => {
                let Ok(val) = serde_json::from_str::<Value>(&txt) else {
                    continue;
                };
                match val.get("method").and_then(Value::as_str) {
                    Some("Runtime.consoleAPICalled") => {
                        if let Some(p) = val.get("params") {
                            if p.get("type").and_then(Value::as_str) == Some("error") {
                                let msg = p
                                    .get("args")
                                    .and_then(Value::as_array)
                                    .map(|args| {
                                        args.iter()
                                            .filter_map(|a| {
                                                a.get("value")
                                                    .and_then(Value::as_str)
                                                    .or_else(|| {
                                                        a.get("description").and_then(Value::as_str)
                                                    })
                                            })
                                            .collect::<Vec<_>>()
                                            .join(" ")
                                    })
                                    .unwrap_or_default();
                                if !msg.is_empty() && console_errors.len() < MAX_STORED_ERRORS {
                                    console_errors.push(msg);
                                }
                            }
                        }
                    }
                    Some("Runtime.exceptionThrown") => {
                        if let Some(desc) = val
                            .pointer("/params/exceptionDetails/exception/description")
                            .or_else(|| val.pointer("/params/exceptionDetails/text"))
                            .and_then(Value::as_str)
                        {
                            if console_errors.len() < MAX_STORED_ERRORS {
                                console_errors.push(desc.to_string());
                            }
                        }
                    }
                    Some("Network.responseReceived") => {
                        if let Some(resp) = val.pointer("/params/response") {
                            let status = resp.get("status").and_then(Value::as_u64).unwrap_or(0);
                            if status >= 400 && network_errors.len() < MAX_STORED_ERRORS {
                                let url = resp
                                    .get("url")
                                    .and_then(Value::as_str)
                                    .unwrap_or("(unknown)");
                                network_errors.push(format!("HTTP {status} {url}"));
                            }
                        }
                    }
                    Some("Network.loadingFailed") => {
                        if network_errors.len() < MAX_STORED_ERRORS {
                            let err_text = val
                                .pointer("/params/errorText")
                                .and_then(Value::as_str)
                                .unwrap_or("loadingFailed");
                            let kind = val
                                .pointer("/params/type")
                                .and_then(Value::as_str)
                                .unwrap_or("Resource");
                            network_errors.push(format!("{kind} failed: {err_text}"));
                        }
                    }
                    _ => {}
                }
                if val.get("id").and_then(Value::as_u64) == Some(id) {
                    if let Some(err) = val.get("error") {
                        return Err(UccError::Tool {
                            tool: "Browser".into(),
                            message: err.to_string(),
                        });
                    }
                    let _ = ws.close(None).await;
                    return Ok(val.get("result").cloned().unwrap_or(Value::Null));
                }
            }
            Ok(Some(Ok(_))) => continue,
            _ => {
                return Err(UccError::Tool {
                    tool: "Browser".into(),
                    message: format!("CDP connection closed waiting for {method}"),
                });
            }
        }
    }
}

fn pick_free_port() -> Result<u16> {
    let listener = TcpListener::bind("127.0.0.1:0")?;
    Ok(listener.local_addr()?.port())
}

pub fn find_obscura_binary() -> Option<PathBuf> {
    if let Some(path_var) = std::env::var_os("PATH") {
        let names: &[&str] = if cfg!(windows) {
            &["obscura.exe", "obscura"]
        } else {
            &["obscura"]
        };
        for dir in std::env::split_paths(&path_var) {
            for n in names {
                let p = dir.join(n);
                if p.is_file() {
                    return Some(p);
                }
            }
        }
    }
    None
}

pub fn find_browser_binary() -> Option<PathBuf> {
    #[cfg(windows)]
    {
        let candidates = [
            r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe",
            r"C:\Program Files\Microsoft\Edge\Application\msedge.exe",
            r"C:\Program Files\Google\Chrome\Application\chrome.exe",
            r"C:\Program Files (x86)\Google\Chrome\Application\chrome.exe",
        ];
        for c in candidates {
            let p = PathBuf::from(c);
            if p.is_file() {
                return Some(p);
            }
        }
    }
    if let Some(path_var) = std::env::var_os("PATH") {
        let names: &[&str] = if cfg!(windows) {
            &["msedge.exe", "chrome.exe", "chromium.exe"]
        } else {
            &["google-chrome", "chromium", "chromium-browser", "microsoft-edge"]
        };
        for dir in std::env::split_paths(&path_var) {
            for n in names {
                let p = dir.join(n);
                if p.is_file() {
                    return Some(p);
                }
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    #[test]
    fn ref_resolver_handles_at_refs_and_css_selectors() {
        let ref_js = resolve_ref_js_expr("@e12");
        assert!(ref_js.contains("window.__afRefs"));
        assert!(ref_js.contains("data-af-ref"));
        assert!(ref_js.contains("\"e12\""));

        let css_js = resolve_ref_js_expr("button.submit");
        assert_eq!(css_js, "document.querySelector(\"button.submit\")");

        let fill_js = build_fill_js("@e3", "hello world");
        assert!(fill_js.contains("HTMLInputElement.prototype"));
        assert!(fill_js.contains("isContentEditable"));
        assert!(fill_js.contains("\"hello world\""));
    }

    #[test]
    fn validate_navigation_url_blocks_file_scheme() {
        assert!(validate_navigation_url("https://example.com").is_ok());
        assert!(validate_navigation_url("http://127.0.0.1:3000").is_ok());
        assert!(validate_navigation_url("about:blank").is_ok());
        assert!(validate_navigation_url("file:///C:/Windows/win.ini").is_err());
        assert!(validate_navigation_url("javascript:alert(1)").is_err());
    }

    #[tokio::test]
    async fn browser_rejects_file_url_without_launching() {
        let mgr = BrowserManager::new();
        let res = mgr
            .action(BrowserActionRequest {
                action: "navigate".into(),
                url: Some("file:///etc/passwd".into()),
                ..Default::default()
            })
            .await
            .unwrap();
        assert!(!res.success);
        assert!(res
            .error
            .unwrap_or_default()
            .contains("Only http://, https://, and about:"));
        assert!(!mgr.status().await.active);
    }

    #[tokio::test]
    async fn resolve_cdp_ws_url_discovers_mock_obscura_endpoint() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let expected_ws = format!("ws://127.0.0.1:{}/devtools/page/obscura-1", addr.port());
        let expected_ws_clone = expected_ws.clone();

        tokio::spawn(async move {
            if let Ok((mut sock, _)) = listener.accept().await {
                let mut buf = [0u8; 1024];
                let _ = sock.read(&mut buf).await;
                let body = json!([
                    { "type": "page", "webSocketDebuggerUrl": expected_ws_clone }
                ])
                .to_string();
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
                let _ = sock.write_all(resp.as_bytes()).await;
            }
        });

        let http = reqwest::Client::new();
        let found = resolve_cdp_ws_url(&http, &format!("http://127.0.0.1:{}", addr.port()))
            .await
            .unwrap();
        assert_eq!(found, expected_ws);
        // Direct ws:// URL returns verbatim.
        assert_eq!(
            resolve_cdp_ws_url(&http, "ws://127.0.0.1:9222/devtools/browser/abc")
                .await
                .unwrap(),
            "ws://127.0.0.1:9222/devtools/browser/abc"
        );
    }

    #[test]
    fn format_refs_output_renders_compact_index() {
        let refs = vec![BrowserRefElement {
            ref_id: "@e1".into(),
            tag: "a".into(),
            role: Some("link".into()),
            label: "Docs".into(),
            href: Some("https://example.com/docs".into()),
            value: None,
            placeholder: None,
            disabled: false,
        }];
        let txt = format_refs_output(&refs, "Welcome");
        assert!(txt.contains("@e1 [a] role=link \"Docs\" -> https://example.com/docs"));
        assert!(txt.contains("Welcome"));
    }
}
