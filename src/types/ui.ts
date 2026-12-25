import type {
  ContentBlock,
  FileDiff,
  HookResult,
  PermissionMode,
  StopReason,
  StreamMetaHeaders,
  TokenUsage,
} from "./ipc";

export type SidebarTab = "sessions" | "files" | "skills";
export type InspectorTab =
  | "checkpoints"
  | "code"
  | "tasks"
  | "browser"
  | "gateway"
  | "subagents"
  | "hooks";
export type DiffViewMode = "unified" | "split";
export type ThinkingEffort = "off" | "low" | "medium" | "high" | "max";

export interface ComposerAttachment {
  id: string;
  name: string;
  kind: "image" | "document";
  mediaType: string;
  data: string; // base64 for image, plain text for document
  sizeBytes: number;
  previewUrl?: string;
}

export interface LiveToolExecution {
  toolUseId: string;
  toolName: string;
  input: Record<string, unknown>;
  output?: string;
  isError?: boolean;
  durationMs?: number;
  diff?: FileDiff;
  status: "running" | "completed";
  startedAt: number;
}

export interface LiveBlockState {
  index: number;
  block: ContentBlock;
  startedAt: number;
  stoppedAt?: number;
  partialJson?: string;
}

export interface LiveTurnState {
  sessionId: string;
  runId: string;
  turnId?: string;
  model: string;
  meta?: StreamMetaHeaders;
  blocks: LiveBlockState[];
  tools: Record<string, LiveToolExecution>;
  stopReason?: StopReason;
  usage?: TokenUsage;
  startedAt: number;
  isStreaming: boolean;
}

export interface ToastMessage {
  id: string;
  kind: "info" | "success" | "warning" | "error";
  title: string;
  detail?: string;
}

export interface WorkspacePreviewFile {
  workspacePath: string;
  filePath: string;
  content: string;
  originalContent: string;
  isDirty: boolean;
  source: "explorer" | "diff" | "tool";
  jumpLine?: number;
}

export interface GitDiffPreview {
  workspacePath: string;
  filePath?: string;
  staged: boolean;
  rawDiff: string;
}

export interface HookLogEntry {
  id: string;
  sessionId: string;
  runId: string;
  result: HookResult;
  timestamp: number;
}

export interface SubagentActivityEntry {
  id: string;
  subagentId: string;
  kind: "delta" | "tool_activity" | "completed" | "failed";
  text: string;
  toolName?: string;
  timestamp: number;
}

export interface CommandPaletteItem {
  id: string;
  group: string;
  label: string;
  hint?: string;
  keywords?: string;
  action: () => void;
}

export interface PermissionModeOption {
  value: PermissionMode;
  label: string;
  shortLabel: string;
  description: string;
  colorClass: string;
}

export interface TokenBarStats {
  used: number;
  remaining: number;
  contextWindow: number;
  sessionUsed: number;
  engineUsed: number;
  streaming: boolean;
}
