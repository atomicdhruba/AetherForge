import { useEffect, useMemo, useRef, useState } from "react";
import { useVirtualizer } from "@tanstack/react-virtual";
import {
  AlertTriangle,
  ArrowUp,
  AtSign,
  Bot,
  Brain,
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
  Search,
  ShieldAlert,
  ShieldCheck,
  Sparkles,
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
  ImageSource,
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
  randomId,
  riskBadgeMeta,
  toRelativePath,
} from "../lib/format";
import { pickAttachmentFiles } from "../lib/ipc";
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
  onOpenHubKeys?: () => void;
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
              <Minimize2 className="h-3 w-3 animate-pulse" />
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
            <div className="flex flex-col items-center justify-center gap-6 py-10 text-center">
              <BrandLogo size={60} className="shadow-xl" />
              <div className="max-w-lg space-y-1.5">
                <h1 className="text-xl font-semibold tracking-tight text-slate-900 dark:text-zinc-50">
                  AetherForge
                </h1>
                <p className="text-sm text-slate-500 dark:text-zinc-400">
                  Autonomous coding workbench &amp; standalone AI chat with a{" "}
                  <span className="af-accent-text font-mono">Built-in FreeLLM Engine</span>,
                  encrypted multi-provider key vault, live diffs, checkpoints, subagents &amp; ConPTY terminals.
                </p>
              </div>
              {!session && !props.workspacePath && (
                <div className="flex flex-wrap items-center justify-center gap-2">
                  {props.onCreateStandaloneChat && (
                    <button
                      type="button"
                      onClick={props.onCreateStandaloneChat}
                      className="af-btn-accent inline-flex items-center gap-1.5 rounded-lg px-3.5 py-1.5 text-xs font-semibold shadow-sm transition"
                    >
                      <MessageSquarePlus className="h-3.5 w-3.5" />
                      <span>New Chat (No Folder)</span>
                    </button>
                  )}
                  {props.onOpenProjectFolder && (
                    <button
                      type="button"
                      onClick={props.onOpenProjectFolder}
                      className="inline-flex items-center gap-1.5 rounded-lg border border-slate-200 bg-white px-3.5 py-1.5 text-xs font-semibold text-slate-800 shadow-sm transition hover:border-slate-300 hover:bg-slate-50 dark:border-zinc-700 dark:bg-zinc-900 dark:text-zinc-100 dark:hover:bg-zinc-800"
                    >
                      <FolderOpen className="h-3.5 w-3.5 text-amber-500" />
                      <span>Open Project Folder</span>
                    </button>
                  )}
                </div>
              )}
              <div className="grid w-full max-w-2xl grid-cols-1 gap-2.5 sm:grid-cols-2">
                {(props.workspacePath ? WORKSPACE_STARTER_PROMPTS : GENERAL_STARTER_PROMPTS).map(
                  (sp) => (
                    <button
                      key={sp.title}
                      type="button"
                      onClick={() => props.onChangeComposerDraft(sp.prompt)}
                      className="group rounded-xl border border-slate-200 bg-slate-50/70 p-3.5 text-left transition hover:border-[var(--af-accent)] hover:bg-white dark:border-zinc-800 dark:bg-zinc-900/50 dark:hover:bg-zinc-900"
                    >
                      <div className="text-xs font-semibold text-slate-800 group-hover:text-[var(--af-accent)] dark:text-zinc-100">
                        {sp.title}
                      </div>
                      <p className="mt-1 line-clamp-2 text-[11.5px] text-slate-500 dark:text-zinc-400">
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
        <Brain className={`h-3.5 w-3.5 ${isStreaming ? "animate-pulse" : ""}`} />
        <span className="font-medium">
          {isStreaming ? "Thinking…" : "Thought process"}
        </span>
        {isStreaming && startedAt && (
          <span className="ml-auto font-mono text-[10px] opacity-80">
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
          <Sparkles className="h-3.5 w-3.5 text-amber-400" />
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
        <div className="flex items-center gap-2 opacity-0 transition group-hover:opacity-100">
          {turn.usage && (
            <span className="font-mono text-[10px]">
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
        <Sparkles className="h-3.5 w-3.5 animate-pulse text-amber-400" />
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
    <div className="shrink-0 border-t border-amber-500/40 bg-amber-500/8 px-4 py-3 backdrop-blur dark:bg-amber-950/35">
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
  workspacePath,
  fileTree,
  projectContext,
  isRunning,
  onSendMessage,
  onCancelRun,
  onCompactSession,
  onQuickWebSearch,
  onOpenHubKeys,
}: AgentCanvasProps) {
  const [attachments, setAttachments] = useState<ComposerAttachment[]>([]);
  const [modelPickerOpen, setModelPickerOpen] = useState(false);
  const [modelQuery, setModelQuery] = useState("");
  const [showUnkeyedModels, setShowUnkeyedModels] = useState(false);
  const [autocompleteIdx, setAutocompleteIdx] = useState(0);
  const [dismissedDraft, setDismissedDraft] = useState<string | null>(null);
  const textareaRef = useRef<HTMLTextAreaElement>(null);
  const modelPickerRef = useRef<HTMLDivElement>(null);

  useEffect(() => {
    const close = (e: MouseEvent) => {
      if (modelPickerRef.current && !modelPickerRef.current.contains(e.target as Node)) {
        setModelPickerOpen(false);
      }
    };
    document.addEventListener("mousedown", close);
    return () => document.removeEventListener("mousedown", close);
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
    if (!files) return;
    const loaded: ComposerAttachment[] = [];
    for (const file of files) {
      if (file.type.startsWith("image/")) {
        const base64 = await new Promise<string>((resolve, reject) => {
          const r = new FileReader();
          r.onload = () => {
            const str = String(r.result || "");
            resolve(str.split(",")[1] || "");
          };
          r.onerror = reject;
          r.readAsDataURL(file);
        });
        loaded.push({
          id: randomId("att"),
          name: file.name,
          kind: "image",
          mediaType: file.type,
          data: base64,
          sizeBytes: file.size,
          previewUrl: `data:${file.type};base64,${base64}`,
        });
      } else {
        const text = await file.text();
        loaded.push({
          id: randomId("att"),
          name: file.name,
          kind: "document",
          mediaType: file.type || "text/plain",
          data: text,
          sizeBytes: file.size,
        });
      }
    }
    setAttachments((prev) => [...prev, ...loaded]);
  };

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

  // Searchable model picker list (pinned routing aliases + keyed FreeLLM models; unkeyed hidden by default)
  const pinnedModelIds = ["auto", "opus", "sonnet", "haiku", "fusion"];
  const { filteredModels, hiddenUnkeyedCount, selectedModelUnkeyed } = useMemo(() => {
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
      (m.provider?.toLowerCase().includes(q) ?? false);

    const unkeyedCount = regulars.filter((m) => isUnkeyed(m) && !isAsyncQueue(m)).length;

    const eligibleRegulars = regulars.filter((m) => {
      if (isAsyncQueue(m) && !q.includes("aihorde")) return false;
      if (isUnkeyed(m) && !showUnkeyedModels) return false;
      return true;
    });

    const all = [...pinned, ...eligibleRegulars];
    const filtered = !q ? all.slice(0, 120) : all.filter(matchQuery).slice(0, 150);

    const selectedEntry = !pinnedModelIds.includes(selectedModel)
      ? map.get(selectedModel)
      : undefined;
    return {
      filteredModels: filtered,
      hiddenUnkeyedCount: unkeyedCount,
      selectedModelUnkeyed: Boolean(selectedEntry && selectedEntry.available === false),
    };
  }, [models, modelQuery, selectedModel, showUnkeyedModels]);

  const activePermOpt =
    PERMISSION_MODE_OPTIONS.find((p) => p.value === permissionMode) ?? PERMISSION_MODE_OPTIONS[0];

  return (
    <div className="relative shrink-0 border-t border-slate-200 bg-slate-50/70 px-3 pb-3 pt-2 dark:border-zinc-800 dark:bg-zinc-950">
      <div className="relative mx-auto max-w-4xl">
        {/* Autocomplete Popup (`/` or `@`) */}
        {autocompleteItems.length > 0 && (
          <div className="absolute bottom-full left-0 z-40 mb-1.5 max-h-60 w-full max-w-lg overflow-y-auto rounded-lg border border-slate-200 bg-white p-1 shadow-2xl dark:border-zinc-700 dark:bg-zinc-900">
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
        <div className="af-composer-shell rounded-xl border border-slate-300 bg-white shadow-sm transition dark:border-zinc-700/90 dark:bg-zinc-900/90">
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
                    <FileText className="h-3.5 w-3.5 text-amber-400" />
                  )}
                  <span className="max-w-[140px] truncate">{att.name}</span>
                  <span className="text-[10px] text-slate-400">
                    {formatBytes(att.sizeBytes)}
                  </span>
                  <button
                    type="button"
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
            placeholder="Ask anything… type / for commands, @ for files (Ctrl+Enter or Enter to send, Shift+Enter newline)"
            className="w-full resize-none bg-transparent px-3.5 pb-1.5 pt-3 text-[13.5px] leading-relaxed text-slate-900 placeholder:text-slate-400 focus:outline-none dark:text-zinc-100 dark:placeholder:text-zinc-500"
          />

          {/* Controls Toolbar */}
          <div className="flex flex-wrap items-center justify-between gap-1 px-2 pb-2 pt-1">
            <div className="flex min-w-0 flex-wrap items-center gap-1">
              {/* Attach file/image */}
              <button
                type="button"
                onClick={() => void handleAttach()}
                className="inline-flex h-7 w-7 items-center justify-center rounded-md text-slate-500 transition hover:bg-slate-100 hover:text-slate-900 dark:text-zinc-400 dark:hover:bg-zinc-800 dark:hover:text-zinc-100"
                title="Attach image or text document"
                aria-label="Attach image or text document"
              >
                <Paperclip className="h-3.5 w-3.5" />
              </button>

              {/* Model Picker */}
              <div className="relative" ref={modelPickerRef}>
                <button
                  type="button"
                  onClick={() => setModelPickerOpen((v) => !v)}
                  className="inline-flex h-7 max-w-[180px] items-center gap-1 rounded-md border border-slate-200 bg-slate-50 px-2 font-mono text-[11px] font-medium text-slate-800 transition hover:border-slate-300 dark:border-zinc-700 dark:bg-zinc-800/80 dark:text-zinc-200 dark:hover:border-zinc-600"
                  title={`Model: ${selectedModel} (${models.length} available)`}
                >
                  <Sparkles className="af-accent-text h-3 w-3 shrink-0" />
                  <span className="truncate">{selectedModel}</span>
                  <ChevronDown className="h-3 w-3 shrink-0 opacity-60" />
                </button>

                {modelPickerOpen && (
                  <div className="absolute bottom-full left-0 z-50 mb-1.5 w-80 overflow-hidden rounded-lg border border-slate-200 bg-white shadow-2xl dark:border-zinc-700 dark:bg-zinc-900">
                    <div className="border-b border-slate-200 p-2 dark:border-zinc-800">
                      <div className="relative">
                        <Search className="pointer-events-none absolute left-2 top-1/2 h-3.5 w-3.5 -translate-y-1/2 text-slate-400" />
                        <input
                          type="text"
                          autoFocus
                          value={modelQuery}
                          onChange={(e) => setModelQuery(e.target.value)}
                          placeholder={`Search ${models.length} models…`}
                          className="w-full rounded border border-slate-200 bg-slate-50 py-1 pl-7 pr-2 text-xs focus:border-[var(--af-accent)] focus:outline-none dark:border-zinc-700 dark:bg-zinc-950"
                        />
                      </div>
                    </div>
                    <div className="max-h-72 overflow-y-auto p-1">
                      {filteredModels.map((m) => {
                        const unkeyed =
                          !pinnedModelIds.includes(m.id) && m.available === false;
                        return (
                          <button
                            key={m.id}
                            type="button"
                            onClick={() => {
                              if (unkeyed) {
                                setModelPickerOpen(false);
                                onOpenHubKeys?.();
                                return;
                              }
                              onChangeModel(m.id);
                              setModelPickerOpen(false);
                            }}
                            className={`flex w-full items-center justify-between gap-2 rounded-md px-2 py-1.5 text-left text-xs ${
                              unkeyed
                                ? "opacity-60 hover:bg-amber-500/10"
                                : "hover:bg-slate-100 dark:hover:bg-zinc-800"
                            } ${
                              selectedModel === m.id
                                ? "bg-amber-500/15 text-amber-600 dark:text-amber-300"
                                : ""
                            }`}
                            title={
                              unkeyed
                                ? "No enabled API key for this provider — click to open FreeLLM Hub"
                                : undefined
                            }
                          >
                            <div className="min-w-0 flex-1">
                              <div className="flex items-center gap-1.5">
                                <span className="truncate font-mono text-[11px] font-medium">
                                  {m.id}
                                </span>
                                {unkeyed && (
                                  <span className="shrink-0 rounded border border-amber-500/40 bg-amber-500/15 px-1 py-0.5 text-[9px] font-semibold uppercase text-amber-500">
                                    No key
                                  </span>
                                )}
                              </div>
                              <div className="truncate text-[10px] text-slate-400 dark:text-zinc-500">
                                {m.provider || "gateway"}
                                {m.contextWindow ? ` · ${formatTokens(m.contextWindow)}` : ""}
                              </div>
                            </div>
                            <div className="flex shrink-0 items-center gap-1 text-slate-400">
                              {m.supportsVision && (
                                <Eye className="h-3 w-3 text-sky-400" aria-label="Vision" />
                              )}
                              {m.supportsTools && (
                                <Wrench className="h-3 w-3 text-emerald-400" aria-label="Tools" />
                              )}
                              {m.supportsThinking && (
                                <Brain className="h-3 w-3 text-violet-400" aria-label="Thinking" />
                              )}
                            </div>
                          </button>
                        );
                      })}
                    </div>
                    {hiddenUnkeyedCount > 0 && (
                      <div className="flex items-center justify-between border-t border-slate-200 bg-slate-50 px-2.5 py-1.5 text-[10.5px] text-slate-500 dark:border-zinc-800 dark:bg-zinc-950/70 dark:text-zinc-400">
                        <span>
                          {showUnkeyedModels
                            ? `Showing ${hiddenUnkeyedCount} unkeyed model(s)`
                            : `${hiddenUnkeyedCount} unkeyed hidden`}
                        </span>
                        <button
                          type="button"
                          onClick={() => setShowUnkeyedModels((v) => !v)}
                          className="font-medium text-sky-500 hover:underline dark:text-sky-400"
                        >
                          {showUnkeyedModels
                            ? "Hide unkeyed"
                            : `Show ${hiddenUnkeyedCount} unkeyed`}
                        </button>
                      </div>
                    )}
                  </div>
                )}
              </div>

              {selectedModelUnkeyed && (
                <div className="inline-flex items-center gap-1 rounded-md border border-amber-500/40 bg-amber-500/10 px-1.5 py-0.5 text-[10px] font-medium text-amber-600 dark:text-amber-300">
                  <AlertTriangle className="h-3 w-3 shrink-0" />
                  <button
                    type="button"
                    onClick={() => onOpenHubKeys?.()}
                    className="hover:underline"
                    title="Open FreeLLM Hub to add an API key for this model"
                  >
                    Add key
                  </button>
                  <span className="opacity-50">/</span>
                  <button
                    type="button"
                    onClick={() => onChangeModel("auto")}
                    className="hover:underline"
                    title="Switch to auto router across enabled providers"
                  >
                    Switch to Auto
                  </button>
                </div>
              )}

              {/* Backend Toggle */}
              <div className="inline-flex h-7 overflow-hidden rounded-md border border-slate-200 text-[10.5px] dark:border-zinc-700">
                <button
                  type="button"
                  onClick={() => onChangeBackend("native_rust")}
                  className={`inline-flex h-full items-center gap-1 px-2 transition ${
                    selectedBackend === "native_rust"
                      ? "af-accent-soft font-medium"
                      : "text-slate-500 hover:bg-slate-100 dark:text-zinc-400 dark:hover:bg-zinc-800"
                  }`}
                  title="Native Rust agent runtime (direct Built-in FreeLLM engine)"
                >
                  <Cpu className="h-3 w-3" />
                  <span className="hidden sm:inline">Rust</span>
                </button>
                <button
                  type="button"
                  onClick={() => onChangeBackend("claude_cli")}
                  className={`inline-flex h-full items-center gap-1 border-l border-slate-200 px-2 transition dark:border-zinc-700 ${
                    selectedBackend === "claude_cli"
                      ? "af-accent-soft font-medium"
                      : "text-slate-500 hover:bg-slate-100 dark:text-zinc-400 dark:hover:bg-zinc-800"
                  }`}
                  title="Claude Code CLI subprocess (stream-json)"
                >
                  <Bot className="h-3 w-3" />
                  <span className="hidden sm:inline">CLI</span>
                </button>
              </div>

              {/* Permission Mode Select */}
              <select
                value={permissionMode}
                onChange={(e) => onChangePermissionMode(e.target.value as PermissionMode)}
                className={`h-7 rounded-md border px-2 text-[10.5px] font-medium focus:outline-none ${
                  permissionMode === "default"
                    ? "border-slate-200 bg-slate-50 text-slate-700 dark:border-zinc-700 dark:bg-zinc-800/80 dark:text-zinc-200"
                    : activePermOpt.colorClass
                }`}
                title={activePermOpt.description}
              >
                {PERMISSION_MODE_OPTIONS.map((opt) => (
                  <option
                    key={opt.value}
                    value={opt.value}
                    className="bg-white text-slate-900 dark:bg-zinc-900 dark:text-zinc-100"
                  >
                    {opt.shortLabel}
                  </option>
                ))}
              </select>

              {/* Thinking Effort Select */}
              <select
                value={thinkingEffort}
                onChange={(e) => onChangeThinkingEffort(e.target.value as ThinkingEffort)}
                className={`h-7 rounded-md border px-1.5 text-[10.5px] font-medium focus:outline-none ${
                  thinkingEffort !== "off"
                    ? "border-violet-500/35 bg-violet-500/10 text-violet-700 dark:text-violet-300"
                    : "border-slate-200 bg-slate-50 text-slate-600 dark:border-zinc-700 dark:bg-zinc-800/80 dark:text-zinc-300"
                }`}
                title="Thinking effort budget"
              >
                {THINKING_EFFORT_OPTIONS.map((opt) => (
                  <option
                    key={opt.value}
                    value={opt.value}
                    className="bg-white text-slate-900 dark:bg-zinc-900 dark:text-zinc-100"
                  >
                    {opt.label}
                  </option>
                ))}
              </select>

              {/* Web Search Toggle */}
              <button
                type="button"
                onClick={onToggleWebSearch}
                onContextMenu={(e) => {
                  e.preventDefault();
                  if (composerDraft.trim()) onQuickWebSearch(composerDraft.trim());
                }}
                className={`inline-flex h-7 items-center gap-1 rounded-md border px-2 text-[10.5px] font-medium transition ${
                  enableWebSearch
                    ? "af-accent-soft"
                    : "border-slate-200 bg-slate-50 text-slate-500 hover:text-slate-800 dark:border-zinc-700 dark:bg-zinc-800/80 dark:text-zinc-400"
                }`}
                title="Toggle Web Search server tool (right-click to run quick search on draft)"
                aria-label="Toggle Web Search"
                aria-pressed={enableWebSearch}
              >
                <Globe className="h-3 w-3" />
                <span className="hidden 2xl:inline">Web</span>
              </button>

              {/* Compression Toggle */}
              <button
                type="button"
                onClick={onToggleCompression}
                className={`inline-flex h-7 items-center gap-1 rounded-md border px-2 text-[10.5px] font-medium transition ${
                  enableCompression
                    ? "af-accent-soft"
                    : "border-slate-200 bg-slate-50 text-slate-500 hover:text-slate-800 dark:border-zinc-700 dark:bg-zinc-800/80 dark:text-zinc-400"
                }`}
                title="Toggle per-turn prompt compression"
                aria-label="Toggle prompt compression"
                aria-pressed={enableCompression}
              >
                <Minimize2 className="h-3 w-3" />
                <span className="hidden 2xl:inline">Compress</span>
              </button>

              {/* Per-turn Routing Strategy */}
              <select
                value={routingStrategy ?? ""}
                onChange={(e) =>
                  onChangeRoutingStrategy(
                    (e.target.value || undefined) as RoutingStrategy | undefined,
                  )
                }
                className="h-7 rounded-md border border-slate-200 bg-slate-50 px-1.5 text-[10.5px] font-medium text-slate-700 focus:outline-none dark:border-zinc-700 dark:bg-zinc-800/80 dark:text-zinc-200"
                title="Per-turn FreeLLMAPI routing strategy override"
              >
                <option
                  value=""
                  className="bg-white text-slate-900 dark:bg-zinc-900 dark:text-zinc-100"
                >
                  Auto
                </option>
                {(["priority", "balanced", "speed", "quality", "cost", "custom"] as const).map(
                  (s) => (
                    <option
                      key={s}
                      value={s}
                      className="bg-white text-slate-900 dark:bg-zinc-900 dark:text-zinc-100"
                    >
                      {s}
                    </option>
                  ),
                )}
              </select>
            </div>

            {/* Right: Send or Stop */}
            <div className="flex shrink-0 items-center gap-1.5">
              {isRunning ? (
                <button
                  type="button"
                  onClick={onCancelRun}
                  className="inline-flex h-7 items-center gap-1.5 rounded-lg bg-rose-600 px-3 text-xs font-semibold text-white shadow-sm transition hover:bg-rose-500 active:scale-[0.98]"
                >
                  <Square className="h-3 w-3 fill-current" />
                  <span>Stop</span>
                </button>
              ) : (
                (() => {
                  const canSend = Boolean(composerDraft.trim() || attachments.length > 0);
                  return (
                    <button
                      type="button"
                      onClick={() => void handleSubmit()}
                      disabled={!canSend}
                      className={`inline-flex h-7 shrink-0 items-center gap-1.5 rounded-lg px-3 text-xs font-semibold transition ${
                        canSend
                          ? "af-btn-accent shadow-sm hover:brightness-105 active:scale-[0.98]"
                          : "cursor-not-allowed border border-slate-300/80 bg-slate-200/80 text-slate-400 dark:border-zinc-700/80 dark:bg-zinc-800/80 dark:text-zinc-500"
                      }`}
                      title="Send message (Enter / Ctrl+Enter)"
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
