import { useCallback, useEffect, useState } from "react";
import {
  Bot,
  FileText,
  FolderInput,
  MessageSquareText,
  Play,
  Plug,
  PlugZap,
  Plus,
  RefreshCw,
  Trash2,
  Wrench,
} from "lucide-react";
import type {
  McpPromptInfo,
  McpPromptResult,
  McpResourceInfo,
  McpResourceReadResult,
  McpServerConfig,
  McpServerStatus,
  McpToolCallResult,
  McpToolInfo,
  McpTransport,
  SubagentInfo,
} from "../../types/ipc";
import type { SubagentActivityEntry } from "../../types/ui";
import { formatTokens, parseCliArgs, randomId } from "../../lib/format";
import { ipc } from "../../lib/ipc";
import { useConfirmDelete } from "../ConfirmDeleteModal";

interface SubagentsMcpPanelProps {
  workspacePath: string;
  subagents: SubagentInfo[];
  subagentActivities: Record<string, SubagentActivityEntry[]>;
  onRefreshSubagents: () => void;
  onInsertPromptSnippet: (snippet: string) => void;
  onNotify: (kind: "success" | "error" | "info" | "warning", title: string, detail?: string) => void;
}

export function SubagentsMcpPanel({
  workspacePath,
  subagents,
  subagentActivities,
  onRefreshSubagents,
  onInsertPromptSnippet,
  onNotify,
}: SubagentsMcpPanelProps) {
  const confirmDelete = useConfirmDelete();
  const [servers, setServers] = useState<McpServerStatus[]>([]);
  const [showAdd, setShowAdd] = useState(false);
  const [name, setName] = useState("");
  const [transport, setTransport] = useState<McpTransport>("stdio");
  const [command, setCommand] = useState("");
  const [argsText, setArgsText] = useState("");
  const [url, setUrl] = useState("");
  const [busyId, setBusyId] = useState<string | null>(null);

  // Interactive tool tester
  const [activeTool, setActiveTool] = useState<McpToolInfo | null>(null);
  const [toolArgsJson, setToolArgsJson] = useState("{}");
  const [toolResult, setToolResult] = useState<McpToolCallResult | null>(null);
  const [callingTool, setCallingTool] = useState(false);

  // Resource & Prompt readers
  const [resourceResult, setResourceResult] = useState<McpResourceReadResult | null>(null);
  const [activePrompt, setActivePrompt] = useState<McpPromptInfo | null>(null);
  const [promptArgsJson, setPromptArgsJson] = useState("{}");
  const [promptResult, setPromptResult] = useState<McpPromptResult | null>(null);

  const loadServers = useCallback(async () => {
    try {
      const list = await ipc.listMcpServers();
      setServers(list);
    } catch {
      // ignore preview errors
    }
  }, []);

  useEffect(() => {
    void loadServers();
  }, [loadServers]);

  const handleAddServer = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!name.trim()) return;
    const cfg: McpServerConfig = {
      id: randomId("mcp"),
      name: name.trim(),
      transport,
      command: transport === "stdio" ? command.trim() || undefined : undefined,
      args: transport === "stdio" ? parseCliArgs(argsText) : [],
      env: {},
      url: transport !== "stdio" ? url.trim() || undefined : undefined,
      headers: {},
      enabled: true,
      scope: "user",
    };
    try {
      await ipc.upsertMcpServer(cfg);
      await loadServers();
      setName("");
      setCommand("");
      setArgsText("");
      setUrl("");
      setShowAdd(false);
      onNotify("success", `Added MCP server "${cfg.name}"`);
    } catch (err) {
      onNotify("error", "Failed to add MCP server", String(err));
    }
  };

  const handleImport = async () => {
    if (!workspacePath) return;
    try {
      const prevIds = new Set(servers.map((s) => s.config.id));
      const imported = await ipc.importWorkspaceMcpServers(workspacePath);
      const addedCount = imported.filter((s) => !prevIds.has(s.config.id)).length;
      setServers(imported);
      onNotify(
        addedCount > 0 ? "success" : "info",
        addedCount > 0
          ? `Imported ${addedCount} new MCP server${addedCount === 1 ? "" : "s"}`
          : "No new servers found in .mcp.json",
        `${imported.length} total configured`,
      );
    } catch (err) {
      onNotify("error", "MCP import failed", String(err));
    }
  };

  const handleConnect = async (srv: McpServerStatus) => {
    setBusyId(srv.config.id);
    try {
      const updated =
        srv.state === "connected"
          ? await ipc.disconnectMcpServer(srv.config.id)
          : await ipc.connectMcpServer(srv.config.id);
      setServers((prev) =>
        prev.map((s) => (s.config.id === updated.config.id ? updated : s)),
      );
      onNotify(
        "success",
        `${srv.config.name}: ${updated.state}`,
        `${updated.tools.length} tools`,
      );
    } catch (err) {
      onNotify("error", `MCP ${srv.config.name} error`, String(err));
    } finally {
      setBusyId(null);
    }
  };

  const handleDelete = async (srv: McpServerStatus) => {
    const confirmed = await confirmDelete({
      title: "Remove MCP server?",
      itemName: srv.config.name,
      confirmLabel: "Confirm Remove",
    });
    if (!confirmed) return;
    try {
      await ipc.deleteMcpServer(srv.config.id);
      setServers((prev) => prev.filter((s) => s.config.id !== srv.config.id));
      if (activeTool?.serverId === srv.config.id) setActiveTool(null);
      onNotify("info", "MCP server removed");
    } catch (err) {
      onNotify("error", "Delete failed", String(err));
    }
  };

  const handleReadResource = async (res: McpResourceInfo) => {
    try {
      const out = await ipc.mcpReadResource(res.serverId, res.uri);
      setResourceResult(out);
    } catch (err) {
      onNotify("error", "Resource read failed", String(err));
    }
  };

  const handleGetPrompt = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!activePrompt) return;
    let parsed: Record<string, unknown> = {};
    try {
      parsed = JSON.parse(promptArgsJson || "{}");
    } catch {
      onNotify("error", "Invalid JSON prompt arguments");
      return;
    }
    try {
      const out = await ipc.mcpGetPrompt(
        activePrompt.serverId,
        activePrompt.name,
        parsed,
      );
      setPromptResult(out);
    } catch (err) {
      onNotify("error", "Prompt fetch failed", String(err));
    }
  };

  const handleCallTool = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!activeTool) return;
    let parsedArgs: Record<string, unknown> = {};
    try {
      parsedArgs = JSON.parse(toolArgsJson || "{}");
    } catch {
      onNotify("error", "Invalid JSON arguments");
      return;
    }
    setCallingTool(true);
    try {
      const res = await ipc.callMcpTool({
        serverId: activeTool.serverId,
        toolName: activeTool.name,
        arguments: parsedArgs,
      });
      setToolResult(res);
    } catch (err) {
      onNotify("error", "MCP tool call failed", String(err));
    } finally {
      setCallingTool(false);
    }
  };

  return (
    <div className="h-full space-y-4 overflow-y-auto p-3 text-xs">
      {/* Live Subagents Section */}
      <section className="space-y-2">
        <div className="flex items-center justify-between">
          <span className="flex items-center gap-1.5 text-[10.5px] font-semibold uppercase tracking-wider text-slate-500 dark:text-zinc-400">
            <Bot className="h-3.5 w-3.5 text-violet-400" />
            <span>Parallel Subagents ({subagents.length})</span>
          </span>
          <button
            type="button"
            onClick={onRefreshSubagents}
            className="rounded p-1 text-slate-400 hover:text-slate-900 dark:hover:text-zinc-100"
            title="Refresh subagents"
          >
            <RefreshCw className="h-3 w-3" />
          </button>
        </div>

        {subagents.length === 0 ? (
          <p className="rounded-lg border border-dashed border-slate-300 p-3 text-[11px] text-slate-400 dark:border-zinc-800 dark:text-zinc-500">
            No subagents spawned in this session yet.
          </p>
        ) : (
          <div className="space-y-2">
            {subagents.map((sa) => {
              const acts = subagentActivities[sa.id] ?? [];
              return (
                <div
                  key={sa.id}
                  className="space-y-1.5 rounded-lg border border-violet-500/30 bg-violet-500/5 p-2.5"
                >
                  <div className="flex items-center justify-between gap-2">
                    <span className="truncate font-semibold text-violet-700 dark:text-violet-300">
                      {sa.name}
                    </span>
                    <span
                      className={`rounded-full px-1.5 py-0.5 text-[9.5px] font-semibold uppercase ${
                        sa.status === "running"
                          ? "animate-pulse bg-amber-500/20 text-amber-400"
                          : sa.status === "completed"
                            ? "bg-emerald-500/20 text-emerald-400"
                            : "bg-rose-500/20 text-rose-400"
                      }`}
                    >
                      {sa.status}
                    </span>
                  </div>
                  <div className="flex items-center justify-between font-mono text-[10px] text-slate-500 dark:text-zinc-400">
                    <span className="truncate">{sa.model}</span>
                    <span>
                      {sa.toolCalls} calls · {formatTokens(sa.inputTokens + sa.outputTokens)} tok
                    </span>
                  </div>
                  {(sa.branch || sa.worktreePath) && (
                    <div
                      className="truncate rounded border border-sky-500/30 bg-sky-500/10 px-1.5 py-0.5 font-mono text-[9.5px] text-sky-400"
                      title={sa.worktreePath}
                    >
                      wt: {sa.branch || sa.worktreePath}
                    </div>
                  )}
                  <p className="line-clamp-2 text-[11px] text-slate-600 dark:text-zinc-300">
                    {sa.resultSummary || sa.description}
                  </p>
                  {acts.length > 0 && (
                    <div className="max-h-24 overflow-y-auto rounded bg-slate-900/90 p-1.5 font-mono text-[10px] text-zinc-300">
                      {acts.slice(-5).map((a) => (
                        <div key={a.id} className="truncate">
                          {a.toolName ? `[${a.toolName}] ` : ""}
                          {a.text}
                        </div>
                      ))}
                    </div>
                  )}
                </div>
              );
            })}
          </div>
        )}
      </section>

      {/* External MCP Host Section */}
      <section className="space-y-2 border-t border-slate-200 pt-3 dark:border-zinc-800">
        <div className="flex items-center justify-between gap-1">
          <span className="flex items-center gap-1.5 text-[10.5px] font-semibold uppercase tracking-wider text-slate-500 dark:text-zinc-400">
            <Plug className="h-3.5 w-3.5 text-sky-400" />
            <span>MCP Servers ({servers.length})</span>
          </span>
          <div className="flex items-center gap-1">
            <button
              type="button"
              onClick={() => void handleImport()}
              className="inline-flex items-center gap-1 rounded border border-slate-200 px-1.5 py-0.5 text-[10px] hover:border-sky-500/50 hover:text-sky-500 dark:border-zinc-700"
              title="Import .mcp.json from workspace"
            >
              <FolderInput className="h-3 w-3" />
              <span>Import</span>
            </button>
            <button
              type="button"
              onClick={() => setShowAdd((v) => !v)}
              className="inline-flex items-center gap-1 rounded bg-sky-500/20 px-1.5 py-0.5 text-[10px] font-medium text-sky-600 dark:text-sky-300"
            >
              <Plus className="h-3 w-3" />
              <span>Add</span>
            </button>
          </div>
        </div>

        {/* Add Server Form */}
        {showAdd && (
          <form
            onSubmit={handleAddServer}
            className="space-y-2 rounded-lg border border-slate-200 bg-white p-2.5 dark:border-zinc-700 dark:bg-zinc-900"
          >
            <div className="flex gap-1.5">
              <input
                type="text"
                value={name}
                onChange={(e) => setName(e.target.value)}
                placeholder="Server name"
                className="min-w-0 flex-1 rounded border border-slate-200 bg-slate-50 px-2 py-1 text-[11px] dark:border-zinc-700 dark:bg-zinc-950"
              />
              <select
                value={transport}
                onChange={(e) => setTransport(e.target.value as McpTransport)}
                className="rounded border border-slate-200 bg-slate-50 px-1.5 py-1 text-[11px] dark:border-zinc-700 dark:bg-zinc-950"
              >
                <option value="stdio">stdio</option>
                <option value="http">http</option>
                <option value="sse">sse</option>
              </select>
            </div>
            {transport === "stdio" ? (
              <>
                <input
                  type="text"
                  value={command}
                  onChange={(e) => setCommand(e.target.value)}
                  placeholder="Command (e.g. npx)"
                  className="w-full rounded border border-slate-200 bg-slate-50 px-2 py-1 font-mono text-[10.5px] dark:border-zinc-700 dark:bg-zinc-950"
                />
                <input
                  type="text"
                  value={argsText}
                  onChange={(e) => setArgsText(e.target.value)}
                  placeholder="Args (space-separated)"
                  className="w-full rounded border border-slate-200 bg-slate-50 px-2 py-1 font-mono text-[10.5px] dark:border-zinc-700 dark:bg-zinc-950"
                />
              </>
            ) : (
              <input
                type="text"
                value={url}
                onChange={(e) => setUrl(e.target.value)}
                placeholder="http://127.0.0.1:31415/mcp"
                className="w-full rounded border border-slate-200 bg-slate-50 px-2 py-1 font-mono text-[10.5px] dark:border-zinc-700 dark:bg-zinc-950"
              />
            )}
            <div className="flex justify-end gap-1.5">
              <button
                type="button"
                onClick={() => setShowAdd(false)}
                className="rounded px-2 py-1 text-[10.5px] text-slate-400"
              >
                Cancel
              </button>
              <button
                type="submit"
                disabled={!name.trim()}
                className="rounded bg-amber-500 px-2.5 py-1 text-[10.5px] font-semibold text-zinc-950 disabled:opacity-40"
              >
                Save Server
              </button>
            </div>
          </form>
        )}

        {/* Server List */}
        {servers.length === 0 ? (
          <p className="rounded-lg border border-dashed border-slate-300 p-3 text-[11px] text-slate-400 dark:border-zinc-800 dark:text-zinc-500">
            No MCP servers configured. Add a stdio/HTTP server or import <code>.mcp.json</code>.
          </p>
        ) : (
          <div className="space-y-2">
            {servers.map((srv) => {
              const connected = srv.state === "connected";
              return (
                <div
                  key={srv.config.id}
                  className="space-y-2 rounded-lg border border-slate-200 bg-white p-2.5 dark:border-zinc-800 dark:bg-zinc-900/60"
                >
                  <div className="flex items-center justify-between gap-2">
                    <div className="flex min-w-0 items-center gap-1.5">
                      <span
                        className={`h-2 w-2 shrink-0 rounded-full ${
                          connected
                            ? "bg-emerald-400"
                            : srv.state === "error"
                              ? "bg-rose-500"
                              : srv.state === "connecting"
                                ? "animate-pulse bg-amber-400"
                                : "bg-zinc-500"
                        }`}
                      />
                      <span className="truncate font-semibold">{srv.config.name}</span>
                      <span className="rounded bg-slate-100 px-1 py-0.5 font-mono text-[9px] text-slate-500 dark:bg-zinc-800 dark:text-zinc-400">
                        {srv.config.transport}
                      </span>
                    </div>
                    <div className="flex shrink-0 items-center gap-1">
                      <button
                        type="button"
                        disabled={busyId === srv.config.id}
                        onClick={() => void handleConnect(srv)}
                        className={`inline-flex items-center gap-1 rounded px-1.5 py-0.5 text-[10px] font-medium ${
                          connected
                            ? "bg-amber-500/15 text-amber-500"
                            : "bg-emerald-500/15 text-emerald-600 dark:text-emerald-300"
                        }`}
                      >
                        <PlugZap className="h-3 w-3" />
                        <span>{connected ? "Disconnect" : "Connect"}</span>
                      </button>
                      <button
                        type="button"
                        onClick={() => void handleDelete(srv)}
                        className="rounded p-1 text-slate-400 hover:text-rose-400"
                        title="Delete MCP server"
                      >
                        <Trash2 className="h-3 w-3" />
                      </button>
                    </div>
                  </div>

                  {srv.error && (
                    <p className="rounded bg-rose-500/10 px-2 py-1 text-[10.5px] text-rose-400">
                      {srv.error}
                    </p>
                  )}

                  {srv.tools.length > 0 && (
                    <div className="flex flex-wrap gap-1">
                      {srv.tools.map((t) => (
                        <button
                          key={t.name}
                          type="button"
                          onClick={() => {
                            setActiveTool(t);
                            setToolArgsJson("{}");
                            setToolResult(null);
                          }}
                          className={`inline-flex items-center gap-1 rounded border px-1.5 py-0.5 font-mono text-[9.5px] transition ${
                            activeTool?.name === t.name &&
                            activeTool?.serverId === t.serverId
                              ? "border-amber-500/60 bg-amber-500/20 text-amber-600 dark:text-amber-300"
                              : "border-slate-200 bg-slate-50 text-slate-600 hover:border-sky-500/50 dark:border-zinc-800 dark:bg-zinc-950 dark:text-zinc-300"
                          }`}
                          title={t.description || t.name}
                        >
                          <Wrench className="h-2.5 w-2.5" />
                          <span>{t.name}</span>
                        </button>
                      ))}
                    </div>
                  )}

                  {srv.resources.length > 0 && (
                    <div className="flex flex-wrap gap-1 border-t border-slate-200/70 pt-1.5 dark:border-zinc-800/70">
                      {srv.resources.map((res) => (
                        <button
                          key={res.uri}
                          type="button"
                          onClick={() => void handleReadResource(res)}
                          className="inline-flex items-center gap-1 rounded border border-emerald-500/30 bg-emerald-500/10 px-1.5 py-0.5 font-mono text-[9.5px] text-emerald-500 hover:bg-emerald-500/20"
                          title={res.uri}
                        >
                          <FileText className="h-2.5 w-2.5" />
                          <span>{res.name}</span>
                        </button>
                      ))}
                    </div>
                  )}

                  {srv.prompts && srv.prompts.length > 0 && (
                    <div className="flex flex-wrap gap-1 border-t border-slate-200/70 pt-1.5 dark:border-zinc-800/70">
                      {srv.prompts.map((pr) => (
                        <button
                          key={pr.name}
                          type="button"
                          onClick={() => {
                            setActivePrompt(pr);
                            setPromptArgsJson("{}");
                            setPromptResult(null);
                          }}
                          className="inline-flex items-center gap-1 rounded border border-violet-500/30 bg-violet-500/10 px-1.5 py-0.5 font-mono text-[9.5px] text-violet-400 hover:bg-violet-500/20"
                          title={pr.description || pr.name}
                        >
                          <MessageSquareText className="h-2.5 w-2.5" />
                          <span>{pr.name}</span>
                        </button>
                      ))}
                    </div>
                  )}
                </div>
              );
            })}
          </div>
        )}

        {/* Interactive MCP Tool Tester */}
        {activeTool && (
          <form
            onSubmit={handleCallTool}
            className="space-y-2 rounded-lg border border-amber-500/35 bg-amber-500/5 p-2.5"
          >
            <div className="flex items-center justify-between">
              <span className="font-mono text-[11px] font-semibold text-amber-600 dark:text-amber-300">
                Test: {activeTool.name}
              </span>
              <button
                type="button"
                onClick={() => setActiveTool(null)}
                className="text-[10px] text-slate-400 hover:text-slate-200"
              >
                Close
              </button>
            </div>
            {activeTool.description && (
              <p className="text-[10.5px] text-slate-500 dark:text-zinc-400">
                {activeTool.description}
              </p>
            )}
            <textarea
              value={toolArgsJson}
              onChange={(e) => setToolArgsJson(e.target.value)}
              rows={3}
              className="w-full rounded border border-slate-200 bg-white p-2 font-mono text-[10.5px] dark:border-zinc-700 dark:bg-zinc-950"
            />
            <button
              type="submit"
              disabled={callingTool}
              className="inline-flex w-full items-center justify-center gap-1 rounded bg-amber-500 py-1 text-[11px] font-semibold text-zinc-950 disabled:opacity-50"
            >
              <Play className="h-3 w-3" />
              <span>{callingTool ? "Calling…" : "Invoke Tool"}</span>
            </button>
            {toolResult && (
              <pre
                className={`max-h-40 overflow-auto rounded border p-2 font-mono text-[10px] ${
                  toolResult.isError
                    ? "border-rose-500/30 bg-rose-500/10 text-rose-300"
                    : "border-slate-200 bg-white text-slate-700 dark:border-zinc-800 dark:bg-zinc-950 dark:text-zinc-300"
                }`}
              >
                {JSON.stringify(toolResult.content, null, 2)}
              </pre>
            )}
          </form>
        )}

        {/* Resource Preview */}
        {resourceResult && (
          <div className="space-y-1.5 rounded-lg border border-emerald-500/35 bg-emerald-500/5 p-2.5">
            <div className="flex items-center justify-between">
              <span className="truncate font-mono text-[10.5px] font-semibold text-emerald-500">
                {resourceResult.uri}
              </span>
              <button
                type="button"
                onClick={() => setResourceResult(null)}
                className="text-[10px] text-slate-400"
              >
                Close
              </button>
            </div>
            <pre className="max-h-40 overflow-auto whitespace-pre-wrap rounded border border-slate-200 bg-white p-2 font-mono text-[10px] dark:border-zinc-800 dark:bg-zinc-950">
              {JSON.stringify(resourceResult.contents, null, 2)}
            </pre>
          </div>
        )}

        {/* Prompt Preview & Insert */}
        {activePrompt && (
          <form
            onSubmit={handleGetPrompt}
            className="space-y-2 rounded-lg border border-violet-500/35 bg-violet-500/5 p-2.5"
          >
            <div className="flex items-center justify-between">
              <span className="font-mono text-[11px] font-semibold text-violet-400">
                Prompt: {activePrompt.name}
              </span>
              <button
                type="button"
                onClick={() => {
                  setActivePrompt(null);
                  setPromptResult(null);
                }}
                className="text-[10px] text-slate-400"
              >
                Close
              </button>
            </div>
            <textarea
              value={promptArgsJson}
              onChange={(e) => setPromptArgsJson(e.target.value)}
              rows={2}
              className="w-full rounded border border-slate-200 bg-white p-2 font-mono text-[10.5px] dark:border-zinc-700 dark:bg-zinc-950"
            />
            <div className="flex gap-1.5">
              <button
                type="submit"
                className="flex-1 rounded bg-violet-500/20 py-1 text-[10.5px] font-medium text-violet-400"
              >
                Render Prompt
              </button>
              {promptResult && (
                <button
                  type="button"
                  onClick={() => {
                    onInsertPromptSnippet(
                      JSON.stringify(promptResult.messages, null, 2),
                    );
                    onNotify("success", "Inserted MCP prompt into composer");
                  }}
                  className="rounded bg-amber-500 px-2.5 py-1 text-[10.5px] font-semibold text-zinc-950"
                >
                  Insert
                </button>
              )}
            </div>
            {promptResult && (
              <pre className="max-h-36 overflow-auto whitespace-pre-wrap rounded border border-slate-200 bg-white p-2 font-mono text-[10px] dark:border-zinc-800 dark:bg-zinc-950">
                {JSON.stringify(promptResult.messages, null, 2)}
              </pre>
            )}
          </form>
        )}
      </section>
    </div>
  );
}
