import type {
  AgentBackend,
  AgentEvent,
  DiffHunk,
  DiffLine,
  FileDiff,
  FileTreeEntry,
  GatewayMode,
  ModelInfo,
  PermissionMode,
  SessionSummary,
  SessionTreeNode,
  ToolRiskLevel,
} from "../types/ipc";
import type { PermissionModeOption, ThinkingEffort } from "../types/ui";

export const PERMISSION_MODE_OPTIONS: PermissionModeOption[] = [
  {
    value: "default",
    label: "Default (Ask)",
    shortLabel: "Default",
    description: "Prompt before edits, shell commands, and risky tools.",
    colorClass:
      "border-slate-200 bg-slate-50 text-slate-700 dark:border-zinc-700 dark:bg-zinc-800/80 dark:text-zinc-200",
  },
  {
    value: "accept_edits",
    label: "Accept Edits",
    shortLabel: "AcceptEdits",
    description: "Auto-approve file edits; still prompt on shell/destructive ops.",
    colorClass:
      "border-sky-500/40 bg-sky-500/12 text-sky-700 dark:border-sky-400/35 dark:text-sky-300",
  },
  {
    value: "plan",
    label: "Plan Mode",
    shortLabel: "Plan",
    description: "Read-only exploration and planning before making changes.",
    colorClass:
      "border-violet-500/40 bg-violet-500/12 text-violet-700 dark:border-violet-400/35 dark:text-violet-300",
  },
  {
    value: "auto",
    label: "Auto",
    shortLabel: "Auto",
    description: "Smart policy auto-approval for safe workspace operations.",
    colorClass:
      "border-emerald-500/40 bg-emerald-500/12 text-emerald-700 dark:border-emerald-400/35 dark:text-emerald-300",
  },
  {
    value: "bypass_permissions",
    label: "Bypass All",
    shortLabel: "Bypass",
    description: "Skip permission prompts entirely. Use with caution.",
    colorClass:
      "border-rose-500/45 bg-rose-500/12 text-rose-700 dark:border-rose-400/40 dark:text-rose-300",
  },
];

export const THINKING_EFFORT_OPTIONS: {
  value: ThinkingEffort;
  label: string;
  budgetTokens?: number;
}[] = [
  { value: "off", label: "Off" },
  { value: "low", label: "Low", budgetTokens: 2048 },
  { value: "medium", label: "Medium", budgetTokens: 8192 },
  { value: "high", label: "High", budgetTokens: 16384 },
  { value: "max", label: "Max", budgetTokens: 32768 },
];

export const BUILTIN_SLASH_COMMANDS: {
  name: string;
  description: string;
  template: string;
}[] = [
  {
    name: "help",
    description: "Show available commands, shortcuts, and capabilities",
    template: "/help",
  },
  {
    name: "compact",
    description: "Compact session conversation history to reclaim context",
    template: "/compact",
  },
  {
    name: "review",
    description: "Review git diff and current changes for bugs & security issues",
    template: "Review the current git diff thoroughly for bugs, edge cases, regressions, and clean architecture.",
  },
  {
    name: "test",
    description: "Run project tests and fix any failures",
    template: "Run the test suite, analyze any failures, and propose or apply minimal fixes.",
  },
  {
    name: "fix",
    description: "Diagnose and fix the reported error or build failure",
    template: "Diagnose the root cause of the issue and apply a clean, verified fix: ",
  },
  {
    name: "plan",
    description: "Analyze the codebase and design an implementation plan",
    template: "Inspect the relevant files and produce a concise, step-by-step implementation plan before editing: ",
  },
  {
    name: "explain",
    description: "Explain how a module, file, or flow works in detail",
    template: "Explain clearly how this works, citing exact file paths and functions: ",
  },
  {
    name: "commit",
    description: "Draft a concise conventional commit message for staged changes",
    template: "Inspect the staged git changes and suggest a crisp conventional commit message.",
  },
];

export function formatTokens(count: number | undefined): string {
  if (count === undefined || Number.isNaN(count)) return "0";
  if (count >= 1_000_000) return `${(count / 1_000_000).toFixed(2)}M`;
  if (count >= 1_000) return `${(count / 1_000).toFixed(1)}k`;
  return String(Math.round(count));
}

export function formatBytes(bytes: number | undefined): string {
  if (!bytes || bytes <= 0) return "0 B";
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KB`;
  return `${(bytes / (1024 * 1024)).toFixed(2)} MB`;
}

export function formatDuration(ms: number | undefined): string {
  if (ms === undefined || ms < 0) return "—";
  if (ms < 1000) return `${Math.round(ms)}ms`;
  if (ms < 60_000) return `${(ms / 1000).toFixed(ms < 10_000 ? 1 : 0)}s`;
  const m = Math.floor(ms / 60_000);
  const s = Math.floor((ms % 60_000) / 1000);
  return `${m}m ${s}s`;
}

export function formatRelativeTime(iso: string | undefined): string {
  if (!iso) return "";
  const ts = Date.parse(iso);
  if (Number.isNaN(ts)) return iso;
  const diff = Date.now() - ts;
  if (diff < 45_000) return "just now";
  if (diff < 3_600_000) return `${Math.floor(diff / 60_000)}m ago`;
  if (diff < 86_400_000) return `${Math.floor(diff / 3_600_000)}h ago`;
  if (diff < 7 * 86_400_000) return `${Math.floor(diff / 86_400_000)}d ago`;
  return new Date(ts).toLocaleDateString();
}

export function pathBasename(path: string | undefined): string {
  if (!path) return "";
  const parts = path.replace(/\\/g, "/").replace(/\/+$/, "").split("/");
  return parts[parts.length - 1] || path;
}

export function toRelativePath(fullPath: string, workspacePath: string): string {
  if (!workspacePath) return fullPath;
  const normFull = fullPath.replace(/\\/g, "/");
  const normWs = workspacePath.replace(/\\/g, "/").replace(/\/+$/, "");
  if (normFull.toLowerCase().startsWith(normWs.toLowerCase() + "/")) {
    return normFull.slice(normWs.length + 1);
  }
  return fullPath;
}

export function permissionModeLabel(mode: PermissionMode): string {
  return (
    PERMISSION_MODE_OPTIONS.find((m) => m.value === mode)?.shortLabel ?? mode
  );
}

export function riskBadgeMeta(risk: ToolRiskLevel): {
  label: string;
  className: string;
} {
  switch (risk) {
    case "read_only":
      return {
        label: "READ",
        className: "border-emerald-500/30 bg-emerald-500/10 text-emerald-300",
      };
    case "edit":
      return {
        label: "EDIT",
        className: "border-sky-500/30 bg-sky-500/10 text-sky-300",
      };
    case "execute":
      return {
        label: "EXEC",
        className: "border-amber-500/40 bg-amber-500/15 text-amber-300",
      };
    case "network":
      return {
        label: "NET",
        className: "border-violet-500/30 bg-violet-500/10 text-violet-300",
      };
    case "destructive":
      return {
        label: "DESTRUCTIVE",
        className: "border-rose-500/50 bg-rose-500/15 text-rose-300",
      };
  }
}

export function gitStatusBadgeClass(status: string): string {
  const s = status.trim().toUpperCase();
  if (s.includes("?") || s === "U") return "text-zinc-400 bg-zinc-500/15 border-zinc-500/30";
  if (s.includes("A")) return "text-emerald-400 bg-emerald-500/15 border-emerald-500/30";
  if (s.includes("D")) return "text-rose-400 bg-rose-500/15 border-rose-500/30";
  if (s.includes("R")) return "text-violet-400 bg-violet-500/15 border-violet-500/30";
  return "text-amber-400 bg-amber-500/15 border-amber-500/30";
}

export function buildSessionTree(sessions: SessionSummary[]): SessionTreeNode[] {
  const map = new Map<string, SessionTreeNode>();
  const sorted = [...sessions].sort((a, b) => {
    if (a.pinned !== b.pinned) return a.pinned ? -1 : 1;
    return Date.parse(b.updatedAt || b.createdAt) - Date.parse(a.updatedAt || a.createdAt);
  });

  for (const s of sorted) {
    map.set(s.id, { session: s, children: [] });
  }

  const roots: SessionTreeNode[] = [];
  for (const s of sorted) {
    const node = map.get(s.id)!;
    if (s.parentSessionId && map.has(s.parentSessionId)) {
      map.get(s.parentSessionId)!.children.push(node);
    } else {
      roots.push(node);
    }
  }
  return roots;
}

export function flattenFileTree(
  entries: FileTreeEntry[],
  out: FileTreeEntry[] = [],
): FileTreeEntry[] {
  for (const entry of entries) {
    if (!entry.isDir) {
      out.push(entry);
    }
    if (entry.children && entry.children.length > 0) {
      flattenFileTree(entry.children, out);
    }
  }
  return out;
}

export function parseUnifiedDiff(raw: string, fallbackPath = "patch"): FileDiff {
  const lines = raw.replace(/\r\n/g, "\n").split("\n");
  let path = fallbackPath;
  let additions = 0;
  let deletions = 0;
  let isNew = false;
  let isDeleted = false;
  const hunks: DiffHunk[] = [];
  let currentHunk: DiffHunk | null = null;
  let oldLine = 0;
  let newLine = 0;

  for (const line of lines) {
    if (line.startsWith("+++ b/")) {
      path = line.slice(6).trim();
      continue;
    }
    if (line.startsWith("+++ /dev/null")) {
      isDeleted = true;
      continue;
    }
    if (line.startsWith("--- /dev/null")) {
      isNew = true;
      continue;
    }
    if (line.startsWith("diff --git ")) {
      const m = line.match(/b\/(.+)$/);
      if (m) path = m[1];
      continue;
    }
    if (line.startsWith("@@")) {
      const match = line.match(/@@ -(\d+)(?:,(\d+))? \+(\d+)(?:,(\d+))? @@/);
      const oStart = match ? Number(match[1]) : 1;
      const oLen = match && match[2] !== undefined ? Number(match[2]) : 1;
      const nStart = match ? Number(match[3]) : 1;
      const nLen = match && match[4] !== undefined ? Number(match[4]) : 1;
      oldLine = oStart;
      newLine = nStart;
      currentHunk = {
        header: line,
        oldStart: oStart,
        oldLines: oLen,
        newStart: nStart,
        newLines: nLen,
        lines: [],
      };
      hunks.push(currentHunk);
      continue;
    }
    if (!currentHunk) continue;
    if (line.startsWith("+")) {
      additions += 1;
      const dl: DiffLine = {
        kind: "added",
        content: line.slice(1),
        newLine: newLine++,
      };
      currentHunk.lines.push(dl);
    } else if (line.startsWith("-")) {
      deletions += 1;
      const dl: DiffLine = {
        kind: "removed",
        content: line.slice(1),
        oldLine: oldLine++,
      };
      currentHunk.lines.push(dl);
    } else if (line.startsWith(" ") || line === "") {
      const dl: DiffLine = {
        kind: "context",
        content: line.startsWith(" ") ? line.slice(1) : "",
        oldLine: oldLine++,
        newLine: newLine++,
      };
      currentHunk.lines.push(dl);
    }
  }

  return {
    path,
    additions,
    deletions,
    isNew,
    isDeleted,
    hunks,
    unified: raw,
  };
}

function pickField<T>(obj: Record<string, unknown>, camel: string, snake: string): T | undefined {
  if (obj[camel] !== undefined) return obj[camel] as T;
  if (obj[snake] !== undefined) return obj[snake] as T;
  return undefined;
}

function normalizeSubagentEvent(raw: unknown): unknown {
  if (!raw || typeof raw !== "object") return raw;
  const se = raw as Record<string, unknown>;
  const kind = se.kind;
  if (typeof kind !== "string") return raw;

  const subagentId = pickField<string>(se, "subagentId", "subagent_id");
  const toolName = pickField<string>(se, "toolName", "tool_name");

  return {
    ...se,
    kind,
    ...(subagentId !== undefined ? { subagentId } : {}),
    ...(toolName !== undefined ? { toolName } : {}),
  };
}

export function normalizeAgentEvent(raw: unknown): AgentEvent | null {
  if (!raw || typeof raw !== "object") return null;
  const ev = raw as Record<string, unknown>;
  if (typeof ev.type !== "string") return null;

  // Defensively normalize top-level AgentEvent & SubagentEvent fields
  // while leaving nested Anthropic wire structs (contentBlock, delta, usage) in snake_case.
  const out: Record<string, unknown> = { ...ev };
  const topMappings: [string, string][] = [
    ["sessionId", "session_id"],
    ["runId", "run_id"],
    ["turnId", "turn_id"],
    ["stopReason", "stop_reason"],
    ["contentBlock", "content_block"],
    ["toolUseId", "tool_use_id"],
    ["toolName", "tool_name"],
    ["isError", "is_error"],
    ["durationMs", "duration_ms"],
    ["requestId", "request_id"],
    ["turnCount", "turn_count"],
    ["compactedTurns", "compacted_turns"],
    ["summaryTokens", "summary_tokens"],
  ];

  for (const [camel, snake] of topMappings) {
    if (out[camel] === undefined && out[snake] !== undefined) {
      out[camel] = out[snake];
    }
  }

  if (ev.type === "subagent_event" && ev.event !== undefined) {
    out.event = normalizeSubagentEvent(ev.event);
  }

  return out as AgentEvent;
}

export function parseCliArgs(input: string): string[] {
  const args: string[] = [];
  let current = "";
  let quote: "'" | '"' | null = null;
  let escaping = false;

  for (let i = 0; i < input.length; i++) {
    const ch = input[i];
    if (escaping) {
      current += ch;
      escaping = false;
      continue;
    }
    if (ch === "\\" && quote !== "'") {
      escaping = true;
      continue;
    }
    if (quote) {
      if (ch === quote) {
        quote = null;
      } else {
        current += ch;
      }
      continue;
    }
    if (ch === '"' || ch === "'") {
      quote = ch;
      continue;
    }
    if (/\s/.test(ch)) {
      if (current.length > 0) {
        args.push(current);
        current = "";
      }
      continue;
    }
    current += ch;
  }
  if (escaping) current += "\\";
  if (current.length > 0) args.push(current);
  return args;
}

export function randomId(prefix = "id"): string {
  return `${prefix}-${Math.random().toString(36).slice(2, 10)}-${Date.now().toString(36)}`;
}

export async function copyToClipboard(text: string): Promise<boolean> {
  try {
    await navigator.clipboard.writeText(text);
    return true;
  } catch {
    try {
      const ta = document.createElement("textarea");
      ta.value = text;
      ta.style.position = "fixed";
      ta.style.opacity = "0";
      document.body.appendChild(ta);
      ta.select();
      const ok = document.execCommand("copy");
      document.body.removeChild(ta);
      return ok;
    } catch {
      return false;
    }
  }
}

export function getLanguageFromPath(filePath: string): string {
  const ext = filePath.split(".").pop()?.toLowerCase() ?? "";
  const map: Record<string, string> = {
    ts: "typescript",
    tsx: "tsx",
    js: "javascript",
    jsx: "jsx",
    rs: "rust",
    py: "python",
    json: "json",
    toml: "toml",
    yaml: "yaml",
    yml: "yaml",
    md: "markdown",
    css: "css",
    html: "html",
    sh: "bash",
    ps1: "powershell",
    sql: "sql",
    go: "go",
  };
  return map[ext] ?? ext;
}

export const SMART_MODEL_ALIASES = new Set(["auto", "opus", "sonnet", "haiku", "fusion"]);

const PROVIDER_LABELS: [string, string][] = [
  ["google", "Google Gemini"],
  ["gemini", "Google Gemini"],
  ["groq", "Groq"],
  ["openrouter", "OpenRouter"],
  ["mistral", "Mistral AI"],
  ["cloudflare", "Cloudflare"],
  ["cf", "Cloudflare"],
  ["nvidia", "NVIDIA NIM"],
  ["nim", "NVIDIA NIM"],
  ["huggingface", "Hugging Face"],
  ["hf", "Hugging Face"],
  ["cohere", "Cohere"],
  ["cerebras", "Cerebras"],
  ["anthropic", "Anthropic"],
  ["openai", "OpenAI"],
  ["ovh", "OVH AI"],
  ["kilo", "Kilo Gateway"],
  ["github", "GitHub Models"],
  ["minimax", "MiniMax"],
  ["zhipu", "Zhipu AI"],
  ["moonshot", "Moonshot"],
  ["sambanova", "SambaNova"],
  ["ollama", "Ollama"],
  ["siliconflow", "SiliconFlow"],
  ["requesty", "Requesty"],
  ["electronhub", "ElectronHub"],
  ["inferbase", "InferBase"],
  ["puter", "Puter"],
];

export function formatProviderDisplayName(raw?: string): string {
  const p = (raw || "").trim().toLowerCase();
  if (!p) return "Provider";
  for (const [needle, label] of PROVIDER_LABELS) {
    if (p === needle) return label;
  }
  const tokens = p.split(/[-_\s/]+/);
  for (const [needle, label] of PROVIDER_LABELS) {
    if (needle.length >= 4 ? p.includes(needle) : tokens.includes(needle)) return label;
  }
  return p.replace(/[-_]+/g, " ").replace(/\b\w/g, (c) => c.toUpperCase());
}

export interface ModelKeyRequirement {
  blocked: boolean;
  title?: string;
  detail?: string;
  provider?: string;
  providerLabel?: string;
  canSwitchToAuto?: boolean;
  openSettings?: boolean;
}

export function getModelKeyRequirement(args: {
  selectedModel: string;
  models: ModelInfo[];
  gatewayMode?: GatewayMode;
  directAnthropicApiKey?: string;
  backend?: AgentBackend;
}): ModelKeyRequirement {
  const { selectedModel, models, gatewayMode = "built_in", directAnthropicApiKey, backend } = args;
  if (models.length === 0) return { blocked: false };

  const regularModels = models.filter((m) => !SMART_MODEL_ALIASES.has(m.id.toLowerCase()));
  const anyKeyed = regularModels.some((m) => m.available !== false);

  if (gatewayMode === "direct_anthropic" && backend !== "claude_cli") {
    if (!directAnthropicApiKey?.trim()) {
      return {
        blocked: true,
        title: "Anthropic API key missing",
        detail: "Add your Direct Anthropic API key in Settings before sending messages.",
        provider: "anthropic",
        providerLabel: "Anthropic",
        openSettings: true,
        canSwitchToAuto: false,
      };
    }
    return { blocked: false };
  }

  const sel = selectedModel.trim();
  const selLower = sel.toLowerCase();
  const isAlias = SMART_MODEL_ALIASES.has(selLower);
  const enforcesFreeLlmVault = backend !== "claude_cli" || gatewayMode === "built_in";

  if (isAlias) {
    if (enforcesFreeLlmVault && regularModels.length > 0 && !anyKeyed) {
      return {
        blocked: true,
        title: "No active provider API keys",
        detail: "Add at least one provider API key in FreeLLM Hub before sending messages.",
        canSwitchToAuto: false,
      };
    }
    return { blocked: false };
  }

  if (!enforcesFreeLlmVault) return { blocked: false };

  // Support explicit `platform:modelId` disambiguation as well as bare `modelId`
  const colonIdx = sel.indexOf(":");
  const prefixPlat = colonIdx > 0 ? sel.slice(0, colonIdx).toLowerCase() : null;
  const bareAfterColon = colonIdx > 0 ? sel.slice(colonIdx + 1) : sel;

  const matches = regularModels.filter((m) => {
    const prov = (m.provider || "").trim().toLowerCase();
    if (prefixPlat && prov === prefixPlat && m.id === bareAfterColon) return true;
    return m.id === sel;
  });

  if (matches.length === 0) return { blocked: false };
  if (matches.some((m) => m.available !== false)) return { blocked: false };

  const primary = matches[0];
  const providerSlug = (primary.provider || "").trim().toLowerCase() || undefined;
  const providerLabel = formatProviderDisplayName(primary.provider);
  return {
    blocked: true,
    title: `API key required for ${providerLabel}`,
    detail: `Add an API key for ${sel} before sending messages${anyKeyed ? ", or switch to Auto." : "."}`,
    provider: providerSlug,
    providerLabel,
    canSwitchToAuto: anyKeyed,
  };
}
