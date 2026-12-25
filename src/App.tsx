import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { AlertCircle, CheckCircle2, Info, X } from "lucide-react";
import type {
  AgentBackend,
  AgentEvent,
  AppSettings,
  BackgroundTaskInfo,
  BuiltinServerStatus,
  CheckpointSummary,
  ClaudeCliInfo,
  ClaudeMdEntry,
  ContentBlock,
  FccStatus,
  FileTreeEntry,
  GatewayHealth,
  GitFileEntry,
  GitStatus,
  GitWorktree,
  InterruptedRunInfo,
  LspDiagnostic,
  ModelInfo,
  MonthlyTokenBudgetSummary,
  PermissionDecision,
  PermissionMode,
  PermissionRequest,
  ProjectContext,
  RoutingStrategy,
  Session,
  SessionContextInfo,
  SessionSearchHit,
  SessionSummary,
  SubagentInfo,
  ThemePreset,
  TodoItem,
  Turn,
  WebSearchResponse,
} from "./types/ipc";
import type {
  CommandPaletteItem,
  GitDiffPreview,
  HookLogEntry,
  InspectorTab,
  LiveTurnState,
  SidebarTab,
  SubagentActivityEntry,
  ThinkingEffort,
  ToastMessage,
  TokenBarStats,
  WorkspacePreviewFile,
} from "./types/ui";
import {
  THINKING_EFFORT_OPTIONS,
  flattenFileTree,
  getModelKeyRequirement,
  normalizeAgentEvent,
  pathBasename,
  randomId,
  toRelativePath,
} from "./lib/format";
import {
  ipc,
  isTauriRuntime,
  listenAgentEvents,
  pickWorkspaceDirectory,
} from "./lib/ipc";
import { AgentCanvas } from "./components/AgentCanvas";
import { BottomTerminal } from "./components/BottomTerminal";
import { CommandPalette } from "./components/CommandPalette";
import { ConfirmDeleteProvider, useConfirmDelete } from "./components/ConfirmDeleteModal";
import { FreeLlmHub, type FreeLlmHubLaunchRequest } from "./components/FreeLlmHub";
import { LeftSidebar } from "./components/LeftSidebar";
import { RightInspector } from "./components/RightInspector";
import { SettingsModal } from "./components/SettingsModal";
import { TopCommandBar, type AppViewMode } from "./components/TopCommandBar";
import {
  THEME_PRESETS,
  applyThemeToDocument,
  getThemeMeta,
  normalizeThemePreset,
} from "./lib/themes";

export default function App() {
  return (
    <ConfirmDeleteProvider>
      <AppInner />
    </ConfirmDeleteProvider>
  );
}

function AppInner() {
  const confirmDelete = useConfirmDelete();
  // Core App & Settings
  const [settings, setSettings] = useState<AppSettings | null>(null);
  const [themePreset, setThemePreset] = useState<ThemePreset>("obsidian_ember");
  const theme: "dark" | "light" = getThemeMeta(themePreset).isDark ? "dark" : "light";
  const [viewMode, setViewMode] = useState<AppViewMode>("workbench");
  const [builtinStatus, setBuiltinStatus] = useState<BuiltinServerStatus | null>(null);
  const [cliInfo, setCliInfo] = useState<ClaudeCliInfo | null>(null);

  // Layout State
  const [sidebarOpen, setSidebarOpen] = useState(true);
  const [inspectorOpen, setInspectorOpen] = useState(true);
  const [terminalOpen, setTerminalOpen] = useState(false);
  const [terminalMax, setTerminalMax] = useState(false);
  const [sidebarWidth, setSidebarWidth] = useState(276);
  const [inspectorWidth, setInspectorWidth] = useState(344);
  const [terminalHeight, setTerminalHeight] = useState(230);
  const [sidebarTab, setSidebarTab] = useState<SidebarTab>("sessions");
  const [inspectorTab, setInspectorTab] = useState<InspectorTab>("checkpoints");
  const [paletteOpen, setPaletteOpen] = useState(false);
  const [settingsOpen, setSettingsOpen] = useState(false);
  const [isFullscreen, setIsFullscreen] = useState(false);
  const [hubLaunchReq, setHubLaunchReq] = useState<FreeLlmHubLaunchRequest | null>(null);

  // Workspace & Git
  const [workspacePath, setWorkspacePath] = useState("");
  const [fileTree, setFileTree] = useState<FileTreeEntry[]>([]);
  const [gitStatus, setGitStatus] = useState<GitStatus | null>(null);
  const [worktrees, setWorktrees] = useState<GitWorktree[]>([]);
  const [projectContext, setProjectContext] = useState<ProjectContext | null>(null);
  const [loadingFiles, setLoadingFiles] = useState(false);
  const [previewFile, setPreviewFile] = useState<WorkspacePreviewFile | null>(null);
  const [gitDiffPreview, setGitDiffPreview] = useState<GitDiffPreview | null>(null);

  // Gateway & FCC
  const [gatewayHealth, setGatewayHealth] = useState<GatewayHealth | null>(null);
  const [fccStatus, setFccStatus] = useState<FccStatus | null>(null);
  const [models, setModels] = useState<ModelInfo[]>([]);
  const [monthlyBudget, setMonthlyBudget] = useState<MonthlyTokenBudgetSummary | null>(null);
  const [launchingGateway, setLaunchingGateway] = useState(false);

  // Sessions & Active Agent State
  const [sessions, setSessions] = useState<SessionSummary[]>([]);
  const [showArchived, setShowArchived] = useState(false);
  const [activeSession, setActiveSession] = useState<Session | null>(null);
  const [turns, setTurns] = useState<Turn[]>([]);
  const [liveTurn, setLiveTurn] = useState<LiveTurnState | null>(null);
  const [isRunning, setIsRunning] = useState(false);
  const [compacting, setCompacting] = useState(false);
  const [todos, setTodos] = useState<TodoItem[]>([]);
  const [contextInfo, setContextInfo] = useState<SessionContextInfo | null>(null);
  const [checkpoints, setCheckpoints] = useState<CheckpointSummary[]>([]);
  const [subagents, setSubagents] = useState<SubagentInfo[]>([]);
  const [subagentActivities, setSubagentActivities] = useState<
    Record<string, SubagentActivityEntry[]>
  >({});
  const [pendingPermission, setPendingPermission] = useState<PermissionRequest | null>(null);
  const [hookLogs, setHookLogs] = useState<HookLogEntry[]>([]);
  const [bgTasks, setBgTasks] = useState<BackgroundTaskInfo[]>([]);
  const [previewDiagnostics, setPreviewDiagnostics] = useState<LspDiagnostic[]>([]);
  const [interruptedRuns, setInterruptedRuns] = useState<InterruptedRunInfo[]>([]);
  const [ftsPaletteHits, setFtsPaletteHits] = useState<SessionSearchHit[]>([]);

  // Composer State
  const [composerDraft, setComposerDraft] = useState("");
  const [selectedModel, setSelectedModel] = useState("auto");
  const [selectedBackend, setSelectedBackend] = useState<AgentBackend>("native_rust");
  const [permissionMode, setPermissionMode] = useState<PermissionMode>("default");
  const [thinkingEffort, setThinkingEffort] = useState<ThinkingEffort>("off");
  const [enableWebSearch, setEnableWebSearch] = useState(true);
  const [enableCompression, setEnableCompression] = useState(true);
  const [routingStrategy, setRoutingStrategy] = useState<RoutingStrategy | undefined>(undefined);

  // Quick Web Search (lifted so composer right-click populates Gateway panel directly)
  const [quickSearchQuery, setQuickSearchQuery] = useState("");
  const [quickSearchResult, setQuickSearchResult] = useState<WebSearchResponse | null>(null);
  const [quickSearching, setQuickSearching] = useState(false);

  // Toasts
  const [toasts, setToasts] = useState<ToastMessage[]>([]);
  const activeSessionIdRef = useRef<string | null>(null);
  activeSessionIdRef.current = activeSession?.id ?? null;
  const workspacePathRef = useRef("");
  workspacePathRef.current = workspacePath;
  const showArchivedRef = useRef(false);
  showArchivedRef.current = showArchived;

  const notify = useCallback(
    (kind: ToastMessage["kind"], title: string, detail?: string) => {
      const id = randomId("toast");
      setToasts((prev) => [...prev.slice(-4), { id, kind, title, detail }]);
      setTimeout(() => {
        setToasts((prev) => prev.filter((t) => t.id !== id));
      }, kind === "error" ? 6000 : 3800);
    },
    [],
  );

  // Sync HTML theme class & data-theme attribute + root font size
  useEffect(() => {
    applyThemeToDocument(themePreset);
  }, [themePreset]);

  useEffect(() => {
    const px = Math.min(18, Math.max(11, settings?.fontSize ?? 13));
    document.documentElement.style.fontSize = `${px + 3}px`;
    document.documentElement.style.setProperty("--ucc-font-size", `${px}px`);
  }, [settings?.fontSize]);

  // Load workspace files, git status, worktrees, and CLAUDE.md/skills/commands
  const refreshWorkspace = useCallback(
    async (ws: string) => {
      if (!ws) return;
      setLoadingFiles(true);
      try {
        const [treeRes, gitRes, wtRes, ctxRes] = await Promise.allSettled([
          ipc.listWorkspaceFiles(ws, 4),
          ipc.getGitStatus(ws),
          ipc.gitListWorktrees(ws),
          ipc.loadProjectContext(ws),
        ]);
        if (treeRes.status === "fulfilled") setFileTree(treeRes.value);
        if (gitRes.status === "fulfilled") setGitStatus(gitRes.value);
        if (wtRes.status === "fulfilled") setWorktrees(wtRes.value);
        if (ctxRes.status === "fulfilled") setProjectContext(ctxRes.value);
      } finally {
        setLoadingFiles(false);
      }
    },
    [],
  );

  const refreshSessions = useCallback(async (includeArch?: boolean) => {
    try {
      const list = await ipc.listSessions(includeArch ?? showArchived);
      setSessions(list);
      return list;
    } catch {
      return [];
    }
  }, [showArchived]);

  const loadSessionBundle = useCallback(async (sessionId: string) => {
    try {
      const [sRes, tRes, tdRes, cRes, cpRes, saRes] = await Promise.allSettled([
        ipc.getSession(sessionId),
        ipc.listTurns(sessionId),
        ipc.getTodos(sessionId),
        ipc.getSessionContextInfo(sessionId),
        ipc.listCheckpoints(sessionId),
        ipc.listSubagents(sessionId),
      ]);

      if (sRes.status === "fulfilled") {
        const s = sRes.value;
        setActiveSession(s);
        setSelectedModel(s.model);
        setSelectedBackend(s.backend);
        setPermissionMode(s.permissionMode);
        if (s.workspacePath) {
          if (s.workspacePath !== workspacePathRef.current) {
            setWorkspacePath(s.workspacePath);
            void refreshWorkspace(s.workspacePath);
          }
        } else {
          setWorkspacePath("");
          setFileTree([]);
          setGitStatus(null);
          setWorktrees([]);
          setProjectContext(null);
          setPreviewFile(null);
          setGitDiffPreview(null);
        }
      }
      if (tRes.status === "fulfilled") setTurns(tRes.value);
      if (tdRes.status === "fulfilled") setTodos(tdRes.value);
      if (cRes.status === "fulfilled") setContextInfo(cRes.value);
      if (cpRes.status === "fulfilled") setCheckpoints(cpRes.value);
      if (saRes.status === "fulfilled") setSubagents(saRes.value);
      setLiveTurn(null);
      setPendingPermission(null);
    } catch (err) {
      notify("error", "Failed to load session", String(err));
    }
  }, [notify]);

  const refreshGateway = useCallback(async () => {
    const [hRes, fRes, mRes, biRes, sRes, mbRes] = await Promise.allSettled([
      ipc.getGatewayHealth(),
      ipc.getFccStatus(),
      ipc.listModels(),
      ipc.builtinServerStatus(),
      ipc.listSessions(showArchivedRef.current),
      ipc.getMonthlyTokenBudget(),
    ]);
    if (hRes.status === "fulfilled") setGatewayHealth(hRes.value);
    if (fRes.status === "fulfilled") setFccStatus(fRes.value);
    if (mRes.status === "fulfilled") setModels(mRes.value);
    if (biRes.status === "fulfilled") setBuiltinStatus(biRes.value);
    if (sRes.status === "fulfilled") setSessions(sRes.value);
    if (mbRes.status === "fulfilled") setMonthlyBudget(mbRes.value);
  }, []);

  // Initial bootstrap
  useEffect(() => {
    let mounted = true;
    void (async () => {
      const [cfgRes, cliRes, sessRes, intrRes] = await Promise.allSettled([
        ipc.getAppSettings(),
        ipc.probeClaudeCli(),
        ipc.listSessions(false),
        ipc.listInterruptedRuns(),
      ]);
      if (!mounted) return;
      if (intrRes.status === "fulfilled" && intrRes.value.length > 0) {
        setInterruptedRuns(intrRes.value);
      }

      let initialWs = "";
      if (cfgRes.status === "fulfilled") {
        const cfg = cfgRes.value;
        setSettings(cfg);
        setThemePreset(normalizeThemePreset(cfg.theme));
        setSelectedModel(cfg.defaultModel || "auto");
        setSelectedBackend(cfg.defaultBackend || "native_rust");
        setPermissionMode(cfg.defaultPermissionMode || "default");
        setEnableCompression(cfg.gateway.enableCompressionHeader);
        initialWs = cfg.recentWorkspaces[0] || "";
      }
      if (cliRes.status === "fulfilled") setCliInfo(cliRes.value);
      if (sessRes.status === "fulfilled") {
        setSessions(sessRes.value);
        if (sessRes.value.length > 0 && isTauriRuntime()) {
          const first = sessRes.value[0];
          initialWs = first.workspacePath || initialWs;
          void loadSessionBundle(first.id);
        }
      }
      if (initialWs) {
        setWorkspacePath(initialWs);
        void refreshWorkspace(initialWs);
      }
      void refreshGateway();
    })();
    return () => {
      mounted = false;
    };
  }, [loadSessionBundle, refreshGateway, refreshWorkspace]);

  const loadSessionBundleRef = useRef(loadSessionBundle);
  loadSessionBundleRef.current = loadSessionBundle;
  const notifyRef = useRef(notify);
  notifyRef.current = notify;
  const refreshSessionsRef = useRef(refreshSessions);
  refreshSessionsRef.current = refreshSessions;
  const refreshWorkspaceRef = useRef(refreshWorkspace);
  refreshWorkspaceRef.current = refreshWorkspace;
  const refreshGatewayRef = useRef(refreshGateway);
  refreshGatewayRef.current = refreshGateway;

  // Global Agent Event Stream Listener (`agent://event`) — mounted once so switching workspaces never drops events
  useEffect(() => {
    let unsub: (() => void) | undefined;
    let alive = true;

    void (async () => {
      unsub = await listenAgentEvents((raw) => {
        if (!alive) return;
        const ev: AgentEvent | null = normalizeAgentEvent(raw);
        if (!ev || ev.type === "ping") return;

        const currentSid = activeSessionIdRef.current;
        const currentWs = workspacePathRef.current;

        switch (ev.type) {
          case "run_started": {
            if (ev.sessionId === currentSid) {
              setIsRunning(true);
              setLiveTurn({
                sessionId: ev.sessionId,
                runId: ev.runId,
                model: ev.model,
                blocks: [],
                tools: {},
                startedAt: Date.now(),
                isStreaming: true,
              });
            }
            void refreshSessionsRef.current();
            break;
          }
          case "message_start": {
            if (ev.sessionId !== currentSid) break;
            setIsRunning(true);
            setLiveTurn((prev) => ({
              sessionId: ev.sessionId,
              runId: ev.runId,
              turnId: ev.turnId,
              model: ev.model,
              meta: ev.meta ?? prev?.meta,
              blocks: [],
              tools: prev?.runId === ev.runId ? prev.tools : {},
              startedAt: prev?.startedAt ?? Date.now(),
              isStreaming: true,
            }));
            break;
          }
          case "content_block_start": {
            if (ev.sessionId !== currentSid) break;
            setLiveTurn((prev) => {
              if (!prev) return prev;
              const stub = ev.contentBlock;
              let block: ContentBlock;
              if (stub.type === "text") {
                block = { type: "text", text: stub.text ?? "" };
              } else if (stub.type === "thinking") {
                block = {
                  type: "thinking",
                  thinking: stub.thinking ?? "",
                  signature: stub.signature,
                };
              } else if (stub.type === "tool_use") {
                block = {
                  type: "tool_use",
                  id: stub.id,
                  name: stub.name,
                  input: stub.input ?? {},
                  thought_signature: stub.thought_signature,
                };
              } else if (stub.type === "server_tool_use") {
                block = {
                  type: "server_tool_use",
                  id: stub.id,
                  name: stub.name,
                  input: stub.input ?? {},
                };
              } else {
                block = {
                  type: "web_search_tool_result",
                  tool_use_id: stub.tool_use_id,
                  content: stub.content ?? [],
                };
              }
              const nextBlocks = [...prev.blocks];
              const existingIdx = nextBlocks.findIndex((b) => b.index === ev.index);
              const entry = { index: ev.index, block, startedAt: Date.now() };
              if (existingIdx >= 0) nextBlocks[existingIdx] = entry;
              else nextBlocks.push(entry);
              return { ...prev, blocks: nextBlocks };
            });
            break;
          }
          case "content_block_delta": {
            if (ev.sessionId !== currentSid) break;
            setLiveTurn((prev) => {
              if (!prev) return prev;
              const nextBlocks = prev.blocks.map((item) => {
                if (item.index !== ev.index) return item;
                if (ev.delta.type === "text_delta" && item.block.type === "text") {
                  return {
                    ...item,
                    block: { ...item.block, text: item.block.text + ev.delta.text },
                  };
                }
                if (
                  ev.delta.type === "thinking_delta" &&
                  item.block.type === "thinking"
                ) {
                  return {
                    ...item,
                    block: {
                      ...item.block,
                      thinking: item.block.thinking + ev.delta.thinking,
                    },
                  };
                }
                if (
                  ev.delta.type === "signature_delta" &&
                  item.block.type === "thinking"
                ) {
                  return {
                    ...item,
                    block: {
                      ...item.block,
                      signature: (item.block.signature ?? "") + ev.delta.signature,
                    },
                  };
                }
                if (
                  ev.delta.type === "input_json_delta" &&
                  item.block.type === "tool_use"
                ) {
                  const partialJson = (item.partialJson ?? "") + ev.delta.partial_json;
                  let parsed = item.block.input;
                  try {
                    parsed = JSON.parse(partialJson) as Record<string, unknown>;
                  } catch {
                    // keep previous input until JSON closes
                  }
                  return {
                    ...item,
                    partialJson,
                    block: { ...item.block, input: parsed },
                  };
                }
                return item;
              });
              return { ...prev, blocks: nextBlocks };
            });
            break;
          }
          case "content_block_stop": {
            if (ev.sessionId !== currentSid) break;
            setLiveTurn((prev) => {
              if (!prev) return prev;
              return {
                ...prev,
                blocks: prev.blocks.map((item) =>
                  item.index === ev.index ? { ...item, stoppedAt: Date.now() } : item,
                ),
              };
            });
            break;
          }
          case "message_delta": {
            if (ev.sessionId !== currentSid) break;
            setLiveTurn((prev) =>
              prev
                ? {
                    ...prev,
                    stopReason: ev.delta.stop_reason ?? prev.stopReason,
                    usage: ev.usage ?? prev.usage,
                  }
                : prev,
            );
            break;
          }
          case "message_stop": {
            if (ev.sessionId !== currentSid) break;
            setLiveTurn((prev) => (prev ? { ...prev, isStreaming: false } : prev));
            break;
          }
          case "tool_started": {
            if (ev.sessionId !== currentSid) break;
            setLiveTurn((prev) => {
              if (!prev) return prev;
              return {
                ...prev,
                tools: {
                  ...prev.tools,
                  [ev.toolUseId]: {
                    toolUseId: ev.toolUseId,
                    toolName: ev.toolName,
                    input: ev.input,
                    status: "running",
                    startedAt: Date.now(),
                  },
                },
              };
            });
            break;
          }
          case "tool_completed": {
            if (ev.sessionId !== currentSid) break;
            setLiveTurn((prev) => {
              if (!prev) return prev;
              const existing = prev.tools[ev.toolUseId];
              return {
                ...prev,
                tools: {
                  ...prev.tools,
                  [ev.toolUseId]: {
                    toolUseId: ev.toolUseId,
                    toolName: ev.toolName,
                    input: existing?.input ?? {},
                    output: ev.output,
                    isError: ev.isError,
                    durationMs: ev.durationMs,
                    diff: ev.diff,
                    status: "completed",
                    startedAt: existing?.startedAt ?? Date.now(),
                  },
                },
              };
            });
            if (ev.diff && currentWs) {
              void ipc.getGitStatus(currentWs).then(setGitStatus).catch(() => {});
            }
            break;
          }
          case "permission_requested": {
            if (ev.request.sessionId === currentSid || !currentSid) {
              setPendingPermission(ev.request);
            }
            break;
          }
          case "permission_resolved": {
            setPendingPermission((prev) =>
              prev && prev.id === ev.requestId ? null : prev,
            );
            break;
          }
          case "hook_executed": {
            setHookLogs((prev) => [
              ...prev.slice(-49),
              {
                id: randomId("hl"),
                sessionId: ev.sessionId,
                runId: ev.runId,
                result: ev.result,
                timestamp: Date.now(),
              },
            ]);
            break;
          }
          case "todo_updated": {
            if (ev.sessionId === currentSid) setTodos(ev.items);
            break;
          }
          case "checkpoint_created": {
            if (ev.checkpoint.sessionId === currentSid) {
              setCheckpoints((prev) => [ev.checkpoint, ...prev]);
            }
            break;
          }
          case "subagent_event": {
            if (ev.sessionId !== currentSid) break;
            const se = ev.event;
            if (se.kind === "started") {
              setSubagents((prev) => {
                const idx = prev.findIndex((s) => s.id === se.subagent.id);
                if (idx >= 0) {
                  const next = [...prev];
                  next[idx] = se.subagent;
                  return next;
                }
                return [...prev, se.subagent];
              });
            } else if (se.kind === "delta") {
              setSubagentActivities((prev) => ({
                ...prev,
                [se.subagentId]: [
                  ...(prev[se.subagentId] ?? []).slice(-30),
                  {
                    id: randomId("sa"),
                    subagentId: se.subagentId,
                    kind: "delta",
                    text: se.text,
                    timestamp: Date.now(),
                  },
                ],
              }));
            } else if (se.kind === "tool_activity") {
              setSubagentActivities((prev) => ({
                ...prev,
                [se.subagentId]: [
                  ...(prev[se.subagentId] ?? []).slice(-30),
                  {
                    id: randomId("sa"),
                    subagentId: se.subagentId,
                    kind: "tool_activity",
                    toolName: se.toolName,
                    text: se.summary,
                    timestamp: Date.now(),
                  },
                ],
              }));
              setSubagents((prev) =>
                prev.map((s) =>
                  s.id === se.subagentId ? { ...s, toolCalls: s.toolCalls + 1 } : s,
                ),
              );
            } else if (se.kind === "completed") {
              setSubagents((prev) =>
                prev.map((s) =>
                  s.id === se.subagentId
                    ? {
                        ...s,
                        status: "completed",
                        resultSummary: se.summary,
                        inputTokens: se.usage.input_tokens,
                        outputTokens: se.usage.output_tokens,
                      }
                    : s,
                ),
              );
            } else if (se.kind === "failed") {
              setSubagents((prev) =>
                prev.map((s) =>
                  s.id === se.subagentId
                    ? { ...s, status: "failed", resultSummary: se.error }
                    : s,
                ),
              );
            }
            break;
          }
          case "compaction_started": {
            if (ev.sessionId === currentSid) setCompacting(true);
            break;
          }
          case "compaction_completed": {
            if (ev.sessionId === currentSid) {
              setCompacting(false);
              notifyRef.current(
                "info",
                "Session compacted",
                `Compacted ${ev.compactedTurns} turns (${ev.summaryTokens} summary tokens)`,
              );
              void loadSessionBundleRef.current(ev.sessionId);
            }
            break;
          }
          case "run_completed":
          case "run_cancelled": {
            if (ev.sessionId === currentSid) {
              setIsRunning(false);
              setLiveTurn(null);
              void loadSessionBundleRef.current(ev.sessionId);
            }
            void refreshSessionsRef.current();
            if (ev.type === "run_completed") {
              void ipc
                .getMonthlyTokenBudget()
                .then(setMonthlyBudget)
                .catch(() => {});
            }
            if (currentWs) void refreshWorkspaceRef.current(currentWs);
            break;
          }
          case "run_failed": {
            if (ev.sessionId === currentSid) {
              setIsRunning(false);
              setLiveTurn(null);
              notifyRef.current("error", "Run failed", ev.error);
              void loadSessionBundleRef.current(ev.sessionId);
            }
            void refreshSessionsRef.current();
            break;
          }
          case "gateway_notice": {
            notifyRef.current("info", "Gateway", ev.message);
            break;
          }
          case "background_task_updated": {
            setBgTasks((prev) => {
              const idx = prev.findIndex((t) => t.id === ev.task.id);
              if (idx >= 0) {
                const next = [...prev];
                next[idx] = ev.task;
                return next;
              }
              return [ev.task, ...prev];
            });
            break;
          }
          case "error": {
            notifyRef.current("error", "Agent Error", ev.message);
            break;
          }
        }
      });
    })();

    return () => {
      alive = false;
      unsub?.();
    };
  }, []);

  const handleToggleFullscreen = useCallback(async () => {
    try {
      const next = await ipc.toggleFullscreen();
      setIsFullscreen(next);
    } catch (err) {
      notify("error", "Fullscreen toggle failed", String(err));
    }
  }, [notify]);

  useEffect(() => {
    const sync = () => {
      void ipc
        .getFullscreen()
        .then(setIsFullscreen)
        .catch(() => {});
    };
    sync();
    window.addEventListener("resize", sync);
    document.addEventListener("fullscreenchange", sync);
    return () => {
      window.removeEventListener("resize", sync);
      document.removeEventListener("fullscreenchange", sync);
    };
  }, []);

  // Global Keyboard Shortcuts
  useEffect(() => {
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === "F11") {
        e.preventDefault();
        void handleToggleFullscreen();
        return;
      }
      const mod = e.ctrlKey || e.metaKey;
      if (!mod) {
        if (e.key === "Escape") {
          setPaletteOpen(false);
          setSettingsOpen(false);
        }
        return;
      }
      const k = e.key.toLowerCase();
      if (k === "k") {
        e.preventDefault();
        setPaletteOpen((v) => !v);
      } else if (k === "b") {
        e.preventDefault();
        setSidebarOpen((v) => !v);
      } else if (k === "j") {
        e.preventDefault();
        setTerminalOpen((v) => !v);
      } else if (e.key === "\\") {
        e.preventDefault();
        setInspectorOpen((v) => !v);
      }
    };
    window.addEventListener("keydown", onKeyDown, true);
    return () => window.removeEventListener("keydown", onKeyDown, true);
  }, [handleToggleFullscreen]);

  // Resizable Splitter Helper
  const startDrag = (
    axis: "x" | "y",
    onDelta: (delta: number) => void,
  ) => {
    return (e: React.MouseEvent) => {
      e.preventDefault();
      let last = axis === "x" ? e.clientX : e.clientY;
      const move = (me: MouseEvent) => {
        const cur = axis === "x" ? me.clientX : me.clientY;
        const delta = cur - last;
        last = cur;
        onDelta(delta);
      };
      const up = () => {
        document.removeEventListener("mousemove", move);
        document.removeEventListener("mouseup", up);
      };
      document.addEventListener("mousemove", move);
      document.addEventListener("mouseup", up);
    };
  };

  const normalizeWsKey = (p: string) =>
    p.trim().replace(/\\/g, "/").replace(/\/+$/, "").toLowerCase();

  const projects = useMemo(() => {
    const seen = new Set<string>();
    const out: string[] = [];
    const candidates = [
      workspacePath,
      ...(settings?.recentWorkspaces ?? []),
      ...(settings?.pinnedWorkspaces ?? []),
      ...sessions.map((s) => s.workspacePath),
    ];
    for (const raw of candidates) {
      const trimmed = (raw || "").trim();
      if (!trimmed || trimmed === ".") continue;
      const key = normalizeWsKey(trimmed);
      if (seen.has(key)) continue;
      seen.add(key);
      out.push(trimmed);
    }
    return out;
  }, [sessions, settings?.pinnedWorkspaces, settings?.recentWorkspaces, workspacePath]);

  const liveTokenStats = useMemo<TokenBarStats>(() => {
    let streamChars = 0;
    if (liveTurn?.isStreaming) {
      for (const b of liveTurn.blocks) {
        if (b.block.type === "text") streamChars += b.block.text.length;
        else if (b.block.type === "thinking") streamChars += b.block.thinking.length;
        else if (b.block.type === "tool_use") streamChars += b.partialJson?.length ?? 0;
      }
    }
    const explicitLiveUsage =
      (liveTurn?.usage?.input_tokens ?? 0) + (liveTurn?.usage?.output_tokens ?? 0);
    const liveUsage =
      explicitLiveUsage > 0
        ? explicitLiveUsage
        : liveTurn?.isStreaming
          ? Math.round(streamChars / 4)
          : 0;
    const contextWindow =
      contextInfo?.contextWindow || settings?.gateway.autoCompactWindow || 104857;
    const used = (contextInfo?.estimatedTokens ?? 0) + liveUsage;
    const remaining = Math.max(0, contextWindow - used);
    const sessionUsed =
      (activeSession?.totalInputTokens ?? 0) +
      (activeSession?.totalOutputTokens ?? 0) +
      liveUsage;
    const engineUsed =
      sessions.reduce(
        (acc, s) => acc + s.totalInputTokens + s.totalOutputTokens,
        0,
      ) + liveUsage;
    return {
      used,
      remaining,
      contextWindow,
      sessionUsed,
      engineUsed,
      streaming: Boolean(isRunning && liveTurn),
    };
  }, [activeSession, contextInfo, isRunning, liveTurn, sessions, settings?.gateway.autoCompactWindow]);

  // Actions
  const handleSelectWorkspace = useCallback(
    async (ws: string) => {
      setWorkspacePath(ws);
      setPreviewFile(null);
      setGitDiffPreview(null);
      await refreshWorkspace(ws);
      if (settings) {
        const wsKey = normalizeWsKey(ws);
        const nextRecent = [
          ws,
          ...settings.recentWorkspaces.filter((r) => normalizeWsKey(r) !== wsKey),
        ].slice(0, 15);
        const nextSettings = { ...settings, recentWorkspaces: nextRecent };
        setSettings(nextSettings);
        void ipc.saveAppSettings(nextSettings).catch(() => {});
      }
      notify("info", `Workspace: ${pathBasename(ws)}`);
    },
    [notify, refreshWorkspace, settings],
  );

  const handlePickWorkspace = async () => {
    const dir = await pickWorkspaceDirectory();
    if (dir) await handleSelectWorkspace(dir);
  };

  const handleCreateSessionInWorkspace = useCallback(
    async (ws: string) => {
      const targetWs = ws.trim();
      if (!targetWs || targetWs === ".") return null;
      try {
        setWorkspacePath(targetWs);
        setPreviewFile(null);
        setGitDiffPreview(null);
        void refreshWorkspace(targetWs);
        if (settings) {
          const wsKey = normalizeWsKey(targetWs);
          const nextRecent = [
            targetWs,
            ...settings.recentWorkspaces.filter((r) => normalizeWsKey(r) !== wsKey),
          ].slice(0, 15);
          const nextSettings = { ...settings, recentWorkspaces: nextRecent };
          setSettings(nextSettings);
          void ipc.saveAppSettings(nextSettings).catch(() => {});
        }
        const s = await ipc.createSession({
          workspacePath: targetWs,
          model: selectedModel,
          permissionMode,
          backend: selectedBackend,
        });
        setActiveSession(s);
        setTurns([]);
        setTodos([]);
        setContextInfo(null);
        setCheckpoints([]);
        setSubagents([]);
        setLiveTurn(null);
        setPendingPermission(null);
        await refreshSessions();
        setSidebarTab("sessions");
        notify("success", `New session in ${pathBasename(targetWs)}`);
        return s;
      } catch (err) {
        notify("error", "Failed to create session", String(err));
        return null;
      }
    },
    [
      notify,
      permissionMode,
      refreshSessions,
      refreshWorkspace,
      selectedBackend,
      selectedModel,
      settings,
    ],
  );

  const handleClearWorkspace = useCallback(() => {
    setWorkspacePath("");
    setFileTree([]);
    setGitStatus(null);
    setWorktrees([]);
    setProjectContext(null);
    setPreviewFile(null);
    setGitDiffPreview(null);
  }, []);

  const handleCreateStandaloneConversation = useCallback(async () => {
    try {
      handleClearWorkspace();
      const s = await ipc.createSession({
        workspacePath: "",
        title: "New Conversation",
        model: selectedModel,
        permissionMode,
        backend: selectedBackend,
      });
      setActiveSession(s);
      setTurns([]);
      setTodos([]);
      setContextInfo(null);
      setCheckpoints([]);
      setSubagents([]);
      setLiveTurn(null);
      setPendingPermission(null);
      await refreshSessions();
      setSidebarTab("sessions");
      setViewMode("workbench");
      notify("success", "New standalone conversation");
      return s;
    } catch (err) {
      notify("error", "Failed to create conversation", String(err));
      return null;
    }
  }, [
    handleClearWorkspace,
    notify,
    permissionMode,
    refreshSessions,
    selectedBackend,
    selectedModel,
  ]);

  const handleCreateProject = useCallback(async () => {
    const dir = await pickWorkspaceDirectory();
    if (!dir) return null;
    return handleCreateSessionInWorkspace(dir);
  }, [handleCreateSessionInWorkspace]);

  const handleCreateSession = useCallback(async () => {
    const ws = workspacePath.trim();
    if (!ws || ws === ".") {
      return handleCreateStandaloneConversation();
    }
    return handleCreateSessionInWorkspace(ws);
  }, [handleCreateSessionInWorkspace, handleCreateStandaloneConversation, workspacePath]);

  const handleTogglePinProject = useCallback(
    (ws: string) => {
      if (!settings) return;
      const key = normalizeWsKey(ws);
      const current = settings.pinnedWorkspaces ?? [];
      const exists = current.some((p) => normalizeWsKey(p) === key);
      const nextPinned = exists
        ? current.filter((p) => normalizeWsKey(p) !== key)
        : [ws, ...current];
      const nextRecent = exists
        ? settings.recentWorkspaces
        : [
            ws,
            ...settings.recentWorkspaces.filter((r) => normalizeWsKey(r) !== key),
          ].slice(0, 15);
      const nextSettings: AppSettings = {
        ...settings,
        pinnedWorkspaces: nextPinned,
        recentWorkspaces: nextRecent,
      };
      setSettings(nextSettings);
      void ipc.saveAppSettings(nextSettings).catch((e) =>
        notify("error", "Failed to save pin", String(e)),
      );
      notify(
        "info",
        exists ? `Unpinned ${pathBasename(ws)}` : `Pinned ${pathBasename(ws)}`,
      );
    },
    [notify, settings],
  );

  const handleAssignProjectGroup = useCallback(
    (ws: string, groupName: string) => {
      if (!settings) return;
      const key = normalizeWsKey(ws);
      const nextGroups: Record<string, string> = {};
      for (const [k, v] of Object.entries(settings.workspaceGroups ?? {})) {
        if (normalizeWsKey(k) !== key && v.trim()) {
          nextGroups[k] = v;
        }
      }
      const trimmed = groupName.trim();
      if (trimmed) {
        nextGroups[ws] = trimmed;
      }
      const nextSettings: AppSettings = {
        ...settings,
        workspaceGroups: nextGroups,
      };
      setSettings(nextSettings);
      void ipc.saveAppSettings(nextSettings).catch((e) =>
        notify("error", "Failed to save project group", String(e)),
      );
      notify(
        "info",
        trimmed
          ? `Moved ${pathBasename(ws)} to "${trimmed}"`
          : `Removed group from ${pathBasename(ws)}`,
      );
    },
    [notify, settings],
  );

  const handleRemoveProject = useCallback(
    async (ws: string) => {
      if (!settings) return;
      const confirmed = await confirmDelete({
        title: "Remove project?",
        itemName: pathBasename(ws),
        message:
          "Removes this folder from your sidebar list. Local files and existing sessions remain intact.",
        confirmLabel: "Confirm Remove",
      });
      if (!confirmed) return;
      const key = normalizeWsKey(ws);
      const nextPinned = (settings.pinnedWorkspaces ?? []).filter(
        (p) => normalizeWsKey(p) !== key,
      );
      const nextRecent = settings.recentWorkspaces.filter(
        (r) => normalizeWsKey(r) !== key,
      );
      const nextGroups: Record<string, string> = {};
      for (const [k, v] of Object.entries(settings.workspaceGroups ?? {})) {
        if (normalizeWsKey(k) !== key && v.trim()) nextGroups[k] = v;
      }
      const nextSettings: AppSettings = {
        ...settings,
        pinnedWorkspaces: nextPinned,
        recentWorkspaces: nextRecent,
        workspaceGroups: nextGroups,
      };
      setSettings(nextSettings);
      void ipc.saveAppSettings(nextSettings).catch((e) =>
        notify("error", "Failed to remove project", String(e)),
      );
      const hasSessions = sessions.some((s) => normalizeWsKey(s.workspacePath) === key);
      if (!hasSessions && normalizeWsKey(workspacePath) === key) {
        const nextActive = nextRecent[0] || "";
        setWorkspacePath(nextActive);
        setPreviewFile(null);
        setGitDiffPreview(null);
        if (nextActive) void refreshWorkspace(nextActive);
        else {
          setFileTree([]);
          setGitStatus(null);
          setWorktrees([]);
          setProjectContext(null);
        }
      }
      notify(
        "info",
        hasSessions
          ? `Unpinned ${pathBasename(ws)} (sessions preserved)`
          : `Removed ${pathBasename(ws)} from projects`,
      );
    },
    [confirmDelete, notify, refreshWorkspace, sessions, settings, workspacePath],
  );

  const handleSendMessage = async (blocks: ContentBlock[], rawText: string) => {
    const trimmed = rawText.trim();
    if (trimmed === "/help") {
      const helpText = [
        "**AetherForge Slash Commands and Shortcuts**",
        "",
        "- `/help`: Show this help summary",
        "- `/compact`: Compact current session history to reclaim context",
        "- `/review`, `/test`, `/fix`, `/plan`, `/explain`, `/commit`: Built-in prompt templates",
        "- `@path/to/file`: Mention workspace files in the composer",
        "- `Ctrl+K`: Command palette",
        "- `Ctrl+B`: Toggle left sidebar",
        "- `Ctrl+\\`: Toggle right inspector",
        "- `Ctrl+J`: Toggle bottom ConPTY terminal",
        "- `Ctrl+Enter` / `Enter`: Send prompt (`Shift+Enter` for newline)",
      ].join("\n");
      setTurns((prev) => [
        ...prev,
        {
          id: randomId("help"),
          sessionId: activeSession?.id ?? "local",
          seq: prev.length + 1,
          role: "assistant",
          content: [{ type: "text", text: helpText }],
          compacted: false,
          createdAt: new Date().toISOString(),
        },
      ]);
      return;
    }

    const keyReq = getModelKeyRequirement({
      selectedModel,
      models,
      gatewayMode: settings?.gateway.mode ?? "built_in",
      directAnthropicApiKey: settings?.gateway.apiKeyOverride,
      backend: selectedBackend,
    });
    if (keyReq.blocked) {
      notify("warning", keyReq.title || "API key required", keyReq.detail);
      return;
    }

    let sid = activeSession?.id;
    if (!sid) {
      const created = await handleCreateSession();
      if (!created) return;
      sid = created.id;
    }

    // Optimistic user turn render (rolled back if sendMessage rejects)
    const optTurnId = randomId("opt-u");
    setTurns((prev) => [
      ...prev,
      {
        id: optTurnId,
        sessionId: sid,
        seq: prev.length + 1,
        role: "user",
        content: blocks,
        compacted: false,
        createdAt: new Date().toISOString(),
      },
    ]);

    const thinkingOpt = THINKING_EFFORT_OPTIONS.find((t) => t.value === thinkingEffort);
    const thinking =
      thinkingEffort === "off"
        ? { type: "disabled" }
        : { type: "enabled", budget_tokens: thinkingOpt?.budgetTokens };

    try {
      setIsRunning(true);
      await ipc.sendMessage({
        sessionId: sid,
        content: blocks,
        model: selectedModel,
        permissionMode,
        thinking,
        enableWebSearch,
        routingStrategy,
        compressionEnabled: enableCompression,
      });
    } catch (err) {
      setIsRunning(false);
      setTurns((prev) => prev.filter((t) => t.id !== optTurnId));
      notify("error", "Failed to send message", String(err));
    }
  };

  const handleCancelRun = async () => {
    if (!activeSession) return;
    try {
      await ipc.cancelRun(activeSession.id);
      setIsRunning(false);
      setLiveTurn(null);
      notify("info", "Cancelled active run");
    } catch (err) {
      notify("error", "Cancel failed", String(err));
    }
  };

  const handleResolvePermission = async (
    requestId: string,
    decision: PermissionDecision,
    reason?: string,
  ) => {
    try {
      await ipc.resolvePermission({ requestId, decision, reason });
      setPendingPermission(null);
    } catch (err) {
      notify("error", "Permission response failed", String(err));
    }
  };

  const handleForkFromTurn = async (turnId?: string) => {
    if (!activeSession) return;
    try {
      const forked = await ipc.forkSession({
        sourceSessionId: activeSession.id,
        upToTurnId: turnId,
        title: `${activeSession.title} (fork)`,
      });
      await refreshSessions();
      await loadSessionBundle(forked.id);
      notify("success", "Forked session", forked.title);
    } catch (err) {
      notify("error", "Fork failed", String(err));
    }
  };

  const handleCompactSession = async () => {
    if (!activeSession) return;
    setCompacting(true);
    try {
      await ipc.compactSession(activeSession.id);
      await loadSessionBundle(activeSession.id);
    } catch (err) {
      notify("error", "Compaction failed", String(err));
    } finally {
      setCompacting(false);
    }
  };

  const handleOpenFile = async (filePath: string, jumpLine?: number) => {
    const ws = workspacePath || ".";
    const rel = toRelativePath(filePath, ws);
    try {
      const [content, diags] = await Promise.all([
        ipc.readWorkspaceFile(ws, rel),
        ipc.lspDiagnostics(ws, rel).catch(() => [] as LspDiagnostic[]),
      ]);
      setPreviewFile({
        workspacePath: ws,
        filePath: rel,
        content,
        originalContent: content,
        isDirty: false,
        source: "explorer",
        jumpLine,
      });
      setPreviewDiagnostics(diags);
      setInspectorOpen(true);
      setInspectorTab("checkpoints");
    } catch (err) {
      notify("error", `Cannot open ${pathBasename(filePath)}`, String(err));
    }
  };

  const handleSavePreviewFile = async () => {
    if (!previewFile) return;
    try {
      await ipc.writeWorkspaceFile(
        previewFile.workspacePath,
        previewFile.filePath,
        previewFile.content,
      );
      setPreviewFile((prev) =>
        prev ? { ...prev, originalContent: prev.content, isDirty: false } : null,
      );
      if (settings?.lspEnabled !== false) {
        void ipc
          .lspNotifyFileChanged(
            previewFile.workspacePath,
            previewFile.filePath,
            previewFile.content,
          )
          .then(setPreviewDiagnostics)
          .catch(() => {});
      }
      notify("success", `Saved ${pathBasename(previewFile.filePath)}`);
      void refreshWorkspace(previewFile.workspacePath);
    } catch (err) {
      notify("error", "Save failed", String(err));
    }
  };

  const handleMentionFile = (filePath: string) => {
    const rel = toRelativePath(filePath, workspacePath).replace(/\\/g, "/");
    setComposerDraft((prev) => `${prev}${prev && !prev.endsWith(" ") ? " " : ""}@${rel} `);
  };

  const handleViewGitDiff = async (file: GitFileEntry) => {
    if (!workspacePath) return;
    try {
      const rawDiff = await ipc.getGitDiff(workspacePath, file.path, file.staged);
      setPreviewFile(null);
      setGitDiffPreview({
        workspacePath,
        filePath: file.path,
        staged: file.staged,
        rawDiff,
      });
      setInspectorOpen(true);
      setInspectorTab("checkpoints");
    } catch (err) {
      notify("error", "Git diff failed", String(err));
    }
  };

  const handleStageFiles = async (paths: string[]) => {
    if (!workspacePath || paths.length === 0) return;
    try {
      await ipc.gitStage(workspacePath, paths);
      setGitStatus(await ipc.getGitStatus(workspacePath));
    } catch (err) {
      notify("error", "Git stage failed", String(err));
    }
  };

  const handleCommit = async (message: string) => {
    if (!workspacePath) return;
    try {
      const out = await ipc.gitCommit(workspacePath, message);
      notify("success", "Committed changes", out.slice(0, 80));
      setGitStatus(await ipc.getGitStatus(workspacePath));
    } catch (err) {
      notify("error", "Git commit failed", String(err));
    }
  };

  const handleCreateWorktree = async (branch: string, targetDir: string) => {
    if (!workspacePath) return;
    try {
      const wt = await ipc.gitCreateWorktree(workspacePath, branch, targetDir);
      setWorktrees(await ipc.gitListWorktrees(workspacePath));
      notify("success", `Created worktree: ${wt.branch || branch}`);
    } catch (err) {
      notify("error", "Worktree creation failed", String(err));
    }
  };

  const handleMergeWorktree = async (wt: GitWorktree) => {
    if (!workspacePath || !wt.branch) return;
    try {
      const res = await ipc.gitMergeWorktree(workspacePath, wt.branch, wt.path);
      setWorktrees(await ipc.gitListWorktrees(workspacePath));
      setGitStatus(await ipc.getGitStatus(workspacePath));
      notify(
        res.success ? "success" : "warning",
        res.success ? `Merged ${wt.branch}` : `Merge conflicts in ${wt.branch}`,
        res.conflicts.length > 0 ? res.conflicts.join(", ") : res.message,
      );
    } catch (err) {
      notify("error", "Worktree merge failed", String(err));
    }
  };

  const handleRemoveWorktree = async (wt: GitWorktree) => {
    if (!workspacePath) return;
    const confirmed = await confirmDelete({
      title: "Remove worktree?",
      itemName: wt.branch || pathBasename(wt.path),
      message: "Removes the isolated Git worktree directory from disk.",
      confirmLabel: "Confirm Remove",
    });
    if (!confirmed) return;
    try {
      await ipc.gitRemoveWorktree(workspacePath, wt.path);
      setWorktrees(await ipc.gitListWorktrees(workspacePath));
      notify("info", `Removed worktree ${wt.branch || pathBasename(wt.path)}`);
    } catch (err) {
      notify("error", "Worktree remove failed", String(err));
    }
  };

  const handleSaveClaudeMd = async (entry: ClaudeMdEntry, newContent: string) => {
    const ws = workspacePath || ".";
    try {
      await ipc.saveClaudeMd(ws, entry.path, newContent);
      notify("success", `Saved ${pathBasename(entry.path)}`);
      setProjectContext(await ipc.loadProjectContext(ws));
    } catch (err) {
      notify("error", "Failed to save CLAUDE.md", String(err));
    }
  };

  const handleRollbackCheckpoint = async (checkpointId: string) => {
    if (!activeSession) return;
    try {
      const res = await ipc.rollbackCheckpoint(activeSession.id, checkpointId);
      notify(
        "success",
        "Checkpoint restored",
        `Restored ${res.restoredFiles.length}, removed ${res.removedFiles.length} file(s).`,
      );
      if (workspacePath) void refreshWorkspace(workspacePath);
    } catch (err) {
      notify("error", "Rollback failed", String(err));
    }
  };

  const handleSyncMonthlyBudgets = useCallback(async () => {
    try {
      const res = await ipc.syncMonthlyBudgets();
      setMonthlyBudget(res.summary);
      void refreshGatewayRef.current();
      notify(
        "success",
        "Monthly quotas synced",
        `${res.modelsUpdated} model(s) updated · ${res.usageRowsSynced} usage row(s) synced`,
      );
    } catch (err) {
      notify("error", "Failed to sync quotas", String(err));
    }
  }, [notify]);

  const handleLaunchGateway = async () => {
    setLaunchingGateway(true);
    try {
      const h = await ipc.launchFreellmapi();
      setGatewayHealth(h);
      if (h.reachable) {
        notify(
          "success",
          h.mode === "built_in"
            ? "Built-in FreeLLM Engine ready"
            : "External FreeLLMAPI online",
          `${h.baseUrl}${h.latencyMs !== undefined ? ` (${h.latencyMs}ms)` : ""}`,
        );
        void refreshGateway();
      } else {
        notify("warning", "External FreeLLMAPI launch initiated", h.error);
      }
    } catch (err) {
      notify("error", "Failed to launch FreeLLMAPI", String(err));
    } finally {
      setLaunchingGateway(false);
    }
  };

  const handleToggleCompression = async () => {
    const next = !enableCompression;
    setEnableCompression(next);
    if (settings) {
      const updated = {
        ...settings,
        gateway: { ...settings.gateway, enableCompressionHeader: next },
      };
      setSettings(updated);
      void ipc.saveAppSettings(updated).catch(() => {});
    }
  };

  const handleChangeBackend = (backend: AgentBackend) => {
    setSelectedBackend(backend);
    if (activeSession) {
      void ipc
        .updateSession(activeSession.id, { backend })
        .then(setActiveSession)
        .catch(() => {});
    }
  };

  const handleChangeModel = (model: string) => {
    setSelectedModel(model);
    if (activeSession) {
      void ipc
        .updateSession(activeSession.id, { model })
        .then(setActiveSession)
        .catch(() => {});
    }
  };

  const handleChangePermissionMode = (mode: PermissionMode) => {
    setPermissionMode(mode);
    if (activeSession) {
      void ipc
        .updateSession(activeSession.id, { permissionMode: mode })
        .then(setActiveSession)
        .catch(() => {});
    }
  };

  const handleSelectThemePreset = useCallback(
    (preset: ThemePreset) => {
      setThemePreset(preset);
      if (settings) {
        const updated = { ...settings, theme: preset };
        setSettings(updated);
        void ipc.saveAppSettings(updated).catch(() => {});
      }
    },
    [settings],
  );

  const handleSaveSettings = async (next: AppSettings) => {
    try {
      const saved = await ipc.saveAppSettings(next);
      setSettings(saved);
      setThemePreset(normalizeThemePreset(saved.theme));
      setEnableCompression(saved.gateway.enableCompressionHeader);
      notify("success", "Settings saved");
      void refreshGateway();
    } catch (err) {
      notify("error", "Failed to save settings", String(err));
      throw err;
    }
  };

  const handleQuickWebSearch = async (query: string) => {
    const q = query.trim();
    if (!q) return;
    setQuickSearchQuery(q);
    setQuickSearching(true);
    setInspectorOpen(true);
    setInspectorTab("gateway");
    try {
      const res = await ipc.webSearch({ query: q, maxResults: 5 });
      setQuickSearchResult(res);
      notify(
        "info",
        `Web search: ${res.results.length} result${res.results.length === 1 ? "" : "s"}`,
        `Source: ${res.source}`,
      );
    } catch (err) {
      notify("error", "Web search failed", String(err));
    } finally {
      setQuickSearching(false);
    }
  };

  // Command Palette Items
  const paletteItems = useMemo<CommandPaletteItem[]>(() => {
    const base: CommandPaletteItem[] = [
      {
        id: "new-standalone-chat",
        group: "Session",
        label: "New Conversation (No Folder)",
        action: () => void handleCreateStandaloneConversation(),
      },
      {
        id: "new-project",
        group: "Workspace",
        label: "New Project (Pick Folder)…",
        action: () => void handleCreateProject(),
      },
      {
        id: "new-session",
        group: "Session",
        label: "Create New Session",
        action: () => void handleCreateSession(),
      },
      {
        id: "compact-session",
        group: "Session",
        label: "Compact Current Session",
        action: () => void handleCompactSession(),
      },
      {
        id: "fork-session",
        group: "Session",
        label: "Fork Current Session",
        action: () => void handleForkFromTurn(turns[turns.length - 1]?.id),
      },
      {
        id: "open-ws",
        group: "Workspace",
        label: "Open Workspace Folder…",
        action: () => void handlePickWorkspace(),
      },
      {
        id: "toggle-sidebar",
        group: "View",
        label: "Toggle Left Sidebar",
        hint: "Ctrl+B",
        action: () => setSidebarOpen((v) => !v),
      },
      {
        id: "toggle-inspector",
        group: "View",
        label: "Toggle Right Inspector",
        hint: "Ctrl+\\",
        action: () => setInspectorOpen((v) => !v),
      },
      {
        id: "toggle-terminal",
        group: "View",
        label: "Toggle Bottom Terminal",
        hint: "Ctrl+J",
        action: () => setTerminalOpen((v) => !v),
      },
      {
        id: "toggle-fullscreen",
        group: "View",
        label: "Toggle Fullscreen",
        hint: "F11",
        action: () => void handleToggleFullscreen(),
      },
      {
        id: "open-hub",
        group: "View",
        label: "Open FreeLLM Hub (Keys, Vault & Built-in Engine)",
        action: () => setViewMode("freellm_hub"),
      },
      {
        id: "open-workbench",
        group: "View",
        label: "Switch to Coding Workbench",
        action: () => setViewMode("workbench"),
      },
      ...THEME_PRESETS.map((p) => ({
        id: `theme-${p.id}`,
        group: "Theme",
        label: `Switch to ${p.label}`,
        hint: p.isDark ? "dark" : "light",
        action: () => handleSelectThemePreset(p.id),
      })),
      {
        id: "open-settings",
        group: "App",
        label: "Open Settings",
        action: () => setSettingsOpen(true),
      },
      {
        id: "tab-sessions",
        group: "Panel",
        label: "Show Sessions Tree",
        action: () => {
          setSidebarOpen(true);
          setSidebarTab("sessions");
        },
      },
      {
        id: "tab-git",
        group: "Panel",
        label: "Show Files & Git",
        action: () => {
          setSidebarOpen(true);
          setSidebarTab("files");
        },
      },
      {
        id: "tab-memory",
        group: "Panel",
        label: "Show Skills, CLAUDE.md & Todos",
        action: () => {
          setSidebarOpen(true);
          setSidebarTab("skills");
        },
      },
      {
        id: "tab-code-intel",
        group: "Panel",
        label: "Open AST RepoMap, LSP & Semantic RAG",
        action: () => {
          setInspectorOpen(true);
          setInspectorTab("code");
        },
      },
      {
        id: "tab-tasks",
        group: "Panel",
        label: "Open Background Tasks",
        action: () => {
          setInspectorOpen(true);
          setInspectorTab("tasks");
        },
      },
      {
        id: "tab-browser",
        group: "Panel",
        label: "Open Headless Browser (CDP)",
        action: () => {
          setInspectorOpen(true);
          setInspectorTab("browser");
        },
      },
      {
        id: "tab-gateway",
        group: "Panel",
        label: "Open FreeLLMAPI & FCC Control Center",
        action: () => {
          setInspectorOpen(true);
          setInspectorTab("gateway");
        },
      },
      {
        id: "tab-mcp",
        group: "Panel",
        label: "Open Subagents & MCP Host",
        action: () => {
          setInspectorOpen(true);
          setInspectorTab("subagents");
        },
      },
      {
        id: "tab-hooks",
        group: "Panel",
        label: "Open Hooks & Permission Rules",
        action: () => {
          setInspectorOpen(true);
          setInspectorTab("hooks");
        },
      },
      {
        id: "launch-gw",
        group: "Gateway",
        label: "Launch / Connect External FreeLLMAPI (Optional)",
        action: () => void handleLaunchGateway(),
      },
      {
        id: "sync-claude",
        group: "Gateway",
        label: "Sync ~/.claude/settings.json",
        action: () =>
          void ipc
            .syncClaudeCodeSettings(selectedModel)
            .then((r) => notify(r.success ? "success" : "warning", "Claude Settings", r.message))
            .catch((e) => notify("error", "Sync failed", String(e))),
      },
    ];

    const sessionItems: CommandPaletteItem[] = sessions.slice(0, 15).map((s) => ({
      id: `sess-${s.id}`,
      group: "Jump",
      label: s.title,
      hint: s.model,
      action: () => void loadSessionBundle(s.id),
    }));

    const fileItems: CommandPaletteItem[] = flattenFileTree(fileTree)
      .slice(0, 30)
      .map((f) => ({
        id: `file-${f.path}`,
        group: "File",
        label: toRelativePath(f.path, workspacePath),
        action: () => void handleOpenFile(f.path),
      }));

    const ftsItems: CommandPaletteItem[] = ftsPaletteHits.map((hit) => ({
      id: `fts-${hit.sessionId}-${hit.turnId}`,
      group: "FTS Hit",
      label: `${hit.sessionTitle}: ${hit.snippet.slice(0, 64)}`,
      hint: `#${hit.seq}`,
      action: () => void loadSessionBundle(hit.sessionId),
    }));

    return [...base, ...ftsItems, ...sessionItems, ...fileItems];
  }, [
    fileTree,
    ftsPaletteHits,
    handleCreateProject,
    handleCreateSession,
    handleCreateStandaloneConversation,
    handleSelectThemePreset,
    handleToggleFullscreen,
    loadSessionBundle,
    notify,
    selectedModel,
    sessions,
    turns,
    workspacePath,
  ]);

  return (
    <div className="ucc-shell flex h-screen w-screen flex-col overflow-hidden bg-slate-50 text-slate-900 dark:bg-zinc-950 dark:text-zinc-100">
      {/* Top Command Bar */}
      <TopCommandBar
        viewMode={viewMode}
        onChangeViewMode={setViewMode}
        gatewayMode={settings?.gateway.mode ?? "built_in"}
        builtinStatus={builtinStatus}
        workspacePath={workspacePath}
        recentWorkspaces={settings?.recentWorkspaces ?? []}
        onPickWorkspace={() => void handlePickWorkspace()}
        onSelectWorkspace={(ws) => void handleSelectWorkspace(ws)}
        onClearWorkspace={() => void handleCreateStandaloneConversation()}
        gitStatus={gitStatus}
        worktrees={worktrees}
        onSelectWorktree={(wt) => void handleSelectWorkspace(wt.path)}
        onOpenGitPanel={() => {
          setViewMode("workbench");
          setSidebarOpen(true);
          setSidebarTab("files");
        }}
        gatewayHealth={gatewayHealth}
        fccStatus={fccStatus}
        onLaunchGateway={() => void handleLaunchGateway()}
        onRefreshGateway={() => void refreshGateway()}
        onOpenGatewayInspector={() => {
          setViewMode("workbench");
          setInspectorOpen(true);
          setInspectorTab("gateway");
        }}
        tokenBar={liveTokenStats}
        monthlyBudget={monthlyBudget}
        onCompactSession={() => void handleCompactSession()}
        themePreset={themePreset}
        onSelectThemePreset={handleSelectThemePreset}
        sidebarOpen={sidebarOpen}
        onToggleSidebar={() => setSidebarOpen((v) => !v)}
        inspectorOpen={inspectorOpen}
        onToggleInspector={() => setInspectorOpen((v) => !v)}
        terminalOpen={terminalOpen}
        onToggleTerminal={() => setTerminalOpen((v) => !v)}
        onOpenCommandPalette={() => setPaletteOpen(true)}
        onOpenSettings={() => setSettingsOpen(true)}
        isFullscreen={isFullscreen}
        onToggleFullscreen={() => void handleToggleFullscreen()}
        launchingGateway={launchingGateway}
      />

      {/* Interrupted Run Crash Recovery Banner */}
      {interruptedRuns.length > 0 && (
        <div className="flex shrink-0 flex-wrap items-center justify-between gap-2 border-b border-amber-500/40 bg-amber-500/10 px-3 py-1.5 text-xs text-amber-800 dark:bg-amber-950/35 dark:text-amber-200">
          <div className="flex min-w-0 items-center gap-2">
            <AlertCircle className="h-3.5 w-3.5 shrink-0 text-amber-500" />
            <span className="truncate">
              {interruptedRuns.length} interrupted run
              {interruptedRuns.length === 1 ? "" : "s"} detected from previous session.
            </span>
          </div>
          <div className="flex shrink-0 items-center gap-1.5">
            {interruptedRuns.slice(0, 2).map((ir) => (
              <button
                key={ir.runId}
                type="button"
                onClick={() => void loadSessionBundle(ir.sessionId)}
                className="rounded border border-amber-500/40 bg-amber-500/20 px-2 py-0.5 text-[10.5px] font-medium hover:bg-amber-500/30"
              >
                Open {ir.sessionTitle.slice(0, 22)}
              </button>
            ))}
            <button
              type="button"
              onClick={() => {
                setInterruptedRuns([]);
                void ipc.dismissInterruptedRuns().catch(() => {});
              }}
              className="rounded px-2 py-0.5 text-[10.5px] opacity-75 hover:opacity-100"
            >
              Dismiss
            </button>
          </div>
        </div>
      )}

      {/* Main Workspace: Workbench or FreeLLM Hub */}
      {viewMode === "freellm_hub" ? (
        <div className="min-h-0 flex-1 overflow-hidden">
          <FreeLlmHub
            builtinStatus={builtinStatus}
            onBuiltinStatusChange={setBuiltinStatus}
            tokenBar={liveTokenStats}
            monthlyBudget={monthlyBudget}
            onSyncMonthlyBudgets={handleSyncMonthlyBudgets}
            routingStrategy={routingStrategy}
            onChangeRoutingStrategy={(s) => {
              setRoutingStrategy(s);
              void ipc.setRoutingStrategy(s).catch(() => {});
            }}
            onVaultChanged={() => void refreshGateway()}
            launchRequest={hubLaunchReq}
            onNotify={notify}
          />
        </div>
      ) : (
      <div className="flex min-h-0 flex-1 overflow-hidden">
        {/* Left Sidebar */}
        {sidebarOpen && (
          <>
            <div style={{ width: `${sidebarWidth}px` }} className="shrink-0 overflow-hidden">
              <LeftSidebar
                activeTab={sidebarTab}
                onChangeTab={setSidebarTab}
                projects={projects}
                pinnedWorkspaces={settings?.pinnedWorkspaces ?? []}
                workspaceGroups={settings?.workspaceGroups ?? {}}
                sessions={sessions}
                activeSessionId={activeSession?.id ?? null}
                showArchived={showArchived}
                onToggleShowArchived={() => {
                  const next = !showArchived;
                  setShowArchived(next);
                  void refreshSessions(next);
                }}
                onSelectSession={(id) => void loadSessionBundle(id)}
                onCreateStandaloneChat={() => void handleCreateStandaloneConversation()}
                onCreateProject={() => void handleCreateProject()}
                onCreateSession={() => void handleCreateSession()}
                onCreateSessionInWorkspace={(ws) => void handleCreateSessionInWorkspace(ws)}
                onSelectWorkspace={(ws) => void handleSelectWorkspace(ws)}
                onTogglePinProject={handleTogglePinProject}
                onAssignProjectGroup={handleAssignProjectGroup}
                onRemoveProject={(ws) => void handleRemoveProject(ws)}
                onPinSession={(s) =>
                  void ipc
                    .updateSession(s.id, { pinned: !s.pinned })
                    .then(() => refreshSessions())
                    .catch((e) => notify("error", "Pin failed", String(e)))
                }
                onArchiveSession={(s) =>
                  void ipc
                    .updateSession(s.id, { archived: !s.archived })
                    .then(() => refreshSessions())
                    .catch((e) => notify("error", "Archive failed", String(e)))
                }
                onForkSession={(s) =>
                  void ipc
                    .forkSession({ sourceSessionId: s.id, title: `${s.title} (fork)` })
                    .then(async (f) => {
                      await refreshSessions();
                      await loadSessionBundle(f.id);
                    })
                    .catch((e) => notify("error", "Fork failed", String(e)))
                }
                onDeleteSession={(s) =>
                  void (async () => {
                    const confirmed = await confirmDelete({
                      title: "Delete session?",
                      itemName: s.title,
                      message:
                        "This permanently deletes the session conversation history and checkpoints.",
                    });
                    if (!confirmed) return;
                    try {
                      await ipc.deleteSession(s.id);
                      if (activeSession?.id === s.id) {
                        setActiveSession(null);
                        setTurns([]);
                      }
                      await refreshSessions();
                    } catch (e) {
                      notify("error", "Delete failed", String(e));
                    }
                  })()
                }
                workspacePath={workspacePath}
                fileTree={fileTree}
                gitStatus={gitStatus}
                worktrees={worktrees}
                loadingFiles={loadingFiles}
                onRefreshWorkspace={() => void refreshWorkspace(workspacePath)}
                onOpenFile={(fp) => void handleOpenFile(fp)}
                onMentionFile={handleMentionFile}
                onViewGitDiff={(f) => void handleViewGitDiff(f)}
                onStageFiles={(paths) => void handleStageFiles(paths)}
                onCommit={handleCommit}
                onCreateWorktree={handleCreateWorktree}
                onMergeWorktree={handleMergeWorktree}
                onRemoveWorktree={handleRemoveWorktree}
                onSelectWorktree={(wt) => void handleSelectWorkspace(wt.path)}
                projectContext={projectContext}
                todos={todos}
                onSaveClaudeMd={handleSaveClaudeMd}
                onInsertPromptSnippet={(snippet) =>
                  setComposerDraft((prev) => `${prev}${prev ? "\n" : ""}${snippet}`)
                }
              />
            </div>
            <div
              onMouseDown={startDrag("x", (d) =>
                setSidebarWidth((w) => Math.max(200, Math.min(480, w + d))),
              )}
              className="ucc-resize-x w-1 shrink-0 bg-transparent"
            />
          </>
        )}

        {/* Center Column: Agent Canvas + Bottom Collapsible ConPTY Terminal */}
        <div className="flex min-w-0 flex-1 flex-col overflow-hidden">
          <div className="min-h-0 flex-1 overflow-hidden">
            <AgentCanvas
              session={activeSession}
              turns={turns}
              liveTurn={liveTurn}
              isRunning={isRunning}
              pendingPermission={pendingPermission}
              subagents={subagents}
              subagentActivities={subagentActivities}
              recentHookLogs={hookLogs}
              compacting={compacting}
              models={models}
              gatewayMode={settings?.gateway.mode ?? "built_in"}
              directAnthropicApiKey={settings?.gateway.apiKeyOverride}
              workspacePath={workspacePath}
              fileTree={fileTree}
              projectContext={projectContext}
              composerDraft={composerDraft}
              onChangeComposerDraft={setComposerDraft}
              selectedModel={selectedModel}
              onChangeModel={handleChangeModel}
              selectedBackend={selectedBackend}
              onChangeBackend={handleChangeBackend}
              permissionMode={permissionMode}
              onChangePermissionMode={handleChangePermissionMode}
              thinkingEffort={thinkingEffort}
              onChangeThinkingEffort={setThinkingEffort}
              enableWebSearch={enableWebSearch}
              onToggleWebSearch={() => setEnableWebSearch((v) => !v)}
              enableCompression={enableCompression}
              onToggleCompression={() => void handleToggleCompression()}
              routingStrategy={routingStrategy}
              onChangeRoutingStrategy={setRoutingStrategy}
              onSendMessage={handleSendMessage}
              onCancelRun={() => void handleCancelRun()}
              onResolvePermission={(id, dec, reason) =>
                void handleResolvePermission(id, dec, reason)
              }
              onForkFromTurn={(tid) => void handleForkFromTurn(tid)}
              onCompactSession={() => void handleCompactSession()}
              onOpenFile={(fp) => void handleOpenFile(fp)}
              onCreateSession={() => void handleCreateSession()}
              onCreateStandaloneChat={() => void handleCreateStandaloneConversation()}
              onOpenProjectFolder={() => void handleCreateProject()}
              onQuickWebSearch={(q) => void handleQuickWebSearch(q)}
              onOpenHubKeys={(provider) => {
                setViewMode("freellm_hub");
                setHubLaunchReq({
                  tab: "providers",
                  addPlatform: provider ?? "",
                  nonce: Date.now(),
                });
              }}
              onOpenSettings={() => setSettingsOpen(true)}
              onNotifyMissingKey={(req) =>
                notify("warning", req.title || "API key required", req.detail)
              }
            />
          </div>

          {terminalOpen && (
            <>
              <div
                onMouseDown={startDrag("y", (d) =>
                  setTerminalHeight((h) => Math.max(120, Math.min(560, h - d))),
                )}
                className="ucc-resize-y h-1 shrink-0 bg-transparent"
              />
              <div
                style={{ height: terminalMax ? "55vh" : `${terminalHeight}px` }}
                className="shrink-0 overflow-hidden"
              >
                <BottomTerminal
                  workspacePath={workspacePath}
                  isOpen={terminalOpen}
                  isMaximized={terminalMax}
                  onToggleMaximize={() => setTerminalMax((v) => !v)}
                  onClose={() => setTerminalOpen(false)}
                  theme={theme}
                  themePreset={themePreset}
                  onError={(msg) => notify("error", "Terminal Error", msg)}
                />
              </div>
            </>
          )}
        </div>

        {/* Right Power Inspector */}
        {inspectorOpen && (
          <>
            <div
              onMouseDown={startDrag("x", (d) =>
                setInspectorWidth((w) => Math.max(260, Math.min(580, w - d))),
              )}
              className="ucc-resize-x w-1 shrink-0 bg-transparent"
            />
            <div style={{ width: `${inspectorWidth}px` }} className="shrink-0 overflow-hidden">
              <RightInspector
                activeTab={inspectorTab}
                onChangeTab={setInspectorTab}
                workspacePath={workspacePath}
                sessionId={activeSession?.id ?? null}
                activeModel={selectedModel}
                theme={theme}
                fontSize={settings?.fontSize ?? 13}
                checkpoints={checkpoints}
                previewFile={previewFile}
                previewDiagnostics={previewDiagnostics}
                onChangePreviewContent={(content) =>
                  setPreviewFile((prev) =>
                    prev
                      ? { ...prev, content, isDirty: content !== prev.originalContent }
                      : null,
                  )
                }
                onSavePreviewFile={handleSavePreviewFile}
                onClosePreviewFile={() => {
                  setPreviewFile(null);
                  setPreviewDiagnostics([]);
                }}
                onOpenFileAtLine={(fp, line) => void handleOpenFile(fp, line)}
                onMentionFile={handleMentionFile}
                gitDiffPreview={gitDiffPreview}
                onCloseGitDiff={() => setGitDiffPreview(null)}
                onRollbackCheckpoint={handleRollbackCheckpoint}
                bgTasks={bgTasks}
                onBgTasksChange={setBgTasks}
                gatewayHealth={gatewayHealth}
                fccStatus={fccStatus}
                onGatewayHealthChange={setGatewayHealth}
                onFccStatusChange={setFccStatus}
                onLaunchGateway={() => void handleLaunchGateway()}
                onOpenFreeLlmHub={() => setViewMode("freellm_hub")}
                launchingGateway={launchingGateway}
                subagents={subagents}
                subagentActivities={subagentActivities}
                onRefreshSubagents={() => {
                  if (activeSession) {
                    void ipc.listSubagents(activeSession.id).then(setSubagents).catch(() => {});
                  }
                }}
                onInsertPromptSnippet={(snippet) =>
                  setComposerDraft((prev) => `${prev}${prev ? "\n" : ""}${snippet}`)
                }
                hookLogs={hookLogs}
                quickSearchQuery={quickSearchQuery}
                quickSearchResult={quickSearchResult}
                quickSearching={quickSearching}
                onRunWebSearch={handleQuickWebSearch}
                onNotify={notify}
              />
            </div>
          </>
        )}
      </div>
      )}

      {/* Modals */}
      <CommandPalette
        isOpen={paletteOpen}
        onClose={() => setPaletteOpen(false)}
        items={paletteItems}
        onQueryChange={(q) => {
          const trimmed = q.trim();
          if (trimmed.length < 2) {
            setFtsPaletteHits([]);
            return;
          }
          void ipc
            .searchSessions(trimmed, 8)
            .then(setFtsPaletteHits)
            .catch(() => setFtsPaletteHits([]));
        }}
      />

      <SettingsModal
        isOpen={settingsOpen}
        settings={settings}
        cliInfo={cliInfo}
        onClose={() => setSettingsOpen(false)}
        onSave={handleSaveSettings}
        onProbeCli={async () => {
          const info = await ipc.probeClaudeCli();
          setCliInfo(info);
        }}
      />

      {/* Toast Stack */}
      {toasts.length > 0 && (
        <div className="pointer-events-none fixed bottom-4 right-4 z-50 flex w-80 max-w-[90vw] flex-col gap-2">
          {toasts.map((t) => {
            const Icon =
              t.kind === "success"
                ? CheckCircle2
                : t.kind === "error" || t.kind === "warning"
                  ? AlertCircle
                  : Info;
            const cls =
              t.kind === "success"
                ? "border-emerald-500/40 bg-zinc-900/95 text-emerald-200"
                : t.kind === "error"
                  ? "border-rose-500/40 bg-zinc-900/95 text-rose-200"
                  : t.kind === "warning"
                    ? "border-amber-500/40 bg-zinc-900/95 text-amber-200"
                    : "border-sky-500/40 bg-zinc-900/95 text-sky-200";
            return (
              <div
                key={t.id}
                className={`pointer-events-auto flex items-start gap-2 rounded-lg border px-3 py-2 text-xs shadow-[0_12px_32px_rgba(0,0,0,0.22)] ${cls}`}
              >
                <Icon className="mt-0.5 h-3.5 w-3.5 shrink-0" />
                <div className="min-w-0 flex-1">
                  <div className="font-semibold text-white">{t.title}</div>
                  {t.detail && (
                    <div className="mt-0.5 break-words text-[11px] opacity-85">
                      {t.detail}
                    </div>
                  )}
                </div>
                <button
                  type="button"
                  onClick={() => setToasts((prev) => prev.filter((x) => x.id !== t.id))}
                  className="text-zinc-400 hover:text-white"
                >
                  <X className="h-3 w-3" />
                </button>
              </div>
            );
          })}
        </div>
      )}
    </div>
  );
}
