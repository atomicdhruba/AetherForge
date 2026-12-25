# AetherForge

**AetherForge** is a local-first, Rust-native AI coding workbench and standalone chat desktop app powered by **Tauri v2**, **React 19 / TypeScript**, and a built-in multi-provider **FreeLLM Engine**.

Use it either as a **standalone conversation app** (no folder required) or as a full **coding IDE workbench** with live diffs, checkpoints, Git worktrees, embedded ConPTY terminals, `tree-sitter` AST repo maps, live LSP diagnostics, MCP servers, hooks, and an optional headless CDP browser.

> Licensed under the [MIT License](LICENSE).

---

## Capabilities

### Built-in FreeLLM Engine & Key Vault
- **In-process loopback router** (`crates/ucc-gateway/src/embedded_server.rs`): Runs on `127.0.0.1:31415` (falls back to an ephemeral loopback port if occupied), serving:
  - `GET /api/ping`, `GET /health`, `GET /api/health`
  - `GET /v1/models`
  - `POST /v1/messages` (also handles `/v1/v1/messages`) and `POST /v1/chat/completions`
- **AES-256-GCM Encrypted Vault** (`crates/ucc-core/src/vault.rs`): Stores provider keys encrypted at rest using a random 32-byte key in `.encryption-key` (compatible with FreeLLMAPI Desktop's format, supporting both 12-byte GCM IVs and 16-byte Node `crypto` IVs).
- **26-Provider Catalog** (`crates/ucc-gateway/src/vault_providers.rs`): 24 built-in entries plus 2 custom OpenAI/Anthropic-compatible endpoint templates:
  - **LLM providers**: Google Gemini, Groq, OpenRouter, NVIDIA NIM, Mistral AI, Hugging Face Router, Cloudflare Workers AI, Cohere, Cerebras, Anthropic, OpenAI, SiliconFlow, Requesty, ElectronHub, InferBase, Puter, Ollama Cloud.
  - **Keyless providers**: Kilo Gateway, OVH AI Endpoints, AI Horde.
  - **Search providers**: Tavily, Exa, Firecrawl, Brave Search.
  - **Custom**: OpenAI-compatible and Anthropic-compatible endpoints (local or remote).
- **External Gateway Interop**: Also supports connecting to an existing **FreeLLMAPI Desktop** instance (`127.0.0.1:31415`, read-only DB key discovery and desktop session APIs) and/or linking with **`free-claude-code`** (`fcc-server` on `127.0.0.1:8082`) with optional cross-gateway fallback.
- **Live Token Tracking & Attachments**: Shows real-time tokens used and remaining in the command bar and FreeLLM Hub, tracks monthly per-model budgets, groups models by provider (`Smart Routing` + provider sections), lets users preview unkeyed models while blocking sends with an inline API-key warning and FreeLLM Hub shortcut until a key is enabled, and supports `Ctrl+V` clipboard and drag-and-drop image/file attachments (`CF_HDROP`, `PNG`, and `CF_DIB` screenshots on Windows).

### Dual Mode: Standalone Chat & Coding Workbench
- **Standalone Folderless Chat**: Click **New Chat** to start a conversation immediately with no project folder attached.
- **Pinned & Grouped Projects**: Attach workspace folders via the native OS folder picker, pin favorites, organize projects into groups, and fork conversations from any turn.
- **Dual Agent Backends**:
  - **Native Rust Agent** (`ucc-agent`): Streaming Anthropic `/v1/messages` loop with tool calls, interactive permission approval, hooks, compaction, parallel subagents, and local semantic chunk storage.
  - **Claude Code CLI Driver** (`ucc-tools/src/claude_cli.rs`): Optional subprocess driver using `--output-format stream-json --input-format stream-json` with clean per-process gateway env vars and optional `PreToolUse` permission hooks.

### 19 Native Tools, Code Intelligence & Sandboxing
- **Filesystem & Search**: `Read`, `Write`, `Edit`, `MultiEdit`, `LS`, `Glob` (`ignore`), `Grep` (`ignore` + `regex`).
- **AST Code Intel (`tree-sitter`)**: `RepoMap` and `SymbolSearch` across Rust, TypeScript, TSX, JavaScript, and Python (`crates/ucc-tools/src/ast_tools.rs`).
- **Live LSP Diagnostics**: Persistent stdio JSON-RPC client (`crates/ucc-tools/src/lsp.rs`) for `rust-analyzer`, `typescript-language-server`, `pyright-langserver`, and `ruff`.
- **Shell, Sandbox & Background Tasks**: `Bash`, `BashBackground`, `TaskOutput`, `TaskKill` with Windows Job Object (`JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`) process-tree cleanup, optional `Docker` / `Wsl` sandbox modes, and RTK-style output compression.
- **Checkpoints & Git Worktrees**: SHA-256 file snapshots with structured unified/line diffs (`similar`), 1-click rollback, Git status/diff/stage/commit, and worktree create/merge/remove.
- **ConPTY Multi-Terminal**: Interactive tabbed terminal built with `portable-pty` and `@xterm/xterm`.
- **Headless CDP Browser**: `Browser` tool (`crates/ucc-tools/src/browser.rs`) driving headless Edge/Chrome/Chromium over WebSocket (`tokio-tungstenite`) for navigation, clicking, typing, DOM snapshots, JS eval, screenshots, and console error capture.
- **MCP Host Client**: Stdio and HTTP/SSE MCP connections supporting tools (`mcp__<server>__<tool>`), resources, and prompts, plus `.mcp.json` / `~/.claude.json` discovery.
- **Web Tools**: `WebSearch` (gateway MCP or DuckDuckGo fallback) and SSRF-safe `WebFetch` (`crates/ucc-gateway/src/web.rs`).
- **Memory, Skills & Commands**: Discovers `CLAUDE.md`, `CLAUDE.local.md`, `AGENTS.md`, `.claude/skills/*/SKILL.md`, and `.claude/commands/*.md` alongside 9 built-in slash commands.

### Desktop UX
- **Two Built-in Themes**: **Dark (Obsidian Amber)** and **Light (Polar Daylight)**.
- **CodeMirror 6 Editor** (Rust, JS/TS, Python, JSON, Markdown) with One Dark theme and virtualized views (`@tanstack/react-virtual`).
- **Keyboard-first**: Command Palette (`Ctrl+K`), sidebar toggle (`Ctrl+B`), terminal toggle (`Ctrl+J`), fullscreen toggle (`F11`), Escape-dismissible modals and autocomplete.
- **Crash Recovery & FTS5 Search**: SQLite WAL database (`ucc.db`, Schema v4 with `turns_fts` full-text search, `semantic_chunks`, `model_monthly_usage`, and automatic interrupted-run detection).

---

## Architecture

```text
+-------------------------------------------------------------------+
|  React 19 + TypeScript + Tailwind v4 + Vite 6  (src/)             |
|  TopCommandBar · LeftSidebar · AgentCanvas · FreeLlmHub           |
|  RightInspector (Diffs, Code Intel, Tasks, Browser, MCP, Hooks)   |
|  BottomTerminal (xterm.js) · Settings · CommandPalette            |
+-------------------------------+-----------------------------------+
                                | 124 Tauri v2 IPC Commands + Events
+-------------------------------v-----------------------------------+
|  Tauri v2 Desktop Shell  (src-tauri/)                             |
|  Tray icon · Native dialog · Opener · Strict CSP                  |
+----------+------------------+------------------+------------------+
           |                  |                  |
   +-------v------+   +-------v-------+   +------v-------+
   |  ucc-agent   |   |  ucc-gateway  |   |  ucc-tools   |
   |  Loop runner |   |  Loopback HTTP|   |  19 tools    |
   |  Permissions |   |  26 providers |   |  tree-sitter |
   |  Hooks       |   |  SSE + Web    |   |  LSP + CDP   |
   |  Subagents   |   |  FreeLLMAPI   |   |  PTY + MCP   |
   |  Compaction  |   |  FCC linker   |   |  Git + Diffs |
   |  Semantic RAG|   |  Embeddings   |   |  JobObject   |
   +-------+------+   +-------+-------+   +------+-------+
           |                  |                  |
           +------------------+------------------+
                              |
                   +----------v----------+
                   |      ucc-core       |
                   |  DTOs · Schema v4   |
                   |  SQLite WAL + FTS5  |
                   |  AES-256-GCM Vault  |
                   +---------------------+
```

---

## Build & Run

### Prerequisites
- **Rust** (`stable`)
- **Node.js** 20+ and `npm`
- **Tauri v2** OS prerequisites (WebView2 on Windows, WebKitGTK on Linux, Xcode CLT on macOS)

### Commands

```bash
# 1. Install frontend dependencies
npm install

# 2. Type-check and build the frontend bundle
npm run build

# 3. Run the Rust workspace tests (85 tests across 5 crates)
cargo test --workspace

# 4. Run in development mode
npm run tauri dev

# 5. Build the release executable
cargo build --release -p aetherforge
```

### Windows GNU / LLVM-MinGW Note
If you are building on Windows without MSVC Build Tools, install and override the GNU toolchain locally, then copy [`.cargo/config.toml.example`](.cargo/config.toml.example) to `.cargo/config.toml` and replace `<USERNAME>` with your Windows username:

```powershell
rustup toolchain install stable-x86_64-pc-windows-gnu
rustup override set stable-x86_64-pc-windows-gnu
Copy-Item .cargo\config.toml.example .cargo\config.toml
```

Both `.cargo/config.toml` and `rust-toolchain.toml` are gitignored so personal paths and host toolchain pins are never committed or forced on CI / macOS / Linux contributors.

---

## Local Data & Environment Variables

| Item | Windows | macOS / Linux |
| --- | --- | --- |
| App data dir | `%APPDATA%\AetherForge` | `~/.aetherforge` |
| SQLite DB | `%APPDATA%\AetherForge\ucc.db` | `~/.aetherforge/ucc.db` |
| Vault master key | `%APPDATA%\AetherForge\.encryption-key` | `~/.aetherforge/.encryption-key` |
| Legacy migration source | `%APPDATA%\UltimateClaudeCode` | `~/.ultimate-claude-code` |
| Optional FreeLLMAPI data | `%APPDATA%\FreeLLMAPI` | `~/.config/FreeLLMAPI` |

Environment variables read by the Rust runtime: `APPDATA`, `LOCALAPPDATA`, `HOME`, `USERPROFILE`, `PATH`, and `SHELL`.

On first launch after renaming from the legacy `UltimateClaudeCode` data directory, `migrate_legacy_app_data_dir()` non-destructively copies `ucc.db` (plus WAL/SHM sidecars and `.encryption-key`) into the new `AetherForge` directory without deleting the original files.

---

## Security & Contributing

- See [SECURITY.md](SECURITY.md) for the local-first security model, vault design, path boundary guards, and vulnerability reporting.
- See [CONTRIBUTING.md](CONTRIBUTING.md) for workspace conventions and PR checks.
- See [LICENSE](LICENSE) for the MIT License.
