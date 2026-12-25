import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import {
  Activity,
  Brain,
  Check,
  CheckCircle2,
  Copy,
  Database,
  Download,
  ExternalLink,
  Eye,
  EyeOff,
  KeyRound,
  Layers,
  Play,
  Plus,
  RefreshCw,
  Search,
  Server,
  ShieldCheck,
  Square,
  Trash2,
  Wrench,
  X,
} from "lucide-react";
import type {
  AppApiKeyCreated,
  AppApiKeyInfo,
  BuiltinServerStatus,
  ImportFreeLlmVaultResult,
  MonthlyTokenBudgetSummary,
  ProviderCatalogEntry,
  RoutingStrategy,
  TestVaultKeyResult,
  UpsertVaultKeyRequest,
  VaultKeyInfo,
  VaultModelInfo,
} from "../types/ipc";
import type { TokenBarStats } from "../types/ui";
import { copyToClipboard, formatRelativeTime, formatTokens } from "../lib/format";
import { ipc, openExternalUrl } from "../lib/ipc";
import { BrandLogo } from "./BrandLogo";
import { useConfirmDelete } from "./ConfirmDeleteModal";

export type HubTab = "engine" | "providers" | "app_keys" | "models";

export interface FreeLlmHubLaunchRequest {
  tab?: HubTab;
  addPlatform?: string;
  nonce: number;
}

const PLATFORM_COLORS: Record<string, string> = {
  google: "#3b82f6",
  groq: "#ef4444",
  cloudflare: "#f97316",
  mistral: "#f59e0b",
  cerebras: "#8b5cf6",
  openrouter: "#10b981",
  nvidia: "#84cc16",
  github: "#06b6d4",
  cohere: "#ec4899",
  huggingface: "#eab308",
  minimax: "#14b8a6",
  zhipu: "#a855f7",
  moonshot: "#0ea5e9",
  ollama: "#64748b",
  sambanova: "#f43f5e",
  kilo: "#22c55e",
  ovh: "#6366f1",
};

const FALLBACK_SWATCHES = ["#64748b", "#14b8a6", "#38bdf8", "#a78bfa", "#fb7185"];
const REVEAL_AUTO_MASK_MS = 15_000;

function platformColor(platform: string, idx = 0): string {
  const key = platform.trim().toLowerCase();
  return PLATFORM_COLORS[key] ?? FALLBACK_SWATCHES[idx % FALLBACK_SWATCHES.length];
}

interface FreeLlmHubProps {
  builtinStatus: BuiltinServerStatus | null;
  onBuiltinStatusChange: (status: BuiltinServerStatus) => void;
  tokenBar: TokenBarStats;
  monthlyBudget: MonthlyTokenBudgetSummary | null;
  onSyncMonthlyBudgets: () => Promise<void>;
  routingStrategy?: RoutingStrategy;
  onChangeRoutingStrategy: (strategy: RoutingStrategy) => void;
  onVaultChanged: () => void;
  launchRequest?: FreeLlmHubLaunchRequest | null;
  onNotify: (
    kind: "success" | "error" | "info" | "warning",
    title: string,
    detail?: string,
  ) => void;
}

const STRATEGIES: { id: RoutingStrategy; label: string; desc: string }[] = [
  { id: "priority", label: "Priority", desc: "Strict provider priority ordering" },
  { id: "balanced", label: "Balanced", desc: "Mix of intelligence, speed & quota" },
  { id: "speed", label: "Speed", desc: "Lowest latency fastest responses" },
  { id: "quality", label: "Quality", desc: "Highest intelligence rank first" },
  { id: "cost", label: "Cost", desc: "Prefer free / low-cost healthy tiers" },
  { id: "custom", label: "Custom", desc: "Honor manual priority overrides" },
];

export function FreeLlmHub({
  builtinStatus,
  onBuiltinStatusChange,
  tokenBar,
  monthlyBudget,
  onSyncMonthlyBudgets,
  routingStrategy = "priority",
  onChangeRoutingStrategy,
  onVaultChanged,
  launchRequest,
  onNotify,
}: FreeLlmHubProps) {
  const confirmDelete = useConfirmDelete();
  const [tab, setTab] = useState<HubTab>("engine");
  const [loading, setLoading] = useState(false);

  const [catalog, setCatalog] = useState<ProviderCatalogEntry[]>([]);
  const [vaultKeys, setVaultKeys] = useState<VaultKeyInfo[]>([]);
  const [appKeys, setAppKeys] = useState<AppApiKeyInfo[]>([]);
  const [models, setModels] = useState<VaultModelInfo[]>([]);

  // Engine / Import
  const [importPath, setImportPath] = useState("");
  const [importing, setImporting] = useState(false);
  const [importResult, setImportResult] = useState<ImportFreeLlmVaultResult | null>(null);
  const [serverBusy, setServerBusy] = useState(false);

  // Provider Keys UI
  const [keyFilter, setKeyFilter] = useState("");
  const [revealedSecrets, setRevealedSecrets] = useState<Record<string, string>>({});
  const [testResults, setTestResults] = useState<Record<string, TestVaultKeyResult>>({});
  const [testingId, setTestingId] = useState<string | null>(null);
  const [modalOpen, setModalOpen] = useState(false);
  const [editingKey, setEditingKey] = useState<VaultKeyInfo | null>(null);
  const [formPlatform, setFormPlatform] = useState("groq");
  const [formLabel, setFormLabel] = useState("");
  const [formSecret, setFormSecret] = useState("");
  const [formBaseUrl, setFormBaseUrl] = useState("");
  const [formPriority, setFormPriority] = useState(100);
  const [formEnabled, setFormEnabled] = useState(true);
  const [savingKey, setSavingKey] = useState(false);

  // App API Keys UI
  const [newKeyName, setNewKeyName] = useState("");
  const [creatingAppKey, setCreatingAppKey] = useState(false);
  const [justCreated, setJustCreated] = useState<AppApiKeyCreated | null>(null);
  const [revealedAppKeys, setRevealedAppKeys] = useState<Record<string, string>>({});
  const [copiedId, setCopiedId] = useState<string | null>(null);
  const secretTimersRef = useRef<Map<string, ReturnType<typeof setTimeout>>>(new Map());
  const appKeyTimersRef = useRef<Map<string, ReturnType<typeof setTimeout>>>(new Map());

  const clearAllRevealedSecrets = useCallback(() => {
    for (const timer of secretTimersRef.current.values()) {
      clearTimeout(timer);
    }
    secretTimersRef.current.clear();
    setRevealedSecrets({});
  }, []);

  const clearAllRevealedAppKeys = useCallback(() => {
    for (const timer of appKeyTimersRef.current.values()) {
      clearTimeout(timer);
    }
    appKeyTimersRef.current.clear();
    setRevealedAppKeys({});
  }, []);

  const clearAllRevealed = useCallback(() => {
    clearAllRevealedSecrets();
    clearAllRevealedAppKeys();
  }, [clearAllRevealedSecrets, clearAllRevealedAppKeys]);

  const scheduleSecretAutoMask = useCallback((id: string) => {
    const existing = secretTimersRef.current.get(id);
    if (existing) clearTimeout(existing);
    const timer = setTimeout(() => {
      secretTimersRef.current.delete(id);
      setRevealedSecrets((prev) => {
        if (!(id in prev)) return prev;
        const next = { ...prev };
        delete next[id];
        return next;
      });
    }, REVEAL_AUTO_MASK_MS);
    secretTimersRef.current.set(id, timer);
  }, []);

  const scheduleAppKeyAutoMask = useCallback((id: string) => {
    const existing = appKeyTimersRef.current.get(id);
    if (existing) clearTimeout(existing);
    const timer = setTimeout(() => {
      appKeyTimersRef.current.delete(id);
      setRevealedAppKeys((prev) => {
        if (!(id in prev)) return prev;
        const next = { ...prev };
        delete next[id];
        return next;
      });
    }, REVEAL_AUTO_MASK_MS);
    appKeyTimersRef.current.set(id, timer);
  }, []);

  // Re-mask secrets whenever switching tabs and drop one-time created key banner off App Keys tab
  useEffect(() => {
    clearAllRevealed();
    if (tab !== "app_keys") {
      setJustCreated(null);
    }
  }, [tab, clearAllRevealed]);

  // Re-mask secrets on window blur, document hide, and unmount
  useEffect(() => {
    const onBlur = () => clearAllRevealed();
    const onVisibilityChange = () => {
      if (document.hidden) clearAllRevealed();
    };
    window.addEventListener("blur", onBlur);
    document.addEventListener("visibilitychange", onVisibilityChange);
    return () => {
      window.removeEventListener("blur", onBlur);
      document.removeEventListener("visibilitychange", onVisibilityChange);
      for (const timer of secretTimersRef.current.values()) clearTimeout(timer);
      secretTimersRef.current.clear();
      for (const timer of appKeyTimersRef.current.values()) clearTimeout(timer);
      appKeyTimersRef.current.clear();
      setRevealedSecrets({});
      setRevealedAppKeys({});
      setJustCreated(null);
    };
  }, [clearAllRevealed]);

  const closeKeyModal = useCallback(() => {
    setModalOpen(false);
    setEditingKey(null);
    setFormSecret("");
  }, []);

  useEffect(() => {
    if (!modalOpen) return;
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        e.preventDefault();
        closeKeyModal();
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [modalOpen, closeKeyModal]);

  // Models UI
  const [modelSearch, setModelSearch] = useState("");
  const [modelPlatformFilter, setModelPlatformFilter] = useState("all");
  const [showAllBudgetModels, setShowAllBudgetModels] = useState(false);
  const [syncingQuotas, setSyncingQuotas] = useState(false);

  const loadAll = useCallback(async () => {
    setLoading(true);
    try {
      const [st, cat, vk, ak, vm] = await Promise.allSettled([
        ipc.builtinServerStatus(),
        ipc.listProviderCatalog(),
        ipc.listVaultKeys(),
        ipc.listAppApiKeys(),
        ipc.listVaultModels(),
      ]);
      if (st.status === "fulfilled") onBuiltinStatusChange(st.value);
      if (cat.status === "fulfilled") setCatalog(cat.value);
      if (vk.status === "fulfilled") setVaultKeys(vk.value);
      if (ak.status === "fulfilled") setAppKeys(ak.value);
      if (vm.status === "fulfilled") setModels(vm.value);
    } finally {
      setLoading(false);
    }
  }, [onBuiltinStatusChange]);

  useEffect(() => {
    void loadAll();
  }, [loadAll]);

  const doCopy = async (id: string, text: string) => {
    if (await copyToClipboard(text)) {
      setCopiedId(id);
      setTimeout(() => setCopiedId((prev) => (prev === id ? null : prev)), 1400);
    }
  };

  const handleServerToggle = async () => {
    setServerBusy(true);
    try {
      const next = builtinStatus?.running
        ? await ipc.stopBuiltinServer()
        : await ipc.startBuiltinServer();
      onBuiltinStatusChange(next);
      onNotify(
        "success",
        next.running ? "Built-in server running" : "Built-in server stopped",
        next.baseUrl,
      );
    } catch (err) {
      onNotify("error", "Built-in server error", String(err));
    } finally {
      setServerBusy(false);
    }
  };

  const handleImport = async () => {
    setImporting(true);
    try {
      const res = await ipc.importFreeLlmVault(importPath.trim() || undefined);
      setImportResult(res);
      await loadAll();
      onVaultChanged();
      onNotify(
        "success",
        `Imported ${res.keysImported} key(s) & ${res.modelsImported} model(s)`,
        res.warnings.length ? `${res.warnings.length} warning(s)` : res.sourceDbPath,
      );
    } catch (err) {
      onNotify("error", "FreeLLMAPI vault import failed", String(err));
    } finally {
      setImporting(false);
    }
  };

  const openAddKeyModal = useCallback(
    (presetPlatform?: string) => {
      setEditingKey(null);
      const target = presetPlatform?.trim().toLowerCase();
      const matched = target
        ? catalog.find(
            (c) =>
              c.platform.toLowerCase() === target ||
              c.name.toLowerCase().includes(target),
          )
        : undefined;
      const plat = matched?.platform || presetPlatform || catalog[0]?.platform || "groq";
      const meta = matched ?? catalog.find((c) => c.platform === plat);
      setFormPlatform(plat);
      setFormLabel("");
      setFormSecret("");
      setFormBaseUrl(meta?.defaultBaseUrl || "");
      setFormPriority(100);
      setFormEnabled(true);
      setModalOpen(true);
    },
    [catalog],
  );

  // Honor external jump requests from the composer ("Add API Key" for a specific provider)
  useEffect(() => {
    if (!launchRequest) return;
    if (launchRequest.tab) setTab(launchRequest.tab);
    if (launchRequest.addPlatform !== undefined) {
      openAddKeyModal(launchRequest.addPlatform || undefined);
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [launchRequest?.nonce]);

  const openEditKeyModal = (vk: VaultKeyInfo) => {
    setEditingKey(vk);
    setFormPlatform(vk.platform);
    setFormLabel(vk.label);
    setFormSecret("");
    setFormBaseUrl(vk.baseUrl || "");
    setFormPriority(vk.priority);
    setFormEnabled(vk.enabled);
    setModalOpen(true);
  };

  const handleSaveKey = async (e: React.FormEvent) => {
    e.preventDefault();
    setSavingKey(true);
    try {
      const req: UpsertVaultKeyRequest = {
        id: editingKey?.id,
        platform: formPlatform,
        label: formLabel.trim() || undefined,
        apiKey: formSecret.trim() || undefined,
        baseUrl: formBaseUrl.trim() || undefined,
        enabled: formEnabled,
        priority: formPriority,
      };
      await ipc.upsertVaultKey(req);
      closeKeyModal();
      await loadAll();
      onVaultChanged();
      onNotify("success", editingKey ? "Updated provider key" : "Added provider key", formPlatform);
    } catch (err) {
      onNotify("error", "Failed to save key", String(err));
    } finally {
      setSavingKey(false);
    }
  };

  const handleToggleReveal = async (id: string) => {
    if (revealedSecrets[id]) {
      const existing = secretTimersRef.current.get(id);
      if (existing) {
        clearTimeout(existing);
        secretTimersRef.current.delete(id);
      }
      setRevealedSecrets((prev) => {
        const next = { ...prev };
        delete next[id];
        return next;
      });
      return;
    }
    try {
      const raw = await ipc.revealVaultKey(id);
      setRevealedSecrets((prev) => ({ ...prev, [id]: raw }));
      scheduleSecretAutoMask(id);
    } catch (err) {
      onNotify("error", "Reveal failed", String(err));
    }
  };

  const handleTestKey = async (id: string) => {
    setTestingId(id);
    try {
      const res = await ipc.testVaultKey(id);
      setTestResults((prev) => ({ ...prev, [id]: res }));
      await loadAll();
      onNotify(
        res.healthy ? "success" : "warning",
        `${res.platform}: ${res.healthy ? "Healthy" : "Unhealthy"}`,
        `${res.message}${res.latencyMs !== undefined ? ` (${res.latencyMs}ms)` : ""}`,
      );
    } catch (err) {
      onNotify("error", "Key test failed", String(err));
    } finally {
      setTestingId(null);
    }
  };

  const handleToggleKeyEnabled = async (vk: VaultKeyInfo) => {
    try {
      await ipc.upsertVaultKey({
        id: vk.id,
        platform: vk.platform,
        label: vk.label,
        baseUrl: vk.baseUrl,
        enabled: !vk.enabled,
        priority: vk.priority,
      });
      await loadAll();
      onVaultChanged();
    } catch (err) {
      onNotify("error", "Toggle failed", String(err));
    }
  };

  const handleDeleteKey = async (vk: VaultKeyInfo) => {
    const confirmed = await confirmDelete({
      title: "Delete provider key?",
      itemName: vk.label || vk.platform,
    });
    if (!confirmed) return;
    try {
      await ipc.deleteVaultKey(vk.id);
      await loadAll();
      onVaultChanged();
      onNotify("info", "Deleted provider key");
    } catch (err) {
      onNotify("error", "Delete failed", String(err));
    }
  };

  const handleCreateAppKey = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!newKeyName.trim()) return;
    setCreatingAppKey(true);
    try {
      const created = await ipc.createAppApiKey({ name: newKeyName.trim() });
      setJustCreated(created);
      setNewKeyName("");
      await loadAll();
      onNotify("success", `Created "${created.info.name}"`, "Copy the key now");
    } catch (err) {
      onNotify("error", "Failed to create app key", String(err));
    } finally {
      setCreatingAppKey(false);
    }
  };

  const handleRevealAppKey = async (id: string) => {
    if (revealedAppKeys[id]) {
      const existing = appKeyTimersRef.current.get(id);
      if (existing) {
        clearTimeout(existing);
        appKeyTimersRef.current.delete(id);
      }
      setRevealedAppKeys((prev) => {
        const next = { ...prev };
        delete next[id];
        return next;
      });
      return;
    }
    try {
      const raw = await ipc.revealAppApiKey(id);
      setRevealedAppKeys((prev) => ({ ...prev, [id]: raw }));
      scheduleAppKeyAutoMask(id);
    } catch (err) {
      onNotify("error", "Reveal failed", String(err));
    }
  };

  const handleRevokeAppKey = async (k: AppApiKeyInfo) => {
    const confirmed = await confirmDelete({
      title: "Revoke app API key?",
      itemName: k.name,
      confirmLabel: "Confirm Revoke",
    });
    if (!confirmed) return;
    try {
      await ipc.revokeAppApiKey(k.id);
      await loadAll();
      onNotify("info", "App API key revoked");
    } catch (err) {
      onNotify("error", "Revoke failed", String(err));
    }
  };

  const handleToggleModel = async (m: VaultModelInfo) => {
    try {
      await ipc.toggleVaultModel(m.id, !m.enabled);
      setModels((prev) =>
        prev.map((x) => (x.id === m.id ? { ...x, enabled: !x.enabled } : x)),
      );
      onVaultChanged();
    } catch (err) {
      onNotify("error", "Model toggle failed", String(err));
    }
  };

  const filteredKeys = useMemo(() => {
    const q = keyFilter.trim().toLowerCase();
    if (!q) return vaultKeys;
    return vaultKeys.filter(
      (k) =>
        k.platform.toLowerCase().includes(q) ||
        k.label.toLowerCase().includes(q) ||
        k.status.toLowerCase().includes(q),
    );
  }, [vaultKeys, keyFilter]);

  const modelPlatforms = useMemo(() => {
    const set = new Set<string>();
    for (const m of models) set.add(m.platform);
    return ["all", ...Array.from(set).sort()];
  }, [models]);

  const filteredModels = useMemo(() => {
    const q = modelSearch.trim().toLowerCase();
    return models
      .filter((m) => modelPlatformFilter === "all" || m.platform === modelPlatformFilter)
      .filter(
        (m) =>
          !q ||
          m.modelId.toLowerCase().includes(q) ||
          m.displayName.toLowerCase().includes(q) ||
          m.platform.toLowerCase().includes(q),
      )
      .slice(0, 200);
  }, [models, modelSearch, modelPlatformFilter]);

  const handleSyncQuotas = async () => {
    setSyncingQuotas(true);
    try {
      await onSyncMonthlyBudgets();
    } finally {
      setSyncingQuotas(false);
    }
  };

  const serverUrl = builtinStatus?.baseUrl || "http://127.0.0.1:31415";
  const activeKeyCount = vaultKeys.filter((k) => k.enabled).length;
  const enabledModelCount = models.filter((m) => m.enabled).length;
  const selectedCatalog = catalog.find((c) => c.platform === formPlatform);
  const budgetedModels = useMemo(
    () => (monthlyBudget?.models ?? []).filter((m) => m.budget > 0),
    [monthlyBudget],
  );
  const visibleBudgetModels = showAllBudgetModels
    ? budgetedModels
    : budgetedModels.slice(0, 12);

  return (
    <div className="flex h-full w-full flex-col overflow-hidden bg-slate-50 dark:bg-zinc-950">
      {/* Header & Tabs */}
      <div className="flex shrink-0 flex-wrap items-center justify-between gap-3 border-b border-slate-200 bg-white px-5 py-3 dark:border-zinc-800 dark:bg-zinc-900/60">
        <div className="flex items-center gap-3">
          <BrandLogo size={32} className="shadow-md" />
          <div>
            <h1 className="text-sm font-semibold tracking-tight text-slate-900 dark:text-zinc-50">
              Built-in FreeLLM Engine
            </h1>
            <p className="text-[11px] text-slate-500 dark:text-zinc-400">
              Local AES-256-GCM encrypted key vault
            </p>
          </div>
        </div>

        <div className="flex items-center gap-2">
          <div className="flex items-center gap-1 rounded-lg border border-slate-200 bg-slate-50 p-0.5 dark:border-zinc-800 dark:bg-zinc-950">
            {(
              [
                { id: "engine", label: "Engine & Import", icon: Server },
                { id: "providers", label: `Provider Keys (${vaultKeys.length})`, icon: KeyRound },
                { id: "app_keys", label: `App API Keys (${appKeys.length})`, icon: ShieldCheck },
                { id: "models", label: `Models (${enabledModelCount})`, icon: Layers },
              ] as const
            ).map((t) => {
              const Icon = t.icon;
              return (
                <button
                  key={t.id}
                  type="button"
                  onClick={() => setTab(t.id)}
                  className={`inline-flex items-center gap-1.5 rounded-md px-2.5 py-1 text-xs font-medium transition ${
                    tab === t.id
                      ? "af-accent-soft border"
                      : "border border-transparent text-slate-500 hover:text-slate-900 dark:text-zinc-400 dark:hover:text-zinc-100"
                  }`}
                >
                  <Icon className="h-3.5 w-3.5" />
                  <span>{t.label}</span>
                </button>
              );
            })}
          </div>
          <button
            type="button"
            onClick={() => openAddKeyModal()}
            className="af-btn-accent inline-flex items-center gap-1.5 rounded-md px-3 py-1.5 text-xs font-semibold"
          >
            <Plus className="h-3.5 w-3.5" />
            <span>Add Provider API Key</span>
          </button>
          <button
            type="button"
            onClick={() => void loadAll()}
            disabled={loading}
            className="rounded-md border border-slate-200 bg-white p-1.5 text-slate-500 hover:text-slate-900 dark:border-zinc-800 dark:bg-zinc-900 dark:text-zinc-400 dark:hover:text-zinc-100"
            title="Refresh FreeLLM Hub"
          >
            <RefreshCw className={`h-3.5 w-3.5 ${loading ? "animate-spin" : ""}`} />
          </button>
        </div>
      </div>

      {/* Body */}
      <div className="min-h-0 flex-1 overflow-y-auto p-5">
        <div className="mx-auto max-w-6xl space-y-5">
          {tab === "engine" && (
            <>
              {/* Hero Status Cards */}
              <div className="grid grid-cols-1 gap-3 md:grid-cols-4">
                <MetricCard
                  label="Engine status"
                  value={builtinStatus?.running ? "Running" : "Stopped"}
                  sub="No external background app"
                  dot={builtinStatus?.running ? "emerald" : "rose"}
                />
                <MetricCard
                  label="Local endpoint"
                  value={serverUrl.replace("http://", "")}
                  sub="Anthropic + OpenAI APIs"
                />
                <MetricCard
                  label="Encrypted vault"
                  value={`${activeKeyCount} active`}
                  sub={`${vaultKeys.length} total in SQLite`}
                />
                <MetricCard
                  label="Models ready"
                  value={String(enabledModelCount)}
                  sub={`${builtinStatus?.requestsServed ?? 0} requests served`}
                />
              </div>

              {/* Monthly Provider Token Budget Card */}
              <div className="space-y-4 rounded-xl border border-slate-200 bg-white p-5 dark:border-zinc-800 dark:bg-zinc-900/60">
                <div className="flex flex-wrap items-center justify-between gap-3">
                  <div className="flex items-center gap-2">
                    <Activity
                      className={`h-4 w-4 ${
                        tokenBar.streaming ? "text-emerald-400" : "af-accent-text"
                      }`}
                    />
                    <span className="text-sm font-semibold text-slate-900 dark:text-zinc-100">
                      Monthly token budget
                    </span>
                    <span className="rounded-full border border-slate-200 bg-slate-100 px-2 py-0.5 font-mono tabular-nums text-[10px] font-medium text-slate-600 dark:border-zinc-700 dark:bg-zinc-800 dark:text-zinc-300">
                      {monthlyBudget?.month || new Date().toISOString().slice(0, 7)} UTC
                    </span>
                  </div>

                  <div className="flex flex-wrap items-center gap-2.5 text-[11px] font-mono tabular-nums">
                    {monthlyBudget && monthlyBudget.totalBudget > 0 ? (
                      <div className="text-slate-600 dark:text-zinc-300">
                        <strong className="text-emerald-600 dark:text-emerald-400">
                          {formatTokens(monthlyBudget.remaining)}
                        </strong>{" "}
                        remaining ·{" "}
                        <span className="text-slate-800 dark:text-zinc-100">
                          {Math.round(monthlyBudget.remainingPct)}%
                        </span>{" "}
                        of {formatTokens(monthlyBudget.totalBudget)} ·{" "}
                        <span
                          className="cursor-help underline decoration-dotted decoration-slate-400 underline-offset-2"
                          title={`Calendar UTC month (${monthlyBudget.month}) across budgeted active models: ${formatTokens(monthlyBudget.used)} used.\nAll active models (including uncapped): ${formatTokens(monthlyBudget.allModelsUsed)} used.`}
                        >
                          {formatTokens(monthlyBudget.used)} used
                        </span>
                      </div>
                    ) : (
                      <span className="text-slate-400 dark:text-zinc-500">
                        No published quotas yet
                      </span>
                    )}

                    <button
                      type="button"
                      disabled={syncingQuotas}
                      onClick={() => void handleSyncQuotas()}
                      className="inline-flex items-center gap-1 rounded-md border border-slate-200 bg-slate-50 px-2 py-1 font-sans text-[10.5px] font-medium text-slate-700 transition hover:border-slate-300 hover:bg-slate-100 disabled:opacity-50 dark:border-zinc-700 dark:bg-zinc-800/80 dark:text-zinc-200 dark:hover:bg-zinc-800"
                      title="Backfill built-in monthly quotas & sync current UTC month usage"
                    >
                      <RefreshCw
                        className={`h-3 w-3 ${syncingQuotas ? "animate-spin" : ""}`}
                      />
                      <span>{syncingQuotas ? "Syncing…" : "Sync Quotas"}</span>
                    </button>
                  </div>
                </div>

                {/* Multi-Provider Segmented Bar */}
                <div className="h-3 w-full overflow-hidden rounded-full bg-slate-200 dark:bg-zinc-800 flex">
                  {budgetedModels
                    .filter((m) => m.remaining > 0 && m.widthPct > 0)
                    .map((m, idx) => (
                      <div
                        key={m.id}
                        style={{
                          width: `${m.widthPct}%`,
                          backgroundColor: platformColor(m.platform, idx),
                        }}
                        className="h-full shrink-0 transition-[width] duration-300 first:rounded-l-full hover:brightness-110"
                        title={`${m.displayName} (${m.platform}): ${formatTokens(m.remaining)} remaining, ${formatTokens(m.used)} used of ${formatTokens(m.budget)}`}
                      />
                    ))}
                </div>

                {/* Platform Pool Chips Row */}
                {monthlyBudget && monthlyBudget.platforms.length > 0 && (
                  <div className="flex flex-wrap gap-1.5">
                    {monthlyBudget.platforms.map((p, idx) => (
                      <div
                        key={p.platform}
                        className="inline-flex items-center gap-1.5 rounded-full border border-slate-200 bg-slate-50 px-2.5 py-1 text-[10.5px] font-mono tabular-nums dark:border-zinc-800 dark:bg-zinc-950/70"
                        title={`${p.platform}: ${p.modelCount} model(s), ${p.keyCount} key(s), ${formatTokens(p.used)} used`}
                      >
                        <span
                          className="h-2 w-2 shrink-0 rounded-full"
                          style={{ backgroundColor: platformColor(p.platform, idx) }}
                        />
                        <span className="font-sans font-medium text-slate-800 dark:text-zinc-200">
                          {p.platform}
                        </span>
                        <span className="text-slate-500 dark:text-zinc-400">
                          {formatTokens(p.remaining)} / {formatTokens(p.budget)}
                        </span>
                        {p.keyCount > 1 && (
                          <span className="rounded bg-slate-200 px-1 text-[9px] font-semibold text-slate-700 dark:bg-zinc-800 dark:text-zinc-300">
                            {p.keyCount}k
                          </span>
                        )}
                      </div>
                    ))}
                  </div>
                )}

                {/* 3-Column Per-Model Breakdown Grid */}
                {budgetedModels.length > 0 ? (
                  <div className="space-y-2.5">
                    <div className="grid grid-cols-1 gap-2 sm:grid-cols-2 lg:grid-cols-3">
                      {visibleBudgetModels.map((m, idx) => (
                        <div
                          key={m.id}
                          className="flex items-center justify-between gap-2 rounded-lg border border-slate-200/80 bg-slate-50/70 px-2.5 py-1.5 text-[11px] dark:border-zinc-800/80 dark:bg-zinc-950/50"
                          title={`${m.displayName} (${m.platform} · ${m.modelId})\n${formatTokens(m.remaining)} remaining · ${formatTokens(m.used)} used of ${formatTokens(m.budget)}${m.keyCount > 1 ? ` (${m.keyCount} keys)` : ""}${m.monthlyTokenBudgetDerived ? "\nDerived from TPD × 30" : ""}`}
                        >
                          <div className="flex min-w-0 items-center gap-1.5">
                            <span
                              className="h-2 w-2 shrink-0 rounded-full"
                              style={{ backgroundColor: platformColor(m.platform, idx) }}
                            />
                            <span className="truncate font-medium text-slate-800 dark:text-zinc-200">
                              {m.displayName}
                            </span>
                          </div>
                          <span className="shrink-0 font-mono text-[10.5px] tabular-nums text-slate-500 dark:text-zinc-400">
                            <span className="text-slate-800 dark:text-zinc-200">
                              {formatTokens(m.remaining)}
                            </span>{" "}
                            / {formatTokens(m.budget)}
                          </span>
                        </div>
                      ))}
                    </div>

                    {budgetedModels.length > 12 && (
                      <div className="flex justify-center">
                        <button
                          type="button"
                          onClick={() => setShowAllBudgetModels((v) => !v)}
                          className="rounded-md border border-slate-200 bg-slate-50 px-3 py-1 text-[11px] font-medium text-slate-600 transition hover:bg-slate-100 hover:text-slate-900 dark:border-zinc-700 dark:bg-zinc-900 dark:text-zinc-300 dark:hover:bg-zinc-800"
                        >
                          {showAllBudgetModels
                            ? "Show top 12 ▴"
                            : `Show all ${budgetedModels.length} models ▾`}
                        </button>
                      </div>
                    )}
                  </div>
                ) : (
                  <div className="py-3 text-center text-xs text-slate-500 dark:text-zinc-400">
                    Add a provider key or sync quotas to populate your monthly token pool.
                  </div>
                )}

                {/* Footer: Unpublished Count + Current Chat Context */}
                <div className="flex flex-wrap items-center justify-between gap-2 border-t border-slate-200 pt-2.5 text-[11px] dark:border-zinc-800">
                  <span className="text-slate-500 dark:text-zinc-400">
                    {monthlyBudget && monthlyBudget.unpublishedCount > 0 ? (
                      <>+{monthlyBudget.unpublishedCount} with no published quota</>
                    ) : (
                      <>
                        {monthlyBudget?.activeModelCount ?? 0} active models ·{" "}
                        {monthlyBudget?.activeKeyCount ?? 0} active keys
                      </>
                    )}
                  </span>

                  <span className="inline-flex items-center gap-1.5 rounded-full bg-slate-100 px-2.5 py-0.5 text-[10.5px] tabular-nums text-slate-600 dark:bg-zinc-800/80 dark:text-zinc-300">
                    <span
                      className={`h-1.5 w-1.5 rounded-full ${
                        tokenBar.streaming ? "bg-emerald-400" : "bg-emerald-500/70"
                      }`}
                    />
                    <span>
                      Chat context: <span className="font-mono">{formatTokens(tokenBar.used)}</span> used ·{" "}
                      <span className="font-mono">{formatTokens(tokenBar.remaining)}</span> left
                    </span>
                  </span>
                </div>
              </div>

              {/* Embedded Server Control */}
              <div className="rounded-xl border border-slate-200 bg-white p-5 dark:border-zinc-800 dark:bg-zinc-900/60">
                <div className="flex flex-wrap items-center justify-between gap-4">
                  <div className="space-y-1">
                    <div className="flex items-center gap-2 text-sm font-semibold">
                      <Activity className="af-accent-text h-4 w-4" />
                      <span>In-Process Local API Server</span>
                      <span className="rounded-full bg-emerald-500/15 px-2 py-0.5 text-[10px] font-medium text-emerald-600 dark:text-emerald-400">
                        Built-in Rust
                      </span>
                    </div>
                    <p className="text-xs text-slate-500 dark:text-zinc-400">
                      AetherForge routes directly to upstream providers in Rust without running any
                      background app. This optional in-process HTTP server on{" "}
                      <code>{serverUrl}</code> lets CLI tools and external SDKs connect using your{" "}
                      <code>af-...</code> App API Keys.
                    </p>
                  </div>
                  <button
                    type="button"
                    disabled={serverBusy}
                    onClick={() => void handleServerToggle()}
                    className={`inline-flex items-center gap-2 rounded-lg px-4 py-2 text-xs font-semibold transition disabled:opacity-50 ${
                      builtinStatus?.running
                        ? "border border-rose-500/40 bg-rose-500/15 text-rose-400 hover:bg-rose-500/25"
                        : "af-btn-accent"
                    }`}
                  >
                    {builtinStatus?.running ? (
                      <>
                        <Square className="h-3.5 w-3.5 fill-current" />
                        <span>Stop Server</span>
                      </>
                    ) : (
                      <>
                        <Play className="h-3.5 w-3.5" />
                        <span>Start Server</span>
                      </>
                    )}
                  </button>
                </div>
              </div>

              {/* Optional Legacy Import (collapsible) */}
              <details className="rounded-xl border border-slate-200 bg-white dark:border-zinc-800 dark:bg-zinc-900/60">
                <summary className="flex cursor-pointer list-none items-center justify-between gap-2 px-5 py-3.5 text-xs font-semibold text-slate-700 hover:text-slate-950 dark:text-zinc-300 dark:hover:text-zinc-100">
                  <span className="flex items-center gap-2">
                    <Database className="h-3.5 w-3.5 opacity-70" />
                    <span>Import legacy keys from freeapi.db</span>
                  </span>
                  <span className="text-[10.5px] font-normal text-slate-400">
                    Migrating from FreeLLMAPI
                  </span>
                </summary>
                <div className="space-y-3 border-t border-slate-200 px-5 py-4 dark:border-zinc-800">
                  <p className="text-xs text-slate-500 dark:text-zinc-400">
                    Reads an existing <code>freeapi.db</code> + <code>.encryption-key</code> strictly
                    read-only, decrypts keys into AetherForge’s own encrypted vault, and imports
                    models. Leave blank to auto-detect <code>%APPDATA%\FreeLLMAPI</code>.
                  </p>
                  <div className="flex flex-wrap gap-2">
                    <input
                      type="text"
                      value={importPath}
                      onChange={(e) => setImportPath(e.target.value)}
                      placeholder="Auto-detect %APPDATA%\FreeLLMAPI"
                      className="min-w-[240px] flex-1 rounded-lg border border-slate-200 bg-slate-50 px-3 py-2 font-mono text-xs focus:outline-none dark:border-zinc-700 dark:bg-zinc-950"
                    />
                    <button
                      type="button"
                      disabled={importing}
                      onClick={() => void handleImport()}
                      className="inline-flex items-center gap-2 rounded-lg border border-slate-300 bg-slate-100 px-4 py-2 text-xs font-semibold text-slate-800 hover:bg-slate-200 disabled:opacity-50 dark:border-zinc-700 dark:bg-zinc-800 dark:text-zinc-100 dark:hover:bg-zinc-700"
                    >
                      <Download className="h-3.5 w-3.5" />
                      <span>{importing ? "Importing Vault…" : "Import Legacy Vault"}</span>
                    </button>
                  </div>

                  {importResult && (
                    <div className="space-y-1.5 rounded-lg border border-emerald-500/35 bg-emerald-500/10 p-3 text-xs text-emerald-700 dark:text-emerald-200">
                      <div className="flex items-center gap-2 font-semibold">
                        <CheckCircle2 className="h-4 w-4" />
                        <span>
                          Imported {importResult.keysImported} key(s) ({importResult.keysSkipped}{" "}
                          skipped) and {importResult.modelsImported} model(s)
                        </span>
                      </div>
                      <div className="font-mono text-[10.5px] opacity-80">
                        Source: {importResult.sourceDbPath}
                      </div>
                      {importResult.warnings.length > 0 && (
                        <ul className="list-disc space-y-0.5 pl-5 text-[11px] text-amber-500 dark:text-amber-300">
                          {importResult.warnings.map((w, i) => (
                            <li key={i}>{w}</li>
                          ))}
                        </ul>
                      )}
                    </div>
                  )}
                </div>
              </details>
            </>
          )}

          {tab === "providers" && (
            <div className="space-y-4">
              <div className="flex flex-wrap items-center justify-between gap-2">
                <div className="relative min-w-[220px] flex-1 max-w-sm">
                  <Search className="pointer-events-none absolute left-2.5 top-1/2 h-3.5 w-3.5 -translate-y-1/2 text-slate-400" />
                  <input
                    type="text"
                    value={keyFilter}
                    onChange={(e) => setKeyFilter(e.target.value)}
                    placeholder="Filter vault keys by provider or label…"
                    className="w-full rounded-lg border border-slate-200 bg-white py-1.5 pl-8 pr-3 text-xs dark:border-zinc-800 dark:bg-zinc-900"
                  />
                </div>
                <div className="flex items-center gap-2">
                  {Object.keys(revealedSecrets).length > 0 && (
                    <button
                      type="button"
                      onClick={clearAllRevealedSecrets}
                      aria-label="Hide revealed keys"
                      className="inline-flex items-center gap-1.5 rounded-lg border border-slate-200 bg-white px-2.5 py-1.5 text-xs font-medium text-slate-600 transition-colors hover:border-slate-300 hover:text-slate-900 dark:border-zinc-700 dark:bg-zinc-900 dark:text-zinc-300 dark:hover:border-zinc-600 dark:hover:text-zinc-100"
                    >
                      <EyeOff className="h-3.5 w-3.5" />
                      <span>Hide revealed</span>
                    </button>
                  )}
                  <button
                    type="button"
                    onClick={() => openAddKeyModal()}
                    className="af-btn-accent inline-flex items-center gap-1.5 rounded-lg px-3.5 py-1.5 text-xs font-semibold"
                  >
                    <Plus className="h-3.5 w-3.5" />
                    <span>Add Provider API Key</span>
                  </button>
                </div>
              </div>

              {/* Vault Keys Table */}
              {filteredKeys.length === 0 ? (
                <div className="rounded-xl border border-dashed border-slate-300 p-8 text-center text-xs text-slate-500 dark:border-zinc-800">
                  No provider keys in vault yet. Click <strong>Add Provider API Key</strong> or
                  import from FreeLLMAPI in the <strong>Engine &amp; Import</strong> tab.
                </div>
              ) : (
                <div className="grid grid-cols-1 gap-3 md:grid-cols-2">
                  {filteredKeys.map((vk) => {
                    const revealed = revealedSecrets[vk.id];
                    const tr = testResults[vk.id];
                    const healthy =
                      tr?.healthy ?? vk.status.toLowerCase().includes("health");
                    return (
                      <div
                        key={vk.id}
                        className="flex flex-col gap-2.5 rounded-xl border border-slate-200 bg-white p-3.5 dark:border-zinc-800 dark:bg-zinc-900/60"
                      >
                        <div className="flex items-start justify-between gap-2">
                          <div className="min-w-0">
                            <div className="flex items-center gap-2">
                              <span
                                className={`h-2 w-2 rounded-full ${
                                  !vk.enabled
                                    ? "bg-zinc-500"
                                    : healthy
                                      ? "bg-emerald-400"
                                      : vk.status === "untested"
                                        ? "bg-sky-400"
                                        : "bg-amber-400"
                                }`}
                              />
                              <span className="font-semibold text-slate-900 dark:text-zinc-100">
                                {vk.label || vk.platform}
                              </span>
                              <span className="rounded bg-slate-100 px-1.5 py-0.5 font-mono text-[10px] text-slate-600 dark:bg-zinc-800 dark:text-zinc-300">
                                {vk.platform}
                              </span>
                            </div>
                            <div className="mt-1 font-mono text-[11px] text-slate-500 dark:text-zinc-400">
                              {revealed || vk.maskedKey}
                            </div>
                          </div>
                          <button
                            type="button"
                            onClick={() => void handleToggleKeyEnabled(vk)}
                            className={`rounded-full px-2 py-0.5 text-[10px] font-semibold ${
                              vk.enabled
                                ? "bg-emerald-500/15 text-emerald-500"
                                : "bg-zinc-700/60 text-zinc-400"
                            }`}
                          >
                            {vk.enabled ? "ON" : "OFF"}
                          </button>
                        </div>

                        {(tr || vk.lastError) && (
                          <div
                            className={`rounded-md px-2 py-1 text-[10.5px] font-mono ${
                              tr?.healthy
                                ? "bg-emerald-500/10 text-emerald-400"
                                : "bg-amber-500/10 text-amber-400"
                            }`}
                          >
                            {tr
                              ? `${tr.message}${tr.latencyMs !== undefined ? ` · ${tr.latencyMs}ms` : ""}`
                              : vk.lastError}
                          </div>
                        )}

                        <div className="flex flex-wrap items-center justify-between gap-2 border-t border-slate-200 pt-2 text-[11px] dark:border-zinc-800">
                          <span className="font-mono text-[10px] text-slate-400">
                            prio {vk.priority}
                            {vk.lastCheckedAt ? ` · ${formatRelativeTime(vk.lastCheckedAt)}` : ""}
                          </span>
                          <div className="flex items-center gap-1">
                            {vk.hasKey && (
                              <>
                                <button
                                  type="button"
                                  onClick={() => void handleToggleReveal(vk.id)}
                                  className="rounded border border-slate-200 p-1 text-slate-500 hover:text-slate-900 dark:border-zinc-700 dark:text-zinc-400 dark:hover:text-zinc-100"
                                  title={revealed ? "Hide key" : "Reveal key"}
                                >
                                  {revealed ? <EyeOff className="h-3 w-3" /> : <Eye className="h-3 w-3" />}
                                </button>
                                <button
                                  type="button"
                                  onClick={() =>
                                    void (async () => {
                                      try {
                                        const raw = revealed || (await ipc.revealVaultKey(vk.id));
                                        await doCopy(vk.id, raw);
                                      } catch (err) {
                                        onNotify("error", "Copy failed", String(err));
                                      }
                                    })()
                                  }
                                  className="rounded border border-slate-200 p-1 text-slate-500 hover:text-slate-900 dark:border-zinc-700 dark:text-zinc-400 dark:hover:text-zinc-100"
                                  title="Copy secret"
                                >
                                  {copiedId === vk.id ? (
                                    <Check className="h-3 w-3 text-emerald-400" />
                                  ) : (
                                    <Copy className="h-3 w-3" />
                                  )}
                                </button>
                              </>
                            )}
                            <button
                              type="button"
                              disabled={testingId === vk.id}
                              onClick={() => void handleTestKey(vk.id)}
                              className="rounded border border-sky-500/40 bg-sky-500/15 px-2 py-0.5 text-[10px] font-medium text-sky-400 hover:bg-sky-500/25 disabled:opacity-40"
                            >
                              {testingId === vk.id ? "Testing…" : "Test"}
                            </button>
                            <button
                              type="button"
                              onClick={() => openEditKeyModal(vk)}
                              className="rounded border border-slate-200 px-2 py-0.5 text-[10px] text-slate-600 hover:border-slate-400 dark:border-zinc-700 dark:text-zinc-300"
                            >
                              Edit
                            </button>
                            <button
                              type="button"
                              onClick={() => void handleDeleteKey(vk)}
                              className="rounded p-1 text-slate-400 hover:text-rose-400"
                              title="Delete key"
                            >
                              <Trash2 className="h-3 w-3" />
                            </button>
                          </div>
                        </div>
                      </div>
                    );
                  })}
                </div>
              )}

              {/* Quick-Add Provider Catalog Pills */}
              {catalog.length > 0 && (
                <div className="space-y-2 border-t border-slate-200 pt-4 dark:border-zinc-800">
                  <div className="text-[11px] font-medium text-slate-500 dark:text-zinc-400">
                    Quick add from provider catalog ({catalog.length})
                  </div>
                  <div className="flex flex-wrap gap-1.5">
                    {catalog.map((c) => (
                      <div
                        key={c.platform}
                        className="inline-flex items-center overflow-hidden rounded-full border border-slate-200 bg-white text-[11px] transition hover:border-sky-500/40 dark:border-zinc-800 dark:bg-zinc-900"
                      >
                        <button
                          type="button"
                          onClick={() => openAddKeyModal(c.platform)}
                          className="inline-flex items-center gap-1.5 px-2.5 py-1 hover:bg-slate-50 dark:hover:bg-zinc-800/70"
                        >
                          <Plus className="h-3 w-3 opacity-60" />
                          <span>{c.name}</span>
                          {c.authKind === "keyless" && (
                            <span className="rounded bg-emerald-500/15 px-1 text-[9px] text-emerald-500">
                              free
                            </span>
                          )}
                        </button>
                        {c.docsUrl && (
                          <button
                            type="button"
                            onClick={() => void openExternalUrl(c.docsUrl)}
                            className="border-l border-slate-200 px-1.5 py-1 text-sky-500 hover:bg-sky-500/10 hover:text-sky-400 dark:border-zinc-800 dark:text-sky-400"
                            title={`Get ${c.name} API key (${c.docsUrl})`}
                            aria-label={`Get ${c.name} API key`}
                          >
                            <ExternalLink className="h-2.5 w-2.5" />
                          </button>
                        )}
                      </div>
                    ))}
                  </div>
                </div>
              )}
            </div>
          )}

          {tab === "app_keys" && (
            <div className="space-y-4">
              <form
                onSubmit={handleCreateAppKey}
                className="flex flex-wrap items-center gap-2 rounded-xl border border-slate-200 bg-white p-4 dark:border-zinc-800 dark:bg-zinc-900/60"
              >
                <input
                  type="text"
                  value={newKeyName}
                  onChange={(e) => setNewKeyName(e.target.value)}
                  placeholder="Key label (e.g. Claude CLI, Cursor, Local Script)…"
                  className="min-w-[220px] flex-1 rounded-lg border border-slate-200 bg-slate-50 px-3 py-1.5 text-xs dark:border-zinc-700 dark:bg-zinc-950"
                />
                <button
                  type="submit"
                  disabled={creatingAppKey || !newKeyName.trim()}
                  className="af-btn-accent inline-flex items-center gap-1.5 rounded-lg px-4 py-1.5 text-xs font-semibold disabled:opacity-40"
                >
                  <Plus className="h-3.5 w-3.5" />
                  <span>Create App API Key</span>
                </button>
              </form>

              {justCreated && (
                <div className="space-y-2 rounded-xl border border-emerald-500/40 bg-emerald-500/10 p-4 text-xs">
                  <div className="flex items-center justify-between">
                    <span className="font-semibold text-emerald-500">
                      New API Key Created: {justCreated.info.name}
                    </span>
                    <button
                      type="button"
                      onClick={() => setJustCreated(null)}
                      className="text-slate-400 hover:text-white"
                    >
                      <X className="h-4 w-4" />
                    </button>
                  </div>
                  <div className="flex items-center gap-2 rounded-lg border border-emerald-500/30 bg-zinc-950 px-3 py-2 font-mono text-[11px] text-emerald-300">
                    <span className="min-w-0 flex-1 break-all">{justCreated.rawKey}</span>
                    <button
                      type="button"
                      onClick={() => void doCopy("just-created", justCreated.rawKey)}
                      className="shrink-0 rounded bg-emerald-500/20 px-2 py-1 text-[10px]"
                    >
                      {copiedId === "just-created" ? "Copied" : "Copy"}
                    </button>
                  </div>
                </div>
              )}

              <div className="space-y-2">
                {appKeys.map((k) => {
                  const revealed = revealedAppKeys[k.id];
                  return (
                    <div
                      key={k.id}
                      className="flex flex-wrap items-center justify-between gap-3 rounded-xl border border-slate-200 bg-white px-4 py-3 text-xs dark:border-zinc-800 dark:bg-zinc-900/60"
                    >
                      <div className="min-w-0">
                        <div className="font-semibold text-slate-900 dark:text-zinc-100">
                          {k.name}
                        </div>
                        <div className="mt-0.5 font-mono text-[11px] text-slate-400">
                          {revealed || k.maskedKey} ·{" "}
                          {k.enabled ? "active" : "revoked"}
                          {k.lastUsedAt ? ` · used ${formatRelativeTime(k.lastUsedAt)}` : ""}
                        </div>
                      </div>
                      <div className="flex items-center gap-1.5">
                        <button
                          type="button"
                          onClick={() => void handleRevealAppKey(k.id)}
                          className="rounded border border-slate-200 p-1.5 text-slate-500 dark:border-zinc-700"
                          title={revealed ? "Hide" : "Reveal"}
                        >
                          {revealed ? <EyeOff className="h-3.5 w-3.5" /> : <Eye className="h-3.5 w-3.5" />}
                        </button>
                        <button
                          type="button"
                          onClick={() =>
                            void (async () => {
                              const raw = revealed || (await ipc.revealAppApiKey(k.id));
                              await doCopy(k.id, raw);
                            })()
                          }
                          className="rounded border border-slate-200 px-2.5 py-1 text-[10.5px] dark:border-zinc-700"
                        >
                          {copiedId === k.id ? "Copied" : "Copy"}
                        </button>
                        <button
                          type="button"
                          onClick={() => void handleRevokeAppKey(k)}
                          className="rounded border border-rose-500/35 bg-rose-500/10 px-2.5 py-1 text-[10.5px] text-rose-400 hover:bg-rose-500/20"
                        >
                          Revoke
                        </button>
                      </div>
                    </div>
                  );
                })}
              </div>

              {/* Copyable External Client Snippets */}
              <div className="grid grid-cols-1 gap-3 md:grid-cols-2">
                <SnippetCard
                  title="Claude Code CLI (Anthropic)"
                  snippet={`$env:ANTHROPIC_BASE_URL="${serverUrl}"\n$env:ANTHROPIC_AUTH_TOKEN="<your-af-key>"\n$env:CLAUDE_CODE_AUTO_MODE_SERVER="0"\nclaude`}
                  copied={copiedId === "snip-claude"}
                  onCopy={() =>
                    void doCopy(
                      "snip-claude",
                      `$env:ANTHROPIC_BASE_URL="${serverUrl}"\n$env:ANTHROPIC_AUTH_TOKEN="<your-af-key>"\n$env:CLAUDE_CODE_AUTO_MODE_SERVER="0"\nclaude`,
                    )
                  }
                />
                <SnippetCard
                  title="OpenAI SDK / Cursor / Continue"
                  snippet={`BASE_URL=${serverUrl}/v1\nAPI_KEY=<your-af-key>\nMODEL=auto`}
                  copied={copiedId === "snip-oai"}
                  onCopy={() =>
                    void doCopy(
                      "snip-oai",
                      `BASE_URL=${serverUrl}/v1\nAPI_KEY=<your-af-key>\nMODEL=auto`,
                    )
                  }
                />
              </div>
            </div>
          )}

          {tab === "models" && (
            <div className="space-y-4">
              {/* Routing Strategy Cards */}
              <div className="grid grid-cols-2 gap-2 md:grid-cols-6">
                {STRATEGIES.map((s) => {
                  const active = routingStrategy === s.id;
                  return (
                    <button
                      key={s.id}
                      type="button"
                      onClick={() => onChangeRoutingStrategy(s.id)}
                      className={`flex flex-col rounded-xl border p-2.5 text-left transition ${
                        active
                          ? "af-accent-soft border"
                          : "border-slate-200 bg-white hover:border-slate-300 dark:border-zinc-800 dark:bg-zinc-900/60"
                      }`}
                    >
                      <span className="text-xs font-semibold">{s.label}</span>
                      <span className="mt-0.5 text-[10px] opacity-75">{s.desc}</span>
                    </button>
                  );
                })}
              </div>

              {/* Filter Bar */}
              <div className="flex flex-wrap items-center gap-2">
                <div className="relative min-w-[220px] flex-1 max-w-sm">
                  <Search className="pointer-events-none absolute left-2.5 top-1/2 h-3.5 w-3.5 -translate-y-1/2 text-slate-400" />
                  <input
                    type="text"
                    value={modelSearch}
                    onChange={(e) => setModelSearch(e.target.value)}
                    placeholder={`Search ${models.length} vault models…`}
                    className="w-full rounded-lg border border-slate-200 bg-white py-1.5 pl-8 pr-3 text-xs dark:border-zinc-800 dark:bg-zinc-900"
                  />
                </div>
                <select
                  value={modelPlatformFilter}
                  onChange={(e) => setModelPlatformFilter(e.target.value)}
                  className="rounded-lg border border-slate-200 bg-white px-2.5 py-1.5 text-xs dark:border-zinc-800 dark:bg-zinc-900"
                >
                  {modelPlatforms.map((p) => (
                    <option key={p} value={p}>
                      {p === "all" ? "All Providers" : p}
                    </option>
                  ))}
                </select>
              </div>

              {/* Models Table */}
              <div className="overflow-x-auto rounded-xl border border-slate-200 bg-white dark:border-zinc-800 dark:bg-zinc-900/60">
                <table className="w-full border-collapse text-left text-xs">
                  <thead className="border-b border-slate-200 bg-slate-50 text-[11px] font-medium text-slate-500 dark:border-zinc-800 dark:bg-zinc-950/60 dark:text-zinc-400">
                    <tr>
                      <th className="px-3 py-2 font-medium">Model</th>
                      <th className="px-3 py-2 font-medium">Provider</th>
                      <th className="px-3 py-2 font-medium">Context</th>
                      <th className="px-3 py-2 font-medium">Monthly quota</th>
                      <th className="px-3 py-2 font-medium">Capabilities</th>
                      <th className="px-3 py-2 text-right font-medium">Enabled</th>
                    </tr>
                  </thead>
                  <tbody className="divide-y divide-slate-200/70 dark:divide-zinc-800/70">
                    {filteredModels.map((m) => (
                      <tr key={m.id} className="hover:bg-slate-50 dark:hover:bg-zinc-900">
                        <td className="px-3 py-2">
                          <div className="font-mono font-medium text-slate-900 dark:text-zinc-100">
                            {m.modelId}
                          </div>
                          {m.displayName !== m.modelId && (
                            <div className="text-[10.5px] text-slate-400">{m.displayName}</div>
                          )}
                        </td>
                        <td className="px-3 py-2 font-mono text-[11px] text-slate-500 dark:text-zinc-400">
                          {m.platform}
                        </td>
                        <td className="px-3 py-2 font-mono text-[11px] text-slate-500">
                          {m.contextWindow ? formatTokens(m.contextWindow) : "—"}
                        </td>
                        <td className="px-3 py-2 font-mono text-[10.5px] text-slate-500 dark:text-zinc-400">
                          <div>
                            {m.monthlyTokenBudget ||
                              (m.monthlyTokenBudgetTokens
                                ? formatTokens(m.monthlyTokenBudgetTokens)
                                : "—")}
                          </div>
                          {(m.rpmLimit || m.rpdLimit) && (
                            <div className="text-[9.5px] opacity-75">
                              {[
                                m.rpmLimit ? `${m.rpmLimit} RPM` : "",
                                m.rpdLimit ? `${m.rpdLimit} RPD` : "",
                              ]
                                .filter(Boolean)
                                .join(" · ")}
                            </div>
                          )}
                        </td>
                        <td className="px-3 py-2">
                          <div className="flex items-center gap-1.5">
                            {m.supportsVision && (
                              <Eye className="h-3.5 w-3.5 text-sky-400" aria-label="Vision" />
                            )}
                            {m.supportsTools && (
                              <Wrench className="h-3.5 w-3.5 text-emerald-400" aria-label="Tools" />
                            )}
                            {m.supportsThinking && (
                              <Brain className="h-3.5 w-3.5 text-violet-400" aria-label="Thinking" />
                            )}
                          </div>
                        </td>
                        <td className="px-3 py-2 text-right">
                          <button
                            type="button"
                            onClick={() => void handleToggleModel(m)}
                            className={`rounded-full px-2.5 py-0.5 text-[10px] font-semibold ${
                              m.enabled
                                ? "bg-emerald-500/20 text-emerald-600 dark:text-emerald-400"
                                : "bg-slate-200 text-slate-500 dark:bg-zinc-700/50 dark:text-zinc-400"
                            }`}
                          >
                            {m.enabled ? "ON" : "OFF"}
                          </button>
                        </td>
                      </tr>
                    ))}
                  </tbody>
                </table>
              </div>
            </div>
          )}
        </div>
      </div>

      {/* Add / Edit Provider Key Modal */}
      {modalOpen && (
        <div
          className="fixed inset-0 z-50 flex items-center justify-center bg-black/60 p-4 backdrop-blur-[2px]"
          onMouseDown={closeKeyModal}
        >
          <form
            onSubmit={handleSaveKey}
            onMouseDown={(e) => e.stopPropagation()}
            role="dialog"
            aria-modal="true"
            aria-label={editingKey ? "Edit Provider Key" : "Add Provider API Key"}
            className="w-full max-w-md space-y-3 rounded-xl border border-slate-200 bg-white p-5 text-xs shadow-xl dark:border-zinc-700 dark:bg-zinc-900"
          >
            <div className="flex items-center justify-between">
              <div className="flex items-center gap-2 text-sm font-semibold">
                <KeyRound className="af-accent-text h-4 w-4" />
                <span>{editingKey ? "Edit provider key" : "Add provider API key"}</span>
              </div>
              <button
                type="button"
                onClick={closeKeyModal}
                aria-label="Close provider key dialog"
                title="Close (Escape)"
                className="rounded p-1 text-slate-400 hover:bg-slate-100 hover:text-slate-800 dark:hover:bg-zinc-800 dark:hover:text-white"
              >
                <X className="h-4 w-4" />
              </button>
            </div>

            <label className="block space-y-1">
              <span className="text-slate-500 dark:text-zinc-400">Provider</span>
              <select
                value={formPlatform}
                onChange={(e) => {
                  const p = e.target.value;
                  setFormPlatform(p);
                  const meta = catalog.find((c) => c.platform === p);
                  if (meta && !editingKey) setFormBaseUrl(meta.defaultBaseUrl);
                }}
                className="w-full rounded-md border border-slate-200 bg-slate-50 px-2.5 py-1.5 dark:border-zinc-700 dark:bg-zinc-950"
              >
                {catalog.map((c) => (
                  <option key={c.platform} value={c.platform}>
                    {c.name} ({c.category})
                  </option>
                ))}
                {!catalog.some((c) => c.platform === formPlatform) && (
                  <option value={formPlatform}>{formPlatform}</option>
                )}
              </select>
            </label>

            <label className="block space-y-1">
              <span className="text-slate-500 dark:text-zinc-400">Label</span>
              <input
                type="text"
                value={formLabel}
                onChange={(e) => setFormLabel(e.target.value)}
                placeholder="e.g. Personal Groq Key"
                className="w-full rounded-md border border-slate-200 bg-slate-50 px-2.5 py-1.5 dark:border-zinc-700 dark:bg-zinc-950"
              />
            </label>

            <div className="space-y-1">
              <div className="flex items-center justify-between gap-2">
                <label
                  htmlFor="vault-api-key-input"
                  className="text-slate-500 dark:text-zinc-400"
                >
                  API Key {editingKey ? "(leave blank to keep existing)" : ""}
                </label>
                {selectedCatalog?.docsUrl && (
                  <button
                    type="button"
                    onClick={() => void openExternalUrl(selectedCatalog.docsUrl)}
                    className="inline-flex items-center gap-1 text-[11px] font-medium text-sky-500 hover:text-sky-400 hover:underline dark:text-sky-400 dark:hover:text-sky-300"
                    title={`Open ${selectedCatalog.name} API key page`}
                  >
                    <span>Get API key</span>
                    <ExternalLink className="h-3 w-3" />
                  </button>
                )}
              </div>
              <input
                id="vault-api-key-input"
                type="password"
                value={formSecret}
                onChange={(e) => setFormSecret(e.target.value)}
                placeholder={selectedCatalog?.keyPlaceholder || "sk-..."}
                className="w-full rounded-md border border-slate-200 bg-slate-50 px-2.5 py-1.5 font-mono dark:border-zinc-700 dark:bg-zinc-950"
              />
            </div>

            <label className="block space-y-1">
              <span className="text-slate-500 dark:text-zinc-400">Custom Base URL (optional)</span>
              <input
                type="text"
                value={formBaseUrl}
                onChange={(e) => setFormBaseUrl(e.target.value)}
                placeholder="https://..."
                className="w-full rounded-md border border-slate-200 bg-slate-50 px-2.5 py-1.5 font-mono dark:border-zinc-700 dark:bg-zinc-950"
              />
            </label>

            <div className="flex items-center gap-4">
              <label className="flex-1 space-y-1">
                <span className="text-slate-500 dark:text-zinc-400">Priority</span>
                <input
                  type="number"
                  value={formPriority}
                  onChange={(e) => setFormPriority(Number(e.target.value) || 100)}
                  className="w-full rounded-md border border-slate-200 bg-slate-50 px-2.5 py-1.5 font-mono dark:border-zinc-700 dark:bg-zinc-950"
                />
              </label>
              <label className="flex items-center gap-2 pt-5">
                <input
                  type="checkbox"
                  checked={formEnabled}
                  onChange={(e) => setFormEnabled(e.target.checked)}
                />
                <span>Enabled</span>
              </label>
            </div>

            <div className="flex justify-end gap-2 pt-2">
              <button
                type="button"
                onClick={closeKeyModal}
                className="rounded-md border border-slate-200 px-3 py-1.5 dark:border-zinc-700"
              >
                Cancel
              </button>
              <button
                type="submit"
                disabled={savingKey}
                className="af-btn-accent rounded-md px-4 py-1.5 font-semibold disabled:opacity-50"
              >
                {savingKey ? "Saving…" : "Save Key"}
              </button>
            </div>
          </form>
        </div>
      )}
    </div>
  );
}

function MetricCard({
  label,
  value,
  sub,
  dot,
}: {
  label: string;
  value: string;
  sub: string;
  dot?: "emerald" | "rose";
}) {
  return (
    <div className="rounded-xl border border-slate-200 bg-white p-4 dark:border-zinc-800 dark:bg-zinc-900/60">
      <div className="text-[11px] font-medium text-slate-500 dark:text-zinc-400">
        {label}
      </div>
      <div className="mt-1 flex items-center gap-2 text-base font-semibold text-slate-900 dark:text-zinc-50">
        {dot && (
          <span
            className={`h-2.5 w-2.5 rounded-full ${
              dot === "emerald" ? "bg-emerald-400" : "bg-rose-500"
            }`}
          />
        )}
        <span className="truncate font-mono">{value}</span>
      </div>
      <div className="mt-0.5 text-[11px] text-slate-500 dark:text-zinc-400">{sub}</div>
    </div>
  );
}

function SnippetCard({
  title,
  snippet,
  copied,
  onCopy,
}: {
  title: string;
  snippet: string;
  copied: boolean;
  onCopy: () => void;
}) {
  return (
    <div className="overflow-hidden rounded-xl border border-slate-200 bg-white dark:border-zinc-800 dark:bg-zinc-900/60">
      <div className="flex items-center justify-between border-b border-slate-200 px-3 py-2 text-[11px] font-semibold dark:border-zinc-800">
        <span>{title}</span>
        <button
          type="button"
          onClick={onCopy}
          className="inline-flex items-center gap-1 rounded border border-slate-200 px-2 py-0.5 text-[10px] dark:border-zinc-700"
        >
          {copied ? <Check className="h-3 w-3 text-emerald-400" /> : <Copy className="h-3 w-3" />}
          <span>{copied ? "Copied" : "Copy"}</span>
        </button>
      </div>
      <pre className="overflow-x-auto bg-slate-950 p-3 font-mono text-[11px] text-zinc-200">
        {snippet}
      </pre>
    </div>
  );
}
