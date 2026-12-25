import { useCallback, useEffect, useState } from "react";
import {
  Activity,
  CheckCircle2,
  Database,
  ExternalLink,
  Globe,
  Layers,
  Link2,
  Play,
  Plus,
  RefreshCw,
  Save,
  Search,
  Server,
  Trash2,
  Users,
  Zap,
} from "lucide-react";
import type {
  AnthropicModelMap,
  AudioSpeechResponse,
  CacheStats,
  ClientProfile,
  CompressionConfig,
  CompressionStats,
  FccStatus,
  FusionConfig,
  GatewayAnalyticsSummary,
  GatewayHealth,
  GatewayMcpStatus,
  ImageGenResponse,
  ProviderHealth,
  QuotaOutlook,
  RoutingConfig,
  RoutingStrategy,
  UsageSummary,
  WebSearchResponse,
} from "../../types/ipc";
import { formatTokens } from "../../lib/format";
import { ipc, openExternalUrl } from "../../lib/ipc";
import { useConfirmDelete } from "../ConfirmDeleteModal";

interface GatewayPanelProps {
  gatewayHealth: GatewayHealth | null;
  fccStatus: FccStatus | null;
  onGatewayHealthChange: (h: GatewayHealth) => void;
  onFccStatusChange: (s: FccStatus) => void;
  onLaunchGateway: () => void;
  onOpenFreeLlmHub?: () => void;
  launchingGateway: boolean;
  onNotify: (kind: "success" | "error" | "info" | "warning", title: string, detail?: string) => void;
  activeModel: string;
  quickSearchQuery?: string;
  quickSearchResult?: WebSearchResponse | null;
  quickSearching?: boolean;
  onRunWebSearch?: (query: string) => Promise<void>;
}

const STRATEGIES: RoutingStrategy[] = [
  "priority",
  "balanced",
  "speed",
  "quality",
  "cost",
  "custom",
];

export function GatewayPanel({
  gatewayHealth,
  fccStatus,
  onGatewayHealthChange,
  onFccStatusChange,
  onLaunchGateway,
  onOpenFreeLlmHub,
  launchingGateway,
  onNotify,
  activeModel,
  quickSearchQuery,
  quickSearchResult,
  quickSearching,
  onRunWebSearch,
}: GatewayPanelProps) {
  const confirmDelete = useConfirmDelete();
  const [loading, setLoading] = useState(false);
  const [providers, setProviders] = useState<ProviderHealth | null>(null);
  const [quota, setQuota] = useState<QuotaOutlook | null>(null);
  const [routing, setRouting] = useState<RoutingConfig | null>(null);
  const [modelMap, setModelMap] = useState<AnthropicModelMap>({
    default: "auto",
    opus: "auto",
    sonnet: "auto",
    haiku: "auto",
  });
  const [compressionCfg, setCompressionCfg] = useState<CompressionConfig>({
    enabled: false,
  });
  const [compressionStats, setCompressionStats] = useState<CompressionStats | null>(
    null,
  );
  const [fusionCfg, setFusionCfg] = useState<FusionConfig>({
    enabled: false,
    models: [],
  });
  const [fusionModelsText, setFusionModelsText] = useState("");
  const [usage, setUsage] = useState<UsageSummary | null>(null);
  const [cache, setCache] = useState<CacheStats | null>(null);
  const [mcpStatus, setMcpStatus] = useState<GatewayMcpStatus | null>(null);
  const [profiles, setProfiles] = useState<ClientProfile[]>([]);
  const [newProfileName, setNewProfileName] = useState("");
  const [newProfilePrompt, setNewProfilePrompt] = useState("");
  const [syncBusy, setSyncBusy] = useState(false);

  // Live Web Search tester (synced with App quick-search props when provided)
  const [searchQuery, setSearchQuery] = useState(quickSearchQuery ?? "");
  const [localSearchRes, setLocalSearchRes] = useState<WebSearchResponse | null>(null);
  const [localSearching, setLocalSearching] = useState(false);

  // Wave 2: FCC Sidecar Lifecycle, Analytics & Multimodal Studio
  const [fccBusy, setFccBusy] = useState(false);
  const [analytics, setAnalytics] = useState<GatewayAnalyticsSummary | null>(null);
  const [imgPrompt, setImgPrompt] = useState("");
  const [imgBusy, setImgBusy] = useState(false);
  const [imgResult, setImgResult] = useState<ImageGenResponse | null>(null);
  const [ttsText, setTtsText] = useState("");
  const [ttsBusy, setTtsBusy] = useState(false);
  const [ttsResult, setTtsResult] = useState<AudioSpeechResponse | null>(null);

  useEffect(() => {
    if (quickSearchQuery !== undefined && quickSearchQuery !== "") {
      setSearchQuery(quickSearchQuery);
    }
  }, [quickSearchQuery]);

  const searchRes = quickSearchResult !== undefined ? quickSearchResult : localSearchRes;
  const searching = quickSearching !== undefined ? quickSearching : localSearching;

  const loadAll = useCallback(async () => {
    setLoading(true);
    try {
      await Promise.allSettled([
        ipc.getGatewayHealth().then(onGatewayHealthChange),
        ipc.getFccStatus().then(onFccStatusChange),
        ipc.getProviderHealth().then(setProviders),
        ipc.getQuotaOutlook().then(setQuota),
        ipc.getRoutingConfig().then(setRouting),
        ipc.getAnthropicMap().then(setModelMap),
        ipc.getCompressionConfig().then(setCompressionCfg),
        ipc.getCompressionStats().then(setCompressionStats),
        ipc.getFusionConfig().then((cfg) => {
          setFusionCfg(cfg);
          setFusionModelsText(cfg.models.join(", "));
        }),
        ipc.getUsageSummary().then(setUsage),
        ipc.getCacheStats().then(setCache),
        ipc.getGatewayMcpStatus().then(setMcpStatus),
        ipc.listClientProfiles().then(setProfiles),
        ipc.gatewayAnalyticsSummary().then(setAnalytics),
      ]);
    } finally {
      setLoading(false);
    }
  }, [onGatewayHealthChange, onFccStatusChange]);

  useEffect(() => {
    void loadAll();
  }, [loadAll]);

  const handleSetStrategy = async (strategy: RoutingStrategy) => {
    try {
      const next = await ipc.setRoutingStrategy(strategy);
      setRouting(next);
      onNotify("success", `Routing strategy: ${strategy}`);
    } catch (err) {
      onNotify("error", "Failed to update strategy", String(err));
    }
  };

  const handleSaveModelMap = async () => {
    try {
      const saved = await ipc.setAnthropicMap(modelMap);
      setModelMap(saved);
      onNotify("success", "Saved Anthropic model map");
    } catch (err) {
      onNotify("error", "Failed to save model map", String(err));
    }
  };

  const handleSaveCompression = async (next: CompressionConfig) => {
    try {
      const saved = await ipc.setCompressionConfig(next);
      setCompressionCfg(saved);
      onNotify("success", `Compression ${saved.enabled ? "enabled" : "disabled"}`);
    } catch (err) {
      onNotify("error", "Compression update failed", String(err));
    }
  };

  const handleSaveFusion = async () => {
    const models = fusionModelsText
      .split(",")
      .map((s) => s.trim())
      .filter(Boolean);
    try {
      const saved = await ipc.setFusionConfig({ ...fusionCfg, models });
      setFusionCfg(saved);
      onNotify("success", `Fusion config saved (${saved.models.length} models)`);
    } catch (err) {
      onNotify("error", "Fusion update failed", String(err));
    }
  };

  const handleClearCache = async () => {
    const confirmed = await confirmDelete({
      title: "Clear gateway cache?",
      message: "Clears cached gateway prompt/response entries.",
      confirmLabel: "Confirm Clear",
    });
    if (!confirmed) return;
    try {
      await ipc.clearGatewayCache();
      const next = await ipc.getCacheStats();
      setCache(next);
      onNotify("success", "Gateway cache cleared");
    } catch (err) {
      onNotify("error", "Failed to clear cache", String(err));
    }
  };

  const handleToggleMcp = async () => {
    try {
      const next = await ipc.setGatewayMcpEnabled(!(mcpStatus?.enabled ?? false));
      setMcpStatus(next);
      onNotify("success", `Gateway MCP ${next.enabled ? "enabled" : "disabled"}`);
    } catch (err) {
      onNotify("error", "Failed to toggle Gateway MCP", String(err));
    }
  };

  const handleSyncFcc = async () => {
    setSyncBusy(true);
    try {
      const syncModels = Array.from(
        new Set(
          [modelMap.default, modelMap.opus, modelMap.sonnet, modelMap.haiku]
            .map((m) => m.trim())
            .filter(Boolean),
        ),
      );
      const res = await ipc.syncFccLink({
        fccBaseUrl: fccStatus?.baseUrl || "http://127.0.0.1:8082",
        freellmapiBaseUrl: gatewayHealth?.baseUrl || "http://127.0.0.1:31415",
        providerName: "freellmapi",
        syncModels,
        writeEnvFile: true,
      });
      if (res.success) {
        onNotify("success", "Linked FreeLLMAPI ↔ FCC", res.message);
        onFccStatusChange(await ipc.getFccStatus());
      } else {
        onNotify("warning", "FCC sync notice", res.message);
      }
    } catch (err) {
      onNotify("error", "FCC sync failed", String(err));
    } finally {
      setSyncBusy(false);
    }
  };

  const handleSyncClaudeSettings = async () => {
    setSyncBusy(true);
    try {
      const res = await ipc.syncClaudeCodeSettings(activeModel || modelMap.default);
      onNotify(
        res.success ? "success" : "warning",
        "Sync ~/.claude/settings.json",
        res.message,
      );
    } catch (err) {
      onNotify("error", "Claude settings sync failed", String(err));
    } finally {
      setSyncBusy(false);
    }
  };

  const handleToggleFccServer = async () => {
    setFccBusy(true);
    try {
      const next = fccStatus?.running ? await ipc.stopFcc() : await ipc.launchFcc();
      onFccStatusChange(next);
      onNotify(
        "success",
        next.running ? "fcc-server started" : "fcc-server stopped",
        next.baseUrl,
      );
    } catch (err) {
      onNotify("error", "FCC lifecycle error", String(err));
    } finally {
      setFccBusy(false);
    }
  };

  const handleGenerateImage = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!imgPrompt.trim()) return;
    setImgBusy(true);
    try {
      const res = await ipc.gatewayGenerateImage({ prompt: imgPrompt.trim(), n: 1 });
      setImgResult(res);
      onNotify("success", "Image generated", res.model);
    } catch (err) {
      onNotify("error", "Image generation failed", String(err));
    } finally {
      setImgBusy(false);
    }
  };

  const handleGenerateSpeech = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!ttsText.trim()) return;
    setTtsBusy(true);
    try {
      const res = await ipc.gatewayGenerateSpeech({ text: ttsText.trim() });
      setTtsResult(res);
      onNotify("success", "Speech generated", `${res.bytes} bytes`);
    } catch (err) {
      onNotify("error", "TTS failed", String(err));
    } finally {
      setTtsBusy(false);
    }
  };

  const handleCreateProfile = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!newProfileName.trim()) return;
    try {
      const p = await ipc.createClientProfile(
        newProfileName.trim(),
        newProfilePrompt.trim() || undefined,
      );
      setProfiles((prev) => [...prev, p]);
      setNewProfileName("");
      setNewProfilePrompt("");
      onNotify("success", `Created profile "${p.name}"`);
    } catch (err) {
      onNotify("error", "Failed to create profile", String(err));
    }
  };

  const handleWebSearch = async (e: React.FormEvent) => {
    e.preventDefault();
    const q = searchQuery.trim();
    if (!q) return;
    if (onRunWebSearch) {
      await onRunWebSearch(q);
      return;
    }
    setLocalSearching(true);
    try {
      const res = await ipc.webSearch({ query: q, maxResults: 5 });
      setLocalSearchRes(res);
    } catch (err) {
      onNotify("error", "Web search failed", String(err));
    } finally {
      setLocalSearching(false);
    }
  };

  const isBuiltinMode = gatewayHealth?.mode === "built_in";
  const online = isBuiltinMode ? true : Boolean(gatewayHealth?.reachable);

  return (
    <div className="h-full space-y-3 overflow-y-auto p-3 text-xs">
      {/* Health Header Card */}
      <div className="space-y-2 rounded-lg border border-slate-200 bg-white p-3 dark:border-zinc-800 dark:bg-zinc-900/60">
        <div className="flex items-center justify-between gap-2">
          <div className="flex items-center gap-2">
            <span
              className={`h-2.5 w-2.5 rounded-full ${
                online
                  ? "bg-emerald-400 shadow-[0_0_8px_rgba(52,211,153,0.8)]"
                  : "bg-rose-500"
              }`}
            />
            <div>
              <div className="font-semibold text-slate-900 dark:text-zinc-100">
                {isBuiltinMode
                  ? "Built-in FreeLLM Engine · Active"
                  : `External Gateway ${online ? "Online" : "Offline"}`}
              </div>
              <div className="font-mono text-[10px] text-slate-400 dark:text-zinc-500">
                {isBuiltinMode
                  ? "Self-Contained · Zero External Apps"
                  : `${gatewayHealth?.baseUrl || "http://127.0.0.1:31415"}${
                      gatewayHealth?.latencyMs !== undefined ? ` · ${gatewayHealth.latencyMs}ms` : ""
                    }${gatewayHealth?.version ? ` · v${gatewayHealth.version}` : ""}`}
              </div>
            </div>
          </div>
          <button
            type="button"
            onClick={() => void loadAll()}
            disabled={loading}
            className="rounded border border-slate-200 p-1.5 text-slate-500 hover:text-slate-900 dark:border-zinc-700 dark:text-zinc-400 dark:hover:text-zinc-100"
            title="Refresh all gateway telemetry"
          >
            <RefreshCw className={`h-3.5 w-3.5 ${loading ? "animate-spin" : ""}`} />
          </button>
        </div>

        <div className="flex flex-wrap gap-1.5 text-[10px]">
          <span
            className={`rounded px-1.5 py-0.5 font-mono ${
              isBuiltinMode || gatewayHealth?.hasUnifiedKey
                ? "bg-emerald-500/15 text-emerald-600 dark:text-emerald-300"
                : "bg-rose-500/15 text-rose-400"
            }`}
          >
            {isBuiltinMode ? "Vault OK" : gatewayHealth?.hasUnifiedKey ? "Key OK" : "No Key"}
          </span>
          <span className="rounded bg-slate-100 px-1.5 py-0.5 font-mono text-slate-600 dark:bg-zinc-800 dark:text-zinc-400">
            mode: {gatewayHealth?.mode || "built_in"}
          </span>
          {!isBuiltinMode && (
            <span
              className={`rounded px-1.5 py-0.5 font-mono ${
                gatewayHealth?.mcpEnabled
                  ? "bg-sky-500/15 text-sky-600 dark:text-sky-300"
                  : "bg-slate-100 text-slate-500 dark:bg-zinc-800 dark:text-zinc-500"
              }`}
            >
              MCP: {gatewayHealth?.mcpEnabled ? "on" : "off"}
            </span>
          )}
        </div>

        {isBuiltinMode && onOpenFreeLlmHub && (
          <button
            type="button"
            onClick={onOpenFreeLlmHub}
            className="af-btn-accent flex w-full items-center justify-center gap-1.5 rounded-md py-1.5 text-xs font-semibold"
          >
            <Server className="h-3.5 w-3.5" />
            <span>Open FreeLLM Hub (Keys &amp; Models) →</span>
          </button>
        )}

        {!isBuiltinMode && !online && (
          <button
            type="button"
            onClick={onLaunchGateway}
            disabled={launchingGateway}
            className="flex w-full items-center justify-center gap-1.5 rounded-md bg-amber-500 py-1.5 text-xs font-semibold text-zinc-950 hover:bg-amber-400 disabled:opacity-50"
          >
            <Play className="h-3.5 w-3.5" />
            <span>{launchingGateway ? "Launching FreeLLMAPI…" : "Launch FreeLLMAPI Desktop"}</span>
          </button>
        )}
      </div>

      {/* Sync / Optional External Sidecar */}
      {isBuiltinMode && !fccStatus?.running ? (
        <details className="rounded-lg border border-slate-200 bg-white dark:border-zinc-800 dark:bg-zinc-900/60">
          <summary className="flex cursor-pointer list-none items-center justify-between gap-2 px-3 py-2 text-[10.5px] font-semibold uppercase tracking-wider text-slate-500 dark:text-zinc-400">
            <span className="flex min-w-0 items-center gap-1.5">
              <Link2 className="h-3.5 w-3.5 shrink-0 text-violet-400" />
              <span className="truncate">Optional External Sidecar</span>
            </span>
            <span className="shrink-0 text-[9.5px] font-normal lowercase">expand</span>
          </summary>
          <div className="grid grid-cols-1 gap-1.5 border-t border-slate-200 p-3 dark:border-zinc-800">
            <button
              type="button"
              disabled={fccBusy}
              onClick={() => void handleToggleFccServer()}
              className="flex items-center justify-center gap-1.5 rounded-md border border-emerald-500/40 bg-emerald-500/15 py-1.5 text-[11px] font-medium text-emerald-600 transition hover:bg-emerald-500/25 disabled:opacity-50 dark:text-emerald-300"
            >
              <Play className="h-3.5 w-3.5" />
              <span>{fccBusy ? "Updating fcc-server…" : "Start fcc-server Sidecar"}</span>
            </button>
            <button
              type="button"
              disabled={syncBusy}
              onClick={() => void handleSyncFcc()}
              className="flex items-center justify-center gap-1.5 rounded-md border border-violet-500/40 bg-violet-500/15 py-1.5 text-[11px] font-medium text-violet-700 transition hover:bg-violet-500/25 disabled:opacity-50 dark:text-violet-300"
            >
              <Zap className="h-3.5 w-3.5" />
              <span>Link External FCC Sidecar</span>
            </button>
            <button
              type="button"
              disabled={syncBusy}
              onClick={() => void handleSyncClaudeSettings()}
              className="flex items-center justify-center gap-1.5 rounded-md border border-sky-500/40 bg-sky-500/15 py-1.5 text-[11px] font-medium text-sky-700 transition hover:bg-sky-500/25 disabled:opacity-50 dark:text-sky-300"
            >
              <CheckCircle2 className="h-3.5 w-3.5" />
              <span>Sync ~/.claude/settings.json</span>
            </button>
          </div>
        </details>
      ) : (
        <div className="space-y-2 rounded-lg border border-slate-200 bg-white p-3 dark:border-zinc-800 dark:bg-zinc-900/60">
          <div className="flex items-center justify-between">
            <span className="flex items-center gap-1.5 text-[10.5px] font-semibold uppercase tracking-wider text-slate-500 dark:text-zinc-400">
              <Link2 className="h-3.5 w-3.5 text-violet-400" />
              <span>Bridge &amp; Sync</span>
            </span>
            <span
              className={`rounded px-1.5 py-0.5 font-mono text-[9.5px] ${
                fccStatus?.running
                  ? "bg-violet-500/20 text-violet-500"
                  : fccStatus?.detected
                    ? "bg-amber-500/15 text-amber-500"
                    : "bg-slate-100 text-slate-400 dark:bg-zinc-800"
              }`}
            >
              FCC: {fccStatus?.running ? "running" : fccStatus?.detected ? "stopped" : "missing"}
            </span>
          </div>
          <div className="grid grid-cols-1 gap-1.5">
            <button
              type="button"
              disabled={fccBusy}
              onClick={() => void handleToggleFccServer()}
              className={`flex items-center justify-center gap-1.5 rounded-md border py-1.5 text-[11px] font-medium transition disabled:opacity-50 ${
                fccStatus?.running
                  ? "border-rose-500/40 bg-rose-500/15 text-rose-500 hover:bg-rose-500/25"
                  : "border-emerald-500/40 bg-emerald-500/15 text-emerald-600 hover:bg-emerald-500/25 dark:text-emerald-300"
              }`}
            >
              <Play className="h-3.5 w-3.5" />
              <span>
                {fccBusy
                  ? "Updating fcc-server…"
                  : fccStatus?.running
                    ? "Stop fcc-server Sidecar"
                    : "Start fcc-server Sidecar"}
              </span>
            </button>
            <button
              type="button"
              disabled={syncBusy}
              onClick={() => void handleSyncFcc()}
              className="flex items-center justify-center gap-1.5 rounded-md border border-violet-500/40 bg-violet-500/15 py-1.5 text-[11px] font-medium text-violet-700 transition hover:bg-violet-500/25 disabled:opacity-50 dark:text-violet-300"
            >
              <Zap className="h-3.5 w-3.5" />
              <span>Link External FCC Sidecar</span>
            </button>
            <button
              type="button"
              disabled={syncBusy}
              onClick={() => void handleSyncClaudeSettings()}
              className="flex items-center justify-center gap-1.5 rounded-md border border-sky-500/40 bg-sky-500/15 py-1.5 text-[11px] font-medium text-sky-700 transition hover:bg-sky-500/25 disabled:opacity-50 dark:text-sky-300"
            >
              <CheckCircle2 className="h-3.5 w-3.5" />
              <span>Sync ~/.claude/settings.json</span>
            </button>
          </div>
        </div>
      )}

      {/* Routing Strategy */}
      <div className="space-y-2 rounded-lg border border-slate-200 bg-white p-3 dark:border-zinc-800 dark:bg-zinc-900/60">
        <div className="flex items-center gap-1.5 text-[10.5px] font-semibold uppercase tracking-wider text-slate-500 dark:text-zinc-400">
          <Layers className="h-3.5 w-3.5 text-amber-400" />
          <span>Routing Strategy</span>
        </div>
        <div className="grid grid-cols-3 gap-1">
          {STRATEGIES.map((s) => (
            <button
              key={s}
              type="button"
              onClick={() => void handleSetStrategy(s)}
              className={`rounded-md border px-2 py-1 text-[10.5px] font-medium capitalize transition ${
                routing?.strategy === s
                  ? "border-amber-500/50 bg-amber-500/20 text-amber-700 dark:text-amber-300"
                  : "border-slate-200 text-slate-600 hover:bg-slate-100 dark:border-zinc-800 dark:text-zinc-400 dark:hover:bg-zinc-800"
              }`}
            >
              {s}
            </button>
          ))}
        </div>
      </div>

      {/* Anthropic Model Map Editor */}
      <div className="space-y-2 rounded-lg border border-slate-200 bg-white p-3 dark:border-zinc-800 dark:bg-zinc-900/60">
        <div className="flex items-center justify-between">
          <span className="text-[10.5px] font-semibold uppercase tracking-wider text-slate-500 dark:text-zinc-400">
            Anthropic Model Map
          </span>
          <button
            type="button"
            onClick={() => void handleSaveModelMap()}
            className="inline-flex items-center gap-1 rounded bg-amber-500 px-2 py-0.5 text-[10px] font-semibold text-zinc-950 hover:bg-amber-400"
          >
            <Save className="h-2.5 w-2.5" />
            <span>Save</span>
          </button>
        </div>
        <div className="grid grid-cols-1 gap-1.5">
          {(["default", "opus", "sonnet", "haiku"] as const).map((tier) => (
            <label key={tier} className="flex items-center gap-2">
              <span className="w-12 font-mono text-[10.5px] text-slate-500 dark:text-zinc-400">
                {tier}
              </span>
              <input
                type="text"
                value={modelMap[tier]}
                onChange={(e) =>
                  setModelMap((prev) => ({ ...prev, [tier]: e.target.value }))
                }
                className="min-w-0 flex-1 rounded border border-slate-200 bg-slate-50 px-2 py-1 font-mono text-[10.5px] focus:border-amber-500 focus:outline-none dark:border-zinc-700 dark:bg-zinc-950"
              />
            </label>
          ))}
        </div>
      </div>

      {/* Provider Health Matrix */}
      <div className="space-y-2 rounded-lg border border-slate-200 bg-white p-3 dark:border-zinc-800 dark:bg-zinc-900/60">
        <div className="flex items-center justify-between">
          <span className="flex items-center gap-1.5 text-[10.5px] font-semibold uppercase tracking-wider text-slate-500 dark:text-zinc-400">
            <Server className="h-3.5 w-3.5 text-emerald-400" />
            <span>Providers ({providers?.providers.length ?? 0})</span>
          </span>
        </div>
        {!providers || providers.providers.length === 0 ? (
          <p className="text-[11px] text-slate-400 dark:text-zinc-500">
            {isBuiltinMode
              ? "No active providers yet. Open FreeLLM Hub to add or enable provider keys."
              : "No provider telemetry yet. Check gateway connection."}
          </p>
        ) : (
          <div className="grid grid-cols-2 gap-1.5">
            {providers.providers.map((p) => {
              const healthy =
                p.status.toLowerCase().includes("health") ||
                p.status === "ok" ||
                p.status === "ready";
              return (
                <div
                  key={p.id}
                  className="flex items-center justify-between gap-1 rounded border border-slate-200 bg-slate-50 px-2 py-1 dark:border-zinc-800 dark:bg-zinc-950/70"
                  title={p.lastError || `${p.name}: ${p.status} (${p.modelCount} models)`}
                >
                  <div className="flex min-w-0 items-center gap-1.5">
                    <span
                      className={`h-1.5 w-1.5 shrink-0 rounded-full ${
                        !p.enabled
                          ? "bg-zinc-500"
                          : healthy
                            ? "bg-emerald-400"
                            : "bg-amber-400"
                      }`}
                    />
                    <span className="truncate font-mono text-[10px]">{p.name}</span>
                  </div>
                  <span className="shrink-0 font-mono text-[9px] text-slate-400">
                    {p.modelCount}
                  </span>
                </div>
              );
            })}
          </div>
        )}
      </div>

      {/* Quota Outlook Bars */}
      {quota && quota.providers.length > 0 && (
        <div className="space-y-2 rounded-lg border border-slate-200 bg-white p-3 dark:border-zinc-800 dark:bg-zinc-900/60">
          <div className="flex items-center gap-1.5 text-[10.5px] font-semibold uppercase tracking-wider text-slate-500 dark:text-zinc-400">
            <Activity className="h-3.5 w-3.5 text-sky-400" />
            <span>Quota Outlook</span>
          </div>
          <div className="space-y-2">
            {quota.providers.map((q) => {
              const pct =
                q.limitRequests && q.remainingRequests !== undefined && q.limitRequests > 0
                  ? Math.min(100, Math.round((q.remainingRequests / q.limitRequests) * 100))
                  : 100;
              return (
                <div key={q.provider} className="space-y-0.5">
                  <div className="flex items-center justify-between text-[10px]">
                    <span className="font-mono font-medium">{q.provider}</span>
                    <span className="font-mono text-slate-400">
                      {q.remainingRequests !== undefined && q.limitRequests !== undefined
                        ? `${q.remainingRequests}/${q.limitRequests}`
                        : q.status || "ok"}
                    </span>
                  </div>
                  <div className="h-1.5 overflow-hidden rounded-full bg-slate-200 dark:bg-zinc-800">
                    <div
                      className={`h-full rounded-full ${
                        pct < 20 ? "bg-rose-500" : pct < 50 ? "bg-amber-400" : "bg-emerald-400"
                      }`}
                      style={{ width: `${pct}%` }}
                    />
                  </div>
                </div>
              );
            })}
          </div>
        </div>
      )}

      {/* Usage, Compression & Cache Stats */}
      <div className="space-y-2.5 rounded-lg border border-slate-200 bg-white p-3 dark:border-zinc-800 dark:bg-zinc-900/60">
        <div className="flex items-center justify-between">
          <span className="flex items-center gap-1.5 text-[10.5px] font-semibold uppercase tracking-wider text-slate-500 dark:text-zinc-400">
            <Database className="h-3.5 w-3.5 text-emerald-400" />
            <span>Stats, Cache &amp; Compression</span>
          </span>
          <button
            type="button"
            onClick={() => void handleClearCache()}
            className="inline-flex items-center gap-1 rounded border border-rose-500/30 bg-rose-500/10 px-1.5 py-0.5 text-[10px] text-rose-500 hover:bg-rose-500/20"
          >
            <Trash2 className="h-2.5 w-2.5" />
            <span>Clear Cache</span>
          </button>
        </div>

        <div className="grid grid-cols-2 gap-1.5 font-mono text-[10.5px]">
          <StatTile label="Requests" value={String(usage?.totalRequests ?? 0)} />
          <StatTile label="Cached" value={formatTokens(usage?.cachedTokens)} />
          <StatTile
            label="Cache Hits/Miss"
            value={`${cache?.hits ?? 0}/${cache?.misses ?? 0}`}
          />
          <StatTile
            label="Saved Tokens"
            value={formatTokens(compressionStats?.savedTokens)}
          />
        </div>

        <div className="flex items-center justify-between border-t border-slate-200 pt-2 dark:border-zinc-800">
          <span className="text-[11px]">Prompt Compression</span>
          <button
            type="button"
            onClick={() =>
              void handleSaveCompression({
                ...compressionCfg,
                enabled: !compressionCfg.enabled,
              })
            }
            className={`rounded-full px-2.5 py-0.5 text-[10px] font-semibold ${
              compressionCfg.enabled
                ? "bg-emerald-500/20 text-emerald-600 dark:text-emerald-300"
                : "bg-slate-200 text-slate-500 dark:bg-zinc-800 dark:text-zinc-400"
            }`}
          >
            {compressionCfg.enabled ? "ON" : "OFF"}
          </button>
        </div>

        <div className="flex items-center justify-between">
          <span className="text-[11px]">Gateway MCP Server ({mcpStatus?.tools.length ?? 0} tools)</span>
          <button
            type="button"
            onClick={() => void handleToggleMcp()}
            className={`rounded-full px-2.5 py-0.5 text-[10px] font-semibold ${
              mcpStatus?.enabled
                ? "bg-sky-500/20 text-sky-600 dark:text-sky-300"
                : "bg-slate-200 text-slate-500 dark:bg-zinc-800 dark:text-zinc-400"
            }`}
          >
            {mcpStatus?.enabled ? "ON" : "OFF"}
          </button>
        </div>

        {mcpStatus?.tools && mcpStatus.tools.length > 0 && (
          <div className="flex flex-wrap gap-1">
            {mcpStatus.tools.map((t) => (
              <span
                key={t}
                className="rounded border border-slate-200 bg-slate-50 px-1.5 py-0.5 font-mono text-[9.5px] text-slate-600 dark:border-zinc-800 dark:bg-zinc-950 dark:text-zinc-400"
              >
                {t}
              </span>
            ))}
          </div>
        )}
      </div>

      {/* Fusion Multi-Model Consensus */}
      <div className="space-y-2 rounded-lg border border-slate-200 bg-white p-3 dark:border-zinc-800 dark:bg-zinc-900/60">
        <div className="flex items-center justify-between">
          <span className="text-[10.5px] font-semibold uppercase tracking-wider text-slate-500 dark:text-zinc-400">
            Fusion Consensus
          </span>
          <label className="flex items-center gap-1.5 text-[10.5px]">
            <input
              type="checkbox"
              checked={fusionCfg.enabled}
              onChange={(e) =>
                setFusionCfg((prev) => ({ ...prev, enabled: e.target.checked }))
              }
            />
            <span>Enabled</span>
          </label>
        </div>
        <input
          type="text"
          value={fusionModelsText}
          onChange={(e) => setFusionModelsText(e.target.value)}
          placeholder="Comma-separated model IDs…"
          className="w-full rounded border border-slate-200 bg-slate-50 px-2 py-1 font-mono text-[10.5px] dark:border-zinc-700 dark:bg-zinc-950"
        />
        <div className="flex gap-1.5">
          <input
            type="text"
            value={fusionCfg.judgeModel ?? ""}
            onChange={(e) =>
              setFusionCfg((prev) => ({ ...prev, judgeModel: e.target.value }))
            }
            placeholder="Judge model (optional)"
            className="min-w-0 flex-1 rounded border border-slate-200 bg-slate-50 px-2 py-1 font-mono text-[10.5px] dark:border-zinc-700 dark:bg-zinc-950"
          />
          <button
            type="button"
            onClick={() => void handleSaveFusion()}
            className="rounded bg-amber-500 px-2.5 py-1 text-[10.5px] font-semibold text-zinc-950"
          >
            Save
          </button>
        </div>
      </div>

      {/* Client Profiles */}
      <div className="space-y-2 rounded-lg border border-slate-200 bg-white p-3 dark:border-zinc-800 dark:bg-zinc-900/60">
        <div className="flex items-center gap-1.5 text-[10.5px] font-semibold uppercase tracking-wider text-slate-500 dark:text-zinc-400">
          <Users className="h-3.5 w-3.5 text-amber-400" />
          <span>Client Profiles ({profiles.length})</span>
        </div>
        {profiles.map((p) => (
          <div
            key={p.id}
            className="rounded border border-slate-200 bg-slate-50 px-2 py-1.5 dark:border-zinc-800 dark:bg-zinc-950/70"
          >
            <div className="flex items-center justify-between">
              <span className="font-medium">{p.name}</span>
              <span className="font-mono text-[9.5px] text-slate-400">
                {p.tokenPreview || (p.enabled ? "active" : "disabled")}
              </span>
            </div>
            {p.systemPrompt && (
              <p className="mt-0.5 line-clamp-1 text-[10px] text-slate-400">
                {p.systemPrompt}
              </p>
            )}
          </div>
        ))}
        <form onSubmit={handleCreateProfile} className="space-y-1.5">
          <input
            type="text"
            value={newProfileName}
            onChange={(e) => setNewProfileName(e.target.value)}
            placeholder="New profile name…"
            className="w-full rounded border border-slate-200 bg-slate-50 px-2 py-1 text-[11px] dark:border-zinc-700 dark:bg-zinc-950"
          />
          <input
            type="text"
            value={newProfilePrompt}
            onChange={(e) => setNewProfilePrompt(e.target.value)}
            placeholder="Optional system prompt…"
            className="w-full rounded border border-slate-200 bg-slate-50 px-2 py-1 text-[11px] dark:border-zinc-700 dark:bg-zinc-950"
          />
          <button
            type="submit"
            disabled={!newProfileName.trim()}
            className="inline-flex w-full items-center justify-center gap-1 rounded border border-amber-500/40 bg-amber-500/15 py-1 text-[11px] font-medium text-amber-600 hover:bg-amber-500/25 disabled:opacity-40 dark:text-amber-300"
          >
            <Plus className="h-3 w-3" />
            <span>Create Profile</span>
          </button>
        </form>
      </div>

      {/* Analytics Summary */}
      {analytics && (
        <div className="space-y-2 rounded-lg border border-slate-200 bg-white p-3 dark:border-zinc-800 dark:bg-zinc-900/60">
          <div className="flex items-center gap-1.5 text-[10.5px] font-semibold uppercase tracking-wider text-slate-500 dark:text-zinc-400">
            <Activity className="h-3.5 w-3.5 text-amber-400" />
            <span>Gateway Analytics</span>
          </div>
          <div className="grid grid-cols-2 gap-1.5 font-mono text-[10.5px]">
            <StatTile label="Total Reqs" value={String(analytics.totalRequests)} />
            <StatTile label="Avg Latency" value={`${Math.round(analytics.avgLatencyMs)}ms`} />
            <StatTile label="Input Tok" value={formatTokens(analytics.totalInputTokens)} />
            <StatTile label="Output Tok" value={formatTokens(analytics.totalOutputTokens)} />
          </div>
        </div>
      )}

      {/* Multimodal Studio: Image Gen + TTS Audio */}
      <div className="space-y-2.5 rounded-lg border border-slate-200 bg-white p-3 dark:border-zinc-800 dark:bg-zinc-900/60">
        <div className="text-[10.5px] font-semibold uppercase tracking-wider text-slate-500 dark:text-zinc-400">
          Multimodal Studio
        </div>
        <form onSubmit={handleGenerateImage} className="flex gap-1">
          <input
            type="text"
            value={imgPrompt}
            onChange={(e) => setImgPrompt(e.target.value)}
            placeholder="Generate image prompt…"
            className="min-w-0 flex-1 rounded border border-slate-200 bg-slate-50 px-2 py-1 text-[11px] dark:border-zinc-700 dark:bg-zinc-950"
          />
          <button
            type="submit"
            disabled={imgBusy || !imgPrompt.trim()}
            className="rounded bg-violet-500/20 px-2 py-1 text-[10.5px] font-medium text-violet-600 dark:text-violet-300 disabled:opacity-40"
          >
            {imgBusy ? "…" : "Img"}
          </button>
        </form>
        {imgResult && (
          <div className="space-y-1">
            {[...imgResult.dataUrls, ...imgResult.urls].map((src, i) => (
              <img
                key={i}
                src={src}
                alt={imgResult.revisedPrompt || "generated"}
                className="w-full rounded border border-slate-200 dark:border-zinc-700"
              />
            ))}
          </div>
        )}
        <form onSubmit={handleGenerateSpeech} className="flex gap-1">
          <input
            type="text"
            value={ttsText}
            onChange={(e) => setTtsText(e.target.value)}
            placeholder="Text to speech…"
            className="min-w-0 flex-1 rounded border border-slate-200 bg-slate-50 px-2 py-1 text-[11px] dark:border-zinc-700 dark:bg-zinc-950"
          />
          <button
            type="submit"
            disabled={ttsBusy || !ttsText.trim()}
            className="rounded bg-emerald-500/20 px-2 py-1 text-[10.5px] font-medium text-emerald-600 dark:text-emerald-300 disabled:opacity-40"
          >
            {ttsBusy ? "…" : "TTS"}
          </button>
        </form>
        {ttsResult && (
          <audio
            controls
            src={`data:${ttsResult.mimeType || "audio/mpeg"};base64,${ttsResult.audioBase64}`}
            className="h-8 w-full"
          />
        )}
      </div>

      {/* Live Web Search Test */}
      <div className="space-y-2 rounded-lg border border-slate-200 bg-white p-3 dark:border-zinc-800 dark:bg-zinc-900/60">
        <div className="flex items-center gap-1.5 text-[10.5px] font-semibold uppercase tracking-wider text-slate-500 dark:text-zinc-400">
          <Globe className="h-3.5 w-3.5 text-sky-400" />
          <span>Quick Web Search</span>
        </div>
        <form onSubmit={handleWebSearch} className="flex gap-1">
          <input
            type="text"
            value={searchQuery}
            onChange={(e) => setSearchQuery(e.target.value)}
            placeholder="Search the web via gateway…"
            className="min-w-0 flex-1 rounded border border-slate-200 bg-slate-50 px-2 py-1 text-[11px] dark:border-zinc-700 dark:bg-zinc-950"
          />
          <button
            type="submit"
            disabled={searching || !searchQuery.trim()}
            aria-label="Run web search"
            title="Run web search"
            className="rounded bg-sky-500/20 px-2 py-1 text-sky-600 hover:bg-sky-500/30 disabled:opacity-40 dark:text-sky-300"
          >
            <Search className="h-3.5 w-3.5" />
          </button>
        </form>
        {searchRes && (
          <div className="space-y-1">
            {searchRes.results.length === 0 ? (
              <p className="text-[10.5px] text-slate-400">No results ({searchRes.source}).</p>
            ) : (
              searchRes.results.map((r, i) => (
                <button
                  key={i}
                  type="button"
                  onClick={() => void openExternalUrl(r.url)}
                  className="flex w-full items-start justify-between gap-1 rounded border border-slate-200 bg-slate-50 p-1.5 text-left hover:border-sky-500/40 dark:border-zinc-800 dark:bg-zinc-950"
                >
                  <div className="min-w-0">
                    <div className="truncate text-[10.5px] font-medium">{r.title}</div>
                    <div className="truncate font-mono text-[9.5px] text-sky-500">{r.url}</div>
                  </div>
                  <ExternalLink className="mt-0.5 h-3 w-3 shrink-0 text-sky-400" />
                </button>
              ))
            )}
          </div>
        )}
      </div>
    </div>
  );
}

function StatTile({ label, value }: { label: string; value: string }) {
  return (
    <div className="rounded border border-slate-200 bg-slate-50 px-2 py-1.5 dark:border-zinc-800 dark:bg-zinc-950/70">
      <div className="text-[9.5px] text-slate-400 dark:text-zinc-500">{label}</div>
      <div className="font-semibold text-slate-800 dark:text-zinc-100">{value}</div>
    </div>
  );
}
