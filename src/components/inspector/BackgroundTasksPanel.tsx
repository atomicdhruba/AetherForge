import { useCallback, useEffect, useState } from "react";
import { Play, RefreshCw, Square, Terminal } from "lucide-react";
import type { BackgroundTaskInfo, BackgroundTaskOutput } from "../../types/ipc";
import { formatBytes, formatRelativeTime } from "../../lib/format";
import { ipc } from "../../lib/ipc";

interface BackgroundTasksPanelProps {
  sessionId: string | null;
  workspacePath: string;
  tasks: BackgroundTaskInfo[];
  onTasksChange: (tasks: BackgroundTaskInfo[]) => void;
  onNotify: (
    kind: "success" | "error" | "info" | "warning",
    title: string,
    detail?: string,
  ) => void;
}

export function BackgroundTasksPanel({
  sessionId,
  workspacePath,
  tasks,
  onTasksChange,
  onNotify,
}: BackgroundTasksPanelProps) {
  const [command, setCommand] = useState("");
  const [starting, setStarting] = useState(false);
  const [selectedId, setSelectedId] = useState<string | null>(null);
  const [output, setOutput] = useState<BackgroundTaskOutput | null>(null);
  const [loadingOut, setLoadingOut] = useState(false);

  const refresh = useCallback(async () => {
    try {
      const list = await ipc.bgList(sessionId ?? undefined);
      onTasksChange(list);
    } catch {
      // ignore in preview
    }
  }, [onTasksChange, sessionId]);

  useEffect(() => {
    void refresh();
  }, [refresh]);

  const loadOutput = useCallback(
    async (taskId: string) => {
      setSelectedId(taskId);
      setLoadingOut(true);
      try {
        const out = await ipc.bgOutput(taskId);
        setOutput(out);
      } catch (err) {
        onNotify("error", "Failed to read task output", String(err));
      } finally {
        setLoadingOut(false);
      }
    },
    [onNotify],
  );

  const handleStart = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!command.trim()) return;
    setStarting(true);
    try {
      const task = await ipc.bgStart(
        sessionId || "global",
        workspacePath || ".",
        command.trim(),
      );
      setCommand("");
      onTasksChange([task, ...tasks.filter((t) => t.id !== task.id)]);
      setSelectedId(task.id);
      onNotify("success", "Background task started", task.command);
    } catch (err) {
      onNotify("error", "Failed to start background task", String(err));
    } finally {
      setStarting(false);
    }
  };

  const handleKill = async (taskId: string) => {
    try {
      const updated = await ipc.bgKill(taskId);
      onTasksChange(tasks.map((t) => (t.id === updated.id ? updated : t)));
      if (selectedId === taskId) {
        void loadOutput(taskId);
      }
      onNotify("info", "Task killed");
    } catch (err) {
      onNotify("error", "Kill failed", String(err));
    }
  };

  return (
    <div className="flex h-full flex-col gap-3 overflow-y-auto p-3 text-xs">
      <div className="flex items-center justify-between">
        <span className="flex items-center gap-1.5 text-[10.5px] font-semibold uppercase tracking-wider text-slate-500 dark:text-zinc-400">
          <Terminal className="h-3.5 w-3.5 text-amber-400" />
          <span>Background Tasks ({tasks.length})</span>
        </span>
        <button
          type="button"
          onClick={() => void refresh()}
          className="rounded border border-slate-200 p-1 text-slate-500 hover:text-slate-900 dark:border-zinc-700 dark:text-zinc-400"
          title="Refresh tasks"
        >
          <RefreshCw className="h-3 w-3" />
        </button>
      </div>

      {/* Quick Runner */}
      <form onSubmit={handleStart} className="flex gap-1">
        <input
          type="text"
          value={command}
          onChange={(e) => setCommand(e.target.value)}
          placeholder="Run background command…"
          className="min-w-0 flex-1 rounded border border-slate-200 bg-white px-2 py-1 font-mono text-[11px] focus:border-amber-500 focus:outline-none dark:border-zinc-700 dark:bg-zinc-950"
        />
        <button
          type="submit"
          disabled={starting || !command.trim()}
          className="inline-flex items-center gap-1 rounded bg-amber-500 px-2.5 py-1 text-[10.5px] font-semibold text-zinc-950 hover:bg-amber-400 disabled:opacity-40"
        >
          <Play className="h-3 w-3" />
          <span>Run</span>
        </button>
      </form>

      {/* Task List */}
      {tasks.length === 0 ? (
        <p className="rounded-lg border border-dashed border-slate-300 p-3 text-[11px] text-slate-400 dark:border-zinc-800 dark:text-zinc-500">
          No background tasks yet. Agents or the quick runner can spawn long-running builds/servers here.
        </p>
      ) : (
        <div className="space-y-1.5">
          {tasks.map((t) => {
            const selected = selectedId === t.id;
            return (
              <div
                key={t.id}
                className={`rounded-lg border p-2 transition ${
                  selected
                    ? "border-amber-500/50 bg-amber-500/10"
                    : "border-slate-200 bg-white dark:border-zinc-800 dark:bg-zinc-900/60"
                }`}
              >
                <div className="flex items-start justify-between gap-2">
                  <button
                    type="button"
                    onClick={() => void loadOutput(t.id)}
                    className="min-w-0 flex-1 text-left"
                  >
                    <div className="truncate font-mono text-[11px] font-medium text-slate-900 dark:text-zinc-100">
                      {t.command}
                    </div>
                    <div className="mt-0.5 flex items-center gap-2 font-mono text-[9.5px] text-slate-400">
                      <span
                        className={
                          t.status === "running"
                            ? "text-amber-400 font-semibold"
                            : t.status === "completed"
                              ? "text-emerald-400"
                              : "text-rose-400"
                        }
                      >
                        {t.status}
                        {t.exitCode !== undefined ? ` (${t.exitCode})` : ""}
                      </span>
                      <span>{formatBytes(t.outputBytes)}</span>
                      <span>{formatRelativeTime(t.startedAt)}</span>
                    </div>
                  </button>
                  {t.status === "running" && (
                    <button
                      type="button"
                      onClick={() => void handleKill(t.id)}
                      className="rounded border border-rose-500/40 bg-rose-500/15 p-1 text-rose-400 hover:bg-rose-500/25"
                      title="Kill task"
                    >
                      <Square className="h-3 w-3 fill-current" />
                    </button>
                  )}
                </div>
              </div>
            );
          })}
        </div>
      )}

      {/* Output Viewer */}
      {selectedId && (
        <div className="space-y-1.5 border-t border-slate-200 pt-2.5 dark:border-zinc-800">
          <div className="flex items-center justify-between">
            <span className="text-[10px] font-semibold uppercase tracking-wider text-slate-500 dark:text-zinc-400">
              Output {output?.truncated ? "(truncated)" : ""}
            </span>
            <button
              type="button"
              onClick={() => void loadOutput(selectedId)}
              disabled={loadingOut}
              className="text-[10px] text-amber-500 hover:underline"
            >
              {loadingOut ? "Loading…" : "Refresh output"}
            </button>
          </div>
          {output && (
            <div className="space-y-1.5">
              <pre className="max-h-56 overflow-auto whitespace-pre-wrap rounded-md border border-slate-200 bg-slate-950 p-2 font-mono text-[10.5px] text-zinc-200 dark:border-zinc-800">
                {output.stdout || "(no stdout)"}
              </pre>
              {output.stderr && (
                <pre className="max-h-36 overflow-auto whitespace-pre-wrap rounded-md border border-rose-500/30 bg-rose-950/30 p-2 font-mono text-[10.5px] text-rose-300">
                  {output.stderr}
                </pre>
              )}
            </div>
          )}
        </div>
      )}
    </div>
  );
}
