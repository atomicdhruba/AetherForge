import { useEffect, useMemo, useRef, useState } from "react";
import { useVirtualizer } from "@tanstack/react-virtual";
import { getCurrentWindow } from "@tauri-apps/api/window";
import {
  AlertTriangle,
  ArrowUp,
  AtSign,
  Bot,
  Brain,
  Check,
  ChevronDown,
  ChevronRight,
  Cpu,
  Eye,
  FileText,
  FolderOpen,
  GitFork,
  Globe,
  MessageSquarePlus,
  Minimize2,
  Paperclip,
  RotateCcw,
  Route,
  Search,
  Shield,
  ShieldAlert,
  ShieldCheck,
  SlidersHorizontal,
  Square,
  Terminal,
  Wrench,
  X,
  Zap,
} from "lucide-react";
import type {
  AgentBackend,
  ContentBlock,
  FileTreeEntry,
  GatewayMode,
  ImageSource,
  LocalAttachmentPayload,
  ModelInfo,
  PermissionDecision,
  PermissionMode,
  PermissionRequest,
  ProjectContext,
  RoutingStrategy,
  Session,
  SubagentInfo,
  Turn,
} from "../types/ipc";
import type {
  ComposerAttachment,
  HookLogEntry,
  LiveTurnState,
  SubagentActivityEntry,
  ThinkingEffort,
} from "../types/ui";
import {
  BUILTIN_SLASH_COMMANDS,
  PERMISSION_MODE_OPTIONS,
  THINKING_EFFORT_OPTIONS,
  flattenFileTree,
  formatBytes,
  formatDuration,
  formatTokens,
  getModelKeyRequirement,
  randomId,
  riskBadgeMeta,
  toRelativePath,
  type ModelKeyRequirement,
} from "../lib/format";
import {
  ipc,
  isTauriRuntime,
  pickAttachmentFiles,
} from "../lib/ipc";
import { DiffViewer } from "./DiffViewer";
import { MarkdownRenderer } from "./MarkdownRenderer";
import { ToolCard, WebSearchResultCard } from "./ToolCard";
import { BrandLogo } from "./BrandLogo";

interface AgentCanvasProps {
  session: Session | null;
  turns: Turn[];
  liveTurn: LiveTurnState | null;
  isRunning: boolean;
  pendingPermission: PermissionRequest | null;
  subagents: SubagentInfo[];
  subagentActivities: Record<string, SubagentActivityEntry[]>;
  recentHookLogs: HookLogEntry[];
  compacting: boolean;
  models: ModelInfo[];
  gatewayMode?: GatewayMode;
  directAnthropicApiKey?: string;
  workspacePath: string;
  fileTree: FileTreeEntry[];
  projectContext: ProjectContext | null;
  // Composer controlled external insertion
  composerDraft: string;
  onChangeComposerDraft: (val: string) => void;
  selectedModel: string;
  onChangeModel: (model: string) => void;
  selectedBackend: AgentBackend;
  onChangeBackend: (backend: AgentBackend) => void;
  permissionMode: PermissionMode;
  onChangePermissionMode: (mode: PermissionMode) => void;
  thinkingEffort: ThinkingEffort;
  onChangeThinkingEffort: (effort: ThinkingEffort) => void;
  enableWebSearch: boolean;
  onToggleWebSearch: () => void;
  enableCompression: boolean;
  onToggleCompression: () => void;
  routingStrategy?: RoutingStrategy;
  onChangeRoutingStrategy: (strategy?: RoutingStrategy) => void;
  // Actions
  onSendMessage: (content: ContentBlock[], rawText: string) => Promise<void>;
  onCancelRun: () => void;
  onResolvePermission: (
    requestId: string,
    decision: PermissionDecision,
    reason?: string,
  ) => void;
  onForkFromTurn: (turnId: string) => void;
  onCompactSession: () => void;
  onOpenFile: (path: string) => void;
  onCreateSession: () => void;
  onCreateStandaloneChat?: () => void;
  onOpenProjectFolder?: () => void;
  onQuickWebSearch: (query: string) => void;
  onOpenHubKeys?: (provider?: string) => void;
  onOpenSettings?: () => void;
  onNotifyMissingKey?: (req: ModelKeyRequirement) => void;
}

const WORKSPACE_STARTER_PROMPTS = [
  {
    title: "Explore Architecture",
    prompt: "Explore this workspace and give me a concise map of the architecture, key modules, and entrypoints.",
  },
  {
    title: "Review Git Changes",
    prompt: "Inspect the current git status and diff, and flag any bugs, edge cases, or improvements.",
  },
  {
    title: "Run Tests & Fix",
    prompt: "Identify the test/build commands for this project, run them, and help diagnose any issues.",
  },
  {
    title: "Refactor & Polish",
    prompt: "Audit the most complex module in this repo for readability, modularity, and safety improvements.",
  },
];

const GENERAL_STARTER_PROMPTS = [
  {
    title: "Explain a Concept",
    prompt: "Explain how modern LLM tool-calling works step by step with a clear analogy.",
  },
  {
    title: "Draft & Edit",
    prompt: "Help me write a crisp, persuasive message explaining our product update to users.",
  },
  {
    title: "Research the Web",
    prompt: "Search the web for the latest developments in open-weight coding models and summarize the top takeaways.",
  },
  {
    title: "Brainstorm & Plan",
    prompt: "Help me break down a new side project idea into a practical weekend MVP plan.",
  },
];

export function AgentCanvas(props: AgentCanvasProps) {
  const {
    session,
    turns,
    liveTurn,
    isRunning,
    pendingPermission,
    subagents,
    subagentActivities,
    recentHookLogs,
    compacting,
    onForkFromTurn,
    onCompactSession,
    onOpenFile,
  } = props;

  const scrollRef = useRef<HTMLDivElement>(null);
  const [autoScroll, setAutoScroll] = useState(true);

  useEffect(() => {
    if (!autoScroll || !scrollRef.current) return;
    scrollRef.current.scrollTop = scrollRef.current.scrollHeight;
  }, [turns.length, liveTurn, pendingPermission, autoScroll]);

  const handleScroll = () => {
    const el = scrollRef.current;
    if (!el) return;
    const distFromBottom = el.scrollHeight - el.scrollTop - el.clientHeight;
    setAutoScroll(distFromBottom < 120);
  };

  // Map toolUseId -> subagent for rich inline Agent cards
  const subagentByToolUse = useMemo(() => {
    const map = new Map<string, SubagentInfo>();
    for (const sa of subagents) {
      if (sa.toolUseId) map.set(sa.toolUseId, sa);
    }
    return map;
  }, [subagents]);

  // Extract latest stream metadata headers for the header bar
  const latestMeta = liveTurn?.meta;

  const virtualizer = useVirtualizer({
    count: turns.length,
    getScrollElement: () => scrollRef.current,
    estimateSize: () => 180,
    overscan: 6,
  });
  const useVirtual = turns.length > 35;

  return (
    <section className="flex h-full min-w-0 flex-1 flex-col overflow-hidden bg-white dark:bg-zinc-950">
      {/* Stream Header Bar */}
      <div className="flex h-9 shrink-0 items-center justify-between gap-2 border-b border-slate-200 bg-slate-50/80 px-3 text-xs dark:border-zinc-800 dark:bg-zinc-900/40">
        <div className="flex min-w-0 items-center gap-2">
          <span className="truncate font-semibold text-slate-900 dark:text-zinc-100">
            {session ? session.title : "New Conversation"}
          </span>
          {session && !session.workspacePath && (
            <span className="shrink-0 rounded border border-slate-200 bg-slate-100 px-1.5 py-0.5 text-[10px] font-medium text-slate-500 dark:border-zinc-700 dark:bg-zinc-800 dark:text-zinc-400">
              No folder
            </span>
          )}
          {session?.parentSessionId && (
            <span className="inline-flex items-center gap-1 rounded bg-violet-500/15 px-1.5 py-0.5 text-[10px] font-medium text-violet-600 dark:text-violet-300">
              <GitFork className="h-2.5 w-2.5" />
              <span>forked</span>
            </span>
          )}
          {latestMeta?.routedVia && (
            <span className="hidden items-center gap-1 rounded border border-emerald-500/30 bg-emerald-500/10 px-1.5 py-0.5 font-mono text-[10px] text-emerald-600 sm:inline-flex dark:text-emerald-300">
              via {latestMeta.routedVia}
            </span>
          )}
          {latestMeta?.routingStrategy && (
            <span className="hidden rounded border border-slate-200 bg-white px-1.5 py-0.5 font-mono text-[10px] text-slate-500 md:inline dark:border-zinc-700 dark:bg-zinc-900 dark:text-zinc-400">
              {latestMeta.routingStrategy}
            </span>
          )}
          {latestMeta?.compression && (
            <span className="hidden rounded border border-sky-500/30 bg-sky-500/10 px-1.5 py-0.5 font-mono text-[10px] text-sky-600 lg:inline dark:text-sky-300">
              cmp: {latestMeta.compression}
            </span>
          )}
          {latestMeta?.fallbackTrail && (
            <span
              className="hidden max-w-[140px] truncate rounded border border-amber-500/30 bg-amber-500/10 px-1.5 py-0.5 font-mono text-[10px] text-amber-600 xl:inline dark:text-amber-300"
              title={`Fallback trail: ${latestMeta.fallbackTrail}`}
            >
              ↳ {latestMeta.fallbackTrail}
            </span>
          )}
        </div>

        <div className="flex shrink-0 items-center gap-1.5">
          {compacting && (
            <span className="inline-flex items-center gap-1 rounded bg-amber-500/15 px-2 py-0.5 text-[10px] text-amber-500">
              <Minimize2 className="h-3 w-3" />
              <span>Compacting…</span>
            </span>
          )}
          {session && (
            <>
              <button
                type="button"
                onClick={onCompactSession}
                disabled={compacting || turns.length === 0}
                className="inline-flex items-center gap-1 rounded border border-slate-200 bg-white px-2 py-0.5 text-[10.5px] text-slate-600 transition hover:border-amber-500/40 hover:text-amber-500 disabled:opacity-40 dark:border-zinc-700 dark:bg-zinc-900 dark:text-zinc-300"
                title="Compact session history"
              >
                <Minimize2 className="h-3 w-3" />
                <span className="hidden sm:inline">Compact</span>
              </button>
              <button
                type="button"
                onClick={() => {
                  const last = turns[turns.length - 1];
                  if (last) onForkFromTurn(last.id);
                }}
                disabled={turns.length === 0}
                className="inline-flex items-center gap-1 rounded border border-slate-200 bg-white px-2 py-0.5 text-[10.5px] text-slate-600 transition hover:border-violet-500/40 hover:text-violet-400 disabled:opacity-40 dark:border-zinc-700 dark:bg-zinc-900 dark:text-zinc-300"
                title="Fork session from latest turn"
              >
                <GitFork className="h-3 w-3" />
                <span className="hidden sm:inline">Fork</span>
              </button>
            </>
          )}
        </div>
      </div>

      {/* Scrollable Turn Stream */}
      <div
        ref={scrollRef}
        onScroll={handleScroll}
        className="min-h-0 flex-1 overflow-y-auto px-4 py-5"
        style={{ fontSize: "var(--ucc-font-size, 13px)" }}
      >
        <div className="mx-auto flex max-w-4xl flex-col gap-4">
          {turns.length === 0 && !liveTurn && (
            <div className="flex flex-col items-center justify-center gap-5 py-10 text-center">
              <BrandLogo size={52} />
              <div className="max-w-md space-y-1">
                <h1 className="text-lg font-semibold tracking-tight text-slate-900 dark:text-zinc-50">
                  AetherForge
                </h1>
                <p className="text-[13px] text-slate-500 dark:text-zinc-400">
                  Local AI workspace with built-in multi-provider routing and code tools
                </p>
              </div>
              {!session && !props.workspacePath && (
                <div className="flex flex-wrap items-center justify-center gap-2">
                  {props.onOpenProjectFolder && (
                    <button
                      type="button"
                      onClick={props.onOpenProjectFolder}
                      className="af-btn-accent inline-flex h-8 items-center gap-1.5 rounded-lg px-3.5 py-1.5 text-xs font-semibold shadow-sm transition-[filter,transform] hover:brightness-105 active:scale-[0.98]"
                    >
                      <FolderOpen className="h-3.5 w-3.5" />
                      <span>Open Project Folder</span>
                    </button>
                  )}
                  {props.onCreateStandaloneChat && (
                    <button
                      type="button"
                      onClick={props.onCreateStandaloneChat}
                      className="inline-flex h-8 items-center gap-1.5 rounded-lg border border-slate-200 bg-white px-3.5 py-1.5 text-xs font-medium text-slate-700 transition-colors hover:border-slate-300 hover:bg-slate-50 dark:border-zinc-700/90 dark:bg-zinc-900 dark:text-zinc-200 dark:hover:border-zinc-600 dark:hover:bg-zinc-800"
                    >
                      <MessageSquarePlus className="h-3.5 w-3.5" />
                      <span>New Chat (No Folder)</span>
                    </button>
                  )}
                </div>
              )}
              <div className="grid w-full max-w-2xl grid-cols-1 divide-y divide-slate-200 overflow-hidden rounded-lg border border-slate-200 sm:grid-cols-2 sm:divide-y-0 dark:divide-zinc-800 dark:border-zinc-800">
                {(props.workspacePath ? WORKSPACE_STARTER_PROMPTS : GENERAL_STARTER_PROMPTS).map(
                  (sp, idx) => (
                    <button
                      key={sp.title}
                      type="button"
                      onClick={() => props.onChangeComposerDraft(sp.prompt)}
                      className={`group px-3.5 py-3 text-left transition-colors hover:bg-slate-50 dark:hover:bg-zinc-900/70 ${
                        idx % 2 === 1 ? "sm:border-l sm:border-slate-200 dark:sm:border-zinc-800" : ""
                      } ${idx >= 2 ? "sm:border-t sm:border-slate-200 dark:sm:border-zinc-800" : ""}`}
                    >
                      <div className="text-xs font-medium text-slate-800 group-hover:text-[var(--af-accent)] dark:text-zinc-100">
                        {sp.title}
                      </div>
                      <p className="mt-0.5 line-clamp-1 text-[11.5px] text-slate-500 dark:text-zinc-400">
                        {sp.prompt}
                      </p>
                    </button>
                  ),
                )}
              </div>
            </div>
          )}

          {/* Committed Turns (virtualized when > 35 turns) */}
          {useVirtual ? (
            <div
              className="relative w-full"
              style={{ height: `${virtualizer.getTotalSize()}px` }}
            >
              {virtualizer.getVirtualItems().map((vRow) => {
                const turn = turns[vRow.index];
                if (!turn) return null;
                return (
                  <div
                    key={turn.id}
                    data-index={vRow.index}
                    ref={virtualizer.measureElement}
                    className="absolute left-0 top-0 w-full pb-4"
                    style={{ transform: `translateY(${vRow.start}px)` }}
                  >
                    <TurnView
                      turn={turn}
                      subagentByToolUse={subagentByToolUse}
                      subagentActivities={subagentActivities}
                      onFork={() => onForkFromTurn(turn.id)}
                      onOpenFile={onOpenFile}
                    />
                  </div>
                );
              })}
            </div>
          ) : (
            turns.map((turn) => (
              <TurnView
                key={turn.id}
                turn={turn}
                subagentByToolUse={subagentByToolUse}
                subagentActivities={subagentActivities}
                onFork={() => onForkFromTurn(turn.id)}
                onOpenFile={onOpenFile}
              />
            ))
          )}

          {/* Live Streaming Turn */}
          {liveTurn && (
            <LiveTurnView
              liveTurn={liveTurn}
              subagentByToolUse={subagentByToolUse}
              subagentActivities={subagentActivities}
              onOpenFile={onOpenFile}
            />
          )}

          {/* Subtle recent hook execution strip */}
          {recentHookLogs.length > 0 && isRunning && (
            <div className="flex flex-wrap items-center gap-1.5 px-1">
              {recentHookLogs.slice(-3).map((hl) => (
                <span
                  key={hl.id}
                  className={`inline-flex items-center gap-1 rounded border px-1.5 py-0.5 font-mono text-[10px] ${
                    hl.result.blocked
                      ? "border-rose-500/40 bg-rose-500/10 text-rose-400"
                      : "border-slate-200 bg-slate-100 text-slate-500 dark:border-zinc-800 dark:bg-zinc-900 dark:text-zinc-400"
                  }`}
                >
                  <Zap className="h-2.5 w-2.5" />
                  <span>
                    {hl.result.event} ({hl.result.exitCode}, {hl.result.durationMs}ms)
                  </span>
                </span>
              ))}
            </div>
          )}
        </div>
      </div>

      {/* Interactive Permission Approval Banner */}
      {pendingPermission && (
        <PermissionBanner
          request={pendingPermission}
          onResolve={props.onResolvePermission}
        />
      )}

      {/* Power Composer */}
      <PowerComposer {...props} />
    </section>
  );
}

// ============================================================================
// Turn Renderer
// ============================================================================

function ThinkingBlock({
  thinking,
  isStreaming = false,
  startedAt,
}: {
  thinking: string;
  isStreaming?: boolean;
  startedAt?: number;
}) {
  const [open, setOpen] = useState(isStreaming);
  const [elapsedMs, setElapsedMs] = useState(0);

  useEffect(() => {
    if (!isStreaming || !startedAt) return;
    const id = setInterval(() => setElapsedMs(Date.now() - startedAt), 200);
    return () => clearInterval(id);
  }, [isStreaming, startedAt]);

  return (
    <div className="overflow-hidden rounded-lg border border-violet-500/25 bg-violet-500/5">
      <button
        type="button"
        onClick={() => setOpen((v) => !v)}
        className="flex w-full items-center gap-2 px-3 py-1.5 text-left text-[11.5px] text-violet-700 hover:bg-violet-500/10 dark:text-violet-300"
      >
        {open ? <ChevronDown className="h-3.5 w-3.5" /> : <ChevronRight className="h-3.5 w-3.5" />}
        <Brain className="h-3.5 w-3.5" />
        <span className="font-medium">
          {isStreaming ? "Thinking…" : "Thought process"}
        </span>
        {isStreaming && startedAt && (
          <span className="ml-auto font-mono text-[10px] tabular-nums opacity-80">
            {formatDuration(elapsedMs)}
          </span>
        )}
      </button>
      {open && (
        <div className="max-h-72 overflow-y-auto border-t border-violet-500/20 px-3 py-2 font-mono text-[11.5px] leading-relaxed whitespace-pre-wrap text-slate-600 dark:text-zinc-300">
          {thinking}
        </div>
      )}
    </div>
  );
}

function TurnView({
  turn,
  subagentByToolUse,
  subagentActivities,
  onFork,
  onOpenFile,
}: {
  turn: Turn;
  subagentByToolUse: Map<string, SubagentInfo>;
  subagentActivities: Record<string, SubagentActivityEntry[]>;
  onFork: () => void;
  onOpenFile: (path: string) => void;
}) {
  // Build lookup of tool results (text + images) by tool_use_id within the turn
  const toolResultMap = useMemo(() => {
    const map = new Map<
      string,
      { output: string; images: ImageSource[]; isError: boolean }
    >();
    for (const block of turn.content) {
      if (block.type === "tool_result") {
        const images: ImageSource[] = [];
        const text =
          typeof block.content === "string"
            ? block.content
            : block.content
                .map((b) => {
                  if (b.type === "text") return b.text;
                  if (b.type === "image") {
                    images.push(b.source);
                    return "";
                  }
                  return JSON.stringify(b);
                })
                .filter(Boolean)
                .join("\n");
        map.set(block.tool_use_id, {
          output: text,
          images,
          isError: Boolean(block.is_error),
        });
      }
    }
    return map;
  }, [turn.content]);

  if (turn.role === "user") {
    // Skip synthetic tool_result-only user messages from cluttering the feed visually
    const nonToolBlocks = turn.content.filter((b) => b.type !== "tool_result");
    if (nonToolBlocks.length === 0) return null;

    return (
      <div className="group flex flex-col items-end gap-1">
        <div className="max-w-[85%] space-y-2 rounded-2xl rounded-tr-sm border border-slate-200 bg-slate-100 px-4 py-2.5 text-slate-900 dark:border-zinc-800 dark:bg-zinc-900 dark:text-zinc-100">
          {nonToolBlocks.map((block, idx) => {
            if (block.type === "text") {
              return (
                <div key={idx} className="whitespace-pre-wrap break-words text-[13.5px] leading-relaxed">
                  {block.text}
                </div>
              );
            }
            if (block.type === "image") {
              const src =
                block.source.type === "base64" && block.source.data
                  ? `data:${block.source.media_type || "image/png"};base64,${block.source.data}`
                  : block.source.url;
              return src ? (
                <img
                  key={idx}
                  src={src}
                  alt="attachment"
                  className="max-h-56 rounded-lg border border-slate-200 dark:border-zinc-700"
                />
              ) : null;
            }
            if (block.type === "document") {
              return (
                <div
                  key={idx}
                  className="inline-flex items-center gap-1.5 rounded border border-slate-300 bg-white px-2 py-1 font-mono text-[11px] dark:border-zinc-700 dark:bg-zinc-950"
                >
                  <FileText className="h-3.5 w-3.5 text-amber-400" />
                  <span>{block.title || "Attached document"}</span>
                </div>
              );
            }
            return null;
          })}
        </div>
        <div className="flex items-center gap-2 px-1 text-[10px] text-slate-400 opacity-0 transition group-hover:opacity-100 dark:text-zinc-500">
          {turn.checkpointId && (
            <span className="inline-flex items-center gap-1 font-mono text-emerald-500">
              <RotateCcw className="h-2.5 w-2.5" />
              <span>checkpoint</span>
            </span>
          )}
          <button
            type="button"
            onClick={onFork}
            className="inline-flex items-center gap-1 hover:text-violet-400"
          >
            <GitFork className="h-2.5 w-2.5" />
            <span>Fork here</span>
          </button>
        </div>
      </div>
    );
  }

  // Assistant / System turn
  return (
    <div className="group space-y-2.5">
      <div className="flex items-center justify-between gap-2 px-0.5 text-[11px] text-slate-400 dark:text-zinc-500">
        <div className="flex items-center gap-1.5">
          <Bot className="h-3.5 w-3.5 text-amber-500 dark:text-amber-400" />
          <span className="font-semibold text-slate-700 dark:text-zinc-300">
            {turn.role === "system" ? "System" : "Assistant"}
          </span>
          {turn.model && (
            <span className="rounded bg-slate-100 px-1.5 py-0.5 font-mono text-[10px] dark:bg-zinc-900">
              {turn.model}
            </span>
          )}
          {turn.compacted && (
            <span className="rounded bg-amber-500/15 px-1.5 py-0.5 text-[10px] text-amber-500">
              compacted
            </span>
          )}
        </div>
        <div className="flex items-center gap-2 opacity-0 transition-opacity group-hover:opacity-100">
          {turn.usage && (
            <span className="font-mono text-[10px] tabular-nums">
              {formatTokens(turn.usage.input_tokens)}→{formatTokens(turn.usage.output_tokens)} tok
            </span>
          )}
          <button
            type="button"
            onClick={onFork}
            className="inline-flex items-center gap-1 hover:text-violet-400"
            title="Fork session from this turn"
          >
            <GitFork className="h-3 w-3" />
            <span>Fork here</span>
          </button>
        </div>
      </div>

      <div className="space-y-2.5 pl-5">
        {turn.content.map((block, idx) => {
          if (block.type === "thinking") {
            return <ThinkingBlock key={idx} thinking={block.thinking} />;
          }
          if (block.type === "text") {
            return <MarkdownRenderer key={idx} content={block.text} />;
          }
          if (block.type === "tool_use") {
            const res = toolResultMap.get(block.id);
            const sa = subagentByToolUse.get(block.id);
            return (
              <ToolCard
                key={block.id || idx}
                toolUseId={block.id}
                toolName={block.name}
                input={block.input}
                output={res?.output}
                images={res?.images}
                isError={res?.isError}
                status="completed"
                subagent={sa}
                subagentActivity={sa ? subagentActivities[sa.id] : undefined}
                onOpenFile={onOpenFile}
              />
            );
          }
          if (block.type === "server_tool_use") {
            return (
              <div
                key={block.id || idx}
                className="inline-flex items-center gap-1.5 rounded-md border border-sky-500/30 bg-sky-500/10 px-2.5 py-1 font-mono text-[11px] text-sky-600 dark:text-sky-300"
              >
                <Globe className="h-3 w-3" />
                <span>
                  {block.name}: {String(block.input.query ?? JSON.stringify(block.input))}
                </span>
              </div>
            );
          }
          if (block.type === "web_search_tool_result") {
            return <WebSearchResultCard key={idx} results={block.content} />;
          }
          return null;
        })}
      </div>
    </div>
  );
}

function LiveTurnView({
  liveTurn,
  subagentByToolUse,
  subagentActivities,
  onOpenFile,
}: {
  liveTurn: LiveTurnState;
  subagentByToolUse: Map<string, SubagentInfo>;
  subagentActivities: Record<string, SubagentActivityEntry[]>;
  onOpenFile: (path: string) => void;
}) {
  const renderedToolIds = new Set<string>();

  return (
    <div className="space-y-2.5">
      <div className="flex items-center gap-2 px-0.5 text-[11px] text-slate-400 dark:text-zinc-500">
        <Bot className="h-3.5 w-3.5 text-amber-500 dark:text-amber-400" />
        <span className="font-semibold text-slate-800 dark:text-zinc-200">Assistant</span>
        <span className="rounded bg-slate-100 px-1.5 py-0.5 font-mono text-[10px] dark:bg-zinc-900">
          {liveTurn.model}
        </span>
        <span className="ml-1 inline-flex items-center gap-1 text-[10px] text-amber-500">
          streaming…
        </span>
      </div>

      <div className="space-y-2.5 pl-5">
        {liveTurn.blocks.map((item) => {
          const b = item.block;
          if (b.type === "thinking") {
            return (
              <ThinkingBlock
                key={item.index}
                thinking={b.thinking}
                isStreaming={!item.stoppedAt && liveTurn.isStreaming}
                startedAt={item.startedAt}
              />
            );
          }
          if (b.type === "text") {
            return (
              <MarkdownRenderer
                key={item.index}
                content={b.text}
                streaming={!item.stoppedAt && liveTurn.isStreaming}
              />
            );
          }
          if (b.type === "tool_use") {
            renderedToolIds.add(b.id);
            const liveTool = liveTurn.tools[b.id];
            const sa = subagentByToolUse.get(b.id);
            return (
              <ToolCard
                key={b.id}
                toolUseId={b.id}
                toolName={liveTool?.toolName || b.name}
                input={liveTool?.input || b.input}
                output={liveTool?.output}
                isError={liveTool?.isError}
                durationMs={liveTool?.durationMs}
                diff={liveTool?.diff}
                status={liveTool?.status || "running"}
                subagent={sa}
                subagentActivity={sa ? subagentActivities[sa.id] : undefined}
                onOpenFile={onOpenFile}
              />
            );
          }
          if (b.type === "server_tool_use") {
            return (
              <div
                key={b.id}
                className="inline-flex items-center gap-1.5 rounded-md border border-sky-500/30 bg-sky-500/10 px-2.5 py-1 font-mono text-[11px] text-sky-600 dark:text-sky-300"
              >
                <Globe className="h-3 w-3 animate-spin" />
                <span>
                  {b.name}: {String(b.input.query ?? "")}
                </span>
              </div>
            );
          }
          if (b.type === "web_search_tool_result") {
            return <WebSearchResultCard key={item.index} results={b.content} />;
          }
          return null;
        })}

        {/* Any tool_started events that didn't emit content_block_start */}
        {Object.values(liveTurn.tools)
          .filter((t) => !renderedToolIds.has(t.toolUseId))
          .map((t) => {
            const sa = subagentByToolUse.get(t.toolUseId);
            return (
              <ToolCard
                key={t.toolUseId}
                toolUseId={t.toolUseId}
                toolName={t.toolName}
                input={t.input}
                output={t.output}
                isError={t.isError}
                durationMs={t.durationMs}
                diff={t.diff}
                status={t.status}
                subagent={sa}
                subagentActivity={sa ? subagentActivities[sa.id] : undefined}
                onOpenFile={onOpenFile}
              />
            );
          })}
      </div>
    </div>
  );
}

// ============================================================================
// Interactive Permission Approval Banner
// ============================================================================

function PermissionBanner({
  request,
  onResolve,
}: {
  request: PermissionRequest;
  onResolve: (requestId: string, decision: PermissionDecision, reason?: string) => void;
}) {
  const [denyReason, setDenyReason] = useState("");
  const risk = riskBadgeMeta(request.riskLevel);

  return (
    <div className="shrink-0 border-t border-amber-500/40 bg-amber-50 px-4 py-3 dark:bg-amber-950/40">
      <div className="mx-auto max-w-4xl space-y-2.5">
        <div className="flex flex-wrap items-center gap-2">
          <ShieldAlert className="h-4 w-4 text-amber-400" />
          <span className="text-xs font-semibold text-slate-900 dark:text-zinc-100">
            Permission Required:
          </span>
          <code className="rounded bg-slate-200 px-1.5 py-0.5 font-mono text-[11px] font-semibold text-amber-700 dark:bg-zinc-900 dark:text-amber-300">
            {request.toolName}
          </code>
          <span className={`rounded border px-1.5 py-0.5 font-mono text-[9.5px] font-bold ${risk.className}`}>
            {risk.label}
          </span>
          {request.summary && (
            <span className="min-w-0 flex-1 truncate text-xs text-slate-600 dark:text-zinc-300">
              {request.summary}
            </span>
          )}
        </div>

        {request.previewDiff ? (
          <DiffViewer diff={request.previewDiff} maxHeightClass="max-h-44" compact />
        ) : (
          <pre className="max-h-28 overflow-auto rounded-md border border-slate-200 bg-white/90 p-2 font-mono text-[11px] text-slate-700 dark:border-zinc-800 dark:bg-zinc-950/90 dark:text-zinc-300">
            {JSON.stringify(request.input, null, 2)}
          </pre>
        )}

        <div className="flex flex-wrap items-center gap-2">
          <button
            type="button"
            onClick={() => onResolve(request.id, "allow")}
            className="inline-flex items-center gap-1 rounded-md bg-emerald-500 px-3 py-1 text-xs font-semibold text-zinc-950 hover:bg-emerald-400"
          >
            <ShieldCheck className="h-3.5 w-3.5" />
            <span>Allow Once</span>
          </button>
          <button
            type="button"
            onClick={() => onResolve(request.id, "allow_session")}
            className="rounded-md border border-emerald-500/40 bg-emerald-500/15 px-3 py-1 text-xs font-medium text-emerald-700 hover:bg-emerald-500/25 dark:text-emerald-300"
          >
            Allow Session
          </button>
          <button
            type="button"
            onClick={() => onResolve(request.id, "allow_always")}
            className="rounded-md border border-sky-500/40 bg-sky-500/15 px-3 py-1 text-xs font-medium text-sky-700 hover:bg-sky-500/25 dark:text-sky-300"
            title={request.suggestedRule ? `Rule: ${request.suggestedRule}` : "Save permanent allow rule"}
          >
            Always Allow Rule
          </button>

          <div className="ml-auto flex flex-1 items-center gap-1.5 sm:max-w-xs">
            <input
              type="text"
              value={denyReason}
              onChange={(e) => setDenyReason(e.target.value)}
              placeholder="Optional denial reason…"
              className="min-w-0 flex-1 rounded-md border border-slate-300 bg-white px-2 py-1 text-xs focus:border-rose-500 focus:outline-none dark:border-zinc-700 dark:bg-zinc-950 dark:text-zinc-200"
            />
            <button
              type="button"
              onClick={() => onResolve(request.id, "deny", denyReason.trim() || undefined)}
              className="inline-flex shrink-0 items-center gap-1 rounded-md bg-rose-500/20 px-3 py-1 text-xs font-semibold text-rose-600 ring-1 ring-rose-500/40 hover:bg-rose-500/30 dark:text-rose-300"
            >
              <AlertTriangle className="h-3.5 w-3.5" />
              <span>Deny</span>
            </button>
          </div>
        </div>
      </div>
    </div>
  );
}

// ============================================================================
// Power Composer
// ============================================================================

const MAX_TEXT_ATTACHMENT_BYTES = 512 * 1024;
const MAX_IMAGE_ATTACHMENT_BYTES = 15 * 1024 * 1024;

const IMAGE_EXT_MIME: Record<string, string> = {
  png: "image/png",
  jpg: "image/jpeg",
  jpeg: "image/jpeg",
  webp: "image/webp",
  gif: "image/gif",
  bmp: "image/bmp",
  svg: "image/svg+xml",
  ico: "image/x-icon",
  avif: "image/avif",
};

const STANDARD_IMAGE_MIMES = new Set([
  "image/png",
  "image/jpeg",
  "image/webp",
  "image/gif",
]);

function inferImageMime(name: string, rawMime: string): string | null {
  const mime = (rawMime || "").trim().toLowerCase();
  if (mime.startsWith("image/")) return mime;
  const ext = name.split(".").pop()?.toLowerCase() || "";
  return IMAGE_EXT_MIME[ext] ?? null;
}

async function convertImageToPngIfNeeded(
  dataUrl: string,
  mime: string,
): Promise<{ mediaType: string; base64: string; previewUrl: string }> {
  const fallbackBase64 = dataUrl.split(",")[1] || "";
  if (STANDARD_IMAGE_MIMES.has(mime)) {
    return { mediaType: mime, base64: fallbackBase64, previewUrl: dataUrl };
  }
  try {
    const img = await new Promise<HTMLImageElement>((resolve, reject) => {
      const el = new Image();
      el.onload = () => resolve(el);
      el.onerror = () => reject(new Error("Image decode failed"));
      el.src = dataUrl;
    });
    const w = img.naturalWidth || img.width || 1;
    const h = img.naturalHeight || img.height || 1;
    const canvas = document.createElement("canvas");
    canvas.width = w;
    canvas.height = h;
    const ctx = canvas.getContext("2d");
    if (!ctx) throw new Error("Canvas unavailable");
    ctx.drawImage(img, 0, 0, w, h);
    const pngUrl = canvas.toDataURL("image/png");
    const pngBase64 = pngUrl.split(",")[1] || fallbackBase64;
    return { mediaType: "image/png", base64: pngBase64, previewUrl: pngUrl };
  } catch {
    return { mediaType: mime, base64: fallbackBase64, previewUrl: dataUrl };
  }
}

async function fileToDataUrl(file: File): Promise<string> {
  return new Promise<string>((resolve, reject) => {
    const reader = new FileReader();
    reader.onload = () => resolve(String(reader.result || ""));
    reader.onerror = () => reject(reader.error || new Error("Read failed"));
    reader.readAsDataURL(file);
  });
}

async function filesToComposerAttachments(files: File[]): Promise<ComposerAttachment[]> {
  const loaded: ComposerAttachment[] = [];
  for (const file of files.slice(0, 12)) {
    const name = file.name || "pasted-file";
    const imgMime = inferImageMime(name, file.type);
    if (imgMime && file.size <= MAX_IMAGE_ATTACHMENT_BYTES) {
      const rawUrl = await fileToDataUrl(file);
      const norm = await convertImageToPngIfNeeded(rawUrl, imgMime);
      if (norm.base64) {
        loaded.push({
          id: randomId("att"),
          name:
            norm.mediaType === "image/png" &&
            imgMime !== "image/png" &&
            !name.toLowerCase().endsWith(".png")
              ? `${name.replace(/\.[^.]+$/, "")}.png`
              : name,
          kind: "image",
          mediaType: norm.mediaType,
          data: norm.base64,
          sizeBytes: file.size,
          previewUrl: norm.previewUrl,
        });
        continue;
      }
    }

    const slice = file.slice(0, MAX_TEXT_ATTACHMENT_BYTES);
    const buf = await slice.arrayBuffer();
    const bytes = new Uint8Array(buf);
    const hasNul = bytes.includes(0);
    let text: string | null = null;
    if (!hasNul) {
      try {
        text = new TextDecoder("utf-8", { fatal: true }).decode(bytes);
      } catch {
        text = null;
      }
    }
    if (text !== null) {
      const truncated =
        file.size > MAX_TEXT_ATTACHMENT_BYTES ? "\n...[truncated at 512 KiB]" : "";
      loaded.push({
        id: randomId("att"),
        name,
        kind: "document",
        mediaType: file.type && file.type.startsWith("text/") ? file.type : "text/plain",
        data: `${text}${truncated}`,
        sizeBytes: file.size,
      });
    } else {
      loaded.push({
        id: randomId("att"),
        name,
        kind: "document",
        mediaType: "text/plain",
        data: `[Binary file attached: ${name} (${file.type || "application/octet-stream"}, ${formatBytes(file.size)})]`,
        sizeBytes: file.size,
      });
    }
  }
  return loaded;
}

async function payloadsToComposerAttachments(
  payloads: LocalAttachmentPayload[],
): Promise<ComposerAttachment[]> {
  const loaded: ComposerAttachment[] = [];
  for (const p of payloads) {
    if (p.kind === "image") {
      const mime = (p.mediaType || "image/png").toLowerCase();
      const rawUrl = `data:${mime};base64,${p.data}`;
      const norm = await convertImageToPngIfNeeded(rawUrl, mime);
      loaded.push({
        id: randomId("att"),
        name: p.name,
        kind: "image",
        mediaType: norm.mediaType,
        data: norm.base64,
        sizeBytes: p.sizeBytes,
        previewUrl: norm.previewUrl,
      });
    } else {
      loaded.push({
        id: randomId("att"),
        name: p.name,
        kind: "document",
        mediaType: p.mediaType || "text/plain",
        data: p.data,
        sizeBytes: p.sizeBytes,
      });
    }
  }
  return loaded;
}

type ComposerMenuId = "model" | "permission" | "thinking" | "routing" | null;

interface ComposerPopoverOption<T extends string> {
  value: T;
  label: string;
  description?: string;
  meta?: string;
  dotClass?: string;
}

function ComposerOptionPopover<T extends string>({
  isOpen,
  onToggle,
  ariaLabel,
  title,
  triggerClassName,
  icon,
  label,
  heading,
  options,
  value,
  onSelect,
  align = "left",
  widthClass = "w-60",
}: {
  isOpen: boolean;
  onToggle: () => void;
  ariaLabel: string;
  title?: string;
  triggerClassName: string;
  icon: React.ReactNode;
  label: string;
  heading: string;
  options: ComposerPopoverOption<T>[];
  value: T;
  onSelect: (val: T) => void;
  align?: "left" | "right";
  widthClass?: string;
}) {
  return (
    <div className="relative">
      <button
        type="button"
        onClick={onToggle}
        aria-label={ariaLabel}
        aria-haspopup="listbox"
        aria-expanded={isOpen}
        title={title}
        className={`inline-flex h-7 items-center gap-1.5 rounded-lg px-2 text-[11px] font-medium transition-colors focus:outline-none ${triggerClassName}`}
      >
        {icon}
        <span className="whitespace-nowrap">{label}</span>
        <ChevronDown
          className={`h-3 w-3 shrink-0 opacity-60 transition-transform ${
            isOpen ? "rotate-180" : ""
          }`}
        />
      </button>

      {isOpen && (
        <div
          role="listbox"
          aria-label={heading}
          className={`absolute bottom-full z-50 mb-1.5 max-w-[calc(100vw-2rem)] overflow-hidden rounded-xl border border-slate-200 bg-white p-1 shadow-[0_12px_32px_rgba(15,23,42,0.12)] dark:border-zinc-700 dark:bg-zinc-900 dark:shadow-[0_12px_32px_rgba(0,0,0,0.35)] ${widthClass} ${
            align === "right" ? "right-0" : "left-0"
          }`}
        >
          <div className="px-2.5 py-1 text-[11px] font-medium text-slate-500 dark:text-zinc-400">
            {heading}
          </div>
          <div className="space-y-0.5">
            {options.map((opt) => {
              const selected = opt.value === value;
              return (
                <button
                  key={opt.value}
                  type="button"
                  role="option"
                  aria-selected={selected}
                  onClick={() => onSelect(opt.value)}
                  className={`flex w-full items-start gap-2 rounded-lg px-2.5 py-1.5 text-left transition-colors ${
                    selected
                      ? "bg-slate-100 text-slate-900 dark:bg-zinc-800 dark:text-zinc-100"
                      : "text-slate-700 hover:bg-slate-50 dark:text-zinc-300 dark:hover:bg-zinc-800/60"
                  }`}
                >
                  {opt.dotClass && (
                    <span
                      className={`mt-1.5 h-1.5 w-1.5 shrink-0 rounded-full ${opt.dotClass}`}
                    />
                  )}
                  <div className="min-w-0 flex-1">
                    <div className="flex items-center justify-between gap-2">
                      <span className="truncate text-xs font-medium">{opt.label}</span>
                      {opt.meta && (
                        <span className="shrink-0 font-mono text-[10px] tabular-nums text-slate-400 dark:text-zinc-500">
                          {opt.meta}
                        </span>
                      )}
                    </div>
                    {opt.description && (
                      <div className="mt-0.5 text-[10.5px] leading-snug text-slate-500 dark:text-zinc-400">
                        {opt.description}
                      </div>
                    )}
                  </div>
                  <Check
                    className={`mt-0.5 h-3.5 w-3.5 shrink-0 ${
                      selected
                        ? "text-[var(--af-accent)] opacity-100"
                        : "opacity-0"
                    }`}
                  />
                </button>
              );
            })}
          </div>
        </div>
      )}
    </div>
  );
}

const PERMISSION_TRIGGER_META: Record<
  PermissionMode,
  { short: string; className: string; dotClass: string }
> = {
  default: {
    short: "Ask",
    className:
      "text-slate-600 hover:bg-slate-200/70 hover:text-slate-900 dark:text-zinc-300 dark:hover:bg-zinc-800 dark:hover:text-zinc-100",
    dotClass: "bg-slate-400 dark:bg-zinc-500",
  },
  accept_edits: {
    short: "Edits",
    className:
      "bg-sky-500/12 text-sky-700 hover:bg-sky-500/18 dark:bg-sky-500/15 dark:text-sky-300 dark:hover:bg-sky-500/22",
    dotClass: "bg-sky-500 dark:bg-sky-400",
  },
  plan: {
    short: "Plan",
    className:
      "bg-violet-500/12 text-violet-700 hover:bg-violet-500/18 dark:bg-violet-500/15 dark:text-violet-300 dark:hover:bg-violet-500/22",
    dotClass: "bg-violet-500 dark:bg-violet-400",
  },
  auto: {
    short: "Auto",
    className:
      "bg-emerald-500/12 text-emerald-700 hover:bg-emerald-500/18 dark:bg-emerald-500/15 dark:text-emerald-300 dark:hover:bg-emerald-500/22",
    dotClass: "bg-emerald-500 dark:bg-emerald-400",
  },
  bypass_permissions: {
    short: "Bypass",
    className:
      "bg-rose-500/12 text-rose-700 hover:bg-rose-500/18 dark:bg-rose-500/15 dark:text-rose-300 dark:hover:bg-rose-500/22",
    dotClass: "bg-rose-500 dark:bg-rose-400",
  },
};

const THINKING_TRIGGER_META: Record<
  ThinkingEffort,
  { short: string; className: string; dotClass: string; desc: string }
> = {
  off: {
    short: "Think",
    className:
      "text-slate-600 hover:bg-slate-200/70 hover:text-slate-900 dark:text-zinc-300 dark:hover:bg-zinc-800 dark:hover:text-zinc-100",
    dotClass: "bg-slate-400 dark:bg-zinc-500",
    desc: "Fast response without extended reasoning",
  },
  low: {
    short: "Low",
    className:
      "bg-indigo-500/12 text-indigo-700 hover:bg-indigo-500/18 dark:bg-indigo-500/15 dark:text-indigo-300 dark:hover:bg-indigo-500/22",
    dotClass: "bg-indigo-500 dark:bg-indigo-400",
    desc: "Brief reasoning for routine tasks",
  },
  medium: {
    short: "Med",
    className:
      "bg-violet-500/12 text-violet-700 hover:bg-violet-500/18 dark:bg-violet-500/15 dark:text-violet-300 dark:hover:bg-violet-500/22",
    dotClass: "bg-violet-500 dark:bg-violet-400",
    desc: "Balanced depth for coding and analysis",
  },
  high: {
    short: "High",
    className:
      "bg-fuchsia-500/12 text-fuchsia-700 hover:bg-fuchsia-500/18 dark:bg-fuchsia-500/15 dark:text-fuchsia-300 dark:hover:bg-fuchsia-500/22",
    dotClass: "bg-fuchsia-500 dark:bg-fuchsia-400",
    desc: "Deep reasoning for complex architecture",
  },
  max: {
    short: "Max",
    className:
      "bg-fuchsia-500/16 text-fuchsia-700 hover:bg-fuchsia-500/24 dark:bg-fuchsia-500/20 dark:text-fuchsia-300 dark:hover:bg-fuchsia-500/28",
    dotClass: "bg-fuchsia-600 dark:bg-fuchsia-300",
    desc: "Maximum reasoning budget",
  },
};

type RoutingMenuValue = "smart" | RoutingStrategy;

const ROUTING_POPOVER_OPTIONS: ComposerPopoverOption<RoutingMenuValue>[] = [
  {
    value: "smart",
    label: "Smart",
    description: "Use workspace default routing policy",
    dotClass: "bg-indigo-500 dark:bg-indigo-400",
  },
  {
    value: "priority",
    label: "Priority",
    description: "Follow configured provider priority order",
    dotClass: "bg-sky-500 dark:bg-sky-400",
  },
  {
    value: "balanced",
    label: "Balanced",
    description: "Balance latency, quality, and quota",
    dotClass: "bg-teal-500 dark:bg-teal-400",
  },
  {
    value: "speed",
    label: "Speed",
    description: "Prefer lowest time-to-first-token",
    dotClass: "bg-cyan-500 dark:bg-cyan-400",
  },
  {
    value: "quality",
    label: "Quality",
    description: "Prefer strongest available reasoning model",
    dotClass: "bg-violet-500 dark:bg-violet-400",
  },
  {
    value: "cost",
    label: "Cost",
    description: "Prefer free-tier and lowest-cost routes",
    dotClass: "bg-emerald-500 dark:bg-emerald-400",
  },
  {
    value: "custom",
    label: "Custom",
    description: "Use custom gateway routing rules",
    dotClass: "bg-rose-500 dark:bg-rose-400",
  },
];

const ROUTING_TRIGGER_CLASS: Record<RoutingMenuValue, string> = {
  smart:
    "text-indigo-700 hover:bg-indigo-500/12 dark:text-indigo-300 dark:hover:bg-indigo-500/15",
  priority:
    "bg-sky-500/12 text-sky-700 hover:bg-sky-500/18 dark:bg-sky-500/15 dark:text-sky-300 dark:hover:bg-sky-500/22",
  balanced:
    "bg-teal-500/12 text-teal-700 hover:bg-teal-500/18 dark:bg-teal-500/15 dark:text-teal-300 dark:hover:bg-teal-500/22",
  speed:
    "bg-cyan-500/12 text-cyan-700 hover:bg-cyan-500/18 dark:bg-cyan-500/15 dark:text-cyan-300 dark:hover:bg-cyan-500/22",
  quality:
    "bg-violet-500/12 text-violet-700 hover:bg-violet-500/18 dark:bg-violet-500/15 dark:text-violet-300 dark:hover:bg-violet-500/22",
  cost:
    "bg-emerald-500/12 text-emerald-700 hover:bg-emerald-500/18 dark:bg-emerald-500/15 dark:text-emerald-300 dark:hover:bg-emerald-500/22",
  custom:
    "bg-rose-500/12 text-rose-700 hover:bg-rose-500/18 dark:bg-rose-500/15 dark:text-rose-300 dark:hover:bg-rose-500/22",
};

function PowerComposer({
  composerDraft,
  onChangeComposerDraft,
  selectedModel,
  onChangeModel,
  selectedBackend,
  onChangeBackend,
  permissionMode,
  onChangePermissionMode,
  thinkingEffort,
  onChangeThinkingEffort,
  enableWebSearch,
  onToggleWebSearch,
  enableCompression,
  onToggleCompression,
  routingStrategy,
  onChangeRoutingStrategy,
  models,
  gatewayMode = "built_in",
  directAnthropicApiKey,
  workspacePath,
  fileTree,
  projectContext,
  isRunning,
  onSendMessage,
  onCancelRun,
  onCompactSession,
  onQuickWebSearch,
  onOpenHubKeys,
  onOpenSettings,
  onNotifyMissingKey,
}: AgentCanvasProps) {
  const [attachments, setAttachments] = useState<ComposerAttachment[]>([]);
  const [openMenu, setOpenMenu] = useState<ComposerMenuId>(null);
  const [modelQuery, setModelQuery] = useState("");
  const [showUnkeyedModels, setShowUnkeyedModels] = useState(false);
  const [collapsedModelGroups, setCollapsedModelGroups] = useState<Record<string, boolean>>({});
  const [isDragOver, setIsDragOver] = useState(false);
  const [missingKeyPulse, setMissingKeyPulse] = useState(false);
  const [autocompleteIdx, setAutocompleteIdx] = useState(0);
  const [dismissedDraft, setDismissedDraft] = useState<string | null>(null);
  const textareaRef = useRef<HTMLTextAreaElement>(null);
  const toolbarRef = useRef<HTMLDivElement>(null);

  useEffect(() => {
    if (!openMenu) return;
    const onMouseDown = (e: MouseEvent) => {
      if (toolbarRef.current && !toolbarRef.current.contains(e.target as Node)) {
        setOpenMenu(null);
      }
    };
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        e.preventDefault();
        setOpenMenu(null);
      }
    };
    document.addEventListener("mousedown", onMouseDown);
    document.addEventListener("keydown", onKeyDown);
    return () => {
      document.removeEventListener("mousedown", onMouseDown);
      document.removeEventListener("keydown", onKeyDown);
    };
  }, [openMenu]);

  // Listen for native OS file drops via Tauri v2 window drag-drop events
  useEffect(() => {
    if (!isTauriRuntime()) return;
    let alive = true;
    let unlisten: (() => void) | undefined;
    void getCurrentWindow()
      .onDragDropEvent((event) => {
        if (!alive) return;
        const p = event.payload;
        if (p.type === "enter" || p.type === "over") {
          setIsDragOver(true);
        } else if (p.type === "leave") {
          setIsDragOver(false);
        } else if (p.type === "drop") {
          setIsDragOver(false);
          if (p.paths && p.paths.length > 0) {
            void ipc
              .readLocalAttachmentPaths(p.paths)
              .then(payloadsToComposerAttachments)
              .then((items) => {
                if (items.length > 0) {
                  setAttachments((prev) => [...prev, ...items]);
                  textareaRef.current?.focus();
                }
              })
              .catch(() => {});
          }
        }
      })
      .then((fn) => {
        if (alive) unlisten = fn;
        else fn();
      })
      .catch(() => {});
    return () => {
      alive = false;
      unlisten?.();
    };
  }, []);

  // Auto-resize textarea
  useEffect(() => {
    const el = textareaRef.current;
    if (!el) return;
    el.style.height = "auto";
    el.style.height = `${Math.min(220, Math.max(52, el.scrollHeight))}px`;
  }, [composerDraft]);

  const flatFiles = useMemo(() => flattenFileTree(fileTree), [fileTree]);

  // Detect `/` slash command or `@` file autocomplete trigger
  const slashMatch = composerDraft.match(/^\/([^\s]*)$/);
  const mentionMatch = composerDraft.match(/(?:^|\s)@([^\s]*)$/);
  const isDismissed = dismissedDraft !== null && dismissedDraft === composerDraft;

  const autocompleteItems = useMemo(() => {
    if (isDismissed) return [];
    if (slashMatch) {
      const q = slashMatch[1].toLowerCase();
      const custom = (projectContext?.commands ?? []).map((c) => ({
        id: `cmd-${c.name}`,
        label: `/${c.name}`,
        desc: c.description,
        insert: c.template || `/${c.name} `,
        kind: "cmd" as const,
      }));
      const builtins = BUILTIN_SLASH_COMMANDS.map((c) => ({
        id: `bi-${c.name}`,
        label: `/${c.name}`,
        desc: c.description,
        insert: c.template,
        kind: "builtin" as const,
      }));
      return [...custom, ...builtins].filter(
        (i) => i.label.toLowerCase().includes(q) || i.desc.toLowerCase().includes(q),
      );
    }
    if (mentionMatch) {
      const q = mentionMatch[1].toLowerCase();
      return flatFiles
        .map((f) => {
          const rel = toRelativePath(f.path, workspacePath).replace(/\\/g, "/");
          return {
            id: f.path,
            label: `@${rel}`,
            desc: formatBytes(f.size),
            insert: `@${rel} `,
            kind: "file" as const,
          };
        })
        .filter((i) => i.label.toLowerCase().includes(q))
        .slice(0, 14);
    }
    return [];
  }, [isDismissed, slashMatch, mentionMatch, projectContext, flatFiles, workspacePath]);

  const applyAutocomplete = (item: (typeof autocompleteItems)[number]) => {
    if (slashMatch) {
      if (item.label === "/compact") {
        onChangeComposerDraft("");
        onCompactSession();
        return;
      }
      if (item.label === "/help") {
        onChangeComposerDraft("");
        void onSendMessage([], "/help");
        return;
      }
      onChangeComposerDraft(item.insert);
    } else if (mentionMatch) {
      const next = composerDraft.replace(/@([^\s]*)$/, item.insert);
      onChangeComposerDraft(next);
    }
    textareaRef.current?.focus();
  };

  const handleAttach = async () => {
    const files = await pickAttachmentFiles();
    if (!files || files.length === 0) return;
    const loaded = await filesToComposerAttachments(files);
    if (loaded.length > 0) {
      setAttachments((prev) => [...prev, ...loaded]);
      textareaRef.current?.focus();
    }
  };

  const handlePaste = async (e: React.ClipboardEvent<HTMLDivElement>) => {
    const cd = e.clipboardData;
    const plainText = cd?.getData("text/plain") ?? "";

    // Collect deduplicated File objects from clipboardData.files and .items
    const seen = new Set<string>();
    const clipboardFiles: File[] = [];
    const addFile = (f: File | null | undefined) => {
      if (!f) return;
      const key = `${f.name}:${f.size}:${f.type}:${f.lastModified}`;
      if (seen.has(key)) return;
      seen.add(key);
      clipboardFiles.push(f);
    };
    if (cd?.files) {
      for (const f of Array.from(cd.files)) addFile(f);
    }
    if (cd?.items) {
      for (const item of Array.from(cd.items)) {
        if (item.kind === "file") addFile(item.getAsFile());
      }
    }

    if (clipboardFiles.length > 0) {
      if (!plainText) e.preventDefault();
      const loaded = await filesToComposerAttachments(clipboardFiles);
      if (loaded.length > 0) {
        setAttachments((prev) => [...prev, ...loaded]);
        textareaRef.current?.focus();
      }
      return;
    }

    // No web File objects and no plain text: fall back to native Win32 clipboard (CF_HDROP / PNG / CF_DIB)
    if (!plainText) {
      e.preventDefault();
      let loaded: ComposerAttachment[] = [];
      if (isTauriRuntime()) {
        try {
          const payloads = await ipc.readClipboardAttachments();
          loaded = await payloadsToComposerAttachments(payloads);
        } catch {
          loaded = [];
        }
      } else if (navigator.clipboard?.read) {
        try {
          const items = await navigator.clipboard.read();
          const browserFiles: File[] = [];
          for (const item of items) {
            const imgType = item.types.find((t) => t.startsWith("image/"));
            if (imgType) {
              const blob = await item.getType(imgType);
              const ext = imgType.split("/")[1]?.replace("jpeg", "jpg") || "png";
              browserFiles.push(
                new File([blob], `pasted-image.${ext}`, { type: imgType }),
              );
            }
          }
          if (browserFiles.length > 0) {
            loaded = await filesToComposerAttachments(browserFiles);
          }
        } catch {
          loaded = [];
        }
      }
      if (loaded.length > 0) {
        setAttachments((prev) => [...prev, ...loaded]);
        textareaRef.current?.focus();
      }
    }
  };

  const handleDragOver = (e: React.DragEvent<HTMLDivElement>) => {
    if (e.dataTransfer?.types?.includes("Files")) {
      e.preventDefault();
      e.dataTransfer.dropEffect = "copy";
      setIsDragOver(true);
    }
  };

  const handleDragLeave = (e: React.DragEvent<HTMLDivElement>) => {
    if (!e.currentTarget.contains(e.relatedTarget as Node | null)) {
      setIsDragOver(false);
    }
  };

  const handleDrop = async (e: React.DragEvent<HTMLDivElement>) => {
    if (!e.dataTransfer?.files || e.dataTransfer.files.length === 0) {
      setIsDragOver(false);
      return;
    }
    e.preventDefault();
    setIsDragOver(false);
    const loaded = await filesToComposerAttachments(Array.from(e.dataTransfer.files));
    if (loaded.length > 0) {
      setAttachments((prev) => [...prev, ...loaded]);
      textareaRef.current?.focus();
    }
  };

  const missingKey = useMemo(
    () =>
      getModelKeyRequirement({
        selectedModel,
        models,
        gatewayMode,
        directAnthropicApiKey,
        backend: selectedBackend,
      }),
    [selectedModel, models, gatewayMode, directAnthropicApiKey, selectedBackend],
  );

  const handleSubmit = async () => {
    const text = composerDraft.trim();
    if (!text && attachments.length === 0) return;
    if (text === "/compact") {
      onChangeComposerDraft("");
      onCompactSession();
      return;
    }
    if (text === "/help") {
      onChangeComposerDraft("");
      await onSendMessage([], "/help");
      return;
    }
    if (missingKey.blocked) {
      setMissingKeyPulse(true);
      setTimeout(() => setMissingKeyPulse(false), 900);
      onNotifyMissingKey?.(missingKey);
      return;
    }

    const blocks: ContentBlock[] = [];
    for (const att of attachments) {
      if (att.kind === "image") {
        blocks.push({
          type: "image",
          source: { type: "base64", media_type: att.mediaType, data: att.data },
        });
      } else {
        blocks.push({
          type: "document",
          title: att.name,
          source: { type: "text", media_type: att.mediaType, data: att.data },
        });
      }
    }
    if (text) {
      blocks.push({ type: "text", text });
    }

    onChangeComposerDraft("");
    setAttachments([]);
    await onSendMessage(blocks, text);
  };

  const handleKeyDown = (e: React.KeyboardEvent<HTMLTextAreaElement>) => {
    if (autocompleteItems.length > 0) {
      if (e.key === "ArrowDown") {
        e.preventDefault();
        setAutocompleteIdx((i) => (i + 1) % autocompleteItems.length);
        return;
      }
      if (e.key === "ArrowUp") {
        e.preventDefault();
        setAutocompleteIdx((i) => (i - 1 + autocompleteItems.length) % autocompleteItems.length);
        return;
      }
      if (e.key === "Tab" || (e.key === "Enter" && !e.shiftKey && !e.ctrlKey && !e.metaKey)) {
        e.preventDefault();
        applyAutocomplete(autocompleteItems[autocompleteIdx] || autocompleteItems[0]);
        return;
      }
      if (e.key === "Escape") {
        e.preventDefault();
        setDismissedDraft(composerDraft);
        return;
      }
    }

    if ((e.ctrlKey || e.metaKey) && e.key === "Enter") {
      e.preventDefault();
      if (!isRunning) void handleSubmit();
      return;
    }
    if (e.key === "Enter" && !e.shiftKey) {
      e.preventDefault();
      if (!isRunning) void handleSubmit();
    }
  };

  // Searchable, grouped model picker list (Smart Routing pinned first + ALL ready providers grouped)
  const pinnedModelIds = ["auto", "opus", "sonnet", "haiku", "fusion"];
  const pinnedSubtitle: Record<string, string> = {
    auto: "Smart Router · Auto",
    opus: "Flagship Tier · Quality",
    sonnet: "Balanced Tier · Coding",
    haiku: "Fast Tier · Low Latency",
    fusion: "Fusion Ensemble · Multi-Model",
  };
  const normalizeProviderGroup = (raw?: string): { key: string; label: string; dot: string } => {
    const p = (raw || "").trim().toLowerCase();
    if (p.includes("google") || p.includes("gemini")) return { key: "google", label: "Google Gemini", dot: "#3b82f6" };
    if (p.includes("groq")) return { key: "groq", label: "Groq", dot: "#ef4444" };
    if (p.includes("openrouter")) return { key: "openrouter", label: "OpenRouter", dot: "#10b981" };
    if (p.includes("mistral")) return { key: "mistral", label: "Mistral AI", dot: "#f59e0b" };
    if (p.includes("cloudflare") || p === "cf") return { key: "cloudflare", label: "Cloudflare", dot: "#f97316" };
    if (p.includes("nvidia") || p === "nim") return { key: "nvidia", label: "NVIDIA NIM", dot: "#84cc16" };
    if (p.includes("huggingface") || p === "hf") return { key: "huggingface", label: "Hugging Face", dot: "#eab308" };
    if (p.includes("cohere")) return { key: "cohere", label: "Cohere", dot: "#ec4899" };
    if (p.includes("cerebras")) return { key: "cerebras", label: "Cerebras", dot: "#8b5cf6" };
    if (p.includes("anthropic")) return { key: "anthropic", label: "Anthropic", dot: "#d97706" };
    if (p.includes("openai")) return { key: "openai", label: "OpenAI", dot: "#14b8a6" };
    if (p.includes("ovh")) return { key: "ovh", label: "OVH AI", dot: "#6366f1" };
    if (p.includes("kilo")) return { key: "kilo", label: "Kilo Gateway", dot: "#22c55e" };
    if (p.includes("github")) return { key: "github", label: "GitHub Models", dot: "#06b6d4" };
    if (p.includes("minimax")) return { key: "minimax", label: "MiniMax", dot: "#0ea5e9" };
    if (p.includes("zhipu")) return { key: "zhipu", label: "Zhipu AI", dot: "#a855f7" };
    if (p.includes("moonshot")) return { key: "moonshot", label: "Moonshot", dot: "#38bdf8" };
    if (p.includes("sambanova")) return { key: "sambanova", label: "SambaNova", dot: "#f43f5e" };
    if (p.includes("ollama")) return { key: "ollama", label: "Ollama", dot: "#64748b" };
    const clean = p ? p.replace(/[-_]+/g, " ").replace(/\b\w/g, (c) => c.toUpperCase()) : "Gateway";
    return { key: p || "gateway", label: clean, dot: "#94a3b8" };
  };

  const { groupedModels, hiddenUnkeyedCount, hasModelQuery } = useMemo(() => {
    const q = modelQuery.trim().toLowerCase();
    const map = new Map<string, ModelInfo>();
    for (const m of models) map.set(m.id, m);

    const pinned: ModelInfo[] = pinnedModelIds.map(
      (id) =>
        map.get(id) ?? {
          id,
          displayName: id.toUpperCase(),
          provider: "alias",
          tier: id === "auto" ? "auto" : "pro",
          available: true,
          supportsVision: true,
          supportsTools: true,
          supportsThinking: true,
        },
    );
    const regulars = models.filter((m) => !pinnedModelIds.includes(m.id));
    const isAsyncQueue = (m: ModelInfo) =>
      (m.provider?.toLowerCase() ?? "").includes("aihorde") ||
      m.id.toLowerCase().startsWith("aihorde:");
    const isUnkeyed = (m: ModelInfo) => m.available === false;

    const matchQuery = (m: ModelInfo) =>
      !q ||
      m.id.toLowerCase().includes(q) ||
      m.displayName.toLowerCase().includes(q) ||
      (m.provider?.toLowerCase().includes(q) ?? false) ||
      (pinnedSubtitle[m.id]?.toLowerCase().includes(q) ?? false);

    const unkeyedCount = regulars.filter((m) => isUnkeyed(m) && !isAsyncQueue(m)).length;

    const eligibleRegulars = regulars.filter((m) => {
      if (isAsyncQueue(m) && !q.includes("aihorde")) return false;
      if (isUnkeyed(m) && !showUnkeyedModels) return false;
      return matchQuery(m);
    });

    type ModelGroup = {
      key: string;
      label: string;
      dot: string;
      models: ModelInfo[];
      allUnkeyed: boolean;
      isSmart?: boolean;
    };

    const groups: ModelGroup[] = [];
    const matchingPinned = pinned.filter(matchQuery);
    if (matchingPinned.length > 0) {
      groups.push({
        key: "__smart__",
        label: "Smart Routing",
        dot: "#8b5cf6",
        models: matchingPinned,
        allUnkeyed: false,
        isSmart: true,
      });
    }

    const byProvider = new Map<string, ModelGroup>();
    for (const m of eligibleRegulars) {
      const meta = normalizeProviderGroup(m.provider);
      let grp = byProvider.get(meta.key);
      if (!grp) {
        grp = {
          key: meta.key,
          label: meta.label,
          dot: meta.dot,
          models: [],
          allUnkeyed: true,
        };
        byProvider.set(meta.key, grp);
      }
      if (m.available !== false) grp.allUnkeyed = false;
      grp.models.push(m);
    }

    const sortedProviders = Array.from(byProvider.values()).sort((a, b) => {
      if (a.allUnkeyed !== b.allUnkeyed) return a.allUnkeyed ? 1 : -1;
      return a.label.localeCompare(b.label, undefined, { sensitivity: "base" });
    });
    groups.push(...sortedProviders);

    return {
      groupedModels: groups,
      hiddenUnkeyedCount: unkeyedCount,
      hasModelQuery: Boolean(q),
    };
  }, [models, modelQuery, showUnkeyedModels]);

  const activePermOpt =
    PERMISSION_MODE_OPTIONS.find((p) => p.value === permissionMode) ?? PERMISSION_MODE_OPTIONS[0];
  const permMeta = PERMISSION_TRIGGER_META[permissionMode];
  const thinkMeta = THINKING_TRIGGER_META[thinkingEffort];
  const activeRoutingValue: RoutingMenuValue = routingStrategy ?? "smart";
  const activeRoutingLabel =
    ROUTING_POPOVER_OPTIONS.find((o) => o.value === activeRoutingValue)?.label ?? "Smart";
  const isAutoModel = selectedModel === "auto";
  const permissionOptions: ComposerPopoverOption<PermissionMode>[] = PERMISSION_MODE_OPTIONS.map(
    (opt) => ({
      value: opt.value,
      label: opt.label,
      description: opt.description,
      dotClass: PERMISSION_TRIGGER_META[opt.value].dotClass,
    }),
  );
  const thinkingOptions: ComposerPopoverOption<ThinkingEffort>[] = THINKING_EFFORT_OPTIONS.map(
    (opt) => ({
      value: opt.value,
      label: opt.label,
      description: THINKING_TRIGGER_META[opt.value].desc,
      meta: opt.budgetTokens ? `${Math.round(opt.budgetTokens / 1024)}K` : undefined,
      dotClass: THINKING_TRIGGER_META[opt.value].dotClass,
    }),
  );

  return (
    <div className="relative shrink-0 border-t border-slate-200 bg-slate-50/70 px-3 pb-3 pt-2 dark:border-zinc-800 dark:bg-zinc-950">
      <div className="relative mx-auto max-w-4xl">
        {/* Autocomplete Popup (`/` or `@`) */}
        {autocompleteItems.length > 0 && (
          <div className="absolute bottom-full left-0 z-40 mb-1.5 max-h-60 w-full max-w-lg overflow-y-auto rounded-lg border border-slate-200 bg-white p-1 shadow-[0_12px_32px_rgba(15,23,42,0.12)] dark:border-zinc-700 dark:bg-zinc-900 dark:shadow-[0_12px_32px_rgba(0,0,0,0.35)]">
            {autocompleteItems.map((item, idx) => (
              <button
                key={item.id}
                type="button"
                onClick={() => applyAutocomplete(item)}
                className={`flex w-full items-center justify-between gap-2 rounded-md px-2.5 py-1.5 text-left text-xs ${
                  idx === autocompleteIdx
                    ? "bg-amber-500/20 text-amber-800 dark:text-amber-200"
                    : "text-slate-700 hover:bg-slate-100 dark:text-zinc-200 dark:hover:bg-zinc-800"
                }`}
              >
                <span className="flex min-w-0 items-center gap-1.5 font-mono">
                  {item.kind === "file" ? (
                    <AtSign className="h-3 w-3 shrink-0 text-sky-400" />
                  ) : (
                    <Terminal className="h-3 w-3 shrink-0 text-amber-400" />
                  )}
                  <span className="truncate font-medium">{item.label}</span>
                </span>
                <span className="shrink-0 truncate text-[10.5px] text-slate-400 dark:text-zinc-500">
                  {item.desc}
                </span>
              </button>
            ))}
          </div>
        )}

        {/* Composer Card */}
        <div
          onPaste={(e) => void handlePaste(e)}
          onDragOver={handleDragOver}
          onDragLeave={handleDragLeave}
          onDrop={(e) => void handleDrop(e)}
          className={`af-composer-shell relative rounded-xl border bg-white shadow-sm transition dark:bg-zinc-900/90 ${
            isDragOver
              ? "border-sky-500 ring-2 ring-sky-500/30 dark:border-sky-400"
              : "border-slate-300 dark:border-zinc-700/90"
          }`}
        >
          {isDragOver && (
            <div className="pointer-events-none absolute inset-0 z-30 flex items-center justify-center rounded-xl border-2 border-dashed border-sky-500 bg-sky-500/12">
              <span className="rounded-lg bg-white/95 px-3 py-1.5 text-xs font-semibold text-sky-700 shadow-sm dark:bg-zinc-900/95 dark:text-sky-300">
                Drop images or files to attach
              </span>
            </div>
          )}
          {/* Attachments Preview */}
          {attachments.length > 0 && (
            <div className="flex flex-wrap gap-1.5 border-b border-slate-200 px-3 py-2 dark:border-zinc-800">
              {attachments.map((att) => (
                <div
                  key={att.id}
                  className="inline-flex items-center gap-1.5 rounded-md border border-slate-200 bg-slate-50 px-2 py-1 text-[11px] dark:border-zinc-700 dark:bg-zinc-800"
                >
                  {att.previewUrl ? (
                    <img
                      src={att.previewUrl}
                      alt={att.name}
                      className="h-5 w-5 rounded object-cover"
                    />
                  ) : (
                    <FileText className="h-3.5 w-3.5 text-sky-500 dark:text-sky-400" />
                  )}
                  <span className="max-w-[140px] truncate">{att.name}</span>
                  <span className="text-[10px] text-slate-400">
                    {formatBytes(att.sizeBytes)}
                  </span>
                  <button
                    type="button"
                    aria-label="Remove attachment"
                    title="Remove attachment"
                    onClick={() =>
                      setAttachments((prev) => prev.filter((a) => a.id !== att.id))
                    }
                    className="text-slate-400 hover:text-rose-400"
                  >
                    <X className="h-3 w-3" />
                  </button>
                </div>
              ))}
            </div>
          )}

          {/* Missing API Key Warning Banner */}
          {missingKey.blocked && (
            <div
              role="alert"
              className={`flex flex-wrap items-center justify-between gap-2 border-b border-amber-500/35 bg-amber-500/12 px-3 py-2 text-[11.5px] text-amber-900 transition dark:bg-amber-500/10 dark:text-amber-200 ${
                missingKeyPulse ? "ring-2 ring-inset ring-amber-500/70" : ""
              }`}
            >
              <div className="flex min-w-0 items-center gap-2">
                <AlertTriangle className="h-3.5 w-3.5 shrink-0 text-amber-600 dark:text-amber-400" />
                <div className="min-w-0">
                  <span className="font-semibold">{missingKey.title}</span>
                  <span className="ml-1.5 opacity-85">{missingKey.detail}</span>
                </div>
              </div>
              <div className="flex shrink-0 items-center gap-1.5">
                {missingKey.openSettings ? (
                  <button
                    type="button"
                    onClick={() => onOpenSettings?.()}
                    className="rounded-md bg-amber-600 px-2.5 py-1 text-[11px] font-semibold text-white transition hover:bg-amber-500"
                  >
                    Open Settings
                  </button>
                ) : (
                  <button
                    type="button"
                    onClick={() => onOpenHubKeys?.(missingKey.provider)}
                    className="rounded-md bg-amber-600 px-2.5 py-1 text-[11px] font-semibold text-white transition hover:bg-amber-500"
                  >
                    Add API Key
                  </button>
                )}
                {missingKey.canSwitchToAuto && (
                  <button
                    type="button"
                    onClick={() => onChangeModel("auto")}
                    className="rounded-md border border-amber-600/40 bg-white/80 px-2 py-1 text-[11px] font-medium text-amber-900 transition hover:bg-white dark:border-amber-400/35 dark:bg-zinc-900/80 dark:text-amber-200 dark:hover:bg-zinc-800"
                  >
                    Switch to Auto
                  </button>
                )}
              </div>
            </div>
          )}

          {/* Input Textarea */}
          <textarea
            ref={textareaRef}
            value={composerDraft}
            onChange={(e) => {
              onChangeComposerDraft(e.target.value);
              setDismissedDraft(null);
              setAutocompleteIdx(0);
            }}
            onKeyDown={handleKeyDown}
            rows={2}
            placeholder="Write a message, paste files, or type / for commands"
            className="w-full resize-none bg-transparent px-3.5 pb-1.5 pt-3 text-[13.5px] leading-relaxed text-slate-900 placeholder:text-slate-400 focus:outline-none dark:text-zinc-100 dark:placeholder:text-zinc-500"
          />

          {/* Controls Toolbar */}
          <div
            ref={toolbarRef}
            className="flex flex-wrap items-center justify-between gap-2 px-2 pb-2 pt-1"
          >
            <div className="flex min-w-0 flex-wrap items-center gap-1">
              {/* Cluster 1: Attach, Model Picker, Recessed Engine Switch */}
              <button
                type="button"
                onClick={() => void handleAttach()}
                className="inline-flex h-7 w-7 shrink-0 items-center justify-center rounded-lg text-slate-500 transition-colors hover:bg-indigo-500/10 hover:text-indigo-600 dark:text-zinc-400 dark:hover:bg-indigo-500/15 dark:hover:text-indigo-300"
                title="Attach image or text document"
                aria-label="Attach image or text document"
              >
                <Paperclip className="h-3.5 w-3.5" />
              </button>

              {/* Model Picker */}
              <div className="relative">
                <button
                  type="button"
                  onClick={() =>
                    setOpenMenu((cur) => (cur === "model" ? null : "model"))
                  }
                  aria-haspopup="listbox"
                  aria-expanded={openMenu === "model"}
                  className={`inline-flex h-7 max-w-[180px] items-center gap-1.5 rounded-lg px-2.5 font-mono text-[11px] font-medium transition-colors ${
                    missingKey.blocked
                      ? "bg-amber-500/15 text-amber-800 hover:bg-amber-500/22 dark:bg-amber-500/15 dark:text-amber-200 dark:hover:bg-amber-500/25"
                      : isAutoModel
                        ? "bg-violet-500/12 text-violet-700 hover:bg-violet-500/18 dark:bg-violet-500/15 dark:text-violet-200 dark:hover:bg-violet-500/25"
                        : "bg-sky-500/12 text-sky-700 hover:bg-sky-500/18 dark:bg-sky-500/15 dark:text-sky-200 dark:hover:bg-sky-500/25"
                  }`}
                  title={
                    missingKey.blocked
                      ? missingKey.title
                      : `Model: ${selectedModel} (${models.length} available)`
                  }
                >
                  {missingKey.blocked ? (
                    <AlertTriangle className="h-3.5 w-3.5 shrink-0 text-amber-600 dark:text-amber-400" />
                  ) : (
                    <Route
                      className={`h-3.5 w-3.5 shrink-0 ${
                        isAutoModel
                          ? "text-violet-600 dark:text-violet-400"
                          : "text-sky-600 dark:text-sky-400"
                      }`}
                    />
                  )}
                  <span className="truncate">{selectedModel}</span>
                  <ChevronDown
                    className={`h-3 w-3 shrink-0 opacity-60 transition-transform ${
                      openMenu === "model" ? "rotate-180" : ""
                    }`}
                  />
                </button>

                {openMenu === "model" && (
                  <div className="absolute bottom-full left-0 z-50 mb-1.5 w-[340px] max-w-[calc(100vw-2rem)] overflow-hidden rounded-xl border border-slate-200 bg-white shadow-[0_12px_32px_rgba(15,23,42,0.12)] dark:border-zinc-700 dark:bg-zinc-900 dark:shadow-[0_12px_32px_rgba(0,0,0,0.35)]">
                    <div className="border-b border-slate-200 p-2 dark:border-zinc-800">
                      <div className="relative">
                        <Search className="pointer-events-none absolute left-2 top-1/2 h-3.5 w-3.5 -translate-y-1/2 text-slate-400" />
                        <input
                          type="text"
                          autoFocus
                          value={modelQuery}
                          onChange={(e) => setModelQuery(e.target.value)}
                          onKeyDown={(e) => {
                            if (e.key === "Escape") {
                              e.preventDefault();
                              setOpenMenu(null);
                            }
                          }}
                          placeholder={`Search ${models.length} models by name or provider…`}
                          className="w-full rounded-md border border-slate-200 bg-slate-50 py-1 pl-7 pr-2 text-xs text-slate-900 placeholder:text-slate-400 focus:border-violet-500 focus:outline-none dark:border-zinc-700 dark:bg-zinc-950 dark:text-zinc-100"
                        />
                      </div>
                    </div>
                    <div className="max-h-80 overflow-y-auto px-1 pb-1">
                      {groupedModels.length === 0 ? (
                        <div className="px-3 py-6 text-center text-xs text-slate-400 dark:text-zinc-500">
                          No matching models found.
                        </div>
                      ) : (
                        groupedModels.map((grp) => {
                          const collapsed =
                            !hasModelQuery &&
                            (collapsedModelGroups[grp.key] ??
                              (showUnkeyedModels && grp.allUnkeyed));
                          return (
                            <div key={grp.key} className="mb-1 last:mb-0">
                              <button
                                type="button"
                                onClick={() =>
                                  setCollapsedModelGroups((prev) => ({
                                    ...prev,
                                    [grp.key]: !(
                                      prev[grp.key] ?? (showUnkeyedModels && grp.allUnkeyed)
                                    ),
                                  }))
                                }
                                className="sticky top-0 z-10 flex w-full items-center gap-1.5 rounded-md bg-white px-2 py-1 text-left transition-colors hover:bg-slate-100 dark:bg-zinc-900 dark:hover:bg-zinc-800/80"
                              >
                                {collapsed ? (
                                  <ChevronRight className="h-3 w-3 shrink-0 text-slate-400 dark:text-zinc-500" />
                                ) : (
                                  <ChevronDown className="h-3 w-3 shrink-0 text-slate-400 dark:text-zinc-500" />
                                )}
                                <span
                                  className="h-2 w-2 shrink-0 rounded-full"
                                  style={{ backgroundColor: grp.dot }}
                                />
                                <span className="min-w-0 flex-1 truncate text-[11px] font-medium text-slate-600 dark:text-zinc-300">
                                  {grp.label}
                                </span>
                                {grp.allUnkeyed && (
                                  <span className="rounded border border-amber-500/35 bg-amber-500/10 px-1 py-0 text-[9px] font-medium text-amber-600 dark:text-amber-400">
                                    No key
                                  </span>
                                )}
                                <span className="shrink-0 rounded-full bg-slate-100 px-1.5 py-0 font-mono text-[9.5px] font-medium tabular-nums text-slate-500 dark:bg-zinc-800 dark:text-zinc-400">
                                  {grp.models.length}
                                </span>
                              </button>

                              {!collapsed && (
                                <div className="mt-0.5 space-y-0.5 pl-1">
                                  {grp.models.map((m) => {
                                    const unkeyed = !grp.isSmart && m.available === false;
                                    const subtitle = grp.isSmart
                                      ? pinnedSubtitle[m.id] || "Smart Router"
                                      : [
                                          grp.label,
                                          m.contextWindow ? formatTokens(m.contextWindow) : "",
                                        ]
                                          .filter(Boolean)
                                          .join(" · ");
                                    return (
                                      <button
                                        key={`${grp.key}:${m.id}`}
                                        type="button"
                                        onClick={() => {
                                          const hasKeyedDuplicate =
                                            unkeyed &&
                                            models.some(
                                              (other) =>
                                                other.id === m.id &&
                                                other.provider !== m.provider &&
                                                other.available !== false,
                                            );
                                          const targetModel =
                                            hasKeyedDuplicate && m.provider
                                              ? `${m.provider}:${m.id}`
                                              : m.id;
                                          onChangeModel(targetModel);
                                          setOpenMenu(null);
                                        }}
                                        className={`flex w-full items-center justify-between gap-2 rounded-md border px-2 py-1.5 text-left text-xs transition-colors ${
                                          selectedModel === m.id ||
                                          selectedModel === `${m.provider}:${m.id}`
                                            ? grp.isSmart
                                              ? "border-violet-500/35 bg-violet-500/12 text-violet-700 dark:text-violet-200"
                                              : unkeyed
                                                ? "border-amber-500/45 bg-amber-500/12 text-amber-800 dark:text-amber-200"
                                                : "border-sky-500/35 bg-sky-500/12 text-sky-700 dark:text-sky-200"
                                            : unkeyed
                                              ? "border-transparent opacity-75 hover:bg-amber-500/10"
                                              : "border-transparent hover:bg-slate-100 dark:hover:bg-zinc-800"
                                        }`}
                                        title={
                                          unkeyed
                                            ? "No API key configured for this provider yet. Select to view requirements"
                                            : undefined
                                        }
                                      >
                                        <div className="min-w-0 flex-1">
                                          <div className="flex items-center gap-1.5">
                                            <span className="truncate font-mono text-[11px] font-medium">
                                              {m.id}
                                            </span>
                                            {unkeyed && (
                                              <span className="shrink-0 rounded border border-amber-500/40 bg-amber-500/15 px-1 py-0.5 text-[9px] font-medium text-amber-600 dark:text-amber-400">
                                                No key
                                              </span>
                                            )}
                                          </div>
                                          <div className="truncate text-[10px] text-slate-400 dark:text-zinc-500">
                                            {subtitle}
                                          </div>
                                        </div>
                                        <div className="flex shrink-0 items-center gap-1 text-slate-400">
                                          {m.supportsVision && (
                                            <Eye className="h-3 w-3 text-sky-500 dark:text-sky-400" aria-label="Vision" />
                                          )}
                                          {m.supportsTools && (
                                            <Wrench className="h-3 w-3 text-emerald-500 dark:text-emerald-400" aria-label="Tools" />
                                          )}
                                          {m.supportsThinking && (
                                            <Brain className="h-3 w-3 text-violet-500 dark:text-violet-400" aria-label="Thinking" />
                                          )}
                                        </div>
                                      </button>
                                    );
                                  })}
                                </div>
                              )}
                            </div>
                          );
                        })
                      )}
                    </div>
                    {hiddenUnkeyedCount > 0 && (
                      <div className="space-y-1 border-t border-slate-200 bg-slate-50 px-2.5 py-1.5 text-[10.5px] text-slate-500 dark:border-zinc-800 dark:bg-zinc-950/70 dark:text-zinc-400">
                        <div className="flex items-center justify-between">
                          <span>
                            {showUnkeyedModels
                              ? `Showing ${hiddenUnkeyedCount} unkeyed model(s)`
                              : `${hiddenUnkeyedCount} unkeyed hidden`}
                          </span>
                          <button
                            type="button"
                            onClick={() => setShowUnkeyedModels((v) => !v)}
                            className="font-medium text-sky-600 hover:underline dark:text-sky-400"
                          >
                            {showUnkeyedModels
                              ? "Hide unkeyed"
                              : `Show ${hiddenUnkeyedCount} unkeyed`}
                          </button>
                        </div>
                        {showUnkeyedModels && (
                          <div className="text-[9.5px] text-slate-400 dark:text-zinc-500">
                            Unkeyed models can be selected to view requirements; add an API key before sending.
                          </div>
                        )}
                      </div>
                    )}
                  </div>
                )}
              </div>

              {/* Recessed Backend Segmented Control */}
              <div
                role="group"
                aria-label="Agent runtime"
                className="inline-flex h-7 shrink-0 items-center rounded-lg bg-slate-200/75 p-0.5 text-[11px] dark:bg-zinc-950/75"
              >
                <button
                  type="button"
                  onClick={() => onChangeBackend("native_rust")}
                  aria-pressed={selectedBackend === "native_rust"}
                  className={`inline-flex h-full items-center gap-1 rounded-md px-2 font-medium transition-colors ${
                    selectedBackend === "native_rust"
                      ? "bg-white text-amber-700 shadow-xs dark:bg-zinc-800 dark:text-amber-300"
                      : "text-slate-500 hover:text-slate-800 dark:text-zinc-400 dark:hover:text-zinc-200"
                  }`}
                  title="Native Rust agent runtime (direct Built-in FreeLLM engine)"
                >
                  <Cpu
                    className={`h-3 w-3 shrink-0 ${
                      selectedBackend === "native_rust"
                        ? "text-amber-600 dark:text-amber-400"
                        : ""
                    }`}
                  />
                  <span className="hidden sm:inline">Rust</span>
                </button>
                <button
                  type="button"
                  onClick={() => onChangeBackend("claude_cli")}
                  aria-pressed={selectedBackend === "claude_cli"}
                  className={`inline-flex h-full items-center gap-1 rounded-md px-2 font-medium transition-colors ${
                    selectedBackend === "claude_cli"
                      ? "bg-white text-cyan-700 shadow-xs dark:bg-zinc-800 dark:text-cyan-300"
                      : "text-slate-500 hover:text-slate-800 dark:text-zinc-400 dark:hover:text-zinc-200"
                  }`}
                  title="Claude Code CLI subprocess (stream-json)"
                >
                  <Bot
                    className={`h-3 w-3 shrink-0 ${
                      selectedBackend === "claude_cli"
                        ? "text-cyan-600 dark:text-cyan-400"
                        : ""
                    }`}
                  />
                  <span className="hidden sm:inline">CLI</span>
                </button>
              </div>

              {/* Hairline Cluster Divider */}
              <span className="mx-0.5 hidden h-4 w-px shrink-0 bg-slate-200 sm:block dark:bg-zinc-800" />

              {/* Cluster 2: Custom Popovers & Borderless Ghost Toggles */}
              <ComposerOptionPopover<PermissionMode>
                isOpen={openMenu === "permission"}
                onToggle={() =>
                  setOpenMenu((cur) => (cur === "permission" ? null : "permission"))
                }
                ariaLabel="Permission mode"
                title={activePermOpt.description}
                triggerClassName={permMeta.className}
                icon={<Shield className="h-3.5 w-3.5 shrink-0" />}
                label={permMeta.short}
                heading="Permission mode"
                options={permissionOptions}
                value={permissionMode}
                onSelect={(val) => {
                  onChangePermissionMode(val);
                  setOpenMenu(null);
                }}
              />

              <ComposerOptionPopover<ThinkingEffort>
                isOpen={openMenu === "thinking"}
                onToggle={() =>
                  setOpenMenu((cur) => (cur === "thinking" ? null : "thinking"))
                }
                ariaLabel="Thinking effort"
                title="Thinking effort budget"
                triggerClassName={thinkMeta.className}
                icon={<Brain className="h-3.5 w-3.5 shrink-0" />}
                label={thinkMeta.short}
                heading="Thinking effort"
                options={thinkingOptions}
                value={thinkingEffort}
                onSelect={(val) => {
                  onChangeThinkingEffort(val);
                  setOpenMenu(null);
                }}
                widthClass="w-56"
              />

              {/* Web Search Ghost Toggle */}
              <button
                type="button"
                onClick={onToggleWebSearch}
                onContextMenu={(e) => {
                  e.preventDefault();
                  if (composerDraft.trim()) onQuickWebSearch(composerDraft.trim());
                }}
                className={`inline-flex h-7 items-center gap-1.5 rounded-lg px-2 text-[11px] font-medium transition-colors ${
                  enableWebSearch
                    ? "bg-sky-500/12 text-sky-700 hover:bg-sky-500/18 dark:bg-sky-500/15 dark:text-sky-300 dark:hover:bg-sky-500/22"
                    : "text-slate-500 hover:bg-slate-200/70 hover:text-sky-600 dark:text-zinc-400 dark:hover:bg-zinc-800 dark:hover:text-sky-300"
                }`}
                title="Toggle Web Search server tool (right-click to run quick search on draft)"
                aria-label="Toggle Web Search"
                aria-pressed={enableWebSearch}
              >
                <Globe className="h-3.5 w-3.5 shrink-0" />
                <span className="whitespace-nowrap">Web</span>
                {enableWebSearch && (
                  <span className="h-1.5 w-1.5 shrink-0 rounded-full bg-sky-500 dark:bg-sky-400" />
                )}
              </button>

              {/* Compression Ghost Toggle */}
              <button
                type="button"
                onClick={onToggleCompression}
                className={`inline-flex h-7 items-center gap-1.5 rounded-lg px-2 text-[11px] font-medium transition-colors ${
                  enableCompression
                    ? "bg-emerald-500/12 text-emerald-700 hover:bg-emerald-500/18 dark:bg-emerald-500/15 dark:text-emerald-300 dark:hover:bg-emerald-500/22"
                    : "text-slate-500 hover:bg-slate-200/70 hover:text-emerald-600 dark:text-zinc-400 dark:hover:bg-zinc-800 dark:hover:text-emerald-300"
                }`}
                title="Toggle per-turn prompt compression"
                aria-label="Toggle prompt compression"
                aria-pressed={enableCompression}
              >
                <Minimize2 className="h-3.5 w-3.5 shrink-0" />
                <span className="whitespace-nowrap">Compress</span>
                {enableCompression && (
                  <span className="h-1.5 w-1.5 shrink-0 rounded-full bg-emerald-500 dark:bg-emerald-400" />
                )}
              </button>

              <ComposerOptionPopover<RoutingMenuValue>
                isOpen={openMenu === "routing"}
                onToggle={() =>
                  setOpenMenu((cur) => (cur === "routing" ? null : "routing"))
                }
                ariaLabel="Routing strategy"
                title="Per-turn FreeLLMAPI routing strategy override"
                triggerClassName={ROUTING_TRIGGER_CLASS[activeRoutingValue]}
                icon={<SlidersHorizontal className="h-3.5 w-3.5 shrink-0" />}
                label={activeRoutingLabel}
                heading="Routing strategy"
                options={ROUTING_POPOVER_OPTIONS}
                value={activeRoutingValue}
                onSelect={(val) => {
                  onChangeRoutingStrategy(val === "smart" ? undefined : val);
                  setOpenMenu(null);
                }}
                align="right"
                widthClass="w-60"
              />
            </div>

            {/* Cluster 3: Send or Stop */}
            <div className="flex shrink-0 items-center gap-1.5">
              {isRunning ? (
                <button
                  type="button"
                  onClick={onCancelRun}
                  className="inline-flex h-7 items-center gap-1.5 rounded-lg bg-rose-600 px-3 text-xs font-semibold text-white shadow-sm transition-colors hover:bg-rose-500 active:scale-[0.98]"
                >
                  <Square className="h-3 w-3 fill-current" />
                  <span>Stop</span>
                </button>
              ) : (
                (() => {
                  const hasInput = Boolean(composerDraft.trim() || attachments.length > 0);
                  const canSend = !missingKey.blocked && hasInput;
                  return (
                    <button
                      type="button"
                      onClick={() => void handleSubmit()}
                      disabled={!canSend}
                      className={`inline-flex h-7 shrink-0 items-center gap-1.5 rounded-lg px-3 text-xs font-semibold transition-colors ${
                        canSend
                          ? "af-btn-send active:scale-[0.98]"
                          : "cursor-not-allowed border border-slate-300/80 bg-slate-200/80 text-slate-400 dark:border-zinc-700/80 dark:bg-zinc-800/80 dark:text-zinc-500"
                      }`}
                      title={
                        missingKey.blocked
                          ? "Add an API key for this model before sending"
                          : "Send message (Enter / Ctrl+Enter)"
                      }
                      aria-label="Send message"
                    >
                      <ArrowUp className="h-3.5 w-3.5" />
                      <span>Send</span>
                    </button>
                  );
                })()
              )}
            </div>
          </div>
        </div>
      </div>
    </div>
  );
}
