import { useCallback, useEffect, useState } from "react";
import {
  AlertTriangle,
  Code2,
  Database,
  FileCode2,
  RefreshCw,
  Search,
  Sparkles,
} from "lucide-react";
import type {
  EmbeddingChunkHit,
  LspDiagnostic,
  LspServerStatus,
  RepoMapSummary,
  SemanticIndexStatus,
  SymbolInfo,
} from "../../types/ipc";
import { pathBasename } from "../../lib/format";
import { ipc } from "../../lib/ipc";

interface CodeIntelPanelProps {
  workspacePath: string;
  onOpenFileAtLine: (filePath: string, line?: number) => void;
  onNotify: (
    kind: "success" | "error" | "info" | "warning",
    title: string,
    detail?: string,
  ) => void;
}

type SubView = "symbols" | "lsp" | "rag";

export function CodeIntelPanel({
  workspacePath,
  onOpenFileAtLine,
  onNotify,
}: CodeIntelPanelProps) {
  const [subView, setSubView] = useState<SubView>("symbols");

  // AST RepoMap & Symbols
  const [repoMap, setRepoMap] = useState<RepoMapSummary | null>(null);
  const [symbolQuery, setSymbolQuery] = useState("");
  const [symbolHits, setSymbolHits] = useState<SymbolInfo[]>([]);
  const [loadingMap, setLoadingMap] = useState(false);

  // LSP
  const [lspServers, setLspServers] = useState<LspServerStatus[]>([]);
  const [diagnostics, setDiagnostics] = useState<LspDiagnostic[]>([]);
  const [diagFilter, setDiagFilter] = useState<"all" | "error" | "warning">("all");
  const [loadingLsp, setLoadingLsp] = useState(false);

  // Semantic RAG
  const [ragStatus, setRagStatus] = useState<SemanticIndexStatus | null>(null);
  const [ragQuery, setRagQuery] = useState("");
  const [ragHits, setRagHits] = useState<EmbeddingChunkHit[]>([]);
  const [ragModel, setRagModel] = useState("");
  const [rerankModel, setRerankModel] = useState("");
  const [indexing, setIndexing] = useState(false);
  const [searchingRag, setSearchingRag] = useState(false);

  const loadRepoMap = useCallback(async () => {
    if (!workspacePath) return;
    setLoadingMap(true);
    try {
      const map = await ipc.buildRepoMap(workspacePath, 80, 300);
      setRepoMap(map);
    } catch (err) {
      onNotify("error", "RepoMap failed", String(err));
    } finally {
      setLoadingMap(false);
    }
  }, [onNotify, workspacePath]);

  const loadLsp = useCallback(async () => {
    if (!workspacePath) return;
    setLoadingLsp(true);
    try {
      const [servers, diags] = await Promise.all([
        ipc.lspStatus(workspacePath),
        ipc.lspDiagnostics(workspacePath),
      ]);
      setLspServers(servers);
      setDiagnostics(diags);
    } catch (err) {
      onNotify("error", "LSP status failed", String(err));
    } finally {
      setLoadingLsp(false);
    }
  }, [onNotify, workspacePath]);

  const loadRagStatus = useCallback(async () => {
    if (!workspacePath) return;
    try {
      const st = await ipc.semanticIndexStatus(workspacePath);
      setRagStatus(st);
    } catch {
      // ignore offline
    }
  }, [workspacePath]);

  useEffect(() => {
    if (!workspacePath) return;
    if (subView === "symbols" && !repoMap) void loadRepoMap();
    if (subView === "lsp") void loadLsp();
    if (subView === "rag") void loadRagStatus();
  }, [subView, workspacePath, repoMap, loadRepoMap, loadLsp, loadRagStatus]);

  const handleFindSymbols = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!workspacePath || !symbolQuery.trim()) {
      setSymbolHits([]);
      return;
    }
    try {
      const hits = await ipc.findSymbols(workspacePath, symbolQuery.trim());
      setSymbolHits(hits);
    } catch (err) {
      onNotify("error", "Symbol search failed", String(err));
    }
  };

  const handleIndexWorkspace = async () => {
    if (!workspacePath) return;
    setIndexing(true);
    try {
      const st = await ipc.semanticIndexWorkspace(
        workspacePath,
        ragModel.trim() || undefined,
      );
      setRagStatus(st);
      onNotify(
        "success",
        "Semantic index updated",
        `${st.indexedFiles} files · ${st.chunkCount} chunks (${st.model || "auto"})`,
      );
    } catch (err) {
      onNotify("error", "Semantic indexing failed", String(err));
    } finally {
      setIndexing(false);
    }
  };

  const handleSearchRag = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!workspacePath || !ragQuery.trim()) return;
    setSearchingRag(true);
    try {
      const hits = await ipc.semanticSearchWorkspace(
        workspacePath,
        ragQuery.trim(),
        12,
        ragModel.trim() || undefined,
        rerankModel.trim() || undefined,
      );
      setRagHits(hits);
    } catch (err) {
      onNotify("error", "Semantic search failed", String(err));
    } finally {
      setSearchingRag(false);
    }
  };

  const displayedSymbols = symbolQuery.trim()
    ? symbolHits
    : (repoMap?.symbols ?? []).slice(0, 120);

  const visibleDiags =
    diagFilter === "all"
      ? diagnostics
      : diagnostics.filter((d) =>
          d.severity.toLowerCase().includes(diagFilter),
        );

  return (
    <div className="flex h-full flex-col overflow-hidden text-xs">
      {/* Sub-view Switcher */}
      <div className="flex shrink-0 items-center gap-1 border-b border-slate-200 bg-white px-2 py-1.5 dark:border-zinc-800 dark:bg-zinc-900/50">
        {(
          [
            { id: "symbols", label: "AST / Map", icon: Code2 },
            {
              id: "lsp",
              label: `LSP${diagnostics.length ? ` (${diagnostics.length})` : ""}`,
              icon: AlertTriangle,
            },
            { id: "rag", label: "RAG", icon: Database },
          ] as const
        ).map((tab) => {
          const Icon = tab.icon;
          return (
            <button
              key={tab.id}
              type="button"
              onClick={() => setSubView(tab.id)}
              className={`inline-flex flex-1 items-center justify-center gap-1 rounded px-2 py-1 text-[10.5px] font-medium transition ${
                subView === tab.id
                  ? "bg-amber-500/20 text-amber-700 dark:text-amber-300"
                  : "text-slate-500 hover:bg-slate-100 dark:text-zinc-400 dark:hover:bg-zinc-800"
              }`}
            >
              <Icon className="h-3 w-3" />
              <span>{tab.label}</span>
            </button>
          );
        })}
      </div>

      {/* Body */}
      <div className="min-h-0 flex-1 overflow-y-auto p-3">
        {subView === "symbols" && (
          <div className="space-y-2.5">
            <form onSubmit={handleFindSymbols} className="flex gap-1">
              <div className="relative flex-1">
                <Search className="pointer-events-none absolute left-2 top-1/2 h-3 w-3 -translate-y-1/2 text-slate-400" />
                <input
                  type="text"
                  value={symbolQuery}
                  onChange={(e) => setSymbolQuery(e.target.value)}
                  placeholder="Search AST symbols…"
                  className="w-full rounded border border-slate-200 bg-white py-1 pl-6 pr-2 text-[11px] focus:border-amber-500 focus:outline-none dark:border-zinc-700 dark:bg-zinc-950"
                />
              </div>
              <button
                type="submit"
                className="rounded bg-amber-500/20 px-2 py-1 text-[10.5px] font-medium text-amber-700 dark:text-amber-300"
              >
                Find
              </button>
              <button
                type="button"
                onClick={() => void loadRepoMap()}
                disabled={loadingMap}
                className="rounded border border-slate-200 p-1 text-slate-500 hover:text-slate-900 dark:border-zinc-700 dark:text-zinc-400 dark:hover:text-zinc-100"
                title="Rebuild tree-sitter RepoMap"
              >
                <RefreshCw
                  className={`h-3.5 w-3.5 ${loadingMap ? "animate-spin" : ""}`}
                />
              </button>
            </form>

            {repoMap && (
              <div className="flex items-center justify-between font-mono text-[10px] text-slate-500 dark:text-zinc-400">
                <span>
                  {repoMap.fileCount} files · {repoMap.symbolCount} symbols
                </span>
                {repoMap.truncated && (
                  <span className="text-amber-500">truncated</span>
                )}
              </div>
            )}

            {displayedSymbols.length === 0 ? (
              <p className="rounded-lg border border-dashed border-slate-300 p-3 text-[11px] text-slate-400 dark:border-zinc-800 dark:text-zinc-500">
                {loadingMap
                  ? "Parsing workspace AST with tree-sitter…"
                  : "No symbols found yet. Click refresh to build the RepoMap."}
              </p>
            ) : (
              <div className="space-y-1">
                {displayedSymbols.map((sym, idx) => (
                  <button
                    key={`${sym.filePath}:${sym.line}:${sym.name}:${idx}`}
                    type="button"
                    onClick={() => onOpenFileAtLine(sym.filePath, sym.line)}
                    className="flex w-full flex-col gap-0.5 rounded-md border border-slate-200 bg-white px-2.5 py-1.5 text-left transition hover:border-amber-500/40 dark:border-zinc-800 dark:bg-zinc-900/60"
                  >
                    <div className="flex items-center justify-between gap-2">
                      <div className="flex min-w-0 items-center gap-1.5">
                        <span className="shrink-0 rounded bg-violet-500/15 px-1 py-0.5 font-mono text-[9px] font-semibold text-violet-600 dark:text-violet-300">
                          {sym.kind}
                        </span>
                        <span className="truncate font-mono text-[11px] font-semibold text-slate-900 dark:text-zinc-100">
                          {sym.name}
                        </span>
                      </div>
                      <span className="shrink-0 font-mono text-[9.5px] text-slate-400">
                        {pathBasename(sym.filePath)}:{sym.line}
                      </span>
                    </div>
                    {sym.signature && (
                      <div className="truncate font-mono text-[10px] text-slate-500 dark:text-zinc-400">
                        {sym.signature}
                      </div>
                    )}
                  </button>
                ))}
              </div>
            )}
          </div>
        )}

        {subView === "lsp" && (
          <div className="space-y-3">
            <div className="flex items-center justify-between">
              <span className="text-[10.5px] font-semibold uppercase tracking-wider text-slate-500 dark:text-zinc-400">
                Language Servers
              </span>
              <button
                type="button"
                onClick={() => void loadLsp()}
                disabled={loadingLsp}
                className="rounded border border-slate-200 p-1 text-slate-500 hover:text-slate-900 dark:border-zinc-700 dark:text-zinc-400"
              >
                <RefreshCw
                  className={`h-3 w-3 ${loadingLsp ? "animate-spin" : ""}`}
                />
              </button>
            </div>

            {lspServers.length === 0 ? (
              <p className="text-[11px] text-slate-400 dark:text-zinc-500">
                No LSP servers active yet. Edit/save a Rust, TS/JS, or Python file to initialize.
              </p>
            ) : (
              <div className="space-y-1.5">
                {lspServers.map((s) => (
                  <div
                    key={s.language}
                    className="rounded-md border border-slate-200 bg-white px-2.5 py-1.5 dark:border-zinc-800 dark:bg-zinc-900/60"
                  >
                    <div className="flex items-center justify-between gap-2">
                      <div className="flex items-center gap-1.5">
                        <span
                          className={`h-2 w-2 rounded-full ${
                            s.running ? "bg-emerald-400" : "bg-zinc-500"
                          }`}
                        />
                        <span className="font-mono font-semibold">
                          {s.language}
                        </span>
                      </div>
                      <span className="font-mono text-[9.5px] text-slate-400">
                        {s.diagnosticCount} diag · {s.openFiles} open
                      </span>
                    </div>
                    {s.error && (
                      <div className="mt-1 text-[10px] text-amber-500">
                        {s.error}
                      </div>
                    )}
                  </div>
                ))}
              </div>
            )}

            <div className="flex items-center gap-1 border-t border-slate-200 pt-2 dark:border-zinc-800">
              {(["all", "error", "warning"] as const).map((f) => (
                <button
                  key={f}
                  type="button"
                  onClick={() => setDiagFilter(f)}
                  className={`rounded px-2 py-0.5 text-[10px] capitalize ${
                    diagFilter === f
                      ? "bg-amber-500/20 font-medium text-amber-600 dark:text-amber-300"
                      : "bg-slate-100 text-slate-500 dark:bg-zinc-900 dark:text-zinc-400"
                  }`}
                >
                  {f}
                </button>
              ))}
            </div>

            {visibleDiags.length === 0 ? (
              <p className="rounded-lg border border-dashed border-slate-300 p-3 text-[11px] text-slate-400 dark:border-zinc-800 dark:text-zinc-500">
                No {diagFilter === "all" ? "" : `${diagFilter} `}diagnostics.
              </p>
            ) : (
              <div className="space-y-1.5">
                {visibleDiags.map((d, idx) => {
                  const isErr = d.severity.toLowerCase().includes("err");
                  return (
                    <button
                      key={`${d.filePath}:${d.line}:${d.column}:${idx}`}
                      type="button"
                      onClick={() => onOpenFileAtLine(d.filePath, d.line)}
                      className={`flex w-full flex-col gap-0.5 rounded-md border p-2 text-left transition ${
                        isErr
                          ? "border-rose-500/35 bg-rose-500/5 hover:border-rose-500/60"
                          : "border-amber-500/35 bg-amber-500/5 hover:border-amber-500/60"
                      }`}
                    >
                      <div className="flex items-center justify-between font-mono text-[10px]">
                        <span
                          className={
                            isErr ? "text-rose-400 font-semibold" : "text-amber-400 font-semibold"
                          }
                        >
                          {d.severity.toUpperCase()}
                          {d.code ? ` ${d.code}` : ""}
                        </span>
                        <span className="text-slate-400">
                          {pathBasename(d.filePath)}:{d.line}:{d.column}
                        </span>
                      </div>
                      <div className="text-[11px] text-slate-700 dark:text-zinc-200">
                        {d.message}
                      </div>
                    </button>
                  );
                })}
              </div>
            )}
          </div>
        )}

        {subView === "rag" && (
          <div className="space-y-3">
            <div className="space-y-2 rounded-lg border border-slate-200 bg-white p-2.5 dark:border-zinc-800 dark:bg-zinc-900/60">
              <div className="flex items-center justify-between">
                <span className="flex items-center gap-1.5 text-[10.5px] font-semibold uppercase tracking-wider text-slate-500 dark:text-zinc-400">
                  <Sparkles className="h-3.5 w-3.5 text-amber-400" />
                  <span>Semantic Index</span>
                </span>
                <span className="font-mono text-[10px] text-slate-400">
                  {ragStatus
                    ? `${ragStatus.indexedFiles}f · ${ragStatus.chunkCount}c`
                    : "unindexed"}
                </span>
              </div>
              {ragStatus?.model && (
                <div className="font-mono text-[10px] text-emerald-500">
                  model: {ragStatus.model}
                </div>
              )}
              <div className="grid grid-cols-2 gap-1.5">
                <input
                  type="text"
                  value={ragModel}
                  onChange={(e) => setRagModel(e.target.value)}
                  placeholder="Embed model (auto)"
                  className="rounded border border-slate-200 bg-slate-50 px-2 py-1 font-mono text-[10px] dark:border-zinc-700 dark:bg-zinc-950"
                />
                <input
                  type="text"
                  value={rerankModel}
                  onChange={(e) => setRerankModel(e.target.value)}
                  placeholder="Rerank model (auto)"
                  className="rounded border border-slate-200 bg-slate-50 px-2 py-1 font-mono text-[10px] dark:border-zinc-700 dark:bg-zinc-950"
                />
              </div>
              <button
                type="button"
                disabled={indexing || !workspacePath}
                onClick={() => void handleIndexWorkspace()}
                className="flex w-full items-center justify-center gap-1.5 rounded-md bg-amber-500 py-1.5 text-[11px] font-semibold text-zinc-950 hover:bg-amber-400 disabled:opacity-40"
              >
                <Database className="h-3.5 w-3.5" />
                <span>{indexing ? "Indexing Workspace…" : "Index Workspace"}</span>
              </button>
            </div>

            <form onSubmit={handleSearchRag} className="flex gap-1">
              <input
                type="text"
                value={ragQuery}
                onChange={(e) => setRagQuery(e.target.value)}
                placeholder="Ask where logic lives…"
                className="min-w-0 flex-1 rounded border border-slate-200 bg-white px-2 py-1.5 text-[11px] focus:border-amber-500 focus:outline-none dark:border-zinc-700 dark:bg-zinc-950"
              />
              <button
                type="submit"
                disabled={searchingRag || !ragQuery.trim()}
                className="inline-flex items-center gap-1 rounded bg-sky-500/20 px-2.5 py-1 text-[11px] font-medium text-sky-600 hover:bg-sky-500/30 disabled:opacity-40 dark:text-sky-300"
              >
                <Search className="h-3 w-3" />
                <span>{searchingRag ? "…" : "Go"}</span>
              </button>
            </form>

            {ragHits.length > 0 && (
              <div className="space-y-2">
                {ragHits.map((hit, idx) => (
                  <button
                    key={`${hit.filePath}:${hit.startLine}:${idx}`}
                    type="button"
                    onClick={() => onOpenFileAtLine(hit.filePath, hit.startLine)}
                    className="flex w-full flex-col gap-1 rounded-lg border border-slate-200 bg-white p-2 text-left transition hover:border-sky-500/50 dark:border-zinc-800 dark:bg-zinc-900/60"
                  >
                    <div className="flex items-center justify-between gap-2 font-mono text-[10px]">
                      <span className="flex min-w-0 items-center gap-1 text-sky-500">
                        <FileCode2 className="h-3 w-3 shrink-0" />
                        <span className="truncate">
                          {pathBasename(hit.filePath)}:{hit.startLine}-{hit.endLine}
                        </span>
                      </span>
                      <span className="shrink-0 rounded bg-emerald-500/15 px-1 text-emerald-500">
                        {(hit.score * 100).toFixed(0)}%
                      </span>
                    </div>
                    {hit.symbolName && (
                      <div className="font-mono text-[10px] font-semibold text-violet-400">
                        {hit.symbolName}
                      </div>
                    )}
                    <pre className="line-clamp-3 overflow-hidden whitespace-pre-wrap font-mono text-[10px] text-slate-600 dark:text-zinc-400">
                      {hit.content}
                    </pre>
                  </button>
                ))}
              </div>
            )}
          </div>
        )}
      </div>
    </div>
  );
}
