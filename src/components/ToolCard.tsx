import { useState } from "react";
import {
  Bot,
  Check,
  CheckCircle2,
  ChevronDown,
  ChevronRight,
  Copy,
  ExternalLink,
  FileCode2,
  FileEdit,
  FileSearch,
  FolderSearch,
  Globe,
  ListTodo,
  Loader2,
  TerminalSquare,
  Wrench,
  XCircle,
} from "lucide-react";
import type { FileDiff, ImageSource, SubagentInfo, WebSearchResultItem } from "../types/ipc";
import type { SubagentActivityEntry } from "../types/ui";
import { copyToClipboard, formatDuration, formatTokens, pathBasename } from "../lib/format";
import { openExternalUrl } from "../lib/ipc";
import { DiffViewer } from "./DiffViewer";

interface ToolCardProps {
  toolUseId: string;
  toolName: string;
  input: Record<string, unknown>;
  output?: string;
  images?: ImageSource[];
  isError?: boolean;
  durationMs?: number;
  diff?: FileDiff;
  status: "running" | "completed";
  subagent?: SubagentInfo;
  subagentActivity?: SubagentActivityEntry[];
  onOpenFile?: (filePath: string) => void;
}

function getToolIcon(toolName: string) {
  const n = toolName.toLowerCase();
  if (n.includes("bash") || n.includes("shell") || n.includes("exec")) return TerminalSquare;
  if (n.includes("edit") || n.includes("write") || n.includes("multiedit")) return FileEdit;
  if (n.includes("read")) return FileCode2;
  if (n.includes("grep") || n.includes("search_files")) return FileSearch;
  if (n.includes("glob") || n.includes("ls") || n.includes("list")) return FolderSearch;
  if (n.includes("agent") || n.includes("task") || n.includes("subagent")) return Bot;
  if (n.includes("browser") || n.includes("web")) return Globe;
  if (n.includes("todo")) return ListTodo;
  return Wrench;
}

function summarizeInput(toolName: string, input: Record<string, unknown>): string {
  const n = toolName.toLowerCase();
  if (n.includes("bash") || n.includes("shell")) {
    return String(input.command ?? input.cmd ?? "");
  }
  if (n.includes("edit") || n.includes("write") || n.includes("read")) {
    return String(input.file_path ?? input.path ?? "");
  }
  if (n.includes("grep")) {
    const p = String(input.pattern ?? input.query ?? "");
    const dir = input.path ? ` in ${pathBasename(String(input.path))}` : "";
    return `${p}${dir}`;
  }
  if (n.includes("glob")) {
    return String(input.pattern ?? "");
  }
  if (n.includes("agent") || n.includes("task")) {
    return String(input.description ?? input.name ?? input.prompt ?? "").slice(0, 80);
  }
  if (n.includes("browser")) {
    const act = String(input.action ?? "").trim();
    const target = String(input.url ?? input.selector ?? input.text ?? input.key ?? "").trim();
    return [act, target].filter(Boolean).join(" ").slice(0, 96);
  }
  if (n.includes("web_search") || n === "websearch") {
    return String(input.query ?? "");
  }
  if (n.includes("web_fetch") || n === "webfetch") {
    return String(input.url ?? "");
  }
  if (n.includes("todo")) {
    const todos = Array.isArray(input.todos) ? input.todos : [];
    return `${todos.length} item${todos.length === 1 ? "" : "s"}`;
  }
  const firstKey = Object.keys(input)[0];
  if (!firstKey) return "";
  const val = input[firstKey];
  return typeof val === "string" ? val.slice(0, 72) : JSON.stringify(val).slice(0, 72);
}

export function ToolCard({
  toolName,
  input,
  output,
  images = [],
  isError = false,
  durationMs,
  diff,
  status,
  subagent,
  subagentActivity,
  onOpenFile,
}: ToolCardProps) {
  const lower = toolName.toLowerCase();
  const isEditTool =
    lower === "edit" || lower === "write" || lower === "multiedit" || Boolean(diff);
  const isBash = lower.includes("bash") || lower.includes("shell");
  const isSearchRead =
    lower === "read" || lower === "grep" || lower === "glob" || lower === "ls";
  const isBrowser = lower.includes("browser");
  const isSubagent = lower === "agent" || lower === "task" || Boolean(subagent);

  const [expanded, setExpanded] = useState(
    isEditTool || isSubagent || isBrowser || status === "running" || isError || images.length > 0,
  );
  const [copiedCmd, setCopiedCmd] = useState(false);
  const [lightboxSrc, setLightboxSrc] = useState<string | null>(null);

  const Icon = getToolIcon(toolName);
  const summary = summarizeInput(toolName, input);

  const handleCopyCommand = async (e: React.MouseEvent) => {
    e.stopPropagation();
    const ok = await copyToClipboard(String(input.command ?? input.cmd ?? ""));
    if (ok) {
      setCopiedCmd(true);
      setTimeout(() => setCopiedCmd(false), 1400);
    }
  };

  // Extract file chips for Grep/Glob/LS/Read outputs
  const fileChips =
    isSearchRead && output && !isError
      ? output
          .split(/\r?\n/)
          .map((l) => l.trim())
          .filter((l) => l && l.length < 240 && !l.startsWith("{"))
          .slice(0, 16)
      : [];

  return (
    <div
      className={`overflow-hidden rounded-lg border transition ${
        isError
          ? "border-rose-500/40 bg-rose-500/5"
          : isSubagent
            ? "border-violet-500/35 bg-violet-500/5"
            : isBrowser
              ? "border-sky-500/35 bg-sky-500/5"
              : "border-slate-200 bg-slate-50/80 dark:border-zinc-800 dark:bg-zinc-900/50"
      }`}
    >
      {/* Header */}
      <button
        type="button"
        onClick={() => setExpanded((v) => !v)}
        className="flex w-full items-center gap-2 px-2.5 py-1.5 text-left text-xs transition hover:bg-slate-100/80 dark:hover:bg-zinc-800/50"
      >
        <span className="text-slate-400 dark:text-zinc-500">
          {expanded ? (
            <ChevronDown className="h-3.5 w-3.5" />
          ) : (
            <ChevronRight className="h-3.5 w-3.5" />
          )}
        </span>

        <Icon
          className={`h-3.5 w-3.5 shrink-0 ${
            isSubagent
              ? "text-violet-400"
              : isBrowser
                ? "text-sky-400"
                : isBash
                  ? "text-amber-400"
                  : isEditTool
                    ? "text-sky-400"
                    : "text-slate-500 dark:text-zinc-400"
          }`}
        />

        <span className="shrink-0 font-mono text-[11px] font-semibold text-slate-800 dark:text-zinc-200">
          {toolName}
        </span>

        {summary && (
          <span
            className="min-w-0 flex-1 truncate font-mono text-[11px] text-slate-500 dark:text-zinc-400"
            title={summary}
          >
            {summary}
          </span>
        )}

        <div className="ml-auto flex shrink-0 items-center gap-1.5">
          {diff && (
            <span className="flex items-center gap-1 font-mono text-[10px] tabular-nums">
              <span className="text-emerald-500">+{diff.additions}</span>
              <span className="text-rose-500">-{diff.deletions}</span>
            </span>
          )}
          {subagent && (
            <span className="rounded border border-violet-500/30 bg-violet-500/15 px-1.5 py-0.5 font-mono text-[9.5px] text-violet-600 dark:text-violet-300">
              {subagent.model}
            </span>
          )}
          {durationMs !== undefined && (
            <span className="font-mono text-[10px] tabular-nums text-slate-400 dark:text-zinc-500">
              {formatDuration(durationMs)}
            </span>
          )}
          {status === "running" ? (
            <Loader2 className="h-3.5 w-3.5 animate-spin text-amber-400" />
          ) : isError ? (
            <XCircle className="h-3.5 w-3.5 text-rose-400" />
          ) : (
            <CheckCircle2 className="h-3.5 w-3.5 text-emerald-400" />
          )}
        </div>
      </button>

      {/* Expanded Content */}
      {expanded && (
        <div className="space-y-2 border-t border-slate-200/80 px-3 py-2.5 text-xs dark:border-zinc-800/80">
          {/* Edit / Write / MultiEdit Diff View */}
          {diff && (
            <div className="space-y-1.5">
              <DiffViewer diff={diff} maxHeightClass="max-h-72" />
              {onOpenFile && diff.path && (
                <button
                  type="button"
                  onClick={() => onOpenFile(diff.path)}
                  className="text-[11px] text-sky-500 hover:underline"
                >
                  Open {pathBasename(diff.path)} in viewer →
                </button>
              )}
            </div>
          )}

          {/* Bash Command + Output */}
          {isBash && (
            <div className="overflow-hidden rounded-md border border-slate-700/60 bg-slate-950 font-mono text-[11.5px] text-slate-100 dark:border-zinc-800">
              <div className="flex items-center justify-between border-b border-zinc-800 bg-zinc-900 px-2.5 py-1 text-[10.5px]">
                <span className="text-amber-400">$ {String(input.command ?? input.cmd ?? "")}</span>
                <button
                  type="button"
                  onClick={handleCopyCommand}
                  className="ml-2 text-zinc-400 hover:text-zinc-100"
                  title="Copy command"
                >
                  {copiedCmd ? (
                    <Check className="h-3 w-3 text-emerald-400" />
                  ) : (
                    <Copy className="h-3 w-3" />
                  )}
                </button>
              </div>
              {output !== undefined && (
                <pre
                  className={`max-h-60 overflow-auto whitespace-pre-wrap p-2.5 text-[11px] ${
                    isError ? "text-rose-300" : "text-zinc-300"
                  }`}
                >
                  {output || "(no output)"}
                </pre>
              )}
            </div>
          )}

          {/* Nested Subagent Card */}
          {isSubagent && (
            <div className="space-y-2 rounded-md border border-violet-500/25 bg-violet-500/5 p-2.5">
              <div className="flex flex-wrap items-center justify-between gap-2">
                <div className="flex items-center gap-2">
                  <span className="font-semibold text-violet-700 dark:text-violet-300">
                    {subagent?.name || String(input.name ?? "Subagent")}
                  </span>
                  <span
                    className={`rounded-full px-1.5 py-0.5 text-[10px] font-medium ${
                      subagent?.status === "completed"
                        ? "bg-emerald-500/15 text-emerald-500"
                        : subagent?.status === "failed"
                          ? "bg-rose-500/15 text-rose-400"
                          : "bg-amber-500/15 text-amber-400"
                    }`}
                  >
                    {subagent?.status || status}
                  </span>
                </div>
                {subagent && (
                  <div className="flex items-center gap-2 font-mono text-[10px] tabular-nums text-slate-500 dark:text-zinc-400">
                    <span>{subagent.toolCalls} tools</span>
                    <span>
                      {formatTokens(subagent.inputTokens + subagent.outputTokens)} tok
                    </span>
                  </div>
                )}
              </div>

              {Boolean(subagent?.description || input.prompt) && (
                <p className="text-[11.5px] text-slate-600 dark:text-zinc-300">
                  {subagent?.description || String(input.prompt ?? "").slice(0, 220)}
                </p>
              )}

              {subagentActivity && subagentActivity.length > 0 && (
                <div className="max-h-36 space-y-1 overflow-y-auto rounded bg-slate-900/90 p-2 font-mono text-[10.5px] text-zinc-300 dark:bg-zinc-950/90">
                  {subagentActivity.slice(-10).map((act) => (
                    <div key={act.id} className="truncate">
                      {act.kind === "tool_activity" ? (
                        <span className="text-sky-400">[{act.toolName}] </span>
                      ) : act.kind === "failed" ? (
                        <span className="text-rose-400">[err] </span>
                      ) : null}
                      <span>{act.text}</span>
                    </div>
                  ))}
                </div>
              )}

              {subagent && (
                <div className="flex flex-wrap items-center gap-2">
                  {(subagent.branch || subagent.worktreePath) && (
                    <span
                      className="rounded border border-sky-500/30 bg-sky-500/10 px-1.5 py-0.5 font-mono text-[9.5px] text-sky-400"
                      title={subagent.worktreePath}
                    >
                      worktree: {subagent.branch || subagent.worktreePath}
                    </span>
                  )}
                </div>
              )}

              {(subagent?.resultSummary || (output && !isError)) && (
                <div className="rounded border border-slate-200 bg-white/80 p-2 text-[11.5px] text-slate-700 dark:border-zinc-800 dark:bg-zinc-950/70 dark:text-zinc-300">
                  {subagent?.resultSummary || output}
                </div>
              )}
            </div>
          )}

          {/* Read / Grep / Glob compact file chips */}
          {isSearchRead && !diff && (
            <div className="space-y-1.5">
              {lower === "read" && typeof (input.file_path ?? input.path) === "string" && onOpenFile && (
                <button
                  type="button"
                  onClick={() => onOpenFile(String(input.file_path ?? input.path))}
                  className="inline-flex items-center gap-1 rounded border border-sky-500/30 bg-sky-500/10 px-2 py-0.5 font-mono text-[11px] text-sky-600 hover:bg-sky-500/20 dark:text-sky-300"
                >
                  <FileCode2 className="h-3 w-3" />
                  <span>{String(input.file_path ?? input.path)}</span>
                </button>
              )}
              {(lower === "glob" || lower === "ls") && fileChips.length > 0 ? (
                <div className="flex flex-wrap gap-1">
                  {fileChips.map((fp, i) => (
                    <button
                      key={i}
                      type="button"
                      onClick={() => onOpenFile?.(fp)}
                      className="max-w-full truncate rounded border border-slate-200 bg-white px-1.5 py-0.5 font-mono text-[10.5px] text-slate-700 hover:border-amber-500/50 hover:text-amber-500 dark:border-zinc-700 dark:bg-zinc-950 dark:text-zinc-300"
                      title={fp}
                    >
                      {pathBasename(fp)}
                    </button>
                  ))}
                </div>
              ) : output !== undefined ? (
                <pre className="max-h-52 overflow-auto whitespace-pre-wrap rounded border border-slate-200 bg-white p-2 font-mono text-[10.5px] text-slate-700 dark:border-zinc-800 dark:bg-zinc-950 dark:text-zinc-300">
                  {output.slice(0, 6000)}
                  {output.length > 6000 ? "\n… (truncated)" : ""}
                </pre>
              ) : null}
            </div>
          )}

          {/* Generic Input/Output (non-bash, non-diff-only, non-subagent, non-search) */}
          {!isBash && !isSubagent && !isSearchRead && !diff && (
            <div className="space-y-1.5">
              <div className="text-[10.5px] font-medium text-slate-500 dark:text-zinc-400">
                Input
              </div>
              <pre className="max-h-40 overflow-auto rounded border border-slate-200 bg-white p-2 font-mono text-[10.5px] text-slate-700 dark:border-zinc-800 dark:bg-zinc-950 dark:text-zinc-300">
                {JSON.stringify(input, null, 2)}
              </pre>
              {output !== undefined && (
                <>
                  <div className="text-[10.5px] font-medium text-slate-500 dark:text-zinc-400">
                    {isError ? "Error output" : "Output"}
                  </div>
                  <pre
                    className={`max-h-52 overflow-auto whitespace-pre-wrap rounded border p-2 font-mono text-[10.5px] ${
                      isError
                        ? "border-rose-500/30 bg-rose-500/10 text-rose-300"
                        : "border-slate-200 bg-white text-slate-700 dark:border-zinc-800 dark:bg-zinc-950 dark:text-zinc-300"
                    }`}
                  >
                    {output.slice(0, 6000)}
                    {output.length > 6000
                      ? `\n… (truncated ${output.length - 6000} chars)`
                      : ""}
                  </pre>
                </>
              )}
            </div>
          )}
          {/* Multimodal Tool Result Images (e.g. Browser Screenshots) */}
          {images.length > 0 && (
            <div className="flex flex-wrap gap-2">
              {images.map((img, i) => {
                const src =
                  img.type === "base64" && img.data
                    ? `data:${img.media_type || "image/png"};base64,${img.data}`
                    : img.url;
                if (!src) return null;
                return (
                  <button
                    key={i}
                    type="button"
                    onClick={() => setLightboxSrc(src)}
                    className="overflow-hidden rounded-lg border border-slate-200 transition hover:border-amber-500/60 dark:border-zinc-700"
                    title="Click to expand screenshot"
                  >
                    <img
                      src={src}
                      alt="tool output"
                      className="max-h-56 max-w-full object-contain"
                    />
                  </button>
                );
              })}
            </div>
          )}

          {lightboxSrc && (
            <div
              className="fixed inset-0 z-50 flex items-center justify-center bg-black/80 p-6"
              onClick={() => setLightboxSrc(null)}
            >
              <img
                src={lightboxSrc}
                alt="expanded tool screenshot"
                className="max-h-[90vh] max-w-[92vw] rounded-lg border border-zinc-700 shadow-[0_12px_32px_rgba(0,0,0,0.45)]"
              />
            </div>
          )}
        </div>
      )}
    </div>
  );
}

interface WebSearchCardProps {
  query?: string;
  results?: WebSearchResultItem[];
}

export function WebSearchResultCard({ query, results = [] }: WebSearchCardProps) {
  return (
    <div className="overflow-hidden rounded-lg border border-sky-500/30 bg-sky-500/5 text-xs">
      <div className="flex items-center gap-2 border-b border-sky-500/20 px-3 py-1.5">
        <Globe className="h-3.5 w-3.5 text-sky-400" />
        <span className="font-medium text-sky-700 dark:text-sky-300">
          Web Search{query ? `: “${query}”` : ""}
        </span>
        <span className="ml-auto font-mono text-[10px] text-sky-600/80 dark:text-sky-400/80">
          {results.length} result{results.length === 1 ? "" : "s"}
        </span>
      </div>
      {results.length > 0 && (
        <div className="divide-y divide-sky-500/15">
          {results.map((r, i) => (
            <button
              key={i}
              type="button"
              onClick={() => void openExternalUrl(r.url)}
              className="flex w-full items-start justify-between gap-2 px-3 py-2 text-left transition hover:bg-sky-500/10"
            >
              <div className="min-w-0 flex-1 space-y-0.5">
                <div className="truncate font-medium text-slate-800 dark:text-zinc-100">
                  {r.title || r.url}
                </div>
                <div className="truncate font-mono text-[10px] text-sky-600 dark:text-sky-400">
                  {r.url}
                </div>
                {r.snippet && (
                  <p className="line-clamp-2 text-[11px] text-slate-500 dark:text-zinc-400">
                    {r.snippet}
                  </p>
                )}
              </div>
              <ExternalLink className="mt-0.5 h-3 w-3 shrink-0 text-sky-400" />
            </button>
          ))}
        </div>
      )}
    </div>
  );
}
