import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { open as openDialog } from "@tauri-apps/plugin-dialog";
import { openUrl } from "@tauri-apps/plugin-opener";
import type {
  AgentEvent,
  AnthropicModelMap,
  AppApiKeyCreated,
  AppApiKeyInfo,
  AppSettings,
  AudioSpeechRequest,
  AudioSpeechResponse,
  BackgroundTaskInfo,
  BackgroundTaskOutput,
  BrowserActionRequest,
  BrowserActionResult,
  BrowserSessionInfo,
  BuiltinServerStatus,
  CacheStats,
  Checkpoint,
  CheckpointSummary,
  ClaudeCliInfo,
  ClientProfile,
  CompressionConfig,
  CompressionStats,
  CreateAppApiKeyRequest,
  CreateSessionRequest,
  EmbeddingChunkHit,
  FccStatus,
  FccSyncConfig,
  FccSyncResult,
  FileDiff,
  FileTreeEntry,
  ForkSessionRequest,
  FusionConfig,
  GatewayAnalyticsSummary,
  GatewayHealth,
  GatewayMcpStatus,
  GatewayStatus,
  GitStatus,
  GitWorktree,
  HookMatcher,
  ImageGenRequest,
  ImageGenResponse,
  ImportFreeLlmVaultResult,
  InterruptedRunInfo,
  LocalAttachmentPayload,
  LspDiagnostic,
  LspServerStatus,
  McpPromptResult,
  McpResourceReadResult,
  McpServerConfig,
  McpServerStatus,
  McpToolCallRequest,
  McpToolCallResult,
  ModelInfo,
  MonthlyTokenBudgetSummary,
  PermissionResponse,
  PermissionRule,
  ProjectContext,
  ProviderCatalogEntry,
  ProviderHealth,
  PtyCreateRequest,
  PtyExitEvent,
  PtyOutputEvent,
  PtyResizeRequest,
  PtySessionInfo,
  PtyWriteRequest,
  QuotaOutlook,
  RepoMapSummary,
  RollbackResult,
  RoutingConfig,
  RoutingStrategy,
  SemanticIndexStatus,
  SendMessageRequest,
  Session,
  SessionContextInfo,
  SessionSearchHit,
  SessionSummary,
  SubagentInfo,
  SymbolInfo,
  TestVaultKeyResult,
  TodoItem,
  Turn,
  UpdateSessionRequest,
  UpsertVaultKeyRequest,
  UsageSummary,
  VaultKeyInfo,
  VaultModelInfo,
  WebSearchRequest,
  WebSearchResponse,
  WorktreeMergeResult,
} from "../types/ipc";

declare global {
  interface Window {
    __TAURI_INTERNALS__?: unknown;
    __TAURI__?: unknown;
  }
}

export function isTauriRuntime(): boolean {
  return (
    typeof window !== "undefined" &&
    (Boolean(window.__TAURI_INTERNALS__) || Boolean(window.__TAURI__))
  );
}

// ============================================================================
// Browser Preview Fallback Data (ONLY used when previewed outside Tauri)
// ============================================================================

const nowIso = () => new Date().toISOString();

const FALLBACK_SETTINGS: AppSettings = {
  defaultModel: "auto",
  defaultPermissionMode: "default",
  defaultBackend: "native_rust",
  gateway: {
    mode: "built_in",
    baseUrl: "http://127.0.0.1:31415",
    freellmapiDataDir: "",
    freellmapiExePath: "",
    fccBaseUrl: "http://127.0.0.1:8082",
    autoLaunchFreellmapi: false,
    autoEnableMcp: true,
    enableCompressionHeader: true,
    exposeCcDiscoveryAliases: true,
    autoCompactWindow: 104857,
    fallbacks: [],
    builtinServerEnabled: true,
    builtinServerPort: 31415,
  },
  maxAgentIterations: 40,
  maxParallelSubagents: 4,
  autoCheckpoint: true,
  autoCompact: true,
  theme: "obsidian_ember",
  fontSize: 13,
  recentWorkspaces: [],
  pinnedWorkspaces: [],
  workspaceGroups: {},
};

const FALLBACK_MODELS: ModelInfo[] = [
  {
    id: "auto",
    displayName: "Auto (FreeLLMAPI Router)",
    provider: "freellmapi",
    tier: "auto",
    available: true,
    supportsVision: true,
    supportsTools: true,
    supportsThinking: true,
    contextWindow: 200000,
  },
  {
    id: "opus",
    displayName: "Claude Opus Alias",
    provider: "anthropic-map",
    tier: "pro",
    available: true,
    supportsVision: true,
    supportsTools: true,
    supportsThinking: true,
    contextWindow: 200000,
  },
  {
    id: "sonnet",
    displayName: "Claude Sonnet Alias",
    provider: "anthropic-map",
    tier: "mid",
    available: true,
    supportsVision: true,
    supportsTools: true,
    supportsThinking: true,
    contextWindow: 200000,
  },
  {
    id: "haiku",
    displayName: "Claude Haiku Alias",
    provider: "anthropic-map",
    tier: "normal",
    available: true,
    supportsVision: false,
    supportsTools: true,
    supportsThinking: false,
    contextWindow: 200000,
  },
  {
    id: "fusion",
    displayName: "Fusion (Multi-Model Consensus)",
    provider: "freellmapi",
    tier: "pro",
    available: true,
    supportsVision: true,
    supportsTools: true,
    supportsThinking: true,
    contextWindow: 128000,
  },
];

async function invokeOrFallback<T>(
  cmd: string,
  args: Record<string, unknown> | undefined,
  fallback: () => T,
): Promise<T> {
  if (!isTauriRuntime()) {
    return fallback();
  }
  return invoke<T>(cmd, args);
}

// ============================================================================
// Dialog & Opener Helpers
// ============================================================================

export async function pickWorkspaceDirectory(): Promise<string | null> {
  if (!isTauriRuntime()) {
    const manual = window.prompt(
      "Browser preview mode — enter workspace path:",
      FALLBACK_SETTINGS.recentWorkspaces[0],
    );
    return manual?.trim() || null;
  }
  const selected = await openDialog({
    directory: true,
    multiple: false,
    title: "Select Workspace Folder",
  });
  return typeof selected === "string" ? selected : null;
}

export async function pickAttachmentFiles(): Promise<File[] | null> {
  // Use a native hidden file input with no accept filter so any image or file type can be attached
  return new Promise((resolve) => {
    const input = document.createElement("input");
    input.type = "file";
    input.multiple = true;
    input.onchange = () => {
      resolve(input.files ? Array.from(input.files) : null);
    };
    input.oncancel = () => resolve(null);
    input.click();
  });
}

export async function openExternalUrl(url: string): Promise<void> {
  if (isTauriRuntime()) {
    await openUrl(url);
  } else {
    window.open(url, "_blank", "noopener,noreferrer");
  }
}

// ============================================================================
// Event Subscriptions
// ============================================================================

export async function listenAgentEvents(
  handler: (event: AgentEvent) => void,
): Promise<UnlistenFn> {
  if (!isTauriRuntime()) return () => {};
  return listen<AgentEvent>("agent://event", (e) => handler(e.payload));
}

export async function listenPtyOutput(
  handler: (event: PtyOutputEvent) => void,
): Promise<UnlistenFn> {
  if (!isTauriRuntime()) return () => {};
  return listen<PtyOutputEvent>("pty://output", (e) => handler(e.payload));
}

export async function listenPtyExit(
  handler: (event: PtyExitEvent) => void,
): Promise<UnlistenFn> {
  if (!isTauriRuntime()) return () => {};
  return listen<PtyExitEvent>("pty://exit", (e) => handler(e.payload));
}

// ============================================================================
// Typed IPC API
// ============================================================================

const FALLBACK_MONTHLY_BUDGET: MonthlyTokenBudgetSummary = {
  month: new Date().toISOString().slice(0, 7),
  totalBudget: 856_000_000,
  remaining: 804_200_000,
  used: 51_800_000,
  allModelsUsed: 52_400_000,
  remainingPct: 93.95,
  unpublishedCount: 2,
  activeModelCount: 12,
  activeKeyCount: 5,
  platforms: [
    {
      platform: "mistral",
      budget: 300_000_000,
      used: 12_400_000,
      remaining: 287_600_000,
      modelCount: 3,
      keyCount: 1,
    },
    {
      platform: "cloudflare",
      budget: 270_000_000,
      used: 8_200_000,
      remaining: 261_800_000,
      modelCount: 3,
      keyCount: 1,
    },
    {
      platform: "google",
      budget: 180_000_000,
      used: 19_600_000,
      remaining: 160_400_000,
      modelCount: 3,
      keyCount: 2,
    },
    {
      platform: "groq",
      budget: 106_000_000,
      used: 11_600_000,
      remaining: 94_400_000,
      modelCount: 3,
      keyCount: 1,
    },
  ],
  models: [
    {
      id: "mb-1",
      platform: "google",
      modelId: "gemini-2.5-pro",
      displayName: "Gemini 2.5 Pro",
      intelligenceRank: 5,
      keyCount: 2,
      monthlyTokenBudgetLabel: "~12M",
      monthlyTokenBudgetDerived: false,
      budget: 24_000_000,
      used: 4_200_000,
      remaining: 19_800_000,
      widthPct: 2.31,
      rpdLimit: 50,
      tpmLimit: 250_000,
      enabled: true,
    },
    {
      id: "mb-2",
      platform: "google",
      modelId: "gemini-2.5-flash",
      displayName: "Gemini 2.5 Flash",
      intelligenceRank: 12,
      keyCount: 2,
      monthlyTokenBudgetLabel: "~30M",
      monthlyTokenBudgetDerived: false,
      budget: 60_000_000,
      used: 8_400_000,
      remaining: 51_600_000,
      widthPct: 6.03,
      rpdLimit: 1000,
      tpmLimit: 250_000,
      enabled: true,
    },
    {
      id: "mb-3",
      platform: "mistral",
      modelId: "codestral-latest",
      displayName: "Codestral Latest",
      intelligenceRank: 15,
      keyCount: 1,
      monthlyTokenBudgetLabel: "~50-100M",
      monthlyTokenBudgetDerived: false,
      budget: 100_000_000,
      used: 6_400_000,
      remaining: 93_600_000,
      widthPct: 10.93,
      rpmLimit: 2,
      tpmLimit: 500_000,
      enabled: true,
    },
    {
      id: "mb-4",
      platform: "groq",
      modelId: "llama-3.3-70b-versatile",
      displayName: "Llama 3.3 70B Versatile",
      intelligenceRank: 18,
      keyCount: 1,
      monthlyTokenBudgetLabel: "~15M",
      monthlyTokenBudgetDerived: false,
      budget: 15_000_000,
      used: 3_100_000,
      remaining: 11_900_000,
      widthPct: 1.39,
      rpmLimit: 30,
      rpdLimit: 1000,
      tpdLimit: 500_000,
      enabled: true,
    },
    {
      id: "mb-5",
      platform: "cloudflare",
      modelId: "@cf/openai/gpt-oss-120b",
      displayName: "GPT-OSS 120B (CF)",
      intelligenceRank: 20,
      keyCount: 1,
      monthlyTokenBudgetLabel: "~18-45M",
      monthlyTokenBudgetDerived: false,
      budget: 45_000_000,
      used: 2_500_000,
      remaining: 42_500_000,
      widthPct: 4.96,
      enabled: true,
    },
    {
      id: "mb-6",
      platform: "mistral",
      modelId: "mistral-large-latest",
      displayName: "Mistral Large",
      intelligenceRank: 22,
      keyCount: 1,
      monthlyTokenBudgetLabel: "~50-100M",
      monthlyTokenBudgetDerived: false,
      budget: 100_000_000,
      used: 3_000_000,
      remaining: 97_000_000,
      widthPct: 11.33,
      rpmLimit: 2,
      tpmLimit: 500_000,
      enabled: true,
    },
    {
      id: "mb-7",
      platform: "groq",
      modelId: "openai/gpt-oss-120b",
      displayName: "GPT-OSS 120B (Groq)",
      intelligenceRank: 24,
      keyCount: 1,
      monthlyTokenBudgetLabel: "~6M",
      monthlyTokenBudgetDerived: false,
      budget: 6_000_000,
      used: 1_900_000,
      remaining: 4_100_000,
      widthPct: 0.48,
      rpmLimit: 30,
      tpdLimit: 200_000,
      enabled: true,
    },
    {
      id: "mb-8",
      platform: "google",
      modelId: "gemini-2.5-flash-lite",
      displayName: "Gemini 2.5 Flash Lite",
      intelligenceRank: 28,
      keyCount: 2,
      monthlyTokenBudgetLabel: "~48M",
      monthlyTokenBudgetDerived: false,
      budget: 96_000_000,
      used: 7_000_000,
      remaining: 89_000_000,
      widthPct: 10.4,
      enabled: true,
    },
    {
      id: "mb-9",
      platform: "cloudflare",
      modelId: "@cf/meta/llama-3.3-70b-instruct-fp8-fast",
      displayName: "Llama 3.3 70B FP8 (CF)",
      intelligenceRank: 30,
      keyCount: 1,
      monthlyTokenBudgetLabel: "~18-45M",
      monthlyTokenBudgetDerived: false,
      budget: 45_000_000,
      used: 2_800_000,
      remaining: 42_200_000,
      widthPct: 4.93,
      enabled: true,
    },
    {
      id: "mb-10",
      platform: "mistral",
      modelId: "devstral-small-latest",
      displayName: "Devstral Small",
      intelligenceRank: 32,
      keyCount: 1,
      monthlyTokenBudgetLabel: "~50-100M",
      monthlyTokenBudgetDerived: false,
      budget: 100_000_000,
      used: 3_000_000,
      remaining: 97_000_000,
      widthPct: 11.33,
      enabled: true,
    },
    {
      id: "mb-11",
      platform: "cloudflare",
      modelId: "@cf/meta/llama-4-scout-17b-16e-instruct",
      displayName: "Llama 4 Scout (CF)",
      intelligenceRank: 34,
      keyCount: 1,
      monthlyTokenBudgetLabel: "~180M",
      monthlyTokenBudgetDerived: false,
      budget: 180_000_000,
      used: 2_900_000,
      remaining: 177_100_000,
      widthPct: 20.69,
      enabled: true,
    },
    {
      id: "mb-12",
      platform: "groq",
      modelId: "meta-llama/llama-4-scout-17b-16e-instruct",
      displayName: "Llama 4 Scout (Groq)",
      intelligenceRank: 36,
      keyCount: 1,
      monthlyTokenBudgetLabel: "~85M",
      monthlyTokenBudgetDerived: false,
      budget: 85_000_000,
      used: 6_600_000,
      remaining: 78_400_000,
      widthPct: 9.16,
      enabled: true,
    },
  ],
};

export const ipc = {
  // Settings & Sessions
  getAppSettings: () =>
    invokeOrFallback<AppSettings>("get_app_settings", undefined, () => ({
      ...FALLBACK_SETTINGS,
    })),
  saveAppSettings: (settings: AppSettings) =>
    invokeOrFallback<AppSettings>(
      "save_app_settings",
      { settings },
      () => settings,
    ),
  listSessions: (includeArchived = false) =>
    invokeOrFallback<SessionSummary[]>(
      "list_sessions",
      { includeArchived },
      () => [],
    ),
  createSession: (req: CreateSessionRequest) =>
    invokeOrFallback<Session>("create_session", { req }, () => ({
      id: `preview-${Date.now()}`,
      title: req.title || "Preview Session",
      workspacePath: req.workspacePath,
      model: req.model || "auto",
      permissionMode: req.permissionMode || "default",
      backend: req.backend || "native_rust",
      systemPrompt: req.systemPrompt,
      pinned: false,
      archived: false,
      totalInputTokens: 0,
      totalOutputTokens: 0,
      turnCount: 0,
      createdAt: nowIso(),
      updatedAt: nowIso(),
    })),
  getSession: (id: string) =>
    invokeOrFallback<Session>("get_session", { id }, () => {
      throw new Error("Tauri backend unavailable in browser preview");
    }),
  updateSession: (id: string, req: UpdateSessionRequest) =>
    invokeOrFallback<Session>("update_session", { id, req }, () => {
      throw new Error("Tauri backend unavailable in browser preview");
    }),
  deleteSession: (id: string) =>
    invokeOrFallback<void>("delete_session", { id }, () => undefined),
  forkSession: (req: ForkSessionRequest) =>
    invokeOrFallback<Session>("fork_session", { req }, () => {
      throw new Error("Tauri backend unavailable in browser preview");
    }),
  listTurns: (sessionId: string) =>
    invokeOrFallback<Turn[]>("list_turns", { sessionId }, () => []),
  getTodos: (sessionId: string) =>
    invokeOrFallback<TodoItem[]>("get_todos", { sessionId }, () => []),
  getSessionContextInfo: (sessionId: string) =>
    invokeOrFallback<SessionContextInfo>(
      "get_session_context_info",
      { sessionId },
      () => ({
        sessionId,
        estimatedTokens: 0,
        contextWindow: 200000,
        compactThreshold: 104857,
        turnCount: 0,
        compactedTurnCount: 0,
      }),
    ),
  listSubagents: (sessionId: string) =>
    invokeOrFallback<SubagentInfo[]>("list_subagents", { sessionId }, () => []),

  // Agent Control
  sendMessage: (req: SendMessageRequest) =>
    invokeOrFallback<string>("send_message", { req }, () => {
      throw new Error("Cannot stream agent runs in browser preview outside Tauri");
    }),
  cancelRun: (sessionId: string) =>
    invokeOrFallback<void>("cancel_run", { sessionId }, () => undefined),
  resolvePermission: (resp: PermissionResponse) =>
    invokeOrFallback<void>("resolve_permission", { resp }, () => undefined),
  compactSession: (sessionId: string) =>
    invokeOrFallback<void>("compact_session", { sessionId }, () => undefined),
  probeClaudeCli: () =>
    invokeOrFallback<ClaudeCliInfo>("probe_claude_cli", undefined, () => ({
      found: false,
      settingsConfigured: false,
    })),

  // Permissions & Hooks
  listPermissionRules: () =>
    invokeOrFallback<PermissionRule[]>(
      "list_permission_rules",
      undefined,
      () => [],
    ),
  upsertPermissionRule: (rule: PermissionRule) =>
    invokeOrFallback<PermissionRule>(
      "upsert_permission_rule",
      { rule },
      () => rule,
    ),
  deletePermissionRule: (id: string) =>
    invokeOrFallback<void>("delete_permission_rule", { id }, () => undefined),
  listHooks: () =>
    invokeOrFallback<HookMatcher[]>("list_hooks", undefined, () => []),
  upsertHook: (matcher: HookMatcher) =>
    invokeOrFallback<HookMatcher>("upsert_hook", { matcher }, () => matcher),
  deleteHook: (id: string) =>
    invokeOrFallback<void>("delete_hook", { id }, () => undefined),

  // Checkpoints, Diffs, Workspace & Git
  listCheckpoints: (sessionId: string) =>
    invokeOrFallback<CheckpointSummary[]>(
      "list_checkpoints",
      { sessionId },
      () => [],
    ),
  getCheckpoint: (checkpointId: string) =>
    invokeOrFallback<Checkpoint>("get_checkpoint", { checkpointId }, () => {
      throw new Error("Checkpoint unavailable in browser preview");
    }),
  rollbackCheckpoint: (sessionId: string, checkpointId: string) =>
    invokeOrFallback<RollbackResult>(
      "rollback_checkpoint",
      { sessionId, checkpointId },
      () => ({
        checkpointId,
        restoredFiles: [],
        removedFiles: [],
        skippedFiles: [],
      }),
    ),
  getFileDiff: (args: { before?: string; after?: string; path: string }) =>
    invokeOrFallback<FileDiff>("get_file_diff", args, () => ({
      path: args.path,
      additions: 0,
      deletions: 0,
      isNew: !args.before,
      isDeleted: !args.after,
      hunks: [],
      unified: "",
    })),
  listWorkspaceFiles: (workspacePath: string, maxDepth = 4) =>
    invokeOrFallback<FileTreeEntry[]>(
      "list_workspace_files",
      { workspacePath, maxDepth },
      () => [],
    ),
  readWorkspaceFile: (workspacePath: string, filePath: string) =>
    invokeOrFallback<string>(
      "read_workspace_file",
      { workspacePath, filePath },
      () => "",
    ),
  writeWorkspaceFile: (workspacePath: string, filePath: string, content: string) =>
    invokeOrFallback<void>(
      "write_workspace_file",
      { workspacePath, filePath, content },
      () => undefined,
    ),
  saveClaudeMd: (workspacePath: string, filePath: string, content: string) =>
    invokeOrFallback<void>(
      "save_claude_md",
      { workspacePath, filePath, content },
      () => undefined,
    ),
  loadProjectContext: (workspacePath: string) =>
    invokeOrFallback<ProjectContext>(
      "load_project_context",
      { workspacePath },
      () => ({
        workspacePath,
        claudeMd: [],
        skills: [],
        commands: [],
      }),
    ),
  getGitStatus: (workspacePath: string) =>
    invokeOrFallback<GitStatus>("get_git_status", { workspacePath }, () => ({
      isRepo: false,
      root: workspacePath,
      ahead: 0,
      behind: 0,
      dirty: false,
      files: [],
    })),
  getGitDiff: (workspacePath: string, filePath?: string, staged?: boolean) =>
    invokeOrFallback<string>(
      "get_git_diff",
      { workspacePath, filePath, staged },
      () => "",
    ),
  gitListWorktrees: (workspacePath: string) =>
    invokeOrFallback<GitWorktree[]>(
      "git_list_worktrees",
      { workspacePath },
      () => [],
    ),
  gitCreateWorktree: (
    workspacePath: string,
    branch: string,
    targetDir: string,
  ) =>
    invokeOrFallback<GitWorktree>(
      "git_create_worktree",
      { workspacePath, branch, targetDir },
      () => ({ path: targetDir, branch, isMain: false }),
    ),
  gitStage: (workspacePath: string, paths: string[]) =>
    invokeOrFallback<void>(
      "git_stage",
      { workspacePath, paths },
      () => undefined,
    ),
  gitCommit: (workspacePath: string, message: string) =>
    invokeOrFallback<string>(
      "git_commit",
      { workspacePath, message },
      () => "preview-commit",
    ),

  // FreeLLMAPI & FCC Gateway Control Center
  getGatewayHealth: () =>
    invokeOrFallback<GatewayHealth>("get_gateway_health", undefined, () => ({
      reachable: false,
      mode: "connect",
      baseUrl: "http://127.0.0.1:31415",
      port: 31415,
      hasUnifiedKey: false,
      mcpEnabled: false,
      error: "Running in browser preview (no Tauri runtime)",
      checkedAt: nowIso(),
    })),
  getGatewayStatus: () =>
    invokeOrFallback<GatewayStatus>("get_gateway_status", undefined, () => ({
      health: {
        reachable: false,
        mode: "connect",
        baseUrl: "http://127.0.0.1:31415",
        port: 31415,
        hasUnifiedKey: false,
        mcpEnabled: false,
        error: "Browser preview",
        checkedAt: nowIso(),
      },
      modelCount: FALLBACK_MODELS.length,
      enabledProviderCount: 0,
      healthyProviderCount: 0,
      routing: { strategy: "priority", fallbacks: [] },
      fcc: {
        detected: false,
        running: false,
        baseUrl: "http://127.0.0.1:8082",
        freellmapiLinked: false,
      },
    })),
  launchFreellmapi: () =>
    invokeOrFallback<GatewayHealth>("launch_freellmapi", undefined, () => {
      throw new Error("Cannot launch desktop binary in browser preview");
    }),
  listModels: () =>
    invokeOrFallback<ModelInfo[]>("list_models", undefined, () => [
      ...FALLBACK_MODELS,
    ]),
  getProviderHealth: () =>
    invokeOrFallback<ProviderHealth>("get_provider_health", undefined, () => ({
      providers: [],
      checkedAt: nowIso(),
    })),
  getQuotaOutlook: () =>
    invokeOrFallback<QuotaOutlook>("get_quota_outlook", undefined, () => ({
      providers: [],
      summary: "Connect to FreeLLMAPI to inspect live provider quotas.",
    })),
  getRoutingConfig: () =>
    invokeOrFallback<RoutingConfig>("get_routing_config", undefined, () => ({
      strategy: "priority",
      modelMap: {
        default: "auto",
        opus: "auto",
        sonnet: "auto",
        haiku: "auto",
      },
      fallbacks: [],
    })),
  setRoutingStrategy: (strategy: RoutingStrategy) =>
    invokeOrFallback<RoutingConfig>(
      "set_routing_strategy",
      { strategy },
      () => ({ strategy, fallbacks: [] }),
    ),
  getAnthropicMap: () =>
    invokeOrFallback<AnthropicModelMap>("get_anthropic_map", undefined, () => ({
      default: "auto",
      opus: "auto",
      sonnet: "auto",
      haiku: "auto",
    })),
  setAnthropicMap: (map: AnthropicModelMap) =>
    invokeOrFallback<AnthropicModelMap>("set_anthropic_map", { map }, () => map),
  getCompressionConfig: () =>
    invokeOrFallback<CompressionConfig>(
      "get_compression_config",
      undefined,
      () => ({ enabled: false }),
    ),
  setCompressionConfig: (cfg: CompressionConfig) =>
    invokeOrFallback<CompressionConfig>(
      "set_compression_config",
      { cfg },
      () => cfg,
    ),
  getCompressionStats: () =>
    invokeOrFallback<CompressionStats>(
      "get_compression_stats",
      undefined,
      () => ({
        totalRequests: 0,
        originalTokens: 0,
        compressedTokens: 0,
        savedTokens: 0,
      }),
    ),
  getFusionConfig: () =>
    invokeOrFallback<FusionConfig>("get_fusion_config", undefined, () => ({
      enabled: false,
      models: [],
    })),
  setFusionConfig: (cfg: FusionConfig) =>
    invokeOrFallback<FusionConfig>("set_fusion_config", { cfg }, () => cfg),
  getUsageSummary: () =>
    invokeOrFallback<UsageSummary>("get_usage_summary", undefined, () => ({
      totalRequests: 0,
      inputTokens: 0,
      outputTokens: 0,
      cachedTokens: 0,
    })),
  getCacheStats: () =>
    invokeOrFallback<CacheStats>("get_cache_stats", undefined, () => ({
      hits: 0,
      misses: 0,
      entries: 0,
    })),
  clearGatewayCache: () =>
    invokeOrFallback<void>("clear_gateway_cache", undefined, () => undefined),
  getGatewayMcpStatus: () =>
    invokeOrFallback<GatewayMcpStatus>(
      "get_gateway_mcp_status",
      undefined,
      () => ({
        enabled: false,
        endpoint: "http://127.0.0.1:31415/mcp",
        tools: [],
      }),
    ),
  setGatewayMcpEnabled: (enabled: boolean) =>
    invokeOrFallback<GatewayMcpStatus>(
      "set_gateway_mcp_enabled",
      { enabled },
      () => ({
        enabled,
        endpoint: "http://127.0.0.1:31415/mcp",
        tools: [],
      }),
    ),
  listClientProfiles: () =>
    invokeOrFallback<ClientProfile[]>(
      "list_client_profiles",
      undefined,
      () => [],
    ),
  createClientProfile: (name: string, systemPrompt?: string) =>
    invokeOrFallback<ClientProfile>(
      "create_client_profile",
      { name, systemPrompt },
      () => ({
        id: `profile-${Date.now()}`,
        name,
        systemPrompt,
        enabled: true,
        createdAt: nowIso(),
      }),
    ),
  getFccStatus: () =>
    invokeOrFallback<FccStatus>("get_fcc_status", undefined, () => ({
      detected: false,
      running: false,
      baseUrl: "http://127.0.0.1:8082",
      freellmapiLinked: false,
    })),
  syncFccLink: (cfg: FccSyncConfig) =>
    invokeOrFallback<FccSyncResult>("sync_fcc_link", { cfg }, () => ({
      success: false,
      message: "Tauri backend unavailable in browser preview",
    })),
  syncClaudeCodeSettings: (model?: string) =>
    invokeOrFallback<FccSyncResult>(
      "sync_claude_code_settings",
      { model },
      () => ({
        success: false,
        message: "Tauri backend unavailable in browser preview",
      }),
    ),
  webSearch: (req: WebSearchRequest) =>
    invokeOrFallback<WebSearchResponse>("web_search", { req }, () => ({
      query: req.query,
      source: "preview",
      results: [],
    })),

  // MCP Host
  listMcpServers: () =>
    invokeOrFallback<McpServerStatus[]>("list_mcp_servers", undefined, () => []),
  upsertMcpServer: (cfg: McpServerConfig) =>
    invokeOrFallback<McpServerStatus>(
      "upsert_mcp_server",
      { cfg },
      () => ({
        config: cfg,
        state: "disconnected",
        tools: [],
        resources: [],
      }),
    ),
  deleteMcpServer: (id: string) =>
    invokeOrFallback<void>("delete_mcp_server", { id }, () => undefined),
  connectMcpServer: (id: string) =>
    invokeOrFallback<McpServerStatus>(
      "connect_mcp_server",
      { id },
      () => {
        throw new Error("Tauri backend unavailable in browser preview");
      },
    ),
  disconnectMcpServer: (id: string) =>
    invokeOrFallback<McpServerStatus>(
      "disconnect_mcp_server",
      { id },
      () => {
        throw new Error("Tauri backend unavailable in browser preview");
      },
    ),
  importWorkspaceMcpServers: (workspacePath: string) =>
    invokeOrFallback<McpServerStatus[]>(
      "import_workspace_mcp_servers",
      { workspacePath },
      () => [],
    ),
  callMcpTool: (req: McpToolCallRequest) =>
    invokeOrFallback<McpToolCallResult>("call_mcp_tool", { req }, () => ({
      isError: true,
      content: [{ type: "text", text: "Unavailable in browser preview" }],
    })),

  // ConPTY Terminal
  ptyCreate: (req: PtyCreateRequest) =>
    invokeOrFallback<PtySessionInfo>("pty_create", { req }, () => ({
      id: `pty-preview-${Date.now()}`,
      title: req.title || "PowerShell (Preview)",
      shell: req.shell || "powershell.exe",
      cwd: req.cwd,
      cols: req.cols || 100,
      rows: req.rows || 24,
      alive: false,
      createdAt: nowIso(),
    })),
  ptyWrite: (req: PtyWriteRequest) =>
    invokeOrFallback<void>("pty_write", { req }, () => undefined),
  ptyResize: (req: PtyResizeRequest) =>
    invokeOrFallback<void>("pty_resize", { req }, () => undefined),
  ptyList: () =>
    invokeOrFallback<PtySessionInfo[]>("pty_list", undefined, () => []),
  ptyKill: (id: string) =>
    invokeOrFallback<void>("pty_kill", { id }, () => undefined),

  // Wave 2: FTS5 Search & Crash Recovery
  searchSessions: (query: string, limit?: number) =>
    invokeOrFallback<SessionSearchHit[]>(
      "search_sessions",
      { query, limit },
      () => [],
    ),
  listInterruptedRuns: () =>
    invokeOrFallback<InterruptedRunInfo[]>(
      "list_interrupted_runs",
      undefined,
      () => [],
    ),
  dismissInterruptedRuns: () =>
    invokeOrFallback<void>("dismiss_interrupted_runs", undefined, () => undefined),

  // Wave 2: AST RepoMap & Live LSP Diagnostics
  buildRepoMap: (
    workspacePath: string,
    maxFiles?: number,
    maxSymbols?: number,
  ) =>
    invokeOrFallback<RepoMapSummary>(
      "build_repo_map",
      { workspacePath, maxFiles, maxSymbols },
      () => ({
        workspacePath,
        fileCount: 0,
        symbolCount: 0,
        symbols: [],
        formatted: "",
        truncated: false,
      }),
    ),
  findSymbols: (workspacePath: string, query: string) =>
    invokeOrFallback<SymbolInfo[]>(
      "find_symbols",
      { workspacePath, query },
      () => [],
    ),
  lspStatus: (workspacePath: string) =>
    invokeOrFallback<LspServerStatus[]>(
      "lsp_status",
      { workspacePath },
      () => [],
    ),
  lspNotifyFileChanged: (
    workspacePath: string,
    filePath: string,
    content: string,
  ) =>
    invokeOrFallback<LspDiagnostic[]>(
      "lsp_notify_file_changed",
      { workspacePath, filePath, content },
      () => [],
    ),
  lspDiagnostics: (workspacePath: string, filePath?: string) =>
    invokeOrFallback<LspDiagnostic[]>(
      "lsp_diagnostics",
      { workspacePath, filePath },
      () => [],
    ),

  // Wave 2: Background Tasks
  bgList: (sessionId?: string) =>
    invokeOrFallback<BackgroundTaskInfo[]>(
      "bg_list",
      { sessionId },
      () => [],
    ),
  bgOutput: (taskId: string) =>
    invokeOrFallback<BackgroundTaskOutput>(
      "bg_output",
      { taskId },
      () => {
        throw new Error("Background tasks unavailable in browser preview");
      },
    ),
  bgKill: (taskId: string) =>
    invokeOrFallback<BackgroundTaskInfo>(
      "bg_kill",
      { taskId },
      () => {
        throw new Error("Background tasks unavailable in browser preview");
      },
    ),
  bgStart: (
    sessionId: string,
    workspacePath: string,
    command: string,
    shell?: string,
  ) =>
    invokeOrFallback<BackgroundTaskInfo>(
      "bg_start",
      { sessionId, workspacePath, command, shell },
      () => {
        throw new Error("Background tasks unavailable in browser preview");
      },
    ),

  // Wave 2: Worktree Merge & Remove
  gitMergeWorktree: (
    workspacePath: string,
    branch: string,
    removeWorktreePath?: string,
  ) =>
    invokeOrFallback<WorktreeMergeResult>(
      "git_merge_worktree",
      { workspacePath, branch, removeWorktreePath },
      () => ({
        success: false,
        branch,
        targetBranch: "main",
        message: "Unavailable in browser preview",
        conflicts: [],
        mergedFiles: [],
      }),
    ),
  gitRemoveWorktree: (workspacePath: string, worktreePath: string) =>
    invokeOrFallback<void>(
      "git_remove_worktree",
      { workspacePath, worktreePath },
      () => undefined,
    ),

  // Wave 2: Headless Browser / Visual Verification
  browserAction: (req: BrowserActionRequest) =>
    invokeOrFallback<BrowserActionResult>(
      "browser_action",
      { req },
      () => ({
        success: false,
        action: req.action,
        consoleErrors: [],
        links: [],
        refs: [],
        networkErrors: [],
        error: "Browser automation unavailable in browser preview",
      }),
    ),
  browserStatus: () =>
    invokeOrFallback<BrowserSessionInfo>(
      "browser_status",
      undefined,
      () => ({
        active: false,
        obscuraDetected: false,
        stealth: true,
        error: "Browser preview mode",
      }),
    ),

  // Wave 2: Semantic Codebase RAG
  semanticIndexWorkspace: (workspacePath: string, embeddingModel?: string) =>
    invokeOrFallback<SemanticIndexStatus>(
      "semantic_index_workspace",
      { workspacePath, embeddingModel },
      () => ({
        workspacePath,
        indexedFiles: 0,
        chunkCount: 0,
        indexing: false,
      }),
    ),
  semanticSearchWorkspace: (
    workspacePath: string,
    query: string,
    topK?: number,
    embeddingModel?: string,
    rerankModel?: string,
  ) =>
    invokeOrFallback<EmbeddingChunkHit[]>(
      "semantic_search_workspace",
      { workspacePath, query, topK, embeddingModel, rerankModel },
      () => [],
    ),
  semanticIndexStatus: (workspacePath: string) =>
    invokeOrFallback<SemanticIndexStatus>(
      "semantic_index_status",
      { workspacePath },
      () => ({
        workspacePath,
        indexedFiles: 0,
        chunkCount: 0,
        indexing: false,
      }),
    ),

  // Wave 2: Managed FCC Sidecar, Analytics & Multimodal Generation
  launchFcc: () =>
    invokeOrFallback<FccStatus>("launch_fcc", undefined, () => {
      throw new Error("Cannot launch fcc-server in browser preview");
    }),
  stopFcc: () =>
    invokeOrFallback<FccStatus>("stop_fcc", undefined, () => ({
      detected: false,
      running: false,
      baseUrl: "http://127.0.0.1:8082",
      freellmapiLinked: false,
    })),
  gatewayAnalyticsSummary: () =>
    invokeOrFallback<GatewayAnalyticsSummary>(
      "gateway_analytics_summary",
      undefined,
      () => ({
        totalRequests: 0,
        totalInputTokens: 0,
        totalOutputTokens: 0,
        totalCostUsd: 0,
        avgLatencyMs: 0,
        byProvider: [],
        byModel: [],
      }),
    ),
  gatewayGenerateImage: (req: ImageGenRequest) =>
    invokeOrFallback<ImageGenResponse>(
      "gateway_generate_image",
      { req },
      () => {
        throw new Error("Image generation unavailable in browser preview");
      },
    ),
  gatewayGenerateSpeech: (req: AudioSpeechRequest) =>
    invokeOrFallback<AudioSpeechResponse>(
      "gateway_generate_speech",
      { req },
      () => {
        throw new Error("Speech generation unavailable in browser preview");
      },
    ),

  // Wave 2: MCP Resources & Prompts
  mcpReadResource: (serverId: string, uri: string) =>
    invokeOrFallback<McpResourceReadResult>(
      "mcp_read_resource",
      { serverId, uri },
      () => ({ uri, contents: [] }),
    ),
  mcpGetPrompt: (
    serverId: string,
    name: string,
    args?: Record<string, unknown>,
  ) =>
    invokeOrFallback<McpPromptResult>(
      "mcp_get_prompt",
      { serverId, name, arguments: args },
      () => ({ messages: [] }),
    ),

  // Wave B: AetherForge Built-In FreeLLM Vault & Embedded Server (16 commands)
  importFreeLlmVault: (sourceDataDir?: string) =>
    invokeOrFallback<ImportFreeLlmVaultResult>(
      "import_freellmapi_vault",
      { sourceDataDir },
      () => ({
        keysImported: 3,
        keysSkipped: 0,
        modelsImported: 5,
        warnings: ["Browser preview mock import — run inside Tauri to import real freeapi.db"],
        sourceDbPath: "%APPDATA%\\FreeLLMAPI\\freeapi.db",
      }),
    ),
  listProviderCatalog: () =>
    invokeOrFallback<ProviderCatalogEntry[]>(
      "list_provider_catalog",
      undefined,
      () => [
        {
          platform: "google",
          name: "Google Gemini",
          category: "LLM",
          authKind: "api_key",
          defaultBaseUrl: "https://generativelanguage.googleapis.com/v1beta",
          keyPlaceholder: "AIza...",
          docsUrl: "https://aistudio.google.com/apikey",
          supportsStreaming: true,
          supportsTools: true,
        },
        {
          platform: "groq",
          name: "Groq",
          category: "LLM",
          authKind: "api_key",
          defaultBaseUrl: "https://api.groq.com/openai/v1",
          keyPlaceholder: "gsk_...",
          docsUrl: "https://console.groq.com/keys",
          supportsStreaming: true,
          supportsTools: true,
        },
        {
          platform: "openrouter",
          name: "OpenRouter",
          category: "LLM",
          authKind: "api_key",
          defaultBaseUrl: "https://openrouter.ai/api/v1",
          keyPlaceholder: "sk-or-...",
          docsUrl: "https://openrouter.ai/keys",
          supportsStreaming: true,
          supportsTools: true,
        },
        {
          platform: "nvidia",
          name: "NVIDIA NIM",
          category: "LLM",
          authKind: "api_key",
          defaultBaseUrl: "https://integrate.api.nvidia.com/v1",
          keyPlaceholder: "nvapi-...",
          docsUrl: "https://build.nvidia.com/settings/api-keys",
          supportsStreaming: true,
          supportsTools: true,
        },
        {
          platform: "mistral",
          name: "Mistral AI",
          category: "LLM",
          authKind: "api_key",
          defaultBaseUrl: "https://api.mistral.ai/v1",
          keyPlaceholder: "...",
          docsUrl: "https://console.mistral.ai/api-keys/",
          supportsStreaming: true,
          supportsTools: true,
        },
        {
          platform: "huggingface",
          name: "Hugging Face Router",
          category: "LLM",
          authKind: "api_key",
          defaultBaseUrl: "https://router.huggingface.co/v1",
          keyPlaceholder: "hf_...",
          docsUrl: "https://huggingface.co/settings/tokens",
          supportsStreaming: true,
          supportsTools: true,
        },
        {
          platform: "kilo",
          name: "Kilo Gateway (Keyless)",
          category: "LLM",
          authKind: "keyless",
          defaultBaseUrl: "https://api.kilo.ai/api/gateway/v1",
          keyPlaceholder: "(no key required)",
          docsUrl: "https://app.kilo.ai",
          supportsStreaming: true,
          supportsTools: true,
        },
        {
          platform: "tavily",
          name: "Tavily Search",
          category: "Search",
          authKind: "api_key",
          defaultBaseUrl: "https://api.tavily.com",
          keyPlaceholder: "tvly-...",
          docsUrl: "https://app.tavily.com/home",
          supportsStreaming: false,
          supportsTools: false,
        },
        {
          platform: "custom_openai",
          name: "Custom OpenAI-Compatible",
          category: "Custom",
          authKind: "api_key",
          defaultBaseUrl: "https://api.openai.com/v1",
          keyPlaceholder: "sk-...",
          docsUrl: "",
          supportsStreaming: true,
          supportsTools: true,
        },
      ],
    ),
  listVaultKeys: () =>
    invokeOrFallback<VaultKeyInfo[]>("list_vault_keys", undefined, () => [
      {
        id: "demo-groq",
        platform: "groq",
        label: "Groq Preview",
        maskedKey: "gsk_••••9f2a",
        hasKey: true,
        enabled: true,
        priority: 10,
        status: "healthy",
        createdAt: nowIso(),
        updatedAt: nowIso(),
      },
      {
        id: "demo-google",
        platform: "google",
        label: "Gemini Preview",
        maskedKey: "AIza••••k8q1",
        hasKey: true,
        enabled: true,
        priority: 20,
        status: "healthy",
        createdAt: nowIso(),
        updatedAt: nowIso(),
      },
    ]),
  upsertVaultKey: (req: UpsertVaultKeyRequest) =>
    invokeOrFallback<VaultKeyInfo>("upsert_vault_key", { req }, () => ({
      id: req.id || `vk-${Date.now()}`,
      platform: req.platform,
      label: req.label || req.platform,
      maskedKey: req.apiKey ? `${req.apiKey.slice(0, 4)}••••${req.apiKey.slice(-4)}` : "••••",
      hasKey: Boolean(req.apiKey),
      baseUrl: req.baseUrl,
      enabled: req.enabled ?? true,
      priority: req.priority ?? 100,
      status: "untested",
      createdAt: nowIso(),
      updatedAt: nowIso(),
    })),
  deleteVaultKey: (id: string) =>
    invokeOrFallback<void>("delete_vault_key", { id }, () => undefined),
  revealVaultKey: (id: string) =>
    invokeOrFallback<string>("reveal_vault_key", { id }, () => "preview-redacted-key"),
  testVaultKey: (id: string) =>
    invokeOrFallback<TestVaultKeyResult>("test_vault_key", { id }, () => ({
      id,
      platform: "preview",
      healthy: true,
      latencyMs: 84,
      message: "Preview check ok (run in Tauri for live probe)",
    })),
  listAppApiKeys: () =>
    invokeOrFallback<AppApiKeyInfo[]>("list_app_api_keys", undefined, () => [
      {
        id: "demo-af-key",
        name: "AetherForge Local Key",
        maskedKey: "af-a••••91e0",
        enabled: true,
        createdAt: nowIso(),
      },
    ]),
  createAppApiKey: (req: CreateAppApiKeyRequest) =>
    invokeOrFallback<AppApiKeyCreated>("create_app_api_key", { req }, () => {
      const raw = `af-preview${Math.random().toString(16).slice(2, 14)}`;
      return {
        info: {
          id: `af-${Date.now()}`,
          name: req.name,
          maskedKey: `${raw.slice(0, 4)}••••${raw.slice(-4)}`,
          enabled: true,
          createdAt: nowIso(),
        },
        rawKey: raw,
      };
    }),
  revokeAppApiKey: (id: string) =>
    invokeOrFallback<void>("revoke_app_api_key", { id }, () => undefined),
  revealAppApiKey: (id: string) =>
    invokeOrFallback<string>("reveal_app_api_key", { id }, () => "af-preview-key"),
  listVaultModels: () =>
    invokeOrFallback<VaultModelInfo[]>("list_vault_models", undefined, () =>
      FALLBACK_MODELS.map((m, i) => ({
        id: `vm-${i}`,
        platform: m.provider || "freellmapi",
        modelId: m.id,
        displayName: m.displayName,
        contextWindow: m.contextWindow,
        supportsVision: m.supportsVision,
        supportsTools: m.supportsTools,
        supportsThinking: m.supportsThinking,
        intelligenceRank: 90 - i * 8,
        speedRank: 75 + i * 4,
        enabled: m.available,
        priority: (i + 1) * 10,
        source: "preview",
        createdAt: nowIso(),
      })),
    ),
  toggleVaultModel: (id: string, enabled: boolean) =>
    invokeOrFallback<void>("toggle_vault_model", { id, enabled }, () => undefined),
  builtinServerStatus: () =>
    invokeOrFallback<BuiltinServerStatus>(
      "builtin_server_status",
      undefined,
      () => ({
        running: true,
        enabled: true,
        port: 31415,
        baseUrl: "http://127.0.0.1:31415",
        requestsServed: 12,
        activeKeyCount: 2,
        enabledModelCount: FALLBACK_MODELS.length,
      }),
    ),
  startBuiltinServer: () =>
    invokeOrFallback<BuiltinServerStatus>(
      "start_builtin_server",
      undefined,
      () => ({
        running: true,
        enabled: true,
        port: 31415,
        baseUrl: "http://127.0.0.1:31415",
        requestsServed: 12,
        activeKeyCount: 2,
        enabledModelCount: FALLBACK_MODELS.length,
      }),
    ),
  stopBuiltinServer: () =>
    invokeOrFallback<BuiltinServerStatus>(
      "stop_builtin_server",
      undefined,
      () => ({
        running: false,
        enabled: true,
        port: 31415,
        baseUrl: "http://127.0.0.1:31415",
        requestsServed: 12,
        activeKeyCount: 2,
        enabledModelCount: FALLBACK_MODELS.length,
      }),
    ),
  getMonthlyTokenBudget: () =>
    invokeOrFallback<MonthlyTokenBudgetSummary>(
      "get_monthly_token_budget",
      undefined,
      () => FALLBACK_MONTHLY_BUDGET,
    ),
  syncMonthlyBudgets: () =>
    invokeOrFallback<{
      modelsUpdated: number;
      usageRowsSynced: number;
      summary: MonthlyTokenBudgetSummary;
    }>("sync_monthly_budgets", undefined, () => ({
      modelsUpdated: 0,
      usageRowsSynced: 0,
      summary: FALLBACK_MONTHLY_BUDGET,
    })),
  getFullscreen: async (): Promise<boolean> => {
    if (isTauriRuntime()) {
      return invoke<boolean>("get_fullscreen");
    }
    return Boolean(typeof document !== "undefined" && document.fullscreenElement);
  },
  toggleFullscreen: async (): Promise<boolean> => {
    if (isTauriRuntime()) {
      return invoke<boolean>("toggle_fullscreen");
    }
    if (typeof document === "undefined") return false;
    if (document.fullscreenElement) {
      await document.exitFullscreen().catch(() => {});
      return false;
    }
    await document.documentElement.requestFullscreen?.().catch(() => {});
    return Boolean(document.fullscreenElement);
  },
  readClipboardAttachments: async (): Promise<LocalAttachmentPayload[]> => {
    if (!isTauriRuntime()) return [];
    return invoke<LocalAttachmentPayload[]>("read_clipboard_attachments");
  },
  readLocalAttachmentPaths: async (
    paths: string[],
  ): Promise<LocalAttachmentPayload[]> => {
    if (!isTauriRuntime() || paths.length === 0) return [];
    return invoke<LocalAttachmentPayload[]>("read_local_attachment_paths", {
      paths,
    });
  },
};
