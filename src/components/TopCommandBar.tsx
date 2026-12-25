import { useState, useRef, useEffect } from "react";
import {
  Activity,
  ChevronDown,
  FolderOpen,
  GitBranch,
  Maximize2,
  MessageSquare,
  Minimize2,
  Moon,
  PanelBottom,
  PanelLeft,
  PanelRight,
  Play,
  RefreshCw,
  Search,
  Server,
  Settings,
  Sun,
  Zap,
} from "lucide-react";
import type {
  BuiltinServerStatus,
  FccStatus,
  GatewayHealth,
  GatewayMode,
  GitStatus,
  GitWorktree,
  MonthlyTokenBudgetSummary,
  ThemePreset,
} from "../types/ipc";
import type { TokenBarStats } from "../types/ui";
import { formatTokens, pathBasename } from "../lib/format";
import { BrandLogo } from "./BrandLogo";

export type AppViewMode = "workbench" | "freellm_hub";

interface TopCommandBarProps {
  viewMode: AppViewMode;
  onChangeViewMode: (mode: AppViewMode) => void;
  gatewayMode: GatewayMode;
  builtinStatus: BuiltinServerStatus | null;
  workspacePath: string;
  recentWorkspaces: string[];
  onPickWorkspace: () => void;
  onSelectWorkspace: (path: string) => void;
  onClearWorkspace: () => void;
  gitStatus: GitStatus | null;
  worktrees: GitWorktree[];
  onSelectWorktree: (wt: GitWorktree) => void;
  onOpenGitPanel: () => void;
  gatewayHealth: GatewayHealth | null;
  fccStatus: FccStatus | null;
  onLaunchGateway: () => void;
  onRefreshGateway: () => void;
  onOpenGatewayInspector: () => void;
  tokenBar: TokenBarStats;
  monthlyBudget: MonthlyTokenBudgetSummary | null;
  onCompactSession: () => void;
  themePreset: ThemePreset;
  onSelectThemePreset: (preset: ThemePreset) => void;
  sidebarOpen: boolean;
  onToggleSidebar: () => void;
  inspectorOpen: boolean;
  onToggleInspector: () => void;
  terminalOpen: boolean;
  onToggleTerminal: () => void;
  onOpenCommandPalette: () => void;
  onOpenSettings: () => void;
  isFullscreen: boolean;
  onToggleFullscreen: () => void;
  launchingGateway: boolean;
}

export function TopCommandBar({
  viewMode,
  onChangeViewMode,
  gatewayMode,
  builtinStatus,
  workspacePath,
  recentWorkspaces,
  onPickWorkspace,
  onSelectWorkspace,
  onClearWorkspace,
  gitStatus,
  worktrees,
  onSelectWorktree,
  onOpenGitPanel,
  gatewayHealth,
  fccStatus,
  onLaunchGateway,
  onRefreshGateway,
  onOpenGatewayInspector,
  tokenBar,
  monthlyBudget,
  onCompactSession,
  themePreset,
  onSelectThemePreset,
  sidebarOpen,
  onToggleSidebar,
  inspectorOpen,
  onToggleInspector,
  terminalOpen,
  onToggleTerminal,
  onOpenCommandPalette,
  onOpenSettings,
  isFullscreen,
  onToggleFullscreen,
  launchingGateway,
}: TopCommandBarProps) {
  const [wsOpen, setWsOpen] = useState(false);
  const [wtOpen, setWtOpen] = useState(false);
  const wsRef = useRef<HTMLDivElement>(null);
  const wtRef = useRef<HTMLDivElement>(null);

  useEffect(() => {
    const close = (e: MouseEvent) => {
      if (wsRef.current && !wsRef.current.contains(e.target as Node)) setWsOpen(false);
      if (wtRef.current && !wtRef.current.contains(e.target as Node)) setWtOpen(false);
    };
    document.addEventListener("mousedown", close);
    return () => document.removeEventListener("mousedown", close);
  }, []);

  const showMonthlyPill =
    viewMode === "freellm_hub" && Boolean(monthlyBudget && monthlyBudget.totalBudget > 0);
  const pillUsed = showMonthlyPill ? monthlyBudget!.used : tokenBar.used;
  const pillRemaining = showMonthlyPill ? monthlyBudget!.remaining : tokenBar.remaining;
  const pillTotal = showMonthlyPill ? monthlyBudget!.totalBudget : tokenBar.contextWindow;
  const pillPct =
    pillTotal > 0 ? Math.min(100, Math.round((pillUsed / pillTotal) * 100)) : 0;
  const ctxColor =
    pillPct >= 80 ? "bg-rose-500" : pillPct >= 55 ? "bg-amber-400" : "bg-emerald-400";
  const tokenTooltip = showMonthlyPill
    ? [
        `${monthlyBudget!.month} UTC Pool: ${formatTokens(monthlyBudget!.remaining)} remaining of ${formatTokens(monthlyBudget!.totalBudget)} (${Math.round(monthlyBudget!.remainingPct)}%) across ${monthlyBudget!.activeKeyCount} keys`,
        `Used (budgeted models): ${formatTokens(monthlyBudget!.used)}`,
        `All active models used: ${formatTokens(monthlyBudget!.allModelsUsed)}`,
      ].join("\n")
    : [
        `Context Used: ${formatTokens(tokenBar.used)} / ${formatTokens(tokenBar.contextWindow)} (${pillPct}%)`,
        `Remaining: ${formatTokens(tokenBar.remaining)}`,
        `Session Total: ${formatTokens(tokenBar.sessionUsed)}`,
        `Engine Total: ${formatTokens(tokenBar.engineUsed)}`,
        tokenBar.streaming ? "Status: Live streaming…" : "Status: Ready",
        viewMode === "workbench" ? "Click to compact current session" : "",
      ]
        .filter(Boolean)
        .join("\n");

  const isBuiltinMode = gatewayMode === "built_in";
  const gwPort = isBuiltinMode ? builtinStatus?.port ?? 31415 : gatewayHealth?.port ?? 31415;
  const gwOnline = isBuiltinMode
    ? Boolean(builtinStatus?.running || gatewayHealth?.reachable || true)
    : Boolean(gatewayHealth?.reachable);
  const isDarkTheme = themePreset !== "polar_daylight";

  return (
    <header className="flex h-11 shrink-0 items-center justify-between gap-1.5 border-b border-slate-200 bg-white px-2 select-none dark:border-zinc-800 dark:bg-zinc-950">
      {/* Left: Brand + Sidebar Toggle + Workspace + Git Branch */}
      <div className="flex min-w-0 items-center gap-1.5">
        <button
          type="button"
          onClick={onToggleSidebar}
          className={`rounded-md p-1.5 transition ${
            sidebarOpen
              ? "bg-slate-200/80 text-slate-900 dark:bg-zinc-800 dark:text-zinc-100"
              : "text-slate-500 hover:bg-slate-100 dark:text-zinc-400 dark:hover:bg-zinc-900"
          }`}
          title="Toggle Sidebar (Ctrl+B)"
        >
          <PanelLeft className="h-4 w-4" />
        </button>

        <div className="hidden items-center gap-1.5 px-0.5 sm:flex">
          <BrandLogo size={24} className="shadow-sm" />
          <span className="text-[12.5px] font-semibold tracking-tight text-slate-900 dark:text-zinc-100">
            AetherForge
          </span>
        </div>

        {/* Mode Toggle: Workbench | FreeLLM Hub */}
        <div className="ml-0.5 inline-flex shrink-0 items-center rounded-md border border-slate-200 bg-slate-50 p-0.5 text-[10.5px] dark:border-zinc-800 dark:bg-zinc-900">
          <button
            type="button"
            onClick={() => onChangeViewMode("workbench")}
            className={`whitespace-nowrap rounded px-2 py-0.5 font-medium transition ${
              viewMode === "workbench"
                ? "af-accent-soft border"
                : "border border-transparent text-slate-500 hover:text-slate-900 dark:text-zinc-400 dark:hover:text-zinc-100"
            }`}
          >
            Workbench
          </button>
          <button
            type="button"
            onClick={() => onChangeViewMode("freellm_hub")}
            className={`inline-flex items-center gap-1 whitespace-nowrap rounded px-2 py-0.5 font-medium transition ${
              viewMode === "freellm_hub"
                ? "af-accent-soft border"
                : "border border-transparent text-slate-500 hover:text-slate-900 dark:text-zinc-400 dark:hover:text-zinc-100"
            }`}
          >
            <Server className="h-3 w-3 shrink-0" />
            <span>FreeLLM Hub</span>
          </button>
        </div>

        <span className="mx-0.5 h-4 w-px bg-slate-200 dark:bg-zinc-800" />

        {/* Workspace Picker */}
        <div className="relative" ref={wsRef}>
          <button
            type="button"
            onClick={() => setWsOpen((v) => !v)}
            className="flex max-w-[144px] items-center gap-1.5 rounded-md border border-slate-200 bg-slate-50 px-2 py-1 text-xs font-medium text-slate-800 transition hover:border-slate-300 2xl:max-w-[200px] dark:border-zinc-800 dark:bg-zinc-900 dark:text-zinc-200 dark:hover:border-zinc-700"
            title={workspacePath || "Standalone conversation (no folder attached)"}
          >
            {workspacePath ? (
              <FolderOpen className="h-3.5 w-3.5 shrink-0 text-amber-500" />
            ) : (
              <MessageSquare className="h-3.5 w-3.5 shrink-0 text-slate-400 dark:text-zinc-400" />
            )}
            <span className="truncate">
              {workspacePath ? pathBasename(workspacePath) : "No Folder"}
            </span>
            <ChevronDown className="h-3 w-3 shrink-0 text-slate-400 dark:text-zinc-500" />
          </button>

          {wsOpen && (
            <div className="absolute left-0 top-full z-50 mt-1 w-72 rounded-lg border border-slate-200 bg-white p-1.5 shadow-[0_12px_32px_rgba(15,23,42,0.1)] dark:border-zinc-700 dark:bg-zinc-900 dark:shadow-[0_12px_32px_rgba(0,0,0,0.3)]">
              <button
                type="button"
                onClick={() => {
                  setWsOpen(false);
                  onClearWorkspace();
                }}
                className="flex w-full items-center gap-2 rounded-md px-2.5 py-1.5 text-left text-xs font-medium text-slate-700 hover:bg-slate-100 dark:text-zinc-200 dark:hover:bg-zinc-800"
              >
                <MessageSquare className="h-3.5 w-3.5 text-sky-500" />
                <span>New Conversation (No Folder)</span>
              </button>
              <button
                type="button"
                onClick={() => {
                  setWsOpen(false);
                  onPickWorkspace();
                }}
                className="flex w-full items-center gap-2 rounded-md px-2.5 py-1.5 text-left text-xs font-medium text-amber-600 hover:bg-slate-100 dark:text-amber-400 dark:hover:bg-zinc-800"
              >
                <FolderOpen className="h-3.5 w-3.5" />
                <span>Browse Folder…</span>
              </button>
              {recentWorkspaces.length > 0 && (
                <>
                  <div className="my-1 border-t border-slate-200 dark:border-zinc-800" />
                  <div className="px-2 py-1 text-[11px] font-medium text-slate-500 dark:text-zinc-400">
                    Recent workspaces
                  </div>
                  <div className="max-h-48 overflow-y-auto">
                    {recentWorkspaces.map((ws) => (
                      <button
                        key={ws}
                        type="button"
                        onClick={() => {
                          setWsOpen(false);
                          onSelectWorkspace(ws);
                        }}
                        className={`flex w-full flex-col rounded-md px-2.5 py-1.5 text-left transition hover:bg-slate-100 dark:hover:bg-zinc-800 ${
                          ws === workspacePath ? "bg-amber-500/10" : ""
                        }`}
                      >
                        <span className="truncate text-xs font-medium text-slate-800 dark:text-zinc-200">
                          {pathBasename(ws)}
                        </span>
                        <span className="truncate font-mono text-[10px] text-slate-400 dark:text-zinc-500">
                          {ws}
                        </span>
                      </button>
                    ))}
                  </div>
                </>
              )}
            </div>
          )}
        </div>

        {/* Git Branch & Worktree Switcher */}
        {gitStatus?.isRepo && (
          <div className="relative hidden md:block" ref={wtRef}>
            <button
              type="button"
              onClick={() => setWtOpen((v) => !v)}
              className="flex max-w-[104px] items-center gap-1 rounded-md border border-slate-200 bg-slate-50 px-2 py-1 text-xs text-slate-700 transition hover:border-slate-300 2xl:max-w-[145px] dark:border-zinc-800 dark:bg-zinc-900 dark:text-zinc-300 dark:hover:border-zinc-700"
              title={`Branch: ${gitStatus.branch || "detached"}${gitStatus.dirty ? " (dirty)" : ""}`}
            >
              <GitBranch className="h-3 w-3 shrink-0 text-sky-400" />
              <span className="truncate font-mono text-[11px]">
                {gitStatus.branch || "HEAD"}
              </span>
              {gitStatus.dirty && (
                <span className="h-1.5 w-1.5 shrink-0 rounded-full bg-amber-400" />
              )}
              <ChevronDown className="h-3 w-3 shrink-0 text-slate-400 dark:text-zinc-500" />
            </button>

            {wtOpen && (
              <div className="absolute left-0 top-full z-50 mt-1 w-72 rounded-lg border border-slate-200 bg-white p-1.5 shadow-[0_12px_32px_rgba(15,23,42,0.1)] dark:border-zinc-700 dark:bg-zinc-900 dark:shadow-[0_12px_32px_rgba(0,0,0,0.3)]">
                <div className="flex items-center justify-between px-2 py-1">
                  <span className="text-[11px] font-medium text-slate-500 dark:text-zinc-400">
                    Git worktrees (<span className="tabular-nums">{worktrees.length}</span>)
                  </span>
                  <button
                    type="button"
                    onClick={() => {
                      setWtOpen(false);
                      onOpenGitPanel();
                    }}
                    className="text-[10px] text-amber-500 hover:underline"
                  >
                    Manage →
                  </button>
                </div>
                {worktrees.length === 0 ? (
                  <div className="px-2 py-2 text-[11px] text-slate-500 dark:text-zinc-400">
                    Single worktree active.
                  </div>
                ) : (
                  worktrees.map((wt) => (
                    <button
                      key={wt.path}
                      type="button"
                      onClick={() => {
                        setWtOpen(false);
                        onSelectWorktree(wt);
                      }}
                      className={`flex w-full flex-col rounded-md px-2.5 py-1.5 text-left transition hover:bg-slate-100 dark:hover:bg-zinc-800 ${
                        wt.path === workspacePath ? "bg-sky-500/10" : ""
                      }`}
                    >
                      <div className="flex items-center gap-1.5">
                        <span className="truncate font-mono text-[11px] font-medium text-slate-800 dark:text-zinc-200">
                          {wt.branch || wt.head?.slice(0, 7) || "worktree"}
                        </span>
                        {wt.isMain && (
                          <span className="rounded bg-slate-200 px-1 text-[9px] text-slate-600 dark:bg-zinc-800 dark:text-zinc-400">
                            main
                          </span>
                        )}
                      </div>
                      <span className="truncate font-mono text-[10px] text-slate-400 dark:text-zinc-500">
                        {wt.path}
                      </span>
                    </button>
                  ))
                )}
              </div>
            )}
          </div>
        )}
      </div>

      {/* Center: Command Palette Trigger */}
      <button
        type="button"
        onClick={onOpenCommandPalette}
        className="hidden h-7 min-w-[110px] max-w-[240px] flex-1 items-center justify-between gap-1.5 rounded-md border border-slate-200 bg-slate-50 px-2 text-[11px] text-slate-500 transition hover:border-slate-300 dark:border-zinc-800 dark:bg-zinc-900/70 dark:text-zinc-400 dark:hover:border-zinc-700 lg:flex"
      >
        <span className="flex min-w-0 items-center gap-1.5 truncate">
          <Search className="h-3.5 w-3.5 shrink-0" />
          <span className="truncate 2xl:hidden">Search</span>
          <span className="hidden truncate 2xl:inline">Search commands, sessions, files</span>
        </span>
        <kbd className="shrink-0 rounded border border-slate-300 bg-white px-1 py-0.5 font-mono text-[9.5px] text-slate-500 dark:border-zinc-700 dark:bg-zinc-800 dark:text-zinc-400">
          Ctrl+K
        </kbd>
      </button>

      {/* Right: Gateway Pill + FCC Badge + Context Meter + Actions */}
      <div className="flex shrink-0 items-center gap-1">
        {/* Built-in / External Gateway Status Pill */}
        <div className="flex items-center overflow-hidden rounded-full border border-slate-200 bg-slate-50 text-[10.5px] dark:border-zinc-800 dark:bg-zinc-900">
          <button
            type="button"
            onClick={() =>
              isBuiltinMode ? onChangeViewMode("freellm_hub") : onOpenGatewayInspector()
            }
            className="flex items-center gap-1.5 px-2 py-1 transition hover:bg-slate-100 dark:hover:bg-zinc-800"
            title={
              isBuiltinMode
                ? `Built-in Rust Engine on :${gwPort} (click to open FreeLLM Hub)`
                : gwOnline
                  ? `External gateway online (${gatewayHealth?.latencyMs ?? "?"}ms)`
                  : gatewayHealth?.error || "Gateway offline (click to configure)"
            }
          >
            <span
              className={`h-2 w-2 rounded-full ${
                gwOnline
                  ? "bg-emerald-400"
                  : "bg-rose-500"
              }`}
            />
            {isBuiltinMode ? (
              <span className="whitespace-nowrap font-medium text-slate-800 dark:text-zinc-200">
                <span className="hidden xl:inline">Built-in Engine · </span>
                <span className="xl:hidden">Engine · </span>
                <span className="font-mono tabular-nums">
                  {builtinStatus?.activeKeyCount ?? 0}K · {builtinStatus?.enabledModelCount ?? 0}M
                </span>
              </span>
            ) : (
              <span className="whitespace-nowrap font-mono font-medium tabular-nums text-slate-800 dark:text-zinc-200">
                :{gwPort}
              </span>
            )}
          </button>

          {!isBuiltinMode && !gwOnline ? (
            <button
              type="button"
              onClick={onLaunchGateway}
              disabled={launchingGateway}
              className="flex items-center gap-1 border-l border-slate-200 bg-amber-500/15 px-2 py-1 text-[10.5px] font-medium text-amber-700 transition hover:bg-amber-500/25 disabled:opacity-50 dark:border-zinc-800 dark:text-amber-300"
              title="Launch external FreeLLMAPI Desktop"
            >
              <Play className="h-2.5 w-2.5" />
              <span className="hidden sm:inline">
                {launchingGateway ? "Starting…" : "Launch External"}
              </span>
            </button>
          ) : (
            <button
              type="button"
              onClick={onRefreshGateway}
              className="border-l border-slate-200 px-1.5 py-1 text-slate-500 transition hover:bg-slate-100 hover:text-slate-900 dark:border-zinc-800 dark:text-zinc-400 dark:hover:bg-zinc-800 dark:hover:text-zinc-100"
              title="Refresh gateway health"
            >
              <RefreshCw className="h-3 w-3" />
            </button>
          )}
        </div>

        {/* FCC Badge (only visible when external FCC sidecar is active or in non-built-in mode) */}
        {(!isBuiltinMode || fccStatus?.running) && (
          <button
            type="button"
            onClick={onOpenGatewayInspector}
            className={`hidden items-center gap-1 rounded-full border px-2 py-1 font-mono text-[10px] transition xl:inline-flex ${
              fccStatus?.running
                ? "border-violet-500/40 bg-violet-500/15 text-violet-600 dark:text-violet-300"
                : "border-slate-200 bg-slate-50 text-slate-400 dark:border-zinc-800 dark:bg-zinc-900 dark:text-zinc-500"
            }`}
            title={`FCC sidecar (${fccStatus?.baseUrl || ":8082"}): ${
              fccStatus?.running
                ? "running"
                : fccStatus?.detected
                  ? "detected (stopped)"
                  : "not detected"
            }`}
          >
            <Zap className="h-2.5 w-2.5" />
            <span>FCC</span>
          </button>
        )}

        {/* Live Token Display Bar (Context in Workbench · Monthly Provider Pool in FreeLLM Hub) */}
        <button
          type="button"
          onClick={viewMode === "workbench" ? onCompactSession : undefined}
          className={`hidden shrink-0 items-center gap-1.5 whitespace-nowrap rounded-full border border-slate-200 bg-slate-50 px-2 py-1 text-[10.5px] transition md:flex dark:border-zinc-800 dark:bg-zinc-900 ${
            viewMode === "workbench"
              ? "cursor-pointer hover:border-amber-500/40"
              : "cursor-default"
          }`}
          title={tokenTooltip}
          aria-label={
            showMonthlyPill
              ? `Monthly pool used ${formatTokens(pillUsed)}, remaining ${formatTokens(pillRemaining)}`
              : `Tokens used ${formatTokens(pillUsed)}, remaining ${formatTokens(pillRemaining)}`
          }
        >
          <Activity
            className={`h-3 w-3 shrink-0 ${
              tokenBar.streaming
                ? "text-emerald-500 dark:text-emerald-400"
                : "text-slate-400 dark:text-zinc-500"
            }`}
          />
          <div className="hidden h-1.5 w-8 overflow-hidden rounded-full bg-slate-200 xl:block 2xl:w-12 dark:bg-zinc-800">
            <div
              className={`h-full rounded-full transition-[width] duration-300 ${ctxColor}`}
              style={{ width: `${Math.max(pillPct, pillUsed > 0 ? 4 : 0)}%` }}
            />
          </div>
          <span className="font-mono text-[10px] tabular-nums text-slate-700 dark:text-zinc-200">
            <span className="font-sans text-slate-400 dark:text-zinc-500">Used</span>{" "}
            {formatTokens(pillUsed)}
          </span>
          <span className="text-slate-300 dark:text-zinc-700">·</span>
          <span className="font-mono text-[10px] tabular-nums text-emerald-600 dark:text-emerald-400">
            <span className="font-sans text-slate-400 dark:text-zinc-500">Left</span>{" "}
            {formatTokens(pillRemaining)}
          </span>
        </button>

        <span className="mx-0.5 h-4 w-px bg-slate-200 dark:bg-zinc-800" />

        <button
          type="button"
          onClick={onOpenCommandPalette}
          className="rounded-md p-1.5 text-slate-500 hover:bg-slate-100 lg:hidden dark:text-zinc-400 dark:hover:bg-zinc-900"
          title="Command Palette (Ctrl+K)"
        >
          <Search className="h-4 w-4" />
        </button>

        <button
          type="button"
          onClick={onToggleTerminal}
          className={`rounded-md p-1.5 transition ${
            terminalOpen
              ? "bg-slate-200/80 text-slate-900 dark:bg-zinc-800 dark:text-zinc-100"
              : "text-slate-500 hover:bg-slate-100 dark:text-zinc-400 dark:hover:bg-zinc-900"
          }`}
          title="Toggle Terminal (Ctrl+J)"
        >
          <PanelBottom className="h-4 w-4" />
        </button>

        <button
          type="button"
          onClick={onToggleInspector}
          className={`rounded-md p-1.5 transition ${
            inspectorOpen
              ? "bg-slate-200/80 text-slate-900 dark:bg-zinc-800 dark:text-zinc-100"
              : "text-slate-500 hover:bg-slate-100 dark:text-zinc-400 dark:hover:bg-zinc-900"
          }`}
          title="Toggle Inspector (Ctrl+\)"
        >
          <PanelRight className="h-4 w-4" />
        </button>

        {/* Direct 1-click Dark / Light Theme Toggle */}
        <button
          type="button"
          onClick={() =>
            onSelectThemePreset(isDarkTheme ? "polar_daylight" : "obsidian_ember")
          }
          className="rounded-md p-1.5 text-slate-500 transition hover:bg-slate-100 hover:text-slate-900 dark:text-zinc-400 dark:hover:bg-zinc-900 dark:hover:text-zinc-100"
          title={
            isDarkTheme
              ? "Switch to Light (Polar Daylight)"
              : "Switch to Dark (Obsidian Amber)"
          }
          aria-label={
            isDarkTheme
              ? "Switch to Light (Polar Daylight)"
              : "Switch to Dark (Obsidian Amber)"
          }
        >
          {isDarkTheme ? (
            <Sun className="h-4 w-4 text-amber-400" />
          ) : (
            <Moon className="h-4 w-4 text-blue-600" />
          )}
        </button>

        <button
          type="button"
          onClick={onToggleFullscreen}
          className="rounded-md p-1.5 text-slate-500 transition hover:bg-slate-100 hover:text-slate-900 dark:text-zinc-400 dark:hover:bg-zinc-900 dark:hover:text-zinc-100"
          title={isFullscreen ? "Exit Fullscreen (F11)" : "Fullscreen (F11)"}
          aria-label={isFullscreen ? "Exit Fullscreen" : "Enter Fullscreen"}
        >
          {isFullscreen ? (
            <Minimize2 className="h-4 w-4" />
          ) : (
            <Maximize2 className="h-4 w-4" />
          )}
        </button>

        <button
          type="button"
          onClick={onOpenSettings}
          className="rounded-md p-1.5 text-slate-500 hover:bg-slate-100 hover:text-slate-900 dark:text-zinc-400 dark:hover:bg-zinc-900 dark:hover:text-zinc-100"
          title="Settings"
          aria-label="Settings"
        >
          <Settings className="h-4 w-4" />
        </button>
      </div>
    </header>
  );
}
