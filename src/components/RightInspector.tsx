import { lazy, Suspense, useEffect, useState } from "react";
import {
  AtSign,
  Bot,
  Code2,
  Globe,
  History,
  ListChecks,
  RotateCcw,
  Save,
  Server,
  Shield,
  X,
} from "lucide-react";
import type {
  BackgroundTaskInfo,
  Checkpoint,
  CheckpointSummary,
  FccStatus,
  FileDiff,
  GatewayHealth,
  LspDiagnostic,
  SubagentInfo,
  WebSearchResponse,
} from "../types/ipc";
import type {
  GitDiffPreview,
  HookLogEntry,
  InspectorTab,
  SubagentActivityEntry,
  WorkspacePreviewFile,
} from "../types/ui";
import { formatRelativeTime, getLanguageFromPath, pathBasename } from "../lib/format";
import { ipc } from "../lib/ipc";
import { DiffViewer } from "./DiffViewer";
import { BackgroundTasksPanel } from "./inspector/BackgroundTasksPanel";
import { BrowserPanel } from "./inspector/BrowserPanel";
import { CodeIntelPanel } from "./inspector/CodeIntelPanel";
import { GatewayPanel } from "./inspector/GatewayPanel";
import { HooksRulesPanel } from "./inspector/HooksRulesPanel";
import { SubagentsMcpPanel } from "./inspector/SubagentsMcpPanel";

const LazyCodeMirrorEditor = lazy(() => import("./CodeMirrorEditor"));

interface RightInspectorProps {
  activeTab: InspectorTab;
  onChangeTab: (tab: InspectorTab) => void;
  workspacePath: string;
  sessionId: string | null;
  activeModel: string;
  theme: "dark" | "light";
  fontSize: number;
  // Checkpoints & Diffs & File Preview
  checkpoints: CheckpointSummary[];
  previewFile: WorkspacePreviewFile | null;
  previewDiagnostics: LspDiagnostic[];
  onChangePreviewContent: (content: string) => void;
  onSavePreviewFile: () => Promise<void>;
  onClosePreviewFile: () => void;
  onOpenFileAtLine: (filePath: string, line?: number) => void;
  onMentionFile: (path: string) => void;
  gitDiffPreview: GitDiffPreview | null;
  onCloseGitDiff: () => void;
  onRollbackCheckpoint: (checkpointId: string) => Promise<void>;
  // Background tasks
  bgTasks: BackgroundTaskInfo[];
  onBgTasksChange: (tasks: BackgroundTaskInfo[]) => void;
  // Gateway & FCC
  gatewayHealth: GatewayHealth | null;
  fccStatus: FccStatus | null;
  onGatewayHealthChange: (h: GatewayHealth) => void;
  onFccStatusChange: (s: FccStatus) => void;
  onLaunchGateway: () => void;
  onOpenFreeLlmHub: () => void;
  launchingGateway: boolean;
  // Subagents & Hooks
  subagents: SubagentInfo[];
  subagentActivities: Record<string, SubagentActivityEntry[]>;
  onRefreshSubagents: () => void;
  onInsertPromptSnippet: (snippet: string) => void;
  hookLogs: HookLogEntry[];
  // Lifted quick web search state
  quickSearchQuery: string;
  quickSearchResult: WebSearchResponse | null;
  quickSearching: boolean;
  onRunWebSearch: (query: string) => Promise<void>;
  // Notifications
  onNotify: (kind: "success" | "error" | "info" | "warning", title: string, detail?: string) => void;
}

export function RightInspector(props: RightInspectorProps) {
  const { activeTab, onChangeTab } = props;

  return (
    <aside className="flex h-full w-full flex-col overflow-hidden border-l border-slate-200 bg-slate-50/70 dark:border-zinc-800 dark:bg-zinc-950/70">
      {/* Inspector Tab Strip (scrollable so all 7 power tabs stay crisp) */}
      <div className="flex h-9 shrink-0 items-center gap-0.5 overflow-x-auto border-b border-slate-200 bg-white px-1 dark:border-zinc-800 dark:bg-zinc-900/60">
        {(
          [
            { id: "checkpoints", label: "Diffs", icon: History, count: props.checkpoints.length || undefined },
            { id: "code", label: "Code", icon: Code2 },
            { id: "tasks", label: "Tasks", icon: ListChecks, count: props.bgTasks.filter((t) => t.status === "running").length || undefined },
            { id: "browser", label: "Web", icon: Globe },
            { id: "gateway", label: "GW", icon: Server },
            { id: "subagents", label: "MCP", icon: Bot, count: props.subagents.filter((s) => s.status === "running").length || undefined },
            { id: "hooks", label: "Rules", icon: Shield },
          ] as const
        ).map((tab) => {
          const Icon = tab.icon;
          const active = activeTab === tab.id;
          return (
            <button
              key={tab.id}
              type="button"
              onClick={() => onChangeTab(tab.id)}
              className={`flex flex-1 shrink-0 items-center justify-center gap-0.5 rounded px-1 py-1 text-[10px] font-medium transition ${
                active
                  ? "bg-slate-200/80 text-slate-900 dark:bg-zinc-800 dark:text-zinc-100"
                  : "text-slate-500 hover:text-slate-800 dark:text-zinc-400 dark:hover:text-zinc-200"
              }`}
            >
              <Icon className="h-3 w-3 shrink-0" />
              <span>{tab.label}</span>
              {"count" in tab && tab.count ? (
                <span className="rounded-full bg-amber-500/20 px-1 font-mono text-[9px] text-amber-600 dark:text-amber-300">
                  {tab.count}
                </span>
              ) : null}
            </button>
          );
        })}
      </div>

      {/* Body */}
      <div className="min-h-0 flex-1 overflow-hidden">
        {activeTab === "checkpoints" && (
          <CheckpointsDiffsTab
            sessionId={props.sessionId}
            theme={props.theme}
            fontSize={props.fontSize}
            checkpoints={props.checkpoints}
            previewFile={props.previewFile}
            previewDiagnostics={props.previewDiagnostics}
            onChangePreviewContent={props.onChangePreviewContent}
            onSavePreviewFile={props.onSavePreviewFile}
            onClosePreviewFile={props.onClosePreviewFile}
            onMentionFile={props.onMentionFile}
            gitDiffPreview={props.gitDiffPreview}
            onCloseGitDiff={props.onCloseGitDiff}
            onRollbackCheckpoint={props.onRollbackCheckpoint}
            onNotify={props.onNotify}
          />
        )}
        {activeTab === "code" && (
          <CodeIntelPanel
            workspacePath={props.workspacePath}
            onOpenFileAtLine={props.onOpenFileAtLine}
            onNotify={props.onNotify}
          />
        )}
        {activeTab === "tasks" && (
          <BackgroundTasksPanel
            sessionId={props.sessionId}
            workspacePath={props.workspacePath}
            tasks={props.bgTasks}
            onTasksChange={props.onBgTasksChange}
            onNotify={props.onNotify}
          />
        )}
        {activeTab === "browser" && <BrowserPanel onNotify={props.onNotify} />}
        {activeTab === "gateway" && (
          <GatewayPanel
            gatewayHealth={props.gatewayHealth}
            fccStatus={props.fccStatus}
            onGatewayHealthChange={props.onGatewayHealthChange}
            onFccStatusChange={props.onFccStatusChange}
            onLaunchGateway={props.onLaunchGateway}
            onOpenFreeLlmHub={props.onOpenFreeLlmHub}
            launchingGateway={props.launchingGateway}
            onNotify={props.onNotify}
            activeModel={props.activeModel}
            quickSearchQuery={props.quickSearchQuery}
            quickSearchResult={props.quickSearchResult}
            quickSearching={props.quickSearching}
            onRunWebSearch={props.onRunWebSearch}
          />
        )}
        {activeTab === "subagents" && (
          <SubagentsMcpPanel
            workspacePath={props.workspacePath}
            subagents={props.subagents}
            subagentActivities={props.subagentActivities}
            onRefreshSubagents={props.onRefreshSubagents}
            onInsertPromptSnippet={props.onInsertPromptSnippet}
            onNotify={props.onNotify}
          />
        )}
        {activeTab === "hooks" && (
          <HooksRulesPanel hookLogs={props.hookLogs} onNotify={props.onNotify} />
        )}
      </div>
    </aside>
  );
}

// ============================================================================
// Checkpoints, File Diffs & Inline Code Viewer
// ============================================================================

function CheckpointsDiffsTab({
  sessionId,
  theme,
  fontSize,
  checkpoints,
  previewFile,
  previewDiagnostics,
  onChangePreviewContent,
  onSavePreviewFile,
  onClosePreviewFile,
  onMentionFile,
  gitDiffPreview,
  onCloseGitDiff,
  onRollbackCheckpoint,
  onNotify,
}: Pick<
  RightInspectorProps,
  | "sessionId"
  | "theme"
  | "fontSize"
  | "checkpoints"
  | "previewFile"
  | "previewDiagnostics"
  | "onChangePreviewContent"
  | "onSavePreviewFile"
  | "onClosePreviewFile"
  | "onMentionFile"
  | "gitDiffPreview"
  | "onCloseGitDiff"
  | "onRollbackCheckpoint"
  | "onNotify"
>) {
  const [selectedCheckpoint, setSelectedCheckpoint] = useState<Checkpoint | null>(null);
  const [activeDiff, setActiveDiff] = useState<FileDiff | null>(null);
  const [rollingBack, setRollingBack] = useState<string | null>(null);
  const [savingFile, setSavingFile] = useState(false);

  useEffect(() => {
    setSelectedCheckpoint(null);
    setActiveDiff(null);
  }, [sessionId]);

  const handleInspectCheckpoint = async (cpId: string) => {
    try {
      const cp = await ipc.getCheckpoint(cpId);
      setSelectedCheckpoint(cp);
      if (cp.files.length > 0) {
        const f = cp.files[0];
        const diff = await ipc.getFileDiff({
          before: f.contentBefore,
          after: f.contentAfter,
          path: f.path,
        });
        setActiveDiff(diff);
      } else {
        setActiveDiff(null);
      }
    } catch (err) {
      onNotify("error", "Failed to load checkpoint", String(err));
    }
  };

  const handleSelectSnapshotFile = async (cp: Checkpoint, idx: number) => {
    const f = cp.files[idx];
    try {
      const diff = await ipc.getFileDiff({
        before: f.contentBefore,
        after: f.contentAfter,
        path: f.path,
      });
      setActiveDiff(diff);
    } catch (err) {
      onNotify("error", "Failed to compute diff", String(err));
    }
  };

  const handleRollback = async (cpId: string) => {
    setRollingBack(cpId);
    try {
      await onRollbackCheckpoint(cpId);
    } finally {
      setRollingBack(null);
    }
  };

  // Inline File Preview / Editor takes priority when opened
  if (previewFile) {
    const lang = getLanguageFromPath(previewFile.filePath);
    return (
      <div className="flex h-full flex-col overflow-hidden">
        <div className="flex items-center justify-between gap-2 border-b border-slate-200 bg-white px-2.5 py-2 dark:border-zinc-800 dark:bg-zinc-900/70">
          <div className="flex min-w-0 items-center gap-1.5">
            <Code2 className="h-3.5 w-3.5 shrink-0 text-amber-400" />
            <span
              className="truncate font-mono text-[11px] font-medium"
              title={previewFile.filePath}
            >
              {pathBasename(previewFile.filePath)}
              {previewFile.jumpLine ? `:${previewFile.jumpLine}` : ""}
            </span>
            {lang && (
              <span className="rounded bg-slate-100 px-1 py-0.5 font-mono text-[9px] text-slate-500 dark:bg-zinc-800 dark:text-zinc-400">
                {lang}
              </span>
            )}
            {previewFile.isDirty && (
              <span className="h-1.5 w-1.5 rounded-full bg-amber-400" title="Unsaved changes" />
            )}
          </div>
          <div className="flex shrink-0 items-center gap-1">
            <button
              type="button"
              onClick={() => onMentionFile(previewFile.filePath)}
              className="rounded p-1 text-slate-400 hover:bg-amber-500/15 hover:text-amber-400"
              title="Mention file in composer"
            >
              <AtSign className="h-3.5 w-3.5" />
            </button>
            <button
              type="button"
              disabled={!previewFile.isDirty || savingFile}
              onClick={async () => {
                setSavingFile(true);
                try {
                  await onSavePreviewFile();
                } finally {
                  setSavingFile(false);
                }
              }}
              className="inline-flex items-center gap-1 rounded bg-amber-500 px-2 py-0.5 text-[10px] font-semibold text-zinc-950 disabled:opacity-40"
            >
              <Save className="h-2.5 w-2.5" />
              <span>{savingFile ? "…" : "Save"}</span>
            </button>
            <button
              type="button"
              onClick={onClosePreviewFile}
              className="rounded p-1 text-slate-400 hover:text-slate-100"
              title="Close file viewer"
            >
              <X className="h-3.5 w-3.5" />
            </button>
          </div>
        </div>
        <div className="min-h-0 flex-1 overflow-hidden bg-slate-50 dark:bg-zinc-950">
          <Suspense
            fallback={
              <div className="p-3 font-mono text-xs text-slate-400">
                Loading CodeMirror editor…
              </div>
            }
          >
            <LazyCodeMirrorEditor
              value={previewFile.content}
              filePath={previewFile.filePath}
              theme={theme}
              fontSize={Math.max(11, fontSize - 1)}
              jumpLine={previewFile.jumpLine}
              onChange={onChangePreviewContent}
            />
          </Suspense>
        </div>
        {previewDiagnostics.length > 0 && (
          <div className="max-h-32 shrink-0 space-y-1 overflow-y-auto border-t border-slate-200 bg-slate-100/90 p-2 font-mono text-[10px] dark:border-zinc-800 dark:bg-zinc-900">
            <div className="text-[9.5px] font-semibold uppercase tracking-wider text-amber-500">
              LSP Diagnostics ({previewDiagnostics.length})
            </div>
            {previewDiagnostics.map((d, i) => (
              <div
                key={i}
                className={
                  d.severity.toLowerCase().includes("err")
                    ? "text-rose-400"
                    : "text-amber-400"
                }
              >
                L{d.line}:{d.column} [{d.severity}] {d.message}
              </div>
            ))}
          </div>
        )}
      </div>
    );
  }

  return (
    <div className="h-full space-y-3 overflow-y-auto p-3 text-xs">
      {/* Active Git Diff Preview */}
      {gitDiffPreview && (
        <div className="space-y-1.5">
          <div className="flex items-center justify-between">
            <span className="text-[10.5px] font-semibold uppercase tracking-wider text-sky-500">
              Git Diff {gitDiffPreview.staged ? "(staged)" : "(working)"}
            </span>
            <button
              type="button"
              onClick={onCloseGitDiff}
              className="rounded p-0.5 text-slate-400 hover:text-slate-200"
            >
              <X className="h-3.5 w-3.5" />
            </button>
          </div>
          <DiffViewer
            unifiedText={gitDiffPreview.rawDiff}
            filePath={gitDiffPreview.filePath}
            maxHeightClass="max-h-96"
          />
        </div>
      )}

      {/* Checkpoints Timeline */}
      <section className="space-y-2">
        <div className="flex items-center gap-1.5 text-[10.5px] font-semibold uppercase tracking-wider text-slate-500 dark:text-zinc-400">
          <History className="h-3.5 w-3.5 text-amber-400" />
          <span>Checkpoints ({checkpoints.length})</span>
        </div>

        {checkpoints.length === 0 ? (
          <p className="rounded-lg border border-dashed border-slate-300 p-3 text-[11px] text-slate-400 dark:border-zinc-800 dark:text-zinc-500">
            Turn-by-turn file snapshots appear here automatically before the agent edits files.
            Click any file in Explorer to preview/edit it here.
          </p>
        ) : (
          <div className="space-y-1.5">
            {checkpoints.map((cp) => {
              const selected = selectedCheckpoint?.id === cp.id;
              return (
                <div
                  key={cp.id}
                  className={`rounded-lg border p-2.5 transition ${
                    selected
                      ? "border-amber-500/50 bg-amber-500/10"
                      : "border-slate-200 bg-white hover:border-slate-300 dark:border-zinc-800 dark:bg-zinc-900/60 dark:hover:border-zinc-700"
                  }`}
                >
                  <div className="flex items-start justify-between gap-2">
                    <button
                      type="button"
                      onClick={() => void handleInspectCheckpoint(cp.id)}
                      className="min-w-0 flex-1 text-left"
                    >
                      <div className="truncate font-medium text-slate-800 dark:text-zinc-100">
                        {cp.label}
                      </div>
                      <div className="font-mono text-[10px] text-slate-400 dark:text-zinc-500">
                        {cp.fileCount} file{cp.fileCount === 1 ? "" : "s"} ·{" "}
                        {formatRelativeTime(cp.createdAt)}
                      </div>
                    </button>
                    <button
                      type="button"
                      disabled={rollingBack === cp.id}
                      onClick={() => void handleRollback(cp.id)}
                      className="inline-flex shrink-0 items-center gap-1 rounded border border-amber-500/40 bg-amber-500/15 px-2 py-0.5 text-[10px] font-medium text-amber-600 hover:bg-amber-500/25 disabled:opacity-40 dark:text-amber-300"
                      title="Rewind workspace files to this checkpoint"
                    >
                      <RotateCcw className="h-2.5 w-2.5" />
                      <span>{rollingBack === cp.id ? "…" : "Rewind"}</span>
                    </button>
                  </div>

                  {selected && selectedCheckpoint.files.length > 0 && (
                    <div className="mt-2 flex flex-wrap gap-1 border-t border-amber-500/20 pt-2">
                      {selectedCheckpoint.files.map((f, idx) => (
                        <button
                          key={f.path}
                          type="button"
                          onClick={() => void handleSelectSnapshotFile(selectedCheckpoint, idx)}
                          className="rounded border border-slate-200 bg-white px-1.5 py-0.5 font-mono text-[9.5px] hover:border-amber-500/50 dark:border-zinc-700 dark:bg-zinc-950"
                        >
                          {pathBasename(f.path)}
                        </button>
                      ))}
                    </div>
                  )}
                </div>
              );
            })}
          </div>
        )}
      </section>

      {activeDiff && (
        <div className="space-y-1.5">
          <div className="text-[10.5px] font-semibold uppercase tracking-wider text-slate-500 dark:text-zinc-400">
            Snapshot Diff
          </div>
          <DiffViewer diff={activeDiff} maxHeightClass="max-h-96" />
        </div>
      )}
    </div>
  );
}
