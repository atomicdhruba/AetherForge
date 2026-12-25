import { useEffect, useMemo, useRef, useState } from "react";
import {
  Archive,
  AtSign,
  BookOpen,
  Check,
  CheckSquare,
  ChevronDown,
  ChevronRight,
  Circle,
  Cpu,
  FileCode2,
  Folder,
  FolderGit2,
  FolderOpen,
  FolderPlus,
  GitBranch,
  GitCommitHorizontal,
  GitFork,
  Loader2,
  MessageSquarePlus,
  Pin,
  PinOff,
  Plus,
  RefreshCw,
  Save,
  Search,
  Sparkles,
  Tag,
  Terminal,
  Trash2,
} from "lucide-react";
import type {
  ClaudeMdEntry,
  FileTreeEntry,
  GitFileEntry,
  GitStatus,
  GitWorktree,
  ProjectContext,
  SessionSearchHit,
  SessionSummary,
  SessionTreeNode,
  TodoItem,
} from "../types/ipc";
import { ipc } from "../lib/ipc";
import type { SidebarTab } from "../types/ui";
import {
  buildSessionTree,
  formatRelativeTime,
  formatTokens,
  gitStatusBadgeClass,
  pathBasename,
  toRelativePath,
} from "../lib/format";

interface LeftSidebarProps {
  activeTab: SidebarTab;
  onChangeTab: (tab: SidebarTab) => void;
  // Sessions & Projects
  projects: string[];
  pinnedWorkspaces: string[];
  workspaceGroups: Record<string, string>;
  sessions: SessionSummary[];
  activeSessionId: string | null;
  showArchived: boolean;
  onToggleShowArchived: () => void;
  onSelectSession: (id: string) => void;
  onCreateStandaloneChat: () => void;
  onCreateProject: () => void;
  onCreateSession: () => void;
  onCreateSessionInWorkspace: (ws: string) => void;
  onSelectWorkspace: (ws: string) => void;
  onTogglePinProject: (ws: string) => void;
  onAssignProjectGroup: (ws: string, groupName: string) => void;
  onRemoveProject: (ws: string) => void;
  onPinSession: (s: SessionSummary) => void;
  onArchiveSession: (s: SessionSummary) => void;
  onForkSession: (s: SessionSummary) => void;
  onDeleteSession: (s: SessionSummary) => void;
  // Files & Git
  workspacePath: string;
  fileTree: FileTreeEntry[];
  gitStatus: GitStatus | null;
  worktrees: GitWorktree[];
  loadingFiles: boolean;
  onRefreshWorkspace: () => void;
  onOpenFile: (path: string) => void;
  onMentionFile: (path: string) => void;
  onViewGitDiff: (file: GitFileEntry) => void;
  onStageFiles: (paths: string[]) => void;
  onCommit: (message: string) => Promise<void>;
  onCreateWorktree: (branch: string, targetDir: string) => Promise<void>;
  onMergeWorktree: (wt: GitWorktree) => Promise<void>;
  onRemoveWorktree: (wt: GitWorktree) => Promise<void>;
  onSelectWorktree: (wt: GitWorktree) => void;
  // Skills & Memory
  projectContext: ProjectContext | null;
  todos: TodoItem[];
  onSaveClaudeMd: (entry: ClaudeMdEntry, newContent: string) => Promise<void>;
  onInsertPromptSnippet: (snippet: string) => void;
}

export function LeftSidebar(props: LeftSidebarProps) {
  const { activeTab, onChangeTab } = props;

  return (
    <aside className="flex h-full w-full flex-col overflow-hidden border-r border-slate-200 bg-slate-50/70 dark:border-zinc-800 dark:bg-zinc-950/70">
      {/* Tab Strip */}
      <div className="flex h-9 shrink-0 items-center border-b border-slate-200 bg-white px-1 dark:border-zinc-800 dark:bg-zinc-900/60">
        {(
          [
            { id: "sessions", label: "Sessions", icon: MessageSquarePlus, count: props.sessions.length },
            {
              id: "files",
              label: "Files & Git",
              icon: FolderGit2,
              count: props.gitStatus?.files.length || undefined,
            },
            {
              id: "skills",
              label: "Memory",
              icon: BookOpen,
              count: props.todos.filter((t) => t.status !== "completed").length || undefined,
            },
          ] as const
        ).map((tab) => {
          const Icon = tab.icon;
          const active = activeTab === tab.id;
          return (
            <button
              key={tab.id}
              type="button"
              onClick={() => onChangeTab(tab.id)}
              className={`flex flex-1 items-center justify-center gap-1 rounded px-1.5 py-1 text-[11px] font-medium transition ${
                active
                  ? "bg-slate-200/80 text-slate-900 dark:bg-zinc-800 dark:text-zinc-100"
                  : "text-slate-500 hover:text-slate-800 dark:text-zinc-400 dark:hover:text-zinc-200"
              }`}
            >
              <Icon className="h-3.5 w-3.5 shrink-0" />
              <span className="truncate">{tab.label}</span>
              {tab.count ? (
                <span className="rounded-full bg-amber-500/20 px-1 font-mono text-[9px] text-amber-600 dark:text-amber-300">
                  {tab.count}
                </span>
              ) : null}
            </button>
          );
        })}
      </div>

      {/* Tab Body */}
      <div className="min-h-0 flex-1 overflow-hidden">
        {activeTab === "sessions" && (
          <SessionsTab
            workspacePath={props.workspacePath}
            projects={props.projects}
            pinnedWorkspaces={props.pinnedWorkspaces}
            workspaceGroups={props.workspaceGroups}
            sessions={props.sessions}
            activeSessionId={props.activeSessionId}
            showArchived={props.showArchived}
            onToggleShowArchived={props.onToggleShowArchived}
            onSelectSession={props.onSelectSession}
            onCreateStandaloneChat={props.onCreateStandaloneChat}
            onCreateProject={props.onCreateProject}
            onCreateSession={props.onCreateSession}
            onCreateSessionInWorkspace={props.onCreateSessionInWorkspace}
            onSelectWorkspace={props.onSelectWorkspace}
            onTogglePinProject={props.onTogglePinProject}
            onAssignProjectGroup={props.onAssignProjectGroup}
            onRemoveProject={props.onRemoveProject}
            onPinSession={props.onPinSession}
            onArchiveSession={props.onArchiveSession}
            onForkSession={props.onForkSession}
            onDeleteSession={props.onDeleteSession}
          />
        )}
        {activeTab === "files" && (
          <FilesGitTab
            workspacePath={props.workspacePath}
            fileTree={props.fileTree}
            gitStatus={props.gitStatus}
            worktrees={props.worktrees}
            loadingFiles={props.loadingFiles}
            onRefreshWorkspace={props.onRefreshWorkspace}
            onOpenFile={props.onOpenFile}
            onMentionFile={props.onMentionFile}
            onViewGitDiff={props.onViewGitDiff}
            onStageFiles={props.onStageFiles}
            onCommit={props.onCommit}
            onCreateWorktree={props.onCreateWorktree}
            onMergeWorktree={props.onMergeWorktree}
            onRemoveWorktree={props.onRemoveWorktree}
            onSelectWorktree={props.onSelectWorktree}
          />
        )}
        {activeTab === "skills" && (
          <SkillsMemoryTab
            projectContext={props.projectContext}
            todos={props.todos}
            onSaveClaudeMd={props.onSaveClaudeMd}
            onInsertPromptSnippet={props.onInsertPromptSnippet}
          />
        )}
      </div>
    </aside>
  );
}

// ============================================================================
// Projects & Sessions Tree Tab
// ============================================================================

const PROJECT_GROUP_PRESETS = ["Work", "Personal", "Client", "Research"];

function normWsKey(path: string): string {
  return path.trim().replace(/\\/g, "/").replace(/\/+$/, "").toLowerCase();
}

function SessionsTab({
  workspacePath,
  projects,
  pinnedWorkspaces,
  workspaceGroups,
  sessions,
  activeSessionId,
  showArchived,
  onToggleShowArchived,
  onSelectSession,
  onCreateStandaloneChat,
  onCreateProject,
  onCreateSessionInWorkspace,
  onSelectWorkspace,
  onTogglePinProject,
  onAssignProjectGroup,
  onRemoveProject,
  onPinSession,
  onArchiveSession,
  onForkSession,
  onDeleteSession,
}: Pick<
  LeftSidebarProps,
  | "workspacePath"
  | "projects"
  | "pinnedWorkspaces"
  | "workspaceGroups"
  | "sessions"
  | "activeSessionId"
  | "showArchived"
  | "onToggleShowArchived"
  | "onSelectSession"
  | "onCreateStandaloneChat"
  | "onCreateProject"
  | "onCreateSession"
  | "onCreateSessionInWorkspace"
  | "onSelectWorkspace"
  | "onTogglePinProject"
  | "onAssignProjectGroup"
  | "onRemoveProject"
  | "onPinSession"
  | "onArchiveSession"
  | "onForkSession"
  | "onDeleteSession"
>) {
  const [query, setQuery] = useState("");
  const [ftsMode, setFtsMode] = useState(false);
  const [ftsHits, setFtsHits] = useState<SessionSearchHit[]>([]);
  const [searchingFts, setSearchingFts] = useState(false);
  const [collapsedProjects, setCollapsedProjects] = useState<Record<string, boolean>>({});
  const [collapsedGroups, setCollapsedGroups] = useState<Record<string, boolean>>({});
  const [groupMenuWs, setGroupMenuWs] = useState<string | null>(null);

  useEffect(() => {
    if (!ftsMode) {
      setFtsHits([]);
      return;
    }
    const q = query.trim();
    if (!q) {
      setFtsHits([]);
      return;
    }
    const timer = setTimeout(() => {
      setSearchingFts(true);
      void ipc
        .searchSessions(q, 25)
        .then(setFtsHits)
        .catch(() => setFtsHits([]))
        .finally(() => setSearchingFts(false));
    }, 220);
    return () => clearTimeout(timer);
  }, [ftsMode, query]);

  const pinnedSet = useMemo(
    () => new Set(pinnedWorkspaces.map(normWsKey)),
    [pinnedWorkspaces],
  );

  const groupLookup = useMemo(() => {
    const map = new Map<string, string>();
    for (const [ws, group] of Object.entries(workspaceGroups)) {
      const g = group.trim();
      if (g) map.set(normWsKey(ws), g);
    }
    return map;
  }, [workspaceGroups]);

  const existingGroups = useMemo(() => {
    const set = new Set<string>(PROJECT_GROUP_PRESETS);
    for (const g of groupLookup.values()) set.add(g);
    return Array.from(set);
  }, [groupLookup]);

  const qLower = query.trim().toLowerCase();

  const { pinnedEntries, groupedBuckets, hasNamedGroups, otherSessions } = useMemo(() => {
    const sessionsByWs = new Map<string, SessionSummary[]>();
    const projectKeySet = new Set(projects.map(normWsKey));

    for (const s of sessions) {
      const k = normWsKey(s.workspacePath || "");
      const arr = sessionsByWs.get(k);
      if (arr) arr.push(s);
      else sessionsByWs.set(k, [s]);
    }

    type ProjectEntry = {
      ws: string;
      key: string;
      group: string;
      pinned: boolean;
      tree: SessionTreeNode[];
      totalSessions: number;
    };

    const matchSession = (s: SessionSummary) =>
      !qLower ||
      s.title.toLowerCase().includes(qLower) ||
      s.model.toLowerCase().includes(qLower) ||
      s.workspacePath.toLowerCase().includes(qLower);

    const pinned: ProjectEntry[] = [];
    const regular: ProjectEntry[] = [];

    for (const ws of projects) {
      const key = normWsKey(ws);
      const group = groupLookup.get(key) || "";
      const pinnedFlag = pinnedSet.has(key);
      const allForWs = sessionsByWs.get(key) ?? [];
      const matchingSessions = qLower ? allForWs.filter(matchSession) : allForWs;
      const wsMatches =
        !qLower ||
        pathBasename(ws).toLowerCase().includes(qLower) ||
        ws.toLowerCase().includes(qLower) ||
        group.toLowerCase().includes(qLower);

      if (qLower && !wsMatches && matchingSessions.length === 0) continue;

      const displaySessions =
        qLower && matchingSessions.length > 0 ? matchingSessions : allForWs;
      const entry: ProjectEntry = {
        ws,
        key,
        group,
        pinned: pinnedFlag,
        tree: buildSessionTree(displaySessions),
        totalSessions: allForWs.length,
      };
      if (pinnedFlag) pinned.push(entry);
      else regular.push(entry);
    }

    // Group non-pinned projects cleanly
    const namedMap = new Map<string, ProjectEntry[]>();
    const ungrouped: ProjectEntry[] = [];
    for (const entry of regular) {
      if (entry.group) {
        const arr = namedMap.get(entry.group);
        if (arr) arr.push(entry);
        else namedMap.set(entry.group, [entry]);
      } else {
        ungrouped.push(entry);
      }
    }

    const sortedNames = Array.from(namedMap.keys()).sort((a, b) =>
      a.localeCompare(b, undefined, { sensitivity: "base" }),
    );
    const buckets: { name: string; label: string; entries: ProjectEntry[] }[] = sortedNames.map(
      (name) => ({ name, label: name, entries: namedMap.get(name)! }),
    );
    if (ungrouped.length > 0) {
      buckets.push({
        name: "__ungrouped__",
        label: "Ungrouped",
        entries: ungrouped,
      });
    }

    const orphanRaw = sessions.filter((s) => !projectKeySet.has(normWsKey(s.workspacePath || "")));
    const orphanFiltered = qLower ? orphanRaw.filter(matchSession) : orphanRaw;

    return {
      pinnedEntries: pinned,
      groupedBuckets: buckets,
      hasNamedGroups: sortedNames.length > 0,
      otherSessions: buildSessionTree(orphanFiltered),
    };
  }, [groupLookup, pinnedSet, projects, qLower, sessions]);

  const activeWsKey = normWsKey(workspacePath);
  const toggleProject = (key: string) =>
    setCollapsedProjects((prev) => ({ ...prev, [key]: !prev[key] }));
  const toggleGroup = (name: string) =>
    setCollapsedGroups((prev) => ({ ...prev, [name]: !prev[name] }));

  return (
    <div className="flex h-full flex-col">
      <div className="space-y-2 border-b border-slate-200 p-2.5 dark:border-zinc-800">
        <div className="grid grid-cols-2 gap-1.5">
          <button
            type="button"
            onClick={onCreateStandaloneChat}
            className="af-btn-accent flex items-center justify-center gap-1 rounded-md px-2 py-1.5 text-[11px] font-semibold shadow-sm transition"
            title="Start a conversation without attaching any folder"
          >
            <MessageSquarePlus className="h-3.5 w-3.5 shrink-0" />
            <span className="truncate">New Chat</span>
          </button>
          <button
            type="button"
            onClick={onCreateProject}
            className="flex items-center justify-center gap-1 rounded-md border border-slate-200 bg-white px-2 py-1.5 text-[11px] font-semibold text-slate-800 shadow-sm transition hover:border-slate-300 hover:bg-slate-50 dark:border-zinc-700 dark:bg-zinc-900 dark:text-zinc-100 dark:hover:border-zinc-600 dark:hover:bg-zinc-800"
            title="Pick a folder in your OS file manager to open a project"
          >
            <FolderPlus className="h-3.5 w-3.5 shrink-0" />
            <span className="truncate">New Project</span>
          </button>
        </div>

        <div className="flex items-center gap-1.5">
          <div className="relative flex-1">
            <Search className="pointer-events-none absolute left-2 top-1/2 h-3 w-3 -translate-y-1/2 text-slate-400 dark:text-zinc-500" />
            <input
              type="text"
              value={query}
              onChange={(e) => setQuery(e.target.value)}
              placeholder={ftsMode ? "Full-text search turns…" : "Search projects & sessions…"}
              className="w-full rounded-md border border-slate-200 bg-white py-1 pl-6 pr-2 text-[11.5px] text-slate-800 placeholder:text-slate-400 focus:border-[var(--af-accent)] focus:outline-none dark:border-zinc-800 dark:bg-zinc-900 dark:text-zinc-200 dark:placeholder:text-zinc-500"
            />
          </div>
          <button
            type="button"
            onClick={() => setFtsMode((v) => !v)}
            className={`rounded-md border px-1.5 py-1 font-mono text-[9.5px] font-semibold transition ${
              ftsMode
                ? "border-sky-500/40 bg-sky-500/15 text-sky-500"
                : "border-slate-200 text-slate-400 hover:text-slate-700 dark:border-zinc-800 dark:text-zinc-500"
            }`}
            title="Toggle FTS5 full-text turn search"
          >
            FTS
          </button>
          <button
            type="button"
            onClick={onToggleShowArchived}
            className={`rounded-md border p-1.5 transition ${
              showArchived
                ? "border-amber-500/40 bg-amber-500/15 text-amber-500"
                : "border-slate-200 text-slate-400 hover:text-slate-700 dark:border-zinc-800 dark:text-zinc-500 dark:hover:text-zinc-300"
            }`}
            title={showArchived ? "Hide archived sessions" : "Show archived sessions"}
          >
            <Archive className="h-3 w-3" />
          </button>
        </div>
      </div>

      <div className="flex-1 overflow-y-auto p-1.5 space-y-3">
        {ftsMode && query.trim() ? (
          searchingFts ? (
            <div className="p-4 text-center text-xs text-slate-400">
              Searching turns (FTS5)…
            </div>
          ) : ftsHits.length === 0 ? (
            <div className="m-2 rounded-lg border border-dashed border-slate-300 p-4 text-center text-xs text-slate-500 dark:border-zinc-800 dark:text-zinc-500">
              No matching turns for “{query.trim()}”.
            </div>
          ) : (
            <div className="space-y-1">
              {ftsHits.map((hit) => (
                <button
                  key={`${hit.sessionId}:${hit.turnId}`}
                  type="button"
                  onClick={() => onSelectSession(hit.sessionId)}
                  className="flex w-full flex-col gap-0.5 rounded-md border border-slate-200 bg-white p-2 text-left transition hover:border-sky-500/40 dark:border-zinc-800 dark:bg-zinc-900/70"
                >
                  <div className="flex items-center justify-between gap-2 text-[11px]">
                    <span className="truncate font-semibold text-slate-900 dark:text-zinc-100">
                      {hit.sessionTitle}
                    </span>
                    <span className="shrink-0 font-mono text-[9.5px] text-sky-400">
                      #{hit.seq} · {hit.role}
                    </span>
                  </div>
                  <p className="line-clamp-2 text-[10.5px] text-slate-500 dark:text-zinc-400">
                    {hit.snippet}
                  </p>
                </button>
              ))}
            </div>
          )
        ) : pinnedEntries.length === 0 &&
          groupedBuckets.length === 0 &&
          otherSessions.length === 0 ? (
          <div className="m-2 rounded-lg border border-dashed border-slate-300 p-4 text-center text-xs text-slate-500 dark:border-zinc-800 dark:text-zinc-500">
            No conversations yet. Click <strong>New Chat</strong> to talk without a folder, or{" "}
            <strong>New Project</strong> to open a folder.
          </div>
        ) : (
          <>
            {/* Standalone Conversations (No Folder) */}
            {otherSessions.length > 0 && (
              <section className="space-y-1">
                <div className="flex items-center gap-1.5 px-1.5 text-[10px] font-semibold uppercase tracking-wider text-slate-500 dark:text-zinc-400">
                  <MessageSquarePlus className="h-2.5 w-2.5" />
                  <span>Conversations</span>
                  <span className="rounded bg-slate-200/70 px-1 py-0.5 text-[8.5px] font-medium normal-case text-slate-500 dark:bg-zinc-800 dark:text-zinc-400">
                    No folder
                  </span>
                  <button
                    type="button"
                    onClick={onCreateStandaloneChat}
                    className="ml-auto rounded p-0.5 text-slate-400 hover:bg-slate-200/70 hover:text-slate-900 dark:hover:bg-zinc-800 dark:hover:text-zinc-100"
                    title="New standalone conversation (no folder)"
                    aria-label="New standalone conversation"
                  >
                    <Plus className="h-3 w-3" />
                  </button>
                </div>
                <div className="space-y-0.5">
                  {otherSessions.map((node) => (
                    <SessionNodeRow
                      key={node.session.id}
                      node={node}
                      depth={0}
                      activeSessionId={activeSessionId}
                      onSelect={onSelectSession}
                      onPin={onPinSession}
                      onArchive={onArchiveSession}
                      onFork={onForkSession}
                      onDelete={onDeleteSession}
                    />
                  ))}
                </div>
              </section>
            )}

            {/* Pinned Projects */}
            {pinnedEntries.length > 0 && (
              <section className="space-y-1">
                <div className="flex items-center gap-1.5 px-1.5 text-[10px] font-semibold uppercase tracking-wider text-amber-600 dark:text-amber-400">
                  <Pin className="h-2.5 w-2.5" />
                  <span>Pinned Projects</span>
                  <span className="ml-auto font-mono text-[9.5px] opacity-75">
                    {pinnedEntries.length}
                  </span>
                </div>
                <div className="space-y-1">
                  {pinnedEntries.map((entry) => (
                    <ProjectGroupRow
                      key={entry.key}
                      ws={entry.ws}
                      wsKey={entry.key}
                      group={entry.group}
                      pinned
                      isActiveWorkspace={entry.key === activeWsKey}
                      collapsed={Boolean(collapsedProjects[entry.key])}
                      onToggleCollapse={() => toggleProject(entry.key)}
                      tree={entry.tree}
                      totalSessions={entry.totalSessions}
                      activeSessionId={activeSessionId}
                      groupMenuOpen={groupMenuWs === entry.key}
                      onOpenGroupMenu={() =>
                        setGroupMenuWs((cur) => (cur === entry.key ? null : entry.key))
                      }
                      onCloseGroupMenu={() => setGroupMenuWs(null)}
                      groupOptions={existingGroups}
                      onSelectWorkspace={onSelectWorkspace}
                      onCreateSessionInWorkspace={onCreateSessionInWorkspace}
                      onTogglePinProject={onTogglePinProject}
                      onAssignProjectGroup={onAssignProjectGroup}
                      onRemoveProject={onRemoveProject}
                      onSelectSession={onSelectSession}
                      onPinSession={onPinSession}
                      onArchiveSession={onArchiveSession}
                      onForkSession={onForkSession}
                      onDeleteSession={onDeleteSession}
                    />
                  ))}
                </div>
              </section>
            )}

            {/* Grouped Projects */}
            {groupedBuckets.length > 0 && (
              <section className="space-y-1.5">
                <div className="flex items-center gap-1.5 px-1.5 text-[10px] font-semibold uppercase tracking-wider text-slate-400 dark:text-zinc-500">
                  <Folder className="h-2.5 w-2.5" />
                  <span>Projects</span>
                  <span className="ml-auto font-mono text-[9.5px] opacity-75">
                    {groupedBuckets.reduce((acc, b) => acc + b.entries.length, 0)}
                  </span>
                </div>

                <div className="space-y-2">
                  {groupedBuckets.map((bucket) => {
                    const isGroupCollapsed = Boolean(collapsedGroups[bucket.name]);
                    return (
                      <div key={bucket.name} className="space-y-1">
                        {hasNamedGroups && (
                          <button
                            type="button"
                            onClick={() => toggleGroup(bucket.name)}
                            className="flex w-full items-center gap-1 rounded px-1.5 py-0.5 text-left text-[10.5px] font-medium text-slate-500 hover:bg-slate-200/60 hover:text-slate-800 dark:text-zinc-400 dark:hover:bg-zinc-900 dark:hover:text-zinc-200"
                          >
                            {isGroupCollapsed ? (
                              <ChevronRight className="h-3 w-3 shrink-0" />
                            ) : (
                              <ChevronDown className="h-3 w-3 shrink-0" />
                            )}
                            <Tag className="h-2.5 w-2.5 shrink-0 opacity-70" />
                            <span className="truncate">{bucket.label}</span>
                            <span className="ml-auto font-mono text-[9.5px] opacity-65">
                              {bucket.entries.length}
                            </span>
                          </button>
                        )}
                        {(!hasNamedGroups || !isGroupCollapsed) && (
                          <div className={`space-y-1 ${hasNamedGroups ? "pl-1.5" : ""}`}>
                            {bucket.entries.map((entry) => (
                              <ProjectGroupRow
                                key={entry.key}
                                ws={entry.ws}
                                wsKey={entry.key}
                                group={entry.group}
                                pinned={false}
                                isActiveWorkspace={entry.key === activeWsKey}
                                collapsed={Boolean(collapsedProjects[entry.key])}
                                onToggleCollapse={() => toggleProject(entry.key)}
                                tree={entry.tree}
                                totalSessions={entry.totalSessions}
                                activeSessionId={activeSessionId}
                                groupMenuOpen={groupMenuWs === entry.key}
                                onOpenGroupMenu={() =>
                                  setGroupMenuWs((cur) => (cur === entry.key ? null : entry.key))
                                }
                                onCloseGroupMenu={() => setGroupMenuWs(null)}
                                groupOptions={existingGroups}
                                onSelectWorkspace={onSelectWorkspace}
                                onCreateSessionInWorkspace={onCreateSessionInWorkspace}
                                onTogglePinProject={onTogglePinProject}
                                onAssignProjectGroup={onAssignProjectGroup}
                                onRemoveProject={onRemoveProject}
                                onSelectSession={onSelectSession}
                                onPinSession={onPinSession}
                                onArchiveSession={onArchiveSession}
                                onForkSession={onForkSession}
                                onDeleteSession={onDeleteSession}
                              />
                            ))}
                          </div>
                        )}
                      </div>
                    );
                  })}
                </div>
              </section>
            )}

          </>
        )}
      </div>
    </div>
  );
}

function ProjectGroupRow({
  ws,
  group,
  pinned,
  isActiveWorkspace,
  collapsed,
  onToggleCollapse,
  tree,
  totalSessions,
  activeSessionId,
  groupMenuOpen,
  onOpenGroupMenu,
  onCloseGroupMenu,
  groupOptions,
  onSelectWorkspace,
  onCreateSessionInWorkspace,
  onTogglePinProject,
  onAssignProjectGroup,
  onRemoveProject,
  onSelectSession,
  onPinSession,
  onArchiveSession,
  onForkSession,
  onDeleteSession,
}: {
  ws: string;
  wsKey: string;
  group: string;
  pinned: boolean;
  isActiveWorkspace: boolean;
  collapsed: boolean;
  onToggleCollapse: () => void;
  tree: SessionTreeNode[];
  totalSessions: number;
  activeSessionId: string | null;
  groupMenuOpen: boolean;
  onOpenGroupMenu: () => void;
  onCloseGroupMenu: () => void;
  groupOptions: string[];
  onSelectWorkspace: (ws: string) => void;
  onCreateSessionInWorkspace: (ws: string) => void;
  onTogglePinProject: (ws: string) => void;
  onAssignProjectGroup: (ws: string, groupName: string) => void;
  onRemoveProject: (ws: string) => void;
  onSelectSession: (id: string) => void;
  onPinSession: (s: SessionSummary) => void;
  onArchiveSession: (s: SessionSummary) => void;
  onForkSession: (s: SessionSummary) => void;
  onDeleteSession: (s: SessionSummary) => void;
}) {
  const [addingCustom, setAddingCustom] = useState(false);
  const [customName, setCustomName] = useState("");
  const menuRef = useRef<HTMLDivElement>(null);

  useEffect(() => {
    if (!groupMenuOpen) {
      setAddingCustom(false);
      setCustomName("");
      return;
    }
    const handleOutside = (e: MouseEvent) => {
      if (menuRef.current && !menuRef.current.contains(e.target as Node)) {
        onCloseGroupMenu();
      }
    };
    document.addEventListener("mousedown", handleOutside);
    return () => document.removeEventListener("mousedown", handleOutside);
  }, [groupMenuOpen, onCloseGroupMenu]);

  return (
    <div
      className={`rounded-lg border transition ${
        isActiveWorkspace
          ? "border-amber-500/35 bg-white/80 dark:border-amber-500/25 dark:bg-zinc-900/60"
          : "border-slate-200/70 bg-white/40 dark:border-zinc-800/70 dark:bg-zinc-900/25"
      }`}
    >
      {/* Project Header Row */}
      <div
        className="group relative flex cursor-pointer items-center gap-1 px-1.5 py-1.5"
        onClick={() => onSelectWorkspace(ws)}
        title={ws}
      >
        <button
          type="button"
          onClick={(e) => {
            e.stopPropagation();
            onToggleCollapse();
          }}
          className="rounded p-0.5 text-slate-400 hover:bg-slate-200/70 hover:text-slate-700 dark:text-zinc-500 dark:hover:bg-zinc-800 dark:hover:text-zinc-200"
          aria-label={collapsed ? "Expand project" : "Collapse project"}
        >
          {collapsed ? (
            <ChevronRight className="h-3 w-3" />
          ) : (
            <ChevronDown className="h-3 w-3" />
          )}
        </button>

        {isActiveWorkspace ? (
          <FolderOpen className="h-3.5 w-3.5 shrink-0 text-amber-500" />
        ) : (
          <Folder className="h-3.5 w-3.5 shrink-0 text-slate-400 dark:text-zinc-500" />
        )}

        <span className="min-w-0 flex-1 truncate text-[11.5px] font-semibold text-slate-800 dark:text-zinc-100">
          {pathBasename(ws)}
        </span>

        {group && (
          <span className="shrink-0 rounded bg-slate-200/80 px-1 py-0.5 text-[8.5px] font-medium text-slate-600 group-hover:hidden dark:bg-zinc-800 dark:text-zinc-400">
            {group}
          </span>
        )}
        {pinned && (
          <Pin className="h-2.5 w-2.5 shrink-0 text-amber-400 group-hover:hidden" />
        )}
        {totalSessions > 0 && (
          <span className="shrink-0 font-mono text-[9.5px] text-slate-400 group-hover:hidden dark:text-zinc-500">
            {totalSessions}
          </span>
        )}

        {/* Hover / Active Actions */}
        <div
          ref={menuRef}
          onClick={(e) => e.stopPropagation()}
          className={`relative items-center gap-0.5 ${
            groupMenuOpen ? "flex" : "hidden group-hover:flex"
          }`}
        >
          <button
            type="button"
            onClick={() => onCreateSessionInWorkspace(ws)}
            className="rounded p-0.5 text-slate-400 hover:bg-slate-200/70 hover:text-emerald-500 dark:hover:bg-zinc-800"
            title="New session in this project"
          >
            <Plus className="h-3 w-3" />
          </button>
          <button
            type="button"
            onClick={onOpenGroupMenu}
            className={`rounded p-0.5 hover:bg-slate-200/70 dark:hover:bg-zinc-800 ${
              groupMenuOpen
                ? "text-sky-400"
                : "text-slate-400 hover:text-sky-400"
            }`}
            title="Assign project group"
          >
            <Tag className="h-3 w-3" />
          </button>
          <button
            type="button"
            onClick={() => onTogglePinProject(ws)}
            className="rounded p-0.5 text-slate-400 hover:bg-slate-200/70 hover:text-amber-400 dark:hover:bg-zinc-800"
            title={pinned ? "Unpin project" : "Pin project"}
          >
            {pinned ? <PinOff className="h-3 w-3" /> : <Pin className="h-3 w-3" />}
          </button>
          <button
            type="button"
            onClick={() => onRemoveProject(ws)}
            className="rounded p-0.5 text-slate-400 hover:bg-slate-200/70 hover:text-rose-400 dark:hover:bg-zinc-800"
            title="Remove project from sidebar (keeps files & sessions)"
          >
            <Trash2 className="h-3 w-3" />
          </button>

          {groupMenuOpen && (
            <div className="absolute right-0 top-full z-50 mt-1 w-44 rounded-lg border border-slate-200 bg-white p-1 shadow-xl dark:border-zinc-700 dark:bg-zinc-900">
              <div className="px-2 py-1 text-[9.5px] font-semibold uppercase tracking-wider text-slate-400 dark:text-zinc-500">
                Assign Group
              </div>
              {groupOptions.map((opt) => (
                <button
                  key={opt}
                  type="button"
                  onClick={() => {
                    onAssignProjectGroup(ws, opt);
                    onCloseGroupMenu();
                  }}
                  className={`flex w-full items-center justify-between rounded px-2 py-1 text-left text-[11px] hover:bg-slate-100 dark:hover:bg-zinc-800 ${
                    group === opt
                      ? "font-semibold text-amber-500"
                      : "text-slate-700 dark:text-zinc-200"
                  }`}
                >
                  <span className="truncate">{opt}</span>
                  {group === opt && <Check className="h-3 w-3 shrink-0" />}
                </button>
              ))}
              <div className="my-1 border-t border-slate-200 dark:border-zinc-800" />
              {addingCustom ? (
                <form
                  onSubmit={(e) => {
                    e.preventDefault();
                    const trimmed = customName.trim();
                    if (!trimmed) return;
                    onAssignProjectGroup(ws, trimmed);
                    onCloseGroupMenu();
                  }}
                  className="flex items-center gap-1 p-1"
                >
                  <input
                    autoFocus
                    type="text"
                    value={customName}
                    onChange={(e) => setCustomName(e.target.value)}
                    placeholder="Group name…"
                    className="min-w-0 flex-1 rounded border border-slate-200 bg-slate-50 px-1.5 py-0.5 text-[11px] dark:border-zinc-700 dark:bg-zinc-950"
                  />
                  <button
                    type="submit"
                    className="rounded bg-amber-500/20 px-1.5 py-0.5 text-[10px] font-semibold text-amber-500 hover:bg-amber-500/30"
                  >
                    Save
                  </button>
                </form>
              ) : (
                <button
                  type="button"
                  onClick={() => setAddingCustom(true)}
                  className="flex w-full items-center gap-1 rounded px-2 py-1 text-left text-[11px] text-sky-500 hover:bg-slate-100 dark:text-sky-400 dark:hover:bg-zinc-800"
                >
                  <Plus className="h-3 w-3" />
                  <span>Custom…</span>
                </button>
              )}
              {group && (
                <button
                  type="button"
                  onClick={() => {
                    onAssignProjectGroup(ws, "");
                    onCloseGroupMenu();
                  }}
                  className="flex w-full items-center gap-1 rounded px-2 py-1 text-left text-[11px] text-slate-500 hover:bg-slate-100 hover:text-rose-400 dark:text-zinc-400 dark:hover:bg-zinc-800"
                >
                  <span>Ungroup</span>
                </button>
              )}
            </div>
          )}
        </div>
      </div>

      {/* Project Sessions */}
      {!collapsed && (
        <div className="space-y-0.5 border-t border-slate-200/60 px-1 py-1 dark:border-zinc-800/60">
          {tree.length === 0 ? (
            <button
              type="button"
              onClick={() => onCreateSessionInWorkspace(ws)}
              className="flex w-full items-center gap-1 rounded px-2 py-1 text-left text-[10.5px] text-slate-400 hover:bg-slate-100 hover:text-slate-700 dark:text-zinc-500 dark:hover:bg-zinc-800/60 dark:hover:text-zinc-300"
            >
              <Plus className="h-2.5 w-2.5" />
              <span>No sessions yet · Start</span>
            </button>
          ) : (
            tree.map((node) => (
              <SessionNodeRow
                key={node.session.id}
                node={node}
                depth={0}
                activeSessionId={activeSessionId}
                onSelect={onSelectSession}
                onPin={onPinSession}
                onArchive={onArchiveSession}
                onFork={onForkSession}
                onDelete={onDeleteSession}
              />
            ))
          )}
        </div>
      )}
    </div>
  );
}

function SessionNodeRow({
  node,
  depth,
  activeSessionId,
  onSelect,
  onPin,
  onArchive,
  onFork,
  onDelete,
}: {
  node: SessionTreeNode;
  depth: number;
  activeSessionId: string | null;
  onSelect: (id: string) => void;
  onPin: (s: SessionSummary) => void;
  onArchive: (s: SessionSummary) => void;
  onFork: (s: SessionSummary) => void;
  onDelete: (s: SessionSummary) => void;
}) {
  const s = node.session;
  const active = s.id === activeSessionId;
  const statusColor =
    s.lastRunStatus === "running"
      ? "bg-amber-400 animate-pulse"
      : s.lastRunStatus === "waiting_permission"
        ? "bg-sky-400 animate-pulse"
        : s.lastRunStatus === "failed"
          ? "bg-rose-500"
          : s.lastRunStatus === "completed"
            ? "bg-emerald-400"
            : "bg-zinc-600";

  return (
    <div>
      <div
        onClick={() => onSelect(s.id)}
        style={{ paddingLeft: `${8 + depth * 14}px` }}
        className={`group relative flex cursor-pointer flex-col gap-1 rounded-md border px-2 py-1.5 transition ${
          active
            ? "border-amber-500/40 bg-amber-500/10"
            : "border-transparent hover:border-slate-200 hover:bg-white dark:hover:border-zinc-800 dark:hover:bg-zinc-900/80"
        }`}
      >
        {depth > 0 && (
          <span
            className="absolute bottom-2 left-2 top-0 w-px bg-slate-300 dark:bg-zinc-700"
            style={{ left: `${depth * 14 - 2}px` }}
          />
        )}
        <div className="flex items-center gap-1.5">
          <span className={`h-1.5 w-1.5 shrink-0 rounded-full ${statusColor}`} />
          {s.pinned && <Pin className="h-2.5 w-2.5 shrink-0 text-amber-400" />}
          {depth > 0 && <GitFork className="h-2.5 w-2.5 shrink-0 text-violet-400" />}
          <span
            className={`min-w-0 flex-1 truncate text-xs font-medium ${
              active
                ? "text-slate-950 dark:text-zinc-50"
                : "text-slate-700 dark:text-zinc-200"
            } ${s.archived ? "opacity-55" : ""}`}
          >
            {s.title}
          </span>

          {/* Hover Actions */}
          <div
            className="hidden items-center gap-0.5 rounded bg-white/90 px-0.5 shadow-sm group-hover:flex dark:bg-zinc-950/90"
            onClick={(e) => e.stopPropagation()}
          >
            <button
              type="button"
              onClick={() => onPin(s)}
              className="rounded p-0.5 text-slate-400 hover:text-amber-400"
              title={s.pinned ? "Unpin" : "Pin"}
            >
              {s.pinned ? <PinOff className="h-3 w-3" /> : <Pin className="h-3 w-3" />}
            </button>
            <button
              type="button"
              onClick={() => onFork(s)}
              className="rounded p-0.5 text-slate-400 hover:text-violet-400"
              title="Fork session"
            >
              <GitFork className="h-3 w-3" />
            </button>
            <button
              type="button"
              onClick={() => onArchive(s)}
              className="rounded p-0.5 text-slate-400 hover:text-sky-400"
              title={s.archived ? "Unarchive" : "Archive"}
            >
              <Archive className="h-3 w-3" />
            </button>
            <button
              type="button"
              onClick={() => onDelete(s)}
              className="rounded p-0.5 text-slate-400 hover:text-rose-400"
              title="Delete session"
            >
              <Trash2 className="h-3 w-3" />
            </button>
          </div>
        </div>

        <div className="flex items-center justify-between gap-1 text-[10px] text-slate-400 dark:text-zinc-500">
          <div className="flex min-w-0 items-center gap-1">
            <span
              className={`inline-flex items-center gap-0.5 rounded px-1 py-0.5 font-mono text-[9px] font-medium ${
                s.backend === "claude_cli"
                  ? "bg-sky-500/15 text-sky-600 dark:text-sky-300"
                  : "bg-amber-500/15 text-amber-700 dark:text-amber-300"
              }`}
            >
              {s.backend === "claude_cli" ? (
                <Terminal className="h-2.5 w-2.5" />
              ) : (
                <Cpu className="h-2.5 w-2.5" />
              )}
              <span>{s.backend === "claude_cli" ? "CLI" : "Rust"}</span>
            </span>
            <span className="truncate font-mono">{s.model}</span>
          </div>
          <span className="shrink-0 font-mono">
            {s.turnCount}t · {formatTokens(s.totalInputTokens + s.totalOutputTokens)} ·{" "}
            {formatRelativeTime(s.updatedAt)}
          </span>
        </div>
      </div>

      {node.children.length > 0 && (
        <div className="mt-0.5 space-y-0.5">
          {node.children.map((child) => (
            <SessionNodeRow
              key={child.session.id}
              node={child}
              depth={depth + 1}
              activeSessionId={activeSessionId}
              onSelect={onSelect}
              onPin={onPin}
              onArchive={onArchive}
              onFork={onFork}
              onDelete={onDelete}
            />
          ))}
        </div>
      )}
    </div>
  );
}

// ============================================================================
// Files & Git Tab
// ============================================================================

function FilesGitTab({
  workspacePath,
  fileTree,
  gitStatus,
  worktrees,
  loadingFiles,
  onRefreshWorkspace,
  onOpenFile,
  onMentionFile,
  onViewGitDiff,
  onStageFiles,
  onCommit,
  onCreateWorktree,
  onMergeWorktree,
  onRemoveWorktree,
  onSelectWorktree,
}: Pick<
  LeftSidebarProps,
  | "workspacePath"
  | "fileTree"
  | "gitStatus"
  | "worktrees"
  | "loadingFiles"
  | "onRefreshWorkspace"
  | "onOpenFile"
  | "onMentionFile"
  | "onViewGitDiff"
  | "onStageFiles"
  | "onCommit"
  | "onCreateWorktree"
  | "onMergeWorktree"
  | "onRemoveWorktree"
  | "onSelectWorktree"
>) {
  const [filter, setFilter] = useState("");
  const [commitMsg, setCommitMsg] = useState("");
  const [committing, setCommitting] = useState(false);
  const [showWtForm, setShowWtForm] = useState(false);
  const [wtBranch, setWtBranch] = useState("");
  const [wtDir, setWtDir] = useState("");
  const [creatingWt, setCreatingWt] = useState(false);
  const [sectionOpen, setSectionOpen] = useState({ git: true, files: true });

  const gitStatusMap = useMemo(() => {
    const map = new Map<string, GitFileEntry>();
    if (gitStatus?.files) {
      for (const f of gitStatus.files) {
        map.set(f.path.replace(/\\/g, "/"), f);
      }
    }
    return map;
  }, [gitStatus]);

  const handleCommit = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!commitMsg.trim()) return;
    setCommitting(true);
    try {
      await onCommit(commitMsg.trim());
      setCommitMsg("");
    } finally {
      setCommitting(false);
    }
  };

  const handleCreateWt = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!wtBranch.trim() || !wtDir.trim()) return;
    setCreatingWt(true);
    try {
      await onCreateWorktree(wtBranch.trim(), wtDir.trim());
      setWtBranch("");
      setWtDir("");
      setShowWtForm(false);
    } finally {
      setCreatingWt(false);
    }
  };

  return (
    <div className="flex h-full flex-col overflow-hidden">
      {/* Header / Filter */}
      <div className="flex items-center gap-1.5 border-b border-slate-200 p-2 dark:border-zinc-800">
        <div className="relative flex-1">
          <Search className="pointer-events-none absolute left-2 top-1/2 h-3 w-3 -translate-y-1/2 text-slate-400 dark:text-zinc-500" />
          <input
            type="text"
            value={filter}
            onChange={(e) => setFilter(e.target.value)}
            placeholder="Filter files…"
            className="w-full rounded border border-slate-200 bg-white py-1 pl-6 pr-2 text-[11px] focus:border-[var(--af-accent)] focus:outline-none dark:border-zinc-800 dark:bg-zinc-900 dark:text-zinc-200"
          />
        </div>
        <button
          type="button"
          onClick={onRefreshWorkspace}
          className="rounded border border-slate-200 p-1 text-slate-500 hover:text-slate-900 dark:border-zinc-800 dark:text-zinc-400 dark:hover:text-zinc-100"
          title="Refresh files & git status"
        >
          <RefreshCw className={`h-3.5 w-3.5 ${loadingFiles ? "animate-spin" : ""}`} />
        </button>
      </div>

      <div className="min-h-0 flex-1 overflow-y-auto">
        {/* Git Section */}
        {gitStatus?.isRepo && (
          <div className="border-b border-slate-200 dark:border-zinc-800">
            <button
              type="button"
              onClick={() => setSectionOpen((s) => ({ ...s, git: !s.git }))}
              className="flex w-full items-center justify-between px-2.5 py-1.5 text-[10.5px] font-semibold uppercase tracking-wider text-slate-500 hover:bg-slate-100 dark:text-zinc-400 dark:hover:bg-zinc-900"
            >
              <span className="flex items-center gap-1.5">
                {sectionOpen.git ? (
                  <ChevronDown className="h-3 w-3" />
                ) : (
                  <ChevronRight className="h-3 w-3" />
                )}
                <GitBranch className="h-3 w-3 text-sky-400" />
                <span>{gitStatus.branch || "HEAD"}</span>
              </span>
              <span className="font-mono text-[10px]">
                {gitStatus.ahead > 0 ? `↑${gitStatus.ahead} ` : ""}
                {gitStatus.behind > 0 ? `↓${gitStatus.behind} ` : ""}
                {gitStatus.files.length}
              </span>
            </button>

            {sectionOpen.git && (
              <div className="space-y-2 px-2 pb-2.5">
                {/* Commit mini-form */}
                <form onSubmit={handleCommit} className="flex gap-1">
                  <input
                    type="text"
                    value={commitMsg}
                    onChange={(e) => setCommitMsg(e.target.value)}
                    placeholder="Commit message…"
                    className="min-w-0 flex-1 rounded border border-slate-200 bg-white px-2 py-1 text-[11px] focus:border-[var(--af-accent)] focus:outline-none dark:border-zinc-800 dark:bg-zinc-900 dark:text-zinc-200"
                  />
                  <button
                    type="submit"
                    disabled={committing || !commitMsg.trim()}
                    className="inline-flex shrink-0 items-center gap-1 rounded bg-sky-500/20 px-2 py-1 text-[10.5px] font-medium text-sky-700 hover:bg-sky-500/30 disabled:opacity-40 dark:text-sky-300"
                    title="Commit staged changes"
                  >
                    <GitCommitHorizontal className="h-3 w-3" />
                    <span>{committing ? "…" : "Commit"}</span>
                  </button>
                </form>

                {/* Changed files list */}
                {gitStatus.files.length > 0 ? (
                  <div className="space-y-0.5">
                    <div className="flex items-center justify-between px-1 text-[10px] text-slate-400 dark:text-zinc-500">
                      <span>Changes</span>
                      <button
                        type="button"
                        onClick={() => onStageFiles(gitStatus.files.map((f) => f.path))}
                        className="text-sky-500 hover:underline"
                      >
                        Stage All
                      </button>
                    </div>
                    <div className="max-h-40 space-y-0.5 overflow-y-auto">
                      {gitStatus.files.map((f) => (
                        <div
                          key={`${f.path}-${f.staged}`}
                          className="group flex items-center gap-1.5 rounded px-1.5 py-1 text-[11px] hover:bg-slate-200/60 dark:hover:bg-zinc-900"
                        >
                          <span
                            className={`w-5 shrink-0 rounded border text-center font-mono text-[9px] font-semibold ${gitStatusBadgeClass(
                              f.status,
                            )}`}
                          >
                            {f.status.slice(0, 2)}
                          </span>
                          <button
                            type="button"
                            onClick={() => onViewGitDiff(f)}
                            className="min-w-0 flex-1 truncate text-left font-mono text-slate-700 hover:text-amber-500 dark:text-zinc-300"
                            title={`View diff: ${f.path}`}
                          >
                            {pathBasename(f.path)}
                          </button>
                          {!f.staged ? (
                            <button
                              type="button"
                              onClick={() => onStageFiles([f.path])}
                              className="hidden rounded px-1 text-[10px] text-emerald-500 hover:bg-emerald-500/15 group-hover:inline"
                              title="Stage file"
                            >
                              +
                            </button>
                          ) : (
                            <span className="text-[9px] text-emerald-500" title="Staged">
                              ●
                            </span>
                          )}
                        </div>
                      ))}
                    </div>
                  </div>
                ) : (
                  <p className="px-1 text-[11px] text-slate-400 dark:text-zinc-500">
                    Working tree clean.
                  </p>
                )}

                {/* Worktrees creator */}
                <div className="space-y-1 border-t border-slate-200/70 pt-1.5 dark:border-zinc-800/70">
                  <div className="flex items-center justify-between px-1 text-[10px] text-slate-400 dark:text-zinc-500">
                    <span>Worktrees ({worktrees.length})</span>
                    <button
                      type="button"
                      onClick={() => setShowWtForm((v) => !v)}
                      className="text-amber-500 hover:underline"
                    >
                      {showWtForm ? "Cancel" : "+ New"}
                    </button>
                  </div>
                  {showWtForm && (
                    <form onSubmit={handleCreateWt} className="space-y-1 rounded border border-slate-200 bg-white p-1.5 dark:border-zinc-800 dark:bg-zinc-900">
                      <input
                        type="text"
                        value={wtBranch}
                        onChange={(e) => setWtBranch(e.target.value)}
                        placeholder="Branch name (e.g. feat/ui)"
                        className="w-full rounded border border-slate-200 bg-slate-50 px-2 py-1 text-[10.5px] dark:border-zinc-700 dark:bg-zinc-950"
                      />
                      <input
                        type="text"
                        value={wtDir}
                        onChange={(e) => setWtDir(e.target.value)}
                        placeholder="Target directory path"
                        className="w-full rounded border border-slate-200 bg-slate-50 px-2 py-1 font-mono text-[10.5px] dark:border-zinc-700 dark:bg-zinc-950"
                      />
                      <button
                        type="submit"
                        disabled={creatingWt || !wtBranch.trim() || !wtDir.trim()}
                        className="w-full rounded bg-amber-500 py-1 text-[10.5px] font-semibold text-zinc-950 disabled:opacity-40"
                      >
                        {creatingWt ? "Creating…" : "Create Worktree"}
                      </button>
                    </form>
                  )}
                  {worktrees.length > 1 && (
                    <div className="space-y-1">
                      {worktrees.map((wt) => (
                        <div
                          key={wt.path}
                          className="flex items-center justify-between gap-1 rounded border border-transparent px-1.5 py-0.5 font-mono text-[10px] text-slate-600 hover:border-slate-200 hover:bg-slate-200/70 dark:text-zinc-400 dark:hover:border-zinc-800 dark:hover:bg-zinc-900"
                        >
                          <button
                            type="button"
                            onClick={() => onSelectWorktree(wt)}
                            className="min-w-0 flex-1 truncate text-left"
                          >
                            {wt.branch || pathBasename(wt.path)}
                          </button>
                          {wt.isMain ? (
                            <span className="shrink-0 text-[9px] text-sky-400">main</span>
                          ) : (
                            <div className="flex shrink-0 items-center gap-1">
                              {wt.branch && (
                                <button
                                  type="button"
                                  onClick={() => void onMergeWorktree(wt)}
                                  className="rounded bg-emerald-500/15 px-1 text-[9px] text-emerald-500 hover:bg-emerald-500/25"
                                  title={`Merge ${wt.branch} into main & remove`}
                                >
                                  Merge
                                </button>
                              )}
                              <button
                                type="button"
                                onClick={() => void onRemoveWorktree(wt)}
                                className="rounded bg-rose-500/15 px-1 text-[9px] text-rose-400 hover:bg-rose-500/25"
                                title="Remove worktree"
                              >
                                ×
                              </button>
                            </div>
                          )}
                        </div>
                      ))}
                    </div>
                  )}
                </div>
              </div>
            )}
          </div>
        )}

        {/* File Tree */}
        <div>
          <button
            type="button"
            onClick={() => setSectionOpen((s) => ({ ...s, files: !s.files }))}
            className="flex w-full items-center justify-between px-2.5 py-1.5 text-[10.5px] font-semibold uppercase tracking-wider text-slate-500 hover:bg-slate-100 dark:text-zinc-400 dark:hover:bg-zinc-900"
          >
            <span className="flex items-center gap-1.5">
              {sectionOpen.files ? (
                <ChevronDown className="h-3 w-3" />
              ) : (
                <ChevronRight className="h-3 w-3" />
              )}
              <span>Explorer</span>
            </span>
            <span className="truncate font-mono text-[9.5px] normal-case opacity-75">
              {pathBasename(workspacePath)}
            </span>
          </button>

          {sectionOpen.files && (
            <div className="px-1.5 pb-4">
              {fileTree.length === 0 ? (
                <p className="px-2 py-3 text-center text-[11px] text-slate-400 dark:text-zinc-500">
                  {loadingFiles
                    ? "Loading workspace files…"
                    : workspacePath
                      ? "No files discovered."
                      : "Pick a workspace folder first."}
                </p>
              ) : (
                fileTree.map((entry) => (
                  <FileTreeNodeRow
                    key={entry.path}
                    entry={entry}
                    depth={0}
                    filter={filter.trim().toLowerCase()}
                    workspacePath={workspacePath}
                    gitStatusMap={gitStatusMap}
                    onOpenFile={onOpenFile}
                    onMentionFile={onMentionFile}
                  />
                ))
              )}
            </div>
          )}
        </div>
      </div>
    </div>
  );
}

function FileTreeNodeRow({
  entry,
  depth,
  filter,
  workspacePath,
  gitStatusMap,
  onOpenFile,
  onMentionFile,
}: {
  entry: FileTreeEntry;
  depth: number;
  filter: string;
  workspacePath: string;
  gitStatusMap: Map<string, GitFileEntry>;
  onOpenFile: (path: string) => void;
  onMentionFile: (path: string) => void;
}) {
  const [open, setOpen] = useState(depth < 1);
  const rel = toRelativePath(entry.path, workspacePath).replace(/\\/g, "/");
  const gitEntry = gitStatusMap.get(rel);

  const matchesFilter = (node: FileTreeEntry): boolean => {
    if (!filter) return true;
    if (node.name.toLowerCase().includes(filter)) return true;
    if (node.children?.some(matchesFilter)) return true;
    return false;
  };

  if (!matchesFilter(entry)) return null;

  if (entry.isDir) {
    const isExpanded = filter ? true : open;
    return (
      <div>
        <button
          type="button"
          onClick={() => setOpen((v) => !v)}
          style={{ paddingLeft: `${6 + depth * 12}px` }}
          className="flex w-full items-center gap-1 rounded px-1 py-1 text-left text-[11.5px] text-slate-700 hover:bg-slate-200/60 dark:text-zinc-300 dark:hover:bg-zinc-900"
        >
          {isExpanded ? (
            <ChevronDown className="h-3 w-3 shrink-0 text-slate-400" />
          ) : (
            <ChevronRight className="h-3 w-3 shrink-0 text-slate-400" />
          )}
          {isExpanded ? (
            <FolderOpen className="h-3.5 w-3.5 shrink-0 text-amber-400/90" />
          ) : (
            <Folder className="h-3.5 w-3.5 shrink-0 text-amber-400/70" />
          )}
          <span className="truncate">{entry.name}</span>
        </button>
        {isExpanded && entry.children && (
          <div>
            {entry.children.map((child) => (
              <FileTreeNodeRow
                key={child.path}
                entry={child}
                depth={depth + 1}
                filter={filter}
                workspacePath={workspacePath}
                gitStatusMap={gitStatusMap}
                onOpenFile={onOpenFile}
                onMentionFile={onMentionFile}
              />
            ))}
          </div>
        )}
      </div>
    );
  }

  return (
    <div
      style={{ paddingLeft: `${18 + depth * 12}px` }}
      className="group flex items-center gap-1 rounded px-1 py-0.5 text-[11.5px] text-slate-600 hover:bg-slate-200/60 dark:text-zinc-400 dark:hover:bg-zinc-900"
    >
      <FileCode2 className="h-3 w-3 shrink-0 text-slate-400 dark:text-zinc-500" />
      <button
        type="button"
        onClick={() => onOpenFile(entry.path)}
        className="min-w-0 flex-1 truncate text-left hover:text-slate-950 dark:hover:text-zinc-100"
        title={entry.path}
      >
        {entry.name}
      </button>
      {gitEntry && (
        <span
          className={`shrink-0 font-mono text-[9.5px] font-bold ${
            gitEntry.status.includes("?")
              ? "text-zinc-400"
              : gitEntry.status.includes("A")
                ? "text-emerald-400"
                : gitEntry.status.includes("D")
                  ? "text-rose-400"
                  : "text-amber-400"
          }`}
        >
          {gitEntry.status.trim()[0]}
        </span>
      )}
      <button
        type="button"
        onClick={() => onMentionFile(entry.path)}
        className="hidden rounded p-0.5 text-slate-400 hover:bg-amber-500/20 hover:text-amber-400 group-hover:inline-flex"
        title={`Mention @${rel} in composer`}
      >
        <AtSign className="h-2.5 w-2.5" />
      </button>
    </div>
  );
}

// ============================================================================
// Skills, Commands, CLAUDE.md Memory & Session Todos Tab
// ============================================================================

function SkillsMemoryTab({
  projectContext,
  todos,
  onSaveClaudeMd,
  onInsertPromptSnippet,
}: Pick<
  LeftSidebarProps,
  "projectContext" | "todos" | "onSaveClaudeMd" | "onInsertPromptSnippet"
>) {
  const [editingPath, setEditingPath] = useState<string | null>(null);
  const [draftContent, setDraftContent] = useState("");
  const [saving, setSaving] = useState(false);

  const completedCount = todos.filter((t) => t.status === "completed").length;
  const todoPct = todos.length > 0 ? Math.round((completedCount / todos.length) * 100) : 0;

  const startEdit = (entry: ClaudeMdEntry) => {
    setEditingPath(entry.path);
    setDraftContent(entry.content);
  };

  const handleSave = async (entry: ClaudeMdEntry) => {
    setSaving(true);
    try {
      await onSaveClaudeMd(entry, draftContent);
      setEditingPath(null);
    } finally {
      setSaving(false);
    }
  };

  return (
    <div className="h-full space-y-4 overflow-y-auto p-2.5 text-xs">
      {/* Active Session Todos */}
      <section className="space-y-2">
        <div className="flex items-center justify-between">
          <span className="flex items-center gap-1.5 text-[10.5px] font-semibold uppercase tracking-wider text-slate-500 dark:text-zinc-400">
            <CheckSquare className="h-3.5 w-3.5 text-emerald-400" />
            <span>Session Todos</span>
          </span>
          {todos.length > 0 && (
            <span className="font-mono text-[10px] text-slate-500 dark:text-zinc-400">
              {completedCount}/{todos.length}
            </span>
          )}
        </div>
        {todos.length > 0 && (
          <div className="h-1 w-full overflow-hidden rounded-full bg-slate-200 dark:bg-zinc-800">
            <div
              className="h-full bg-emerald-400 transition-all"
              style={{ width: `${todoPct}%` }}
            />
          </div>
        )}
        {todos.length === 0 ? (
          <p className="rounded border border-dashed border-slate-300 px-2.5 py-2 text-[11px] text-slate-400 dark:border-zinc-800 dark:text-zinc-500">
            No active todo items yet. The agent updates this checklist live via TodoWrite.
          </p>
        ) : (
          <ul className="space-y-1">
            {todos.map((t) => (
              <li
                key={t.id}
                className="flex items-start gap-2 rounded-md border border-slate-200 bg-white px-2 py-1.5 dark:border-zinc-800 dark:bg-zinc-900/60"
              >
                {t.status === "completed" ? (
                  <Check className="mt-0.5 h-3.5 w-3.5 shrink-0 text-emerald-400" />
                ) : t.status === "in_progress" ? (
                  <Loader2 className="mt-0.5 h-3.5 w-3.5 shrink-0 animate-spin text-amber-400" />
                ) : (
                  <Circle className="mt-0.5 h-3.5 w-3.5 shrink-0 text-zinc-500" />
                )}
                <div className="min-w-0 flex-1">
                  <div
                    className={`text-[11.5px] ${
                      t.status === "completed"
                        ? "text-slate-400 line-through dark:text-zinc-500"
                        : "text-slate-800 dark:text-zinc-200"
                    }`}
                  >
                    {t.content}
                  </div>
                  {t.status === "in_progress" && t.activeForm && (
                    <div className="text-[10px] text-amber-500">{t.activeForm}</div>
                  )}
                </div>
              </li>
            ))}
          </ul>
        )}
      </section>

      {/* CLAUDE.md Memory Files */}
      <section className="space-y-2">
        <div className="flex items-center gap-1.5 text-[10.5px] font-semibold uppercase tracking-wider text-slate-500 dark:text-zinc-400">
          <BookOpen className="h-3.5 w-3.5 text-amber-400" />
          <span>CLAUDE.md Memory ({projectContext?.claudeMd.length ?? 0})</span>
        </div>

        {!projectContext || projectContext.claudeMd.length === 0 ? (
          <p className="rounded border border-dashed border-slate-300 px-2.5 py-2 text-[11px] text-slate-400 dark:border-zinc-800 dark:text-zinc-500">
            No CLAUDE.md files discovered in workspace or global config.
          </p>
        ) : (
          <div className="space-y-2">
            {projectContext.claudeMd.map((entry) => {
              const isEditing = editingPath === entry.path;
              return (
                <div
                  key={entry.path}
                  className="overflow-hidden rounded-lg border border-slate-200 bg-white dark:border-zinc-800 dark:bg-zinc-900/60"
                >
                  <div className="flex items-center justify-between gap-2 border-b border-slate-200 px-2 py-1.5 dark:border-zinc-800">
                    <div className="min-w-0">
                      <div className="truncate font-mono text-[10.5px] font-semibold text-slate-800 dark:text-zinc-200">
                        {pathBasename(entry.path)}
                      </div>
                      <div className="truncate text-[9.5px] text-slate-400 dark:text-zinc-500">
                        {entry.scope}
                      </div>
                    </div>
                    {!isEditing ? (
                      <button
                        type="button"
                        onClick={() => startEdit(entry)}
                        className="rounded border border-slate-200 px-2 py-0.5 text-[10px] hover:border-amber-500/50 hover:text-amber-500 dark:border-zinc-700"
                      >
                        Edit
                      </button>
                    ) : (
                      <div className="flex gap-1">
                        <button
                          type="button"
                          onClick={() => setEditingPath(null)}
                          className="rounded px-1.5 py-0.5 text-[10px] text-slate-400 hover:text-slate-200"
                        >
                          Cancel
                        </button>
                        <button
                          type="button"
                          disabled={saving}
                          onClick={() => void handleSave(entry)}
                          className="inline-flex items-center gap-1 rounded bg-amber-500 px-2 py-0.5 text-[10px] font-semibold text-zinc-950 disabled:opacity-50"
                        >
                          <Save className="h-2.5 w-2.5" />
                          <span>{saving ? "…" : "Save"}</span>
                        </button>
                      </div>
                    )}
                  </div>
                  {isEditing ? (
                    <textarea
                      value={draftContent}
                      onChange={(e) => setDraftContent(e.target.value)}
                      rows={9}
                      className="w-full resize-y bg-slate-50 p-2 font-mono text-[11px] leading-relaxed text-slate-800 focus:outline-none dark:bg-zinc-950 dark:text-zinc-200"
                    />
                  ) : (
                    <pre className="max-h-32 overflow-auto whitespace-pre-wrap p-2 font-mono text-[10.5px] text-slate-600 dark:text-zinc-400">
                      {entry.content.slice(0, 800)}
                      {entry.content.length > 800 ? "\n…" : ""}
                    </pre>
                  )}
                </div>
              );
            })}
          </div>
        )}
      </section>

      {/* Skills */}
      <section className="space-y-1.5">
        <div className="flex items-center gap-1.5 text-[10.5px] font-semibold uppercase tracking-wider text-slate-500 dark:text-zinc-400">
          <Sparkles className="h-3.5 w-3.5 text-violet-400" />
          <span>Skills ({projectContext?.skills.length ?? 0})</span>
        </div>
        {!projectContext || projectContext.skills.length === 0 ? (
          <p className="text-[11px] text-slate-400 dark:text-zinc-500">
            No <code>.claude/skills</code> found.
          </p>
        ) : (
          projectContext.skills.map((skill) => (
            <button
              key={skill.id}
              type="button"
              onClick={() => onInsertPromptSnippet(skill.body || `Use skill: ${skill.name}\n`)}
              className="flex w-full flex-col gap-0.5 rounded-md border border-slate-200 bg-white px-2.5 py-1.5 text-left transition hover:border-violet-500/40 dark:border-zinc-800 dark:bg-zinc-900/60"
            >
              <div className="flex items-center justify-between gap-2">
                <span className="truncate font-medium text-violet-600 dark:text-violet-300">
                  {skill.name}
                </span>
                <span className="text-[9px] text-slate-400">{skill.scope}</span>
              </div>
              <span className="line-clamp-2 text-[10.5px] text-slate-500 dark:text-zinc-400">
                {skill.description}
              </span>
            </button>
          ))
        )}
      </section>

      {/* Slash Commands */}
      <section className="space-y-1.5">
        <div className="flex items-center gap-1.5 text-[10.5px] font-semibold uppercase tracking-wider text-slate-500 dark:text-zinc-400">
          <Terminal className="h-3.5 w-3.5 text-sky-400" />
          <span>Commands ({projectContext?.commands.length ?? 0})</span>
        </div>
        {!projectContext || projectContext.commands.length === 0 ? (
          <p className="text-[11px] text-slate-400 dark:text-zinc-500">
            No custom <code>.claude/commands</code> found. Built-ins available via <code>/</code>.
          </p>
        ) : (
          projectContext.commands.map((cmd) => (
            <button
              key={cmd.path}
              type="button"
              onClick={() => onInsertPromptSnippet(`/${cmd.name} `)}
              className="flex w-full flex-col gap-0.5 rounded-md border border-slate-200 bg-white px-2.5 py-1.5 text-left transition hover:border-sky-500/40 dark:border-zinc-800 dark:bg-zinc-900/60"
            >
              <span className="font-mono font-medium text-sky-600 dark:text-sky-300">
                /{cmd.name}
              </span>
              <span className="line-clamp-1 text-[10.5px] text-slate-500 dark:text-zinc-400">
                {cmd.description}
              </span>
            </button>
          ))
        )}
      </section>
    </div>
  );
}
