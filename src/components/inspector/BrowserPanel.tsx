import { useCallback, useEffect, useState } from "react";
import {
  AlertTriangle,
  ArrowDown,
  ArrowLeft,
  ArrowRight,
  Camera,
  Clock,
  Code2,
  CornerDownLeft,
  ExternalLink,
  FileText,
  Globe,
  Link2,
  Loader2,
  MousePointerClick,
  Power,
  RefreshCw,
  ScanEye,
  Send,
  Settings2,
  ShieldCheck,
  X,
} from "lucide-react";
import type {
  BrowserActionResult,
  BrowserRefElement,
  BrowserSessionInfo,
} from "../../types/ipc";
import { ipc, openExternalUrl } from "../../lib/ipc";

type ResultTab = "preview" | "markdown" | "errors";

interface BrowserPanelProps {
  onNotify: (
    kind: "success" | "error" | "info" | "warning",
    title: string,
    detail?: string,
  ) => void;
}

export function BrowserPanel({ onNotify }: BrowserPanelProps) {
  const [info, setInfo] = useState<BrowserSessionInfo | null>(null);
  const [url, setUrl] = useState("http://localhost:1420");
  const [selector, setSelector] = useState("");
  const [typeText, setTypeText] = useState("");
  const [script, setScript] = useState("document.title");
  const [busy, setBusy] = useState(false);
  const [result, setResult] = useState<BrowserActionResult | null>(null);
  const [resultTab, setResultTab] = useState<ResultTab>("preview");
  const [lightboxSrc, setLightboxSrc] = useState<string | null>(null);

  // Obscura / Engine Config
  const [showConfig, setShowConfig] = useState(false);
  const [stealth, setStealth] = useState(true);
  const [fullPage, setFullPage] = useState(false);
  const [cdpUrl, setCdpUrl] = useState("");

  // Persist last screenshot/refs/markdown/links/errors cleanly across actions
  const [lastScreenshot, setLastScreenshot] = useState<string | null>(null);
  const [lastRefs, setLastRefs] = useState<BrowserRefElement[]>([]);
  const [lastMarkdown, setLastMarkdown] = useState<string>("");
  const [lastLinks, setLastLinks] = useState<string[]>([]);
  const [consoleErrors, setConsoleErrors] = useState<string[]>([]);
  const [networkErrors, setNetworkErrors] = useState<string[]>([]);

  const loadStatus = useCallback(async () => {
    try {
      const st = await ipc.browserStatus();
      setInfo(st);
      if (st.currentUrl && !url) setUrl(st.currentUrl);
      if (typeof st.stealth === "boolean") setStealth(st.stealth);
    } catch {
      // ignore in browser preview
    }
  }, [url]);

  useEffect(() => {
    void loadStatus();
  }, [loadStatus]);

  const runAction = async (
    action: string,
    extra?: {
      url?: string;
      selector?: string;
      text?: string;
      script?: string;
      key?: string;
      scrollY?: number;
      timeoutMs?: number;
    },
  ) => {
    setBusy(true);
    try {
      const res = await ipc.browserAction({
        action,
        viewportWidth: 1280,
        viewportHeight: 720,
        stealth,
        fullPage,
        cdpUrl: cdpUrl.trim() || undefined,
        ...extra,
      });
      setResult(res);
      if (res.url) setUrl(res.url);
      if (res.screenshotBase64) {
        const src = res.screenshotBase64.startsWith("data:")
          ? res.screenshotBase64
          : `data:image/png;base64,${res.screenshotBase64}`;
        setLastScreenshot(src);
      }
      if (res.refs && res.refs.length > 0) {
        setLastRefs(res.refs);
      } else if (action === "snapshot" && res.success) {
        setLastRefs([]);
      }
      if (res.markdown) {
        setLastMarkdown(res.markdown);
      } else if (action === "markdown" && res.text) {
        setLastMarkdown(res.text);
      }
      if (res.links && res.links.length > 0) {
        setLastLinks(res.links);
      } else if (action === "links" && res.success) {
        setLastLinks([]);
      }
      if (action === "close" && res.success) {
        setLastScreenshot(null);
        setLastRefs([]);
        setLastMarkdown("");
        setLastLinks([]);
        setConsoleErrors([]);
        setNetworkErrors([]);
      } else {
        if (res.consoleErrors) setConsoleErrors(res.consoleErrors);
        if (res.networkErrors) setNetworkErrors(res.networkErrors);
      }

      if (action === "markdown" || action === "links") {
        setResultTab("markdown");
      } else if (action === "screenshot" || action === "snapshot") {
        setResultTab("preview");
      }

      if (!res.success && res.error) {
        onNotify("warning", `Browser ${action}`, res.error);
      }
      await loadStatus();
    } catch (err) {
      onNotify("error", `Browser ${action} failed`, String(err));
    } finally {
      setBusy(false);
    }
  };

  const activeEngine = info?.engine || result?.engine;
  const isExternalCdp = activeEngine === "obscura_cdp" || Boolean(cdpUrl.trim());
  const totalErrors = consoleErrors.length + networkErrors.length;

  const engineBadge = info?.active
    ? isExternalCdp
      ? "Obscura CDP"
      : `Stealth CDP${info.debugPort ? ` :${info.debugPort}` : ""}`
    : isExternalCdp
      ? "External CDP"
      : "Idle · Ready";

  const parseLinkEntry = (raw: string): { label: string; href: string } => {
    const idx = raw.indexOf(" -> ");
    if (idx >= 0) {
      return { label: raw.slice(0, idx).trim(), href: raw.slice(idx + 4).trim() };
    }
    return { label: raw, href: raw };
  };

  return (
    <div className="flex h-full flex-col gap-2.5 overflow-y-auto p-3 text-xs">
      {/* Header & Engine Status */}
      <div className="flex flex-wrap items-center justify-between gap-1.5">
        <div className="flex min-w-0 items-center gap-1.5">
          <Globe className="h-3.5 w-3.5 shrink-0 text-sky-400" />
          <span className="truncate text-[10.5px] font-semibold uppercase tracking-wider text-slate-600 dark:text-zinc-300">
            Agent Browser
          </span>
          <span
            className={`shrink-0 rounded-full px-1.5 py-0.5 font-mono text-[9.5px] font-medium ${
              info?.active
                ? "bg-emerald-500/15 text-emerald-600 dark:text-emerald-400"
                : "bg-slate-200/80 text-slate-500 dark:bg-zinc-800 dark:text-zinc-400"
            }`}
            title={
              info?.cdpUrl ||
              (info?.binaryPath ? `Binary: ${info.binaryPath}` : "Built-in headless CDP")
            }
          >
            {engineBadge}
          </span>
          {info?.obscuraDetected && (
            <span
              className="shrink-0 rounded-full border border-emerald-500/35 bg-emerald-500/10 px-1.5 py-0.5 font-mono text-[9px] font-semibold text-emerald-600 dark:text-emerald-400"
              title="Obscura binary detected on PATH"
            >
              Obscura Ready
            </span>
          )}
        </div>

        <div className="flex shrink-0 items-center gap-1">
          <button
            type="button"
            onClick={() => setShowConfig((v) => !v)}
            className={`rounded border p-1 transition ${
              showConfig || cdpUrl.trim()
                ? "border-amber-500/45 bg-amber-500/15 text-amber-600 dark:text-amber-300"
                : "border-slate-200 text-slate-500 hover:text-slate-900 dark:border-zinc-700 dark:text-zinc-400 dark:hover:text-zinc-100"
            }`}
            title="Engine, Stealth & Obscura CDP settings"
          >
            <Settings2 className="h-3 w-3" />
          </button>
          <button
            type="button"
            onClick={() => void loadStatus()}
            className="rounded border border-slate-200 p-1 text-slate-500 hover:text-slate-900 dark:border-zinc-700 dark:text-zinc-400 dark:hover:text-zinc-100"
            title="Refresh browser status"
          >
            <RefreshCw className={`h-3 w-3 ${busy ? "animate-spin" : ""}`} />
          </button>
          {info?.active && (
            <button
              type="button"
              disabled={busy}
              onClick={() => void runAction("close")}
              className="rounded border border-rose-500/40 bg-rose-500/15 p-1 text-rose-500 hover:bg-rose-500/25 dark:text-rose-400"
              title={isExternalCdp ? "Detach from external CDP" : "Close headless browser"}
            >
              <Power className="h-3 w-3" />
            </button>
          )}
        </div>
      </div>

      {/* Collapsible Engine / Obscura CDP Config */}
      {showConfig && (
        <div className="space-y-2 rounded-lg border border-slate-200 bg-white p-2.5 text-[11px] dark:border-zinc-800 dark:bg-zinc-900/70">
          <div className="flex flex-wrap items-center gap-3">
            <label className="inline-flex cursor-pointer items-center gap-1.5 text-slate-700 dark:text-zinc-200">
              <input
                type="checkbox"
                checked={stealth}
                onChange={(e) => setStealth(e.target.checked)}
                className="accent-[var(--af-accent)]"
              />
              <ShieldCheck className="h-3 w-3 text-emerald-500" />
              <span>Stealth</span>
              <span className="font-mono text-[9.5px] text-slate-400 dark:text-zinc-500">
                webdriver mask
              </span>
            </label>

            <label className="inline-flex cursor-pointer items-center gap-1.5 text-slate-700 dark:text-zinc-200">
              <input
                type="checkbox"
                checked={fullPage}
                onChange={(e) => setFullPage(e.target.checked)}
                className="accent-[var(--af-accent)]"
              />
              <span>Full Page</span>
            </label>
          </div>

          <label className="block space-y-1">
            <span className="text-[10px] font-medium text-slate-500 dark:text-zinc-400">
              Obscura / External CDP URL (optional)
            </span>
            <input
              type="text"
              value={cdpUrl}
              onChange={(e) => setCdpUrl(e.target.value)}
              placeholder="http://127.0.0.1:9222 or ws://..."
              className="w-full rounded border border-slate-200 bg-slate-50 px-2 py-1 font-mono text-[10.5px] text-slate-900 placeholder:text-slate-400 focus:border-amber-500 focus:outline-none dark:border-zinc-700 dark:bg-zinc-950 dark:text-zinc-100"
            />
            <span className="block font-mono text-[9.5px] text-slate-400 dark:text-zinc-500">
              Tip: run <code>obscura serve --port 9222</code> to attach cleanly without killing it on detach.
            </span>
          </label>
        </div>
      )}

      {/* Navigation Bar: Back / Forward / Reload + URL */}
      <form
        onSubmit={(e) => {
          e.preventDefault();
          if (url.trim()) void runAction("navigate", { url: url.trim() });
        }}
        className="flex items-center gap-1"
      >
        <button
          type="button"
          disabled={busy || !info?.active}
          onClick={() => void runAction("back")}
          className="rounded border border-slate-200 bg-white p-1 text-slate-500 hover:text-slate-900 disabled:opacity-35 dark:border-zinc-700 dark:bg-zinc-900 dark:text-zinc-400 dark:hover:text-zinc-100"
          title="Back"
        >
          <ArrowLeft className="h-3 w-3" />
        </button>
        <button
          type="button"
          disabled={busy || !info?.active}
          onClick={() => void runAction("forward")}
          className="rounded border border-slate-200 bg-white p-1 text-slate-500 hover:text-slate-900 disabled:opacity-35 dark:border-zinc-700 dark:bg-zinc-900 dark:text-zinc-400 dark:hover:text-zinc-100"
          title="Forward"
        >
          <ArrowRight className="h-3 w-3" />
        </button>
        <button
          type="button"
          disabled={busy || !info?.active}
          onClick={() => void runAction("reload")}
          className="rounded border border-slate-200 bg-white p-1 text-slate-500 hover:text-slate-900 disabled:opacity-35 dark:border-zinc-700 dark:bg-zinc-900 dark:text-zinc-400 dark:hover:text-zinc-100"
          title="Reload"
        >
          <RefreshCw className="h-3 w-3" />
        </button>
        <input
          type="text"
          value={url}
          onChange={(e) => setUrl(e.target.value)}
          placeholder="https://example.com"
          className="min-w-0 flex-1 rounded border border-slate-200 bg-white px-2 py-1 font-mono text-[11px] text-slate-900 focus:border-sky-500 focus:outline-none dark:border-zinc-700 dark:bg-zinc-950 dark:text-zinc-100"
        />
        <button
          type="submit"
          disabled={busy || !url.trim()}
          className="inline-flex shrink-0 items-center gap-1 rounded border border-sky-500/35 bg-sky-500/15 px-2 py-1 text-[10.5px] font-medium text-sky-700 hover:bg-sky-500/25 disabled:opacity-40 dark:text-sky-300"
        >
          {busy ? <Loader2 className="h-3 w-3 animate-spin" /> : <Send className="h-3 w-3" />}
          <span>Go</span>
        </button>
      </form>

      {/* Quick Agent Actions */}
      <div className="grid grid-cols-4 gap-1">
        <button
          type="button"
          disabled={busy}
          onClick={() => void runAction("snapshot")}
          className="inline-flex items-center justify-center gap-1 rounded border border-emerald-500/35 bg-emerald-500/12 px-1.5 py-1 text-[10.5px] font-medium text-emerald-700 hover:bg-emerald-500/20 disabled:opacity-40 dark:text-emerald-300"
          title="Index interactive @e1..@eN DOM refs"
        >
          <ScanEye className="h-3 w-3 shrink-0" />
          <span>Refs</span>
        </button>
        <button
          type="button"
          disabled={busy}
          onClick={() => void runAction("screenshot")}
          className="inline-flex items-center justify-center gap-1 rounded border border-amber-500/40 bg-amber-500/15 px-1.5 py-1 text-[10.5px] font-medium text-amber-700 hover:bg-amber-500/25 disabled:opacity-40 dark:text-amber-300"
          title={fullPage ? "Capture full-page screenshot" : "Capture viewport screenshot"}
        >
          <Camera className="h-3 w-3 shrink-0" />
          <span>Shot</span>
        </button>
        <button
          type="button"
          disabled={busy}
          onClick={() => void runAction("markdown")}
          className="inline-flex items-center justify-center gap-1 rounded border border-slate-200 bg-white px-1.5 py-1 text-[10.5px] font-medium text-slate-700 hover:border-slate-300 disabled:opacity-40 dark:border-zinc-700 dark:bg-zinc-900 dark:text-zinc-200"
          title="Extract clean Markdown"
        >
          <FileText className="h-3 w-3 shrink-0" />
          <span>MD</span>
        </button>
        <button
          type="button"
          disabled={busy}
          onClick={() => void runAction("links")}
          className="inline-flex items-center justify-center gap-1 rounded border border-slate-200 bg-white px-1.5 py-1 text-[10.5px] font-medium text-slate-700 hover:border-slate-300 disabled:opacity-40 dark:border-zinc-700 dark:bg-zinc-900 dark:text-zinc-200"
          title="Extract visible links"
        >
          <Link2 className="h-3 w-3 shrink-0" />
          <span>Links</span>
        </button>
      </div>

      {/* Interactive Target Action Box (@ref or CSS selector) */}
      <div className="space-y-1.5 rounded-lg border border-slate-200 bg-white p-2 dark:border-zinc-800 dark:bg-zinc-900/60">
        <div className="flex gap-1">
          <input
            type="text"
            value={selector}
            onChange={(e) => setSelector(e.target.value)}
            placeholder="@e1 or CSS selector (e.g. button.submit)"
            className="min-w-0 flex-1 rounded border border-slate-200 bg-slate-50 px-2 py-1 font-mono text-[10.5px] text-slate-900 focus:border-amber-500 focus:outline-none dark:border-zinc-700 dark:bg-zinc-950 dark:text-zinc-100"
          />
          <button
            type="button"
            disabled={busy || !selector.trim()}
            onClick={() => void runAction("click", { selector: selector.trim() })}
            className="inline-flex shrink-0 items-center gap-1 rounded border border-slate-200 bg-slate-50 px-2 py-1 text-[10px] font-medium text-slate-700 hover:border-amber-500/50 disabled:opacity-40 dark:border-zinc-700 dark:bg-zinc-800 dark:text-zinc-200"
          >
            <MousePointerClick className="h-3 w-3" />
            <span>Click</span>
          </button>
        </div>

        <div className="flex gap-1">
          <input
            type="text"
            value={typeText}
            onChange={(e) => setTypeText(e.target.value)}
            placeholder="Text to fill or wait for…"
            className="min-w-0 flex-1 rounded border border-slate-200 bg-slate-50 px-2 py-1 text-[10.5px] text-slate-900 focus:border-amber-500 focus:outline-none dark:border-zinc-700 dark:bg-zinc-950 dark:text-zinc-100"
          />
          <button
            type="button"
            disabled={busy || !selector.trim() || !typeText}
            onClick={() =>
              void runAction("fill", {
                selector: selector.trim(),
                text: typeText,
              })
            }
            className="af-btn-accent shrink-0 rounded px-2 py-1 text-[10px] font-semibold disabled:opacity-40"
          >
            Fill
          </button>
          <button
            type="button"
            disabled={busy || (!selector.trim() && !typeText.trim())}
            onClick={() =>
              void runAction("wait_for", {
                selector: selector.trim() || undefined,
                text: typeText.trim() || undefined,
                timeoutMs: 8000,
              })
            }
            className="inline-flex shrink-0 items-center gap-0.5 rounded border border-slate-200 px-1.5 py-1 text-[10px] text-slate-600 hover:border-sky-500/50 disabled:opacity-40 dark:border-zinc-700 dark:text-zinc-300"
            title="Wait up to 8s for selector or text"
          >
            <Clock className="h-3 w-3" />
            <span>Wait</span>
          </button>
        </div>

        <div className="flex items-center gap-1 pt-0.5">
          <button
            type="button"
            disabled={busy || !info?.active}
            onClick={() => void runAction("press_key", { key: "Enter" })}
            className="inline-flex flex-1 items-center justify-center gap-1 rounded border border-slate-200 bg-slate-50 py-0.5 text-[10px] text-slate-600 hover:border-slate-300 disabled:opacity-40 dark:border-zinc-700 dark:bg-zinc-950 dark:text-zinc-300"
          >
            <CornerDownLeft className="h-2.5 w-2.5" />
            <span>Press Enter</span>
          </button>
          <button
            type="button"
            disabled={busy || !info?.active}
            onClick={() =>
              void runAction("scroll", {
                selector: selector.trim() || undefined,
                scrollY: selector.trim() ? undefined : 600,
              })
            }
            className="inline-flex flex-1 items-center justify-center gap-1 rounded border border-slate-200 bg-slate-50 py-0.5 text-[10px] text-slate-600 hover:border-slate-300 disabled:opacity-40 dark:border-zinc-700 dark:bg-zinc-950 dark:text-zinc-300"
          >
            <ArrowDown className="h-2.5 w-2.5" />
            <span>Scroll ↓</span>
          </button>
        </div>
      </div>

      {/* Tabbed Results Viewer */}
      <div className="flex shrink-0 items-center gap-0.5 rounded-lg border border-slate-200 bg-slate-100/80 p-0.5 text-[10.5px] dark:border-zinc-800 dark:bg-zinc-900">
        <button
          type="button"
          onClick={() => setResultTab("preview")}
          className={`flex-1 rounded px-1.5 py-1 font-medium transition ${
            resultTab === "preview"
              ? "af-accent-soft border"
              : "border border-transparent text-slate-500 hover:text-slate-900 dark:text-zinc-400 dark:hover:text-zinc-100"
          }`}
        >
          Preview &amp; Refs{lastRefs.length > 0 ? ` (${lastRefs.length})` : ""}
        </button>
        <button
          type="button"
          onClick={() => setResultTab("markdown")}
          className={`flex-1 rounded px-1.5 py-1 font-medium transition ${
            resultTab === "markdown"
              ? "af-accent-soft border"
              : "border border-transparent text-slate-500 hover:text-slate-900 dark:text-zinc-400 dark:hover:text-zinc-100"
          }`}
        >
          MD &amp; Links{lastLinks.length > 0 ? ` (${lastLinks.length})` : ""}
        </button>
        <button
          type="button"
          onClick={() => setResultTab("errors")}
          className={`inline-flex flex-1 items-center justify-center gap-1 rounded px-1.5 py-1 font-medium transition ${
            resultTab === "errors"
              ? "af-accent-soft border"
              : "border border-transparent text-slate-500 hover:text-slate-900 dark:text-zinc-400 dark:hover:text-zinc-100"
          }`}
        >
          <span>Errors &amp; JS</span>
          {totalErrors > 0 && (
            <span className="rounded-full bg-rose-500/20 px-1 font-mono text-[9px] text-rose-500">
              {totalErrors}
            </span>
          )}
        </button>
      </div>

      {/* Tab Body */}
      <div className="min-h-0 flex-1 space-y-2.5 overflow-y-auto">
        {resultTab === "preview" && (
          <>
            {result?.title && (
              <div className="truncate font-semibold text-slate-800 dark:text-zinc-100">
                {result.title}
              </div>
            )}

            {lastScreenshot ? (
              <button
                type="button"
                onClick={() => setLightboxSrc(lastScreenshot)}
                className="block w-full overflow-hidden rounded-lg border border-slate-200 transition hover:border-amber-500/50 dark:border-zinc-700"
                title="Click to zoom screenshot"
              >
                <img
                  src={lastScreenshot}
                  alt="Browser screenshot"
                  className="w-full object-contain"
                />
              </button>
            ) : (
              <div className="rounded-lg border border-dashed border-slate-300 px-3 py-4 text-center text-[11px] text-slate-400 dark:border-zinc-800 dark:text-zinc-500">
                Navigate to a URL and click <strong>Shot</strong> or <strong>Refs</strong>.
              </div>
            )}

            {lastRefs.length > 0 && (
              <div className="space-y-1.5">
                <div className="flex items-center justify-between text-[10px] font-semibold uppercase tracking-wider text-slate-500 dark:text-zinc-400">
                  <span>Interactive @ref Elements ({lastRefs.length})</span>
                  <span className="font-normal normal-case opacity-75">
                    click to select · dbl-click to click
                  </span>
                </div>
                <div className="flex max-h-56 flex-wrap gap-1 overflow-y-auto rounded-lg border border-slate-200 bg-white p-1.5 dark:border-zinc-800 dark:bg-zinc-950/60">
                  {lastRefs.map((el) => (
                    <div
                      key={el.refId}
                      className={`group inline-flex max-w-full items-center gap-1 rounded border px-1.5 py-0.5 text-[10px] transition ${
                        selector === el.refId
                          ? "af-accent-soft"
                          : el.disabled
                            ? "border-slate-200 bg-slate-100 text-slate-400 opacity-60 dark:border-zinc-800 dark:bg-zinc-900"
                            : "border-slate-200 bg-slate-50 text-slate-700 hover:border-sky-500/50 dark:border-zinc-800 dark:bg-zinc-900 dark:text-zinc-300"
                      }`}
                    >
                      <button
                        type="button"
                        onClick={() => setSelector(el.refId)}
                        onDoubleClick={() => {
                          setSelector(el.refId);
                          void runAction("click", { selector: el.refId });
                        }}
                        className="inline-flex min-w-0 items-center gap-1 text-left"
                        title={[
                          `${el.refId} <${el.tag}>${el.role ? ` role=${el.role}` : ""}`,
                          el.label && `label: ${el.label}`,
                          el.href && `href: ${el.href}`,
                          el.placeholder && `placeholder: ${el.placeholder}`,
                        ]
                          .filter(Boolean)
                          .join("\n")}
                      >
                        <span className="shrink-0 font-mono font-semibold text-sky-600 dark:text-sky-400">
                          {el.refId}
                        </span>
                        <span className="shrink-0 font-mono text-[9.5px] opacity-65">
                          {el.tag}
                        </span>
                        <span className="max-w-[140px] truncate">
                          {el.label || el.placeholder || el.value || ""}
                        </span>
                      </button>
                      {!el.disabled && (
                        <button
                          type="button"
                          onClick={() => {
                            setSelector(el.refId);
                            void runAction("click", { selector: el.refId });
                          }}
                          className="shrink-0 text-slate-400 opacity-70 hover:text-amber-500 hover:opacity-100"
                          title={`Click ${el.refId}`}
                        >
                          <MousePointerClick className="h-2.5 w-2.5" />
                        </button>
                      )}
                    </div>
                  ))}
                </div>
              </div>
            )}

            {result?.text && result.action !== "markdown" && result.action !== "links" && (
              <pre className="max-h-36 overflow-auto whitespace-pre-wrap rounded border border-slate-200 bg-slate-50 p-2 font-mono text-[10px] text-slate-700 dark:border-zinc-800 dark:bg-zinc-950 dark:text-zinc-300">
                {result.text}
              </pre>
            )}
          </>
        )}

        {resultTab === "markdown" && (
          <div className="space-y-3">
            {lastMarkdown ? (
              <div className="space-y-1">
                <div className="text-[10px] font-semibold uppercase tracking-wider text-slate-500 dark:text-zinc-400">
                  Page Markdown
                </div>
                <pre className="max-h-56 overflow-auto whitespace-pre-wrap rounded-lg border border-slate-200 bg-white p-2.5 font-mono text-[10.5px] text-slate-800 dark:border-zinc-800 dark:bg-zinc-950 dark:text-zinc-200">
                  {lastMarkdown}
                </pre>
              </div>
            ) : (
              <div className="rounded-lg border border-dashed border-slate-300 p-3 text-center text-[11px] text-slate-400 dark:border-zinc-800 dark:text-zinc-500">
                Click <strong>MD</strong> to extract clean Markdown from the active page.
              </div>
            )}

            <div className="space-y-1">
              <div className="text-[10px] font-semibold uppercase tracking-wider text-slate-500 dark:text-zinc-400">
                Extracted Links ({lastLinks.length})
              </div>
              {lastLinks.length === 0 ? (
                <div className="rounded-lg border border-dashed border-slate-300 p-3 text-center text-[11px] text-slate-400 dark:border-zinc-800 dark:text-zinc-500">
                  Click <strong>Links</strong> to list visible links.
                </div>
              ) : (
                <div className="flex max-h-48 flex-col gap-1 overflow-y-auto">
                  {lastLinks.map((entry, idx) => {
                    const { label, href } = parseLinkEntry(entry);
                    const isHttp = /^https?:\/\//i.test(href);
                    return (
                      <div
                        key={`${href}-${idx}`}
                        className="flex items-center justify-between gap-2 rounded border border-slate-200 bg-white px-2 py-1 text-[10.5px] dark:border-zinc-800 dark:bg-zinc-900/60"
                      >
                        <button
                          type="button"
                          onClick={() => {
                            if (isHttp) {
                              setUrl(href);
                              void runAction("navigate", { url: href });
                            }
                          }}
                          className="min-w-0 flex-1 truncate text-left hover:text-sky-500"
                          title={href}
                        >
                          <span className="font-medium text-slate-800 dark:text-zinc-100">
                            {label || href}
                          </span>
                          {label && label !== href && (
                            <span className="ml-1.5 font-mono text-[9.5px] text-slate-400">
                              {href}
                            </span>
                          )}
                        </button>
                        {isHttp && (
                          <button
                            type="button"
                            onClick={() => void openExternalUrl(href)}
                            className="shrink-0 text-sky-500 hover:text-sky-400"
                            title="Open in system browser"
                          >
                            <ExternalLink className="h-3 w-3" />
                          </button>
                        )}
                      </div>
                    );
                  })}
                </div>
              )}
            </div>
          </div>
        )}

        {resultTab === "errors" && (
          <div className="space-y-2.5">
            {/* Console Errors */}
            <div className="space-y-1">
              <div className="flex items-center gap-1 text-[10px] font-semibold uppercase tracking-wider text-rose-500">
                <AlertTriangle className="h-3 w-3" />
                <span>Console Errors ({consoleErrors.length})</span>
              </div>
              {consoleErrors.length === 0 ? (
                <div className="rounded border border-dashed border-slate-300 px-2.5 py-2 text-[10.5px] text-slate-400 dark:border-zinc-800 dark:text-zinc-500">
                  No JS console errors captured.
                </div>
              ) : (
                <div className="max-h-28 space-y-0.5 overflow-y-auto rounded border border-rose-500/30 bg-rose-500/10 p-2 font-mono text-[10px] text-rose-700 dark:text-rose-300">
                  {consoleErrors.map((err, i) => (
                    <div key={i} className="break-words">
                      {err}
                    </div>
                  ))}
                </div>
              )}
            </div>

            {/* HTTP Network Errors */}
            <div className="space-y-1">
              <div className="flex items-center gap-1 text-[10px] font-semibold uppercase tracking-wider text-amber-500">
                <Globe className="h-3 w-3" />
                <span>HTTP Network Errors ({networkErrors.length})</span>
              </div>
              {networkErrors.length === 0 ? (
                <div className="rounded border border-dashed border-slate-300 px-2.5 py-2 text-[10.5px] text-slate-400 dark:border-zinc-800 dark:text-zinc-500">
                  No failed HTTP requests captured.
                </div>
              ) : (
                <div className="max-h-28 space-y-0.5 overflow-y-auto rounded border border-amber-500/35 bg-amber-500/10 p-2 font-mono text-[10px] text-amber-800 dark:text-amber-300">
                  {networkErrors.map((err, i) => (
                    <div key={i} className="break-words">
                      {err}
                    </div>
                  ))}
                </div>
              )}
            </div>

            {/* Evaluate JS REPL */}
            <form
              onSubmit={(e) => {
                e.preventDefault();
                if (script.trim()) void runAction("eval", { script: script.trim() });
              }}
              className="space-y-1.5 border-t border-slate-200 pt-2.5 dark:border-zinc-800"
            >
              <div className="text-[10px] font-semibold uppercase tracking-wider text-slate-500 dark:text-zinc-400">
                Evaluate JS
              </div>
              <textarea
                value={script}
                onChange={(e) => setScript(e.target.value)}
                rows={3}
                placeholder="JavaScript expression to evaluate…"
                className="w-full rounded border border-slate-200 bg-white p-2 font-mono text-[10.5px] text-slate-900 focus:border-violet-500 focus:outline-none dark:border-zinc-700 dark:bg-zinc-950 dark:text-zinc-100"
              />
              <button
                type="submit"
                disabled={busy || !script.trim()}
                className="inline-flex w-full items-center justify-center gap-1 rounded border border-violet-500/40 bg-violet-500/15 py-1 text-[10.5px] font-medium text-violet-700 hover:bg-violet-500/25 disabled:opacity-40 dark:text-violet-300"
              >
                <Code2 className="h-3 w-3" />
                <span>Evaluate JS</span>
              </button>
              {result?.action === "eval" && result.text !== undefined && (
                <pre className="max-h-28 overflow-auto whitespace-pre-wrap rounded border border-slate-200 bg-slate-50 p-2 font-mono text-[10px] text-slate-800 dark:border-zinc-800 dark:bg-zinc-950 dark:text-zinc-200">
                  {result.text}
                </pre>
              )}
            </form>
          </div>
        )}
      </div>

      {/* Screenshot Lightbox */}
      {lightboxSrc && (
        <div
          className="fixed inset-0 z-50 flex items-center justify-center bg-black/80 p-6 backdrop-blur-[2px]"
          onClick={() => setLightboxSrc(null)}
        >
          <button
            type="button"
            onClick={() => setLightboxSrc(null)}
            className="fixed right-5 top-5 rounded-full bg-zinc-900/90 p-2 text-zinc-200 hover:text-white"
            aria-label="Close screenshot preview"
          >
            <X className="h-4 w-4" />
          </button>
          <img
            src={lightboxSrc}
            alt="Expanded browser screenshot"
            onClick={(e) => e.stopPropagation()}
            className="max-h-[90vh] max-w-[92vw] rounded-lg border border-zinc-700 shadow-2xl"
          />
        </div>
      )}
    </div>
  );
}
