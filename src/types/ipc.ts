/**
 * Canonical IPC & domain TypeScript DTOs mirroring `crates/ucc-core/src/types.rs`.
 *
 * Conventions:
 * - App/IPC structs use camelCase.
 * - Anthropic `/v1/messages` wire structs & `ContentBlock` use snake_case.
 */

// ============================================================================
// Sessions, Runs, Turns
// ============================================================================

export type AgentBackend = "native_rust" | "claude_cli";

export type RunStatus =
  | "pending"
  | "running"
  | "waiting_permission"
  | "completed"
  | "failed"
  | "cancelled";

export type TurnRole = "system" | "user" | "assistant";

export interface Session {
  id: string;
  title: string;
  workspacePath: string;
  model: string;
  permissionMode: PermissionMode;
  backend: AgentBackend;
  systemPrompt?: string;
  parentSessionId?: string;
  forkedFromTurnId?: string;
  claudeCliSessionId?: string;
  worktreePath?: string | null;
  pinned: boolean;
  archived: boolean;
  totalInputTokens: number;
  totalOutputTokens: number;
  turnCount: number;
  createdAt: string;
  updatedAt: string;
}

export interface SessionSummary {
  id: string;
  title: string;
  workspacePath: string;
  model: string;
  permissionMode: PermissionMode;
  backend: AgentBackend;
  parentSessionId?: string;
  pinned: boolean;
  archived: boolean;
  totalInputTokens: number;
  totalOutputTokens: number;
  turnCount: number;
  lastRunStatus?: RunStatus;
  createdAt: string;
  updatedAt: string;
}

export interface SessionRun {
  id: string;
  sessionId: string;
  status: RunStatus;
  model: string;
  routedVia?: string;
  routingStrategy?: string;
  compressionHeader?: string;
  errorMessage?: string;
  inputTokens: number;
  outputTokens: number;
  webSearchRequests: number;
  startedAt: string;
  endedAt?: string;
}

export interface Turn {
  id: string;
  sessionId: string;
  runId?: string;
  seq: number;
  role: TurnRole;
  content: ContentBlock[];
  model?: string;
  stopReason?: StopReason;
  usage?: TokenUsage;
  checkpointId?: string;
  compacted: boolean;
  createdAt: string;
}

export interface SessionTreeNode {
  session: SessionSummary;
  children: SessionTreeNode[];
}

export interface CreateSessionRequest {
  title?: string;
  workspacePath: string;
  model?: string;
  permissionMode?: PermissionMode;
  backend?: AgentBackend;
  systemPrompt?: string;
}

export interface UpdateSessionRequest {
  title?: string;
  model?: string;
  permissionMode?: PermissionMode;
  backend?: AgentBackend;
  systemPrompt?: string;
  pinned?: boolean;
  archived?: boolean;
  claudeCliSessionId?: string;
  worktreePath?: string;
}

export interface ForkSessionRequest {
  sourceSessionId: string;
  upToTurnId?: string;
  title?: string;
}

export interface SessionContextInfo {
  sessionId: string;
  estimatedTokens: number;
  contextWindow: number;
  compactThreshold: number;
  turnCount: number;
  compactedTurnCount: number;
}

export interface SendMessageRequest {
  sessionId: string;
  content: ContentBlock[];
  model?: string;
  permissionMode?: PermissionMode;
  thinking?: AnthropicThinkingConfig;
  enableWebSearch?: boolean;
  routingStrategy?: RoutingStrategy;
  compressionEnabled?: boolean;
}

// ============================================================================
// Anthropic Content Blocks & Wire Types (snake_case)
// ============================================================================

export interface CacheControl {
  type: string;
}

export interface ImageSource {
  type: "base64" | "url" | string;
  media_type?: string;
  data?: string;
  url?: string;
}

export interface DocumentSource {
  type: "text" | "content" | string;
  media_type?: string;
  data?: string;
  content?: unknown;
}

export type ToolResultContent = string | ContentBlock[];

export interface WebSearchResultItem {
  type: string;
  url: string;
  title: string;
  encrypted_content?: string;
  page_age?: string;
  snippet?: string;
}

export type ContentBlock =
  | {
      type: "text";
      text: string;
      cache_control?: CacheControl;
    }
  | {
      type: "thinking";
      thinking: string;
      signature?: string;
    }
  | {
      type: "tool_use";
      id: string;
      name: string;
      input: Record<string, unknown>;
      thought_signature?: string;
    }
  | {
      type: "tool_result";
      tool_use_id: string;
      content: ToolResultContent;
      is_error?: boolean;
      cache_control?: CacheControl;
    }
  | {
      type: "image";
      source: ImageSource;
    }
  | {
      type: "document";
      source: DocumentSource;
      title?: string;
      cache_control?: CacheControl;
    }
  | {
      type: "server_tool_use";
      id: string;
      name: string;
      input: Record<string, unknown>;
    }
  | {
      type: "web_search_tool_result";
      tool_use_id: string;
      content: WebSearchResultItem[];
    };

export type StopReason =
  | "end_turn"
  | "max_tokens"
  | "stop_sequence"
  | "tool_use"
  | "pause_turn"
  | "refusal";

export interface ServerToolUseUsage {
  web_search_requests: number;
}

export interface TokenUsage {
  input_tokens: number;
  output_tokens: number;
  cache_creation_input_tokens?: number;
  cache_read_input_tokens?: number;
  server_tool_use?: ServerToolUseUsage;
}

export interface SafeguardResult {
  type: string;
  status: unknown;
}

export interface AnthropicMessage {
  role: "user" | "assistant" | "system";
  content: ContentBlock[];
}

export type SystemPrompt = string | ContentBlock[];

export interface AnthropicToolDef {
  type?: string;
  name: string;
  description?: string;
  input_schema?: Record<string, unknown>;
  max_uses?: number;
  allowed_domains?: string[];
  blocked_domains?: string[];
}

export type AnthropicToolChoice =
  | { type: "auto"; disable_parallel_tool_use?: boolean }
  | { type: "any"; disable_parallel_tool_use?: boolean }
  | { type: "tool"; name: string; disable_parallel_tool_use?: boolean }
  | { type: "none" };

export interface AnthropicThinkingConfig {
  type: "enabled" | "disabled" | "adaptive" | "auto" | string;
  budget_tokens?: number;
}

export interface AnthropicMessageRequest {
  model: string;
  max_tokens?: number;
  messages: AnthropicMessage[];
  system?: SystemPrompt;
  temperature?: number;
  top_p?: number;
  top_k?: number;
  stream?: boolean;
  stop_sequences?: string[];
  tools?: AnthropicToolDef[];
  tool_choice?: AnthropicToolChoice;
  thinking?: AnthropicThinkingConfig;
  safeguards?: unknown[];
}

export interface AnthropicMessageResponse {
  id: string;
  type: string;
  role: string;
  model: string;
  content: ContentBlock[];
  stop_reason?: StopReason;
  stop_sequence?: string;
  usage: TokenUsage;
  safeguard_results?: SafeguardResult[];
  routed_via?: string;
  routing_strategy?: string;
  compression_header?: string;
}

export interface CountTokensResponse {
  input_tokens: number;
}

export type ContentDelta =
  | { type: "text_delta"; text: string }
  | { type: "thinking_delta"; thinking: string }
  | { type: "signature_delta"; signature: string }
  | { type: "input_json_delta"; partial_json: string };

export type ContentBlockStub =
  | { type: "text"; text?: string }
  | { type: "thinking"; thinking?: string; signature?: string }
  | {
      type: "tool_use";
      id: string;
      name: string;
      input?: Record<string, unknown>;
      thought_signature?: string;
    }
  | {
      type: "server_tool_use";
      id: string;
      name: string;
      input?: Record<string, unknown>;
    }
  | {
      type: "web_search_tool_result";
      tool_use_id: string;
      content?: WebSearchResultItem[];
    };

export interface MessageDeltaPayload {
  stop_reason?: StopReason;
  stop_sequence?: string;
  safeguard_results?: SafeguardResult[];
}

export type AnthropicStreamEvent =
  | { type: "message_start"; message: unknown }
  | { type: "content_block_start"; index: number; content_block: ContentBlockStub }
  | { type: "content_block_delta"; index: number; delta: ContentDelta }
  | { type: "content_block_stop"; index: number }
  | { type: "message_delta"; delta: MessageDeltaPayload; usage?: TokenUsage }
  | { type: "message_stop" }
  | { type: "ping" }
  | { type: "error"; error: unknown };

export interface StreamMetaHeaders {
  routedVia?: string;
  routingStrategy?: string;
  compression?: string;
  fallbackTrail?: string;
  rateLimitRemaining?: string;
}

// ============================================================================
// Permissions & Hooks
// ============================================================================

export type PermissionMode =
  | "default"
  | "accept_edits"
  | "plan"
  | "auto"
  | "bypass_permissions";

export type ToolRiskLevel =
  | "read_only"
  | "edit"
  | "execute"
  | "network"
  | "destructive";

export type PermissionDecision =
  | "allow"
  | "allow_session"
  | "allow_always"
  | "deny";

export type PermissionRuleAction = "allow" | "ask" | "deny";

export interface PermissionRule {
  id: string;
  toolPattern: string;
  argumentPattern?: string;
  action: PermissionRuleAction;
  scope: string;
  createdAt: string;
}

export interface PermissionPolicy {
  mode: PermissionMode;
  allowRules: string[];
  denyRules: string[];
  askRules: string[];
}

export interface PermissionRequest {
  id: string;
  sessionId: string;
  runId: string;
  toolUseId: string;
  toolName: string;
  input: Record<string, unknown>;
  riskLevel: ToolRiskLevel;
  summary?: string;
  suggestedRule?: string;
  previewDiff?: FileDiff;
  createdAt: string;
}

export interface PermissionResponse {
  requestId: string;
  decision: PermissionDecision;
  reason?: string;
  updatedInput?: Record<string, unknown>;
}

export type HookEvent =
  | "PreToolUse"
  | "PostToolUse"
  | "Notification"
  | "Stop"
  | "SubagentStop"
  | "UserPromptSubmit"
  | "PreCompact"
  | "SessionStart";

export interface HookHandler {
  type: string;
  command: string;
  timeoutMs?: number;
}

export interface HookMatcher {
  id: string;
  event: HookEvent;
  matcher?: string;
  hooks: HookHandler[];
  enabled: boolean;
}

export interface HookConfig {
  matchers: HookMatcher[];
}

export interface HookResult {
  event: HookEvent;
  command: string;
  exitCode: number;
  stdout: string;
  stderr: string;
  blocked: boolean;
  durationMs: number;
  updatedInput?: Record<string, unknown>;
}

// ============================================================================
// Checkpoints, File Diffs, Git & Workspace
// ============================================================================

export type DiffLineKind = "context" | "added" | "removed";

export interface DiffLine {
  kind: DiffLineKind;
  content: string;
  oldLine?: number;
  newLine?: number;
}

export interface DiffHunk {
  header: string;
  oldStart: number;
  oldLines: number;
  newStart: number;
  newLines: number;
  lines: DiffLine[];
}

export interface FileDiff {
  path: string;
  additions: number;
  deletions: number;
  isNew: boolean;
  isDeleted: boolean;
  hunks: DiffHunk[];
  unified: string;
}

export interface FileSnapshot {
  path: string;
  existed: boolean;
  contentBefore?: string;
  contentAfter?: string;
  sha256Before?: string;
  sha256After?: string;
}

export interface Checkpoint {
  id: string;
  sessionId: string;
  turnId?: string;
  label: string;
  files: FileSnapshot[];
  createdAt: string;
}

export interface CheckpointSummary {
  id: string;
  sessionId: string;
  turnId?: string;
  label: string;
  fileCount: number;
  createdAt: string;
}

export interface RollbackResult {
  checkpointId: string;
  restoredFiles: string[];
  removedFiles: string[];
  skippedFiles: string[];
}

export interface GitFileEntry {
  path: string;
  status: string;
  staged: boolean;
}

export interface GitStatus {
  isRepo: boolean;
  root: string;
  branch?: string;
  ahead: number;
  behind: number;
  dirty: boolean;
  files: GitFileEntry[];
}

export interface GitWorktree {
  path: string;
  branch?: string;
  head?: string;
  isMain: boolean;
}

export interface FileTreeEntry {
  name: string;
  path: string;
  isDir: boolean;
  size?: number;
  children?: FileTreeEntry[];
}

// ============================================================================
// Gateway: FreeLLMAPI, Routing, Quota, Compression, Fusion, FCC
// ============================================================================

export type GatewayMode =
  | "built_in"
  | "connect"
  | "launch"
  | "direct_anthropic"
  | "fcc_proxy";

export type RoutingStrategy =
  | "priority"
  | "balanced"
  | "speed"
  | "quality"
  | "cost"
  | "custom";

export type ModelTier = "pro" | "mid" | "normal" | "auto";

export interface GatewayConfig {
  mode: GatewayMode;
  baseUrl: string;
  freellmapiDataDir?: string;
  freellmapiExePath?: string;
  fccBaseUrl?: string;
  apiKeyOverride?: string;
  autoLaunchFreellmapi: boolean;
  autoEnableMcp: boolean;
  enableCompressionHeader: boolean;
  exposeCcDiscoveryAliases: boolean;
  autoCompactWindow: number;
  fallbacks: FallbackEntry[];
  builtinServerEnabled?: boolean;
  builtinServerPort?: number;
}

export interface GatewayHealth {
  reachable: boolean;
  mode: GatewayMode;
  baseUrl: string;
  port?: number;
  latencyMs?: number;
  version?: string;
  hasUnifiedKey: boolean;
  mcpEnabled: boolean;
  desktopExeFound?: string;
  error?: string;
  checkedAt: string;
}

export interface GatewayStatus {
  health: GatewayHealth;
  modelCount: number;
  enabledProviderCount: number;
  healthyProviderCount: number;
  routing: RoutingConfig;
  fcc: FccStatus;
}

export interface ModelInfo {
  id: string;
  displayName: string;
  provider?: string;
  tier?: ModelTier;
  available: boolean;
  supportsVision: boolean;
  supportsTools: boolean;
  supportsThinking: boolean;
  contextWindow?: number;
  createdAt?: string;
}

export interface AnthropicModelMap {
  default: string;
  opus: string;
  sonnet: string;
  haiku: string;
}

export interface ProviderInfo {
  id: string;
  name: string;
  enabled: boolean;
  status: string;
  modelCount: number;
  cooldownUntil?: string;
  latencyMs?: number;
  lastError?: string;
}

export interface ProviderHealth {
  providers: ProviderInfo[];
  checkedAt: string;
}

export interface ProviderQuota {
  provider: string;
  remainingRequests?: number;
  limitRequests?: number;
  remainingTokens?: number;
  resetsAt?: string;
  status?: string;
}

export interface QuotaOutlook {
  providers: ProviderQuota[];
  summary?: string;
  raw?: unknown;
}

export interface FallbackEntry {
  model: string;
  provider?: string;
  reasoningEffort?: string;
  enabled: boolean;
}

export interface RoutingConfig {
  strategy: RoutingStrategy;
  modelMap?: AnthropicModelMap;
  fallbacks: FallbackEntry[];
  raw?: unknown;
}

export interface CompressionConfig {
  enabled: boolean;
  mode?: string;
  targetRatio?: number;
  raw?: unknown;
}

export interface CompressionStats {
  totalRequests: number;
  originalTokens: number;
  compressedTokens: number;
  savedTokens: number;
  raw?: unknown;
}

export interface UnifyConfig {
  enabled: boolean;
  raw?: unknown;
}

export interface FusionConfig {
  enabled: boolean;
  models: string[];
  judgeModel?: string;
  raw?: unknown;
}

export interface ClientProfile {
  id: string;
  name: string;
  systemPrompt?: string;
  enabled: boolean;
  tokenPreview?: string;
  createdAt?: string;
}

export interface UsageSummary {
  totalRequests: number;
  inputTokens: number;
  outputTokens: number;
  cachedTokens: number;
  raw?: unknown;
}

export interface CacheStats {
  hits: number;
  misses: number;
  entries: number;
  raw?: unknown;
}

export interface GatewayMcpStatus {
  enabled: boolean;
  endpoint: string;
  tools: string[];
}

// ============================================================================
// free-claude-code (FCC) Optional Sidecar
// ============================================================================

export interface FccCustomProviderConfig {
  name: string;
  apiFormat: string;
  baseUrl: string;
  apiKeyConfigured: boolean;
  models: string[];
}

export interface FccStatus {
  detected: boolean;
  running: boolean;
  baseUrl: string;
  configPath?: string;
  binaryPath?: string;
  freellmapiLinked: boolean;
  customProvider?: FccCustomProviderConfig;
  error?: string;
}

export interface FccSyncConfig {
  fccBaseUrl: string;
  freellmapiBaseUrl: string;
  providerName: string;
  syncModels: string[];
  writeEnvFile: boolean;
}

export interface FccSyncResult {
  success: boolean;
  message: string;
  envPath?: string;
}

// ============================================================================
// Web Search & Fetch
// ============================================================================

export interface WebSearchRequest {
  query: string;
  maxResults?: number;
  allowedDomains?: string[];
  blockedDomains?: string[];
}

export interface WebSearchResponse {
  query: string;
  source: string;
  results: WebSearchResultItem[];
}

export interface WebFetchRequest {
  url: string;
  maxChars?: number;
}

export interface WebFetchResponse {
  url: string;
  status: number;
  contentType?: string;
  title?: string;
  content: string;
  truncated: boolean;
}

// ============================================================================
// MCP Host Client
// ============================================================================

export type McpTransport = "stdio" | "http" | "sse";

export type McpConnectionState =
  | "disconnected"
  | "connecting"
  | "connected"
  | "error";

export interface McpServerConfig {
  id: string;
  name: string;
  transport: McpTransport;
  command?: string;
  args: string[];
  env: Record<string, string>;
  url?: string;
  headers: Record<string, string>;
  enabled: boolean;
  scope: string;
}

export interface McpToolInfo {
  serverId: string;
  serverName: string;
  name: string;
  description?: string;
  inputSchema: Record<string, unknown>;
}

export interface McpResourceInfo {
  serverId: string;
  uri: string;
  name: string;
  mimeType?: string;
}

export interface McpPromptArgument {
  name: string;
  description?: string;
  required: boolean;
}

export interface McpPromptInfo {
  serverId: string;
  serverName: string;
  name: string;
  description?: string;
  arguments: McpPromptArgument[];
}

export interface McpPromptResult {
  description?: string;
  messages: unknown[];
}

export interface McpResourceReadResult {
  uri: string;
  contents: unknown[];
}

export interface McpServerStatus {
  config: McpServerConfig;
  state: McpConnectionState;
  tools: McpToolInfo[];
  resources: McpResourceInfo[];
  prompts?: McpPromptInfo[];
  error?: string;
}

export interface McpToolCallRequest {
  serverId: string;
  toolName: string;
  arguments: Record<string, unknown>;
}

export interface McpToolCallResult {
  isError: boolean;
  content: unknown[];
}

// ============================================================================
// Skills, Slash Commands, CLAUDE.md Memory, Todos
// ============================================================================

export interface SkillDef {
  id: string;
  name: string;
  description: string;
  path: string;
  scope: string;
  body: string;
}

export interface SlashCommandDef {
  name: string;
  description: string;
  path: string;
  scope: string;
  template: string;
}

export interface ClaudeMdEntry {
  path: string;
  scope: string;
  content: string;
}

export interface ProjectContext {
  workspacePath: string;
  claudeMd: ClaudeMdEntry[];
  skills: SkillDef[];
  commands: SlashCommandDef[];
}

export type TodoStatus = "pending" | "in_progress" | "completed";

export interface TodoItem {
  id: string;
  content: string;
  status: TodoStatus;
  activeForm?: string;
}

// ============================================================================
// PTY (ConPTY) Multi-Terminal
// ============================================================================

export interface PtySessionInfo {
  id: string;
  title: string;
  shell: string;
  cwd: string;
  cols: number;
  rows: number;
  alive: boolean;
  createdAt: string;
}

export interface PtyCreateRequest {
  title?: string;
  shell?: string;
  cwd: string;
  cols?: number;
  rows?: number;
  env?: Record<string, string>;
}

export interface PtyWriteRequest {
  id: string;
  data: string;
}

export interface PtyResizeRequest {
  id: string;
  cols: number;
  rows: number;
}

export interface PtyOutputEvent {
  id: string;
  data: string;
}

export interface PtyExitEvent {
  id: string;
  exitCode?: number;
}

// ============================================================================
// Subagents & Streaming Agent Events
// ============================================================================

export type SubagentStatus =
  | "pending"
  | "running"
  | "completed"
  | "failed"
  | "cancelled";

export interface SubagentInfo {
  id: string;
  parentSessionId: string;
  parentRunId: string;
  toolUseId?: string;
  name: string;
  description: string;
  prompt: string;
  model: string;
  status: SubagentStatus;
  resultSummary?: string;
  toolCalls: number;
  inputTokens: number;
  outputTokens: number;
  startedAt: string;
  endedAt?: string;
  worktreePath?: string;
  branch?: string;
}

export type SubagentEvent =
  | { kind: "started"; subagent: SubagentInfo }
  | { kind: "delta"; subagentId: string; text: string }
  | { kind: "tool_activity"; subagentId: string; toolName: string; summary: string }
  | { kind: "completed"; subagentId: string; summary: string; usage: TokenUsage }
  | { kind: "failed"; subagentId: string; error: string };

export type AgentEvent =
  | { type: "run_started"; sessionId: string; runId: string; model: string }
  | {
      type: "run_completed";
      sessionId: string;
      runId: string;
      usage: TokenUsage;
      stopReason?: StopReason;
    }
  | { type: "run_failed"; sessionId: string; runId: string; error: string }
  | { type: "run_cancelled"; sessionId: string; runId: string }
  | {
      type: "message_start";
      sessionId: string;
      runId: string;
      turnId: string;
      model: string;
      meta?: StreamMetaHeaders;
    }
  | {
      type: "content_block_start";
      sessionId: string;
      runId: string;
      index: number;
      contentBlock: ContentBlockStub;
    }
  | {
      type: "content_block_delta";
      sessionId: string;
      runId: string;
      index: number;
      delta: ContentDelta;
    }
  | {
      type: "content_block_stop";
      sessionId: string;
      runId: string;
      index: number;
    }
  | {
      type: "message_delta";
      sessionId: string;
      runId: string;
      delta: MessageDeltaPayload;
      usage?: TokenUsage;
    }
  | { type: "message_stop"; sessionId: string; runId: string; turnId: string }
  | {
      type: "tool_started";
      sessionId: string;
      runId: string;
      toolUseId: string;
      toolName: string;
      input: Record<string, unknown>;
    }
  | {
      type: "tool_completed";
      sessionId: string;
      runId: string;
      toolUseId: string;
      toolName: string;
      output: string;
      isError: boolean;
      durationMs: number;
      diff?: FileDiff;
    }
  | { type: "permission_requested"; request: PermissionRequest }
  | {
      type: "permission_resolved";
      requestId: string;
      decision: PermissionDecision;
    }
  | {
      type: "hook_executed";
      sessionId: string;
      runId: string;
      result: HookResult;
    }
  | { type: "todo_updated"; sessionId: string; items: TodoItem[] }
  | { type: "checkpoint_created"; checkpoint: CheckpointSummary }
  | {
      type: "subagent_event";
      sessionId: string;
      runId: string;
      event: SubagentEvent;
    }
  | { type: "compaction_started"; sessionId: string; turnCount: number }
  | {
      type: "compaction_completed";
      sessionId: string;
      compactedTurns: number;
      summaryTokens: number;
    }
  | { type: "gateway_notice"; sessionId: string; message: string }
  | {
      type: "background_task_updated";
      sessionId: string;
      task: BackgroundTaskInfo;
    }
  | { type: "error"; sessionId: string; runId?: string; message: string }
  | { type: "ping" };

// ============================================================================
// AST / RepoMap & LSP
// ============================================================================

export interface SymbolInfo {
  name: string;
  kind: string;
  filePath: string;
  line: number;
  endLine: number;
  signature?: string;
}

export interface RepoMapSummary {
  workspacePath: string;
  fileCount: number;
  symbolCount: number;
  symbols: SymbolInfo[];
  formatted: string;
  truncated: boolean;
}

export interface LspDiagnostic {
  filePath: string;
  line: number;
  column: number;
  severity: string;
  message: string;
  code?: string;
  source?: string;
}

export interface LspServerStatus {
  language: string;
  command: string;
  running: boolean;
  rootPath?: string;
  openFiles: number;
  diagnosticCount: number;
  error?: string;
}

// ============================================================================
// Background Tasks
// ============================================================================

export type BackgroundTaskStatus =
  | "running"
  | "completed"
  | "failed"
  | "killed";

export interface BackgroundTaskInfo {
  id: string;
  sessionId: string;
  command: string;
  cwd: string;
  status: BackgroundTaskStatus;
  exitCode?: number;
  outputBytes: number;
  startedAt: string;
  endedAt?: string;
}

export interface BackgroundTaskOutput {
  task: BackgroundTaskInfo;
  stdout: string;
  stderr: string;
  truncated: boolean;
}

// ============================================================================
// Semantic Codebase RAG & Multimodal FreeLLMAPI Extensions
// ============================================================================

export interface SemanticIndexStatus {
  workspacePath: string;
  indexedFiles: number;
  chunkCount: number;
  model?: string;
  lastIndexedAt?: string;
  indexing: boolean;
}

export interface EmbeddingChunkHit {
  filePath: string;
  startLine: number;
  endLine: number;
  symbolName: string;
  score: number;
  content: string;
}

export interface ImageGenRequest {
  prompt: string;
  model?: string;
  size?: string;
  n?: number;
}

export interface ImageGenResponse {
  model: string;
  dataUrls: string[];
  urls: string[];
  revisedPrompt?: string;
}

export interface AudioSpeechRequest {
  text: string;
  model?: string;
  voice?: string;
  format?: string;
}

export interface AudioSpeechResponse {
  model: string;
  mimeType: string;
  audioBase64: string;
  bytes: number;
}

export interface GatewayAnalyticsSummary {
  totalRequests: number;
  totalInputTokens: number;
  totalOutputTokens: number;
  totalCostUsd: number;
  avgLatencyMs: number;
  byProvider: unknown[];
  byModel: unknown[];
  raw?: unknown;
}

export interface GatewayFallbackConfig {
  enabled: boolean;
  entries: FallbackEntry[];
  crossGatewayFallback: boolean;
}

// ============================================================================
// Browser / Visual Verification
// ============================================================================

export interface BrowserRefElement {
  refId: string;
  tag: string;
  role?: string;
  label: string;
  href?: string;
  value?: string;
  placeholder?: string;
  disabled: boolean;
}

export interface BrowserActionRequest {
  action: string;
  url?: string;
  selector?: string;
  text?: string;
  script?: string;
  viewportWidth?: number;
  viewportHeight?: number;
  key?: string;
  scrollY?: number;
  timeoutMs?: number;
  cdpUrl?: string;
  stealth?: boolean;
  fullPage?: boolean;
}

export interface BrowserActionResult {
  success: boolean;
  action: string;
  url?: string;
  title?: string;
  text?: string;
  screenshotBase64?: string;
  consoleErrors: string[];
  error?: string;
  markdown?: string;
  links?: string[];
  refs?: BrowserRefElement[];
  networkErrors?: string[];
  engine?: string;
}

export interface BrowserSessionInfo {
  active: boolean;
  binaryPath?: string;
  currentUrl?: string;
  debugPort?: number;
  error?: string;
  engine?: string;
  obscuraDetected?: boolean;
  stealth?: boolean;
  cdpUrl?: string;
}

// ============================================================================
// FTS5 Session Search, Crash Recovery & Worktree Merge
// ============================================================================

export interface SessionSearchHit {
  sessionId: string;
  sessionTitle: string;
  workspacePath: string;
  turnId: string;
  seq: number;
  role: string;
  snippet: string;
  score: number;
  createdAt: string;
}

export interface InterruptedRunInfo {
  runId: string;
  sessionId: string;
  sessionTitle: string;
  workspacePath: string;
  model: string;
  previousStatus: RunStatus;
  startedAt: string;
}

export interface WorktreeMergeResult {
  success: boolean;
  branch: string;
  targetBranch: string;
  message: string;
  conflicts: string[];
  mergedFiles: string[];
}

// ============================================================================
// AetherForge Built-in Key Vault, App API Keys, Model Catalog & Embedded Server
// ============================================================================

export type ProviderAuthKind = "api_key" | "account_token" | "keyless";

export interface ProviderCatalogEntry {
  platform: string;
  name: string;
  category: string;
  authKind: ProviderAuthKind;
  defaultBaseUrl: string;
  keyPlaceholder: string;
  docsUrl: string;
  supportsStreaming: boolean;
  supportsTools: boolean;
}

export interface VaultKeyInfo {
  id: string;
  platform: string;
  label: string;
  maskedKey: string;
  hasKey: boolean;
  baseUrl?: string;
  enabled: boolean;
  priority: number;
  status: string;
  lastError?: string;
  lastCheckedAt?: string;
  createdAt: string;
  updatedAt: string;
}

export interface UpsertVaultKeyRequest {
  id?: string;
  platform: string;
  label?: string;
  apiKey?: string;
  baseUrl?: string;
  enabled?: boolean;
  priority?: number;
}

export interface TestVaultKeyResult {
  id: string;
  platform: string;
  healthy: boolean;
  latencyMs?: number;
  message: string;
  discoveredModels?: string[];
}

export interface AppApiKeyInfo {
  id: string;
  name: string;
  maskedKey: string;
  enabled: boolean;
  lastUsedAt?: string;
  createdAt: string;
}

export interface AppApiKeyCreated {
  info: AppApiKeyInfo;
  rawKey: string;
}

export interface CreateAppApiKeyRequest {
  name: string;
}

export interface VaultModelInfo {
  id: string;
  platform: string;
  modelId: string;
  displayName: string;
  contextWindow?: number;
  supportsVision: boolean;
  supportsTools: boolean;
  supportsThinking: boolean;
  intelligenceRank: number;
  speedRank: number;
  enabled: boolean;
  priority: number;
  source: string;
  createdAt: string;
  monthlyTokenBudget?: string;
  monthlyTokenBudgetTokens?: number;
  rpmLimit?: number;
  rpdLimit?: number;
  tpmLimit?: number;
  tpdLimit?: number;
}

export interface MonthlyModelBudgetRow {
  id: string;
  platform: string;
  modelId: string;
  displayName: string;
  intelligenceRank: number;
  keyCount: number;
  monthlyTokenBudgetLabel?: string;
  monthlyTokenBudgetDerived: boolean;
  budget: number;
  used: number;
  remaining: number;
  widthPct: number;
  rpmLimit?: number;
  rpdLimit?: number;
  tpmLimit?: number;
  tpdLimit?: number;
  enabled: boolean;
}

export interface MonthlyPlatformBudgetRow {
  platform: string;
  budget: number;
  used: number;
  remaining: number;
  modelCount: number;
  keyCount: number;
}

export interface MonthlyTokenBudgetSummary {
  month: string;
  totalBudget: number;
  remaining: number;
  used: number;
  allModelsUsed: number;
  remainingPct: number;
  unpublishedCount: number;
  activeModelCount: number;
  activeKeyCount: number;
  platforms: MonthlyPlatformBudgetRow[];
  models: MonthlyModelBudgetRow[];
}

export interface VaultModelInput {
  platform: string;
  modelId: string;
  displayName: string;
  contextWindow?: number;
  supportsVision?: boolean;
  supportsTools?: boolean;
  supportsThinking?: boolean;
  intelligenceRank?: number;
  speedRank?: number;
  enabled?: boolean;
  priority?: number;
  source?: string;
}

export interface ImportFreeLlmVaultResult {
  keysImported: number;
  keysSkipped: number;
  modelsImported: number;
  warnings: string[];
  sourceDbPath: string;
}

export interface BuiltinServerStatus {
  running: boolean;
  enabled: boolean;
  port: number;
  baseUrl: string;
  requestsServed: number;
  activeKeyCount: number;
  enabledModelCount: number;
  error?: string;
}

// ============================================================================
// App Settings & Claude CLI Probe
// ============================================================================

export type ThemePreset = "obsidian_ember" | "polar_daylight";

export type SandboxMode = "job_object" | "docker" | "wsl";

export interface AppSettings {
  defaultModel: string;
  defaultPermissionMode: PermissionMode;
  defaultBackend: AgentBackend;
  gateway: GatewayConfig;
  maxAgentIterations: number;
  maxParallelSubagents: number;
  autoCheckpoint: boolean;
  autoCompact: boolean;
  theme: string;
  fontSize: number;
  recentWorkspaces: string[];
  sandboxEnabled?: boolean;
  sandboxMode?: SandboxMode;
  shellCompression?: boolean;
  lspEnabled?: boolean;
  crossGatewayFallback?: boolean;
  pinnedWorkspaces?: string[];
  workspaceGroups?: Record<string, string>;
}

export interface ClaudeCliInfo {
  found: boolean;
  path?: string;
  version?: string;
  settingsConfigured: boolean;
  configuredBaseUrl?: string;
}

export interface ErrorPayload {
  kind: string;
  message: string;
  code?: string;
  status?: number;
}

export interface LocalAttachmentPayload {
  name: string;
  kind: "image" | "document";
  mediaType: string;
  data: string;
  sizeBytes: number;
  localPath?: string | null;
}
