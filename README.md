<div align="center">

<img src="docs/assets/aetherforge-banner.svg" alt="AetherForge — Local-First Rust AI Coding Workbench and Built-in FreeLLM Engine" width="100%" />

<p>
  <strong>Open-source, local-first AI coding IDE and multi-provider LLM router desktop app built in Rust, Tauri v2, and React 19.</strong>
</p>

<p>
  <a href="https://github.com/atomicdhruba/AetherForge/actions/workflows/ci.yml"><img src="https://github.com/atomicdhruba/AetherForge/actions/workflows/ci.yml/badge.svg" alt="CI" /></a>
  <a href="https://github.com/atomicdhruba/AetherForge/releases/latest"><img src="https://img.shields.io/github/v/release/atomicdhruba/AetherForge?label=release&color=f59e0b" alt="Latest Release" /></a>
  <a href="https://github.com/atomicdhruba/AetherForge/releases"><img src="https://img.shields.io/github/downloads/atomicdhruba/AetherForge/total?color=10b981" alt="Downloads" /></a>
  <a href="https://github.com/atomicdhruba/AetherForge/stargazers"><img src="https://img.shields.io/github/stars/atomicdhruba/AetherForge?color=3b82f6" alt="GitHub Stars" /></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-MIT-64748b" alt="MIT License" /></a>
  <img src="https://img.shields.io/badge/Rust-workspace%20(5%20crates)-ea580c" alt="Rust Workspace" />
  <img src="https://img.shields.io/badge/Tauri-v2-24c8db" alt="Tauri v2" />
</p>

<p>
  <a href="#downloads--quick-start">Downloads</a> ·
  <a href="#visual-showcase">Showcase</a> ·
  <a href="#architecture">Architecture</a> ·
  <a href="#built-in-freellm-engine--encrypted-vault">FreeLLM Engine</a> ·
  <a href="#19-native-tools--ide-capabilities">Tools</a> ·
  <a href="#build-from-source">Build</a> ·
  <a href="SECURITY.md">Security</a>
</p>

</div>

---

AetherForge combines a **standalone AI chat app** (no project folder required) with a **full coding workbench** and an **in-process multi-provider LLM gateway**. Add free or paid API keys from 26 provider templates into the local AES-256-GCM vault, route requests across models automatically, inspect live diffs and checkpoints, run commands in embedded ConPTY terminals, and keep all data on your machine in SQLite WAL.

## Downloads & Quick Start

| Platform | Package | Link |
| --- | --- | --- |
| Windows (x64, portable) | `AetherForge-v0.1.0-windows-x86_64.zip` | [Download v0.1.0](https://github.com/atomicdhruba/AetherForge/releases/download/v0.1.0/AetherForge-v0.1.0-windows-x86_64.zip) |
| All Releases | Binaries & checksums | [Latest Release](https://github.com/atomicdhruba/AetherForge/releases/latest) |

Verify the downloaded archive against `SHA256SUMS.txt` on Windows PowerShell:

```powershell
Get-FileHash .\AetherForge-v0.1.0-windows-x86_64.zip -Algorithm SHA256
# Compare with the matching line in SHA256SUMS.txt from the release page
```

Extract the zip and launch `aetherforge.exe`. Open **FreeLLM Hub** to add a provider API key (or use a keyless provider like Kilo Gateway, OVH AI Endpoints, or AI Horde), then click **New Project** to open a repository or **New Chat** to start a folderless conversation.

## Visual Showcase

| Dark (`Obsidian Amber`) | Light (`Polar Daylight`) |
| :---: | :---: |
| <img src="docs/screenshots/workbench-dark.png" alt="AetherForge Workbench in Obsidian Amber dark theme" width="100%" /> | <img src="docs/screenshots/workbench-light.png" alt="AetherForge Workbench in Polar Daylight light theme" width="100%" /> |

| Grouped Model Picker & Unkeyed Guard | FreeLLM Hub & Encrypted Vault | Headless CDP Agent Browser |
| :---: | :---: | :---: |
| <img src="docs/screenshots/model-picker-dark.png" alt="Provider-grouped model picker with inline missing-key warning" width="100%" /> | <img src="docs/screenshots/freellm-hub-dark.png" alt="FreeLLM Hub provider keys, monthly token budget, and routing" width="100%" /> | <img src="docs/screenshots/agent-browser-dark.png" alt="Headless Chromium/Edge CDP browser verification panel" width="100%" /> |

## Why AetherForge

- **No separate proxy daemon required**: Runs an in-process `hyper` HTTP/1 loopback server on `127.0.0.1:31415` (ephemeral fallback if occupied) serving `/v1/messages` and `/v1/chat/completions` for the native agent loop, Claude Code CLI, and external SDKs.
- **Native Rust performance**: File search (`ignore` + `regex`), diffs (`similar`), AST parsing (`tree-sitter`), SQLite WAL + FTS5 persistence (`rusqlite`), ConPTY terminals (`portable-pty`), and AES-256-GCM encryption (`aes-gcm`) run directly in compiled Rust crates.
- **Encrypted key vault with short-lived reveal**: Keys stay encrypted at rest in `.encryption-key`, auto-re-mask after 15 seconds when revealed, clear immediately on blur or tab switch, and copy to clipboard without showing plaintext on screen.
- **Unkeyed-model preview without failed sends**: Select any model in the grouped picker to inspect requirements; sending is blocked before creating a session or turn with an inline warning banner and a shortcut straight to that provider's Add Key dialog.
- **Dual-mode workspace**: Start a folderless chat immediately or open a local repository with pinned/grouped projects, Git worktrees, live diffs, and 1-click checkpoint rollback.
- **Optional interoperability**: Connect to an existing FreeLLMAPI Desktop instance (`127.0.0.1:31415`) or link with `free-claude-code` (`fcc-server` on `127.0.0.1:8082`) with cross-gateway fallback.

## Built-in FreeLLM Engine & Encrypted Vault

The embedded router (`crates/ucc-gateway/src/embedded_server.rs`) binds strictly to `127.0.0.1` (default port `31415`) and exposes:

- `GET /api/ping`, `GET /health`, `GET /api/health`
- `GET /v1/models`
- `POST /v1/messages` (also accepts `/v1/v1/messages`)
- `POST /v1/chat/completions`

Provider credentials are encrypted with **AES-256-GCM** using a 32-byte key in `.encryption-key` (compatible with both 12-byte GCM IVs and 16-byte IVs). Inference routes under `/v1/*` fail closed with `401` when no enabled `app_api_keys` exist, and CORS origins are restricted to `localhost`, `127.0.0.1`, and `tauri.localhost`.

### 26 Provider Catalog Entries

From `crates/ucc-gateway/src/vault_providers.rs`:

| Category | Count | Providers |
| --- | :---: | --- |
| API-key / account LLM | 17 | Google Gemini, Groq, OpenRouter, NVIDIA NIM, Mistral AI, Hugging Face Router, Cloudflare Workers AI, Cohere, Cerebras, Anthropic, OpenAI, SiliconFlow, Requesty, ElectronHub, InferBase, Puter (`account_token`), Ollama Cloud |
| Keyless LLM | 3 | Kilo Gateway, OVH AI Endpoints, AI Horde |
| Web Search | 4 | Tavily Search, Exa Search, Firecrawl, Brave Search |
| Custom Endpoint Templates | 2 | Custom OpenAI-Compatible, Custom Anthropic-Compatible |

Other engine features:
- Live **Tokens Used** and **Tokens Remaining** display in the command bar and FreeLLM Hub.
- Monthly per-model token budget tracking stored in SQLite (`model_monthly_usage`, Schema v4).
- Provider-grouped Model Picker (`Smart Routing` aliases + per-provider sections) with clear `No key` badges.
- Native image and file attachments via Paperclip, `Ctrl+V` clipboard (`CF_HDROP`, `PNG`, and `CF_DIB` screenshots on Windows), and OS drag-and-drop.

## 19 Native Tools & IDE Capabilities

Registered in `crates/ucc-tools/src/lib.rs`, plus dynamic external MCP tools formatted as `mcp__<server>__<tool>`:

| Group | Tools | Implementation Details |
| --- | --- | --- |
| Filesystem | `Read`, `Write`, `Edit`, `MultiEdit`, `LS` | 1-based line reads, binary guard, exact/atomic edits, canonicalized workspace boundary checks (`checkpoint.rs`) |
| Search & AST | `Glob`, `Grep`, `RepoMap`, `SymbolSearch` | Gitignore-aware search (`ignore` + `regex`) and `tree-sitter` symbol extraction for Rust, TypeScript, TSX, JavaScript, and Python |
| Shell & Tasks | `Bash`, `BashBackground`, `TaskOutput`, `TaskKill` | Windows Job Object (`JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`) tree cleanup, optional `Docker` / `Wsl` sandboxes, RTK-style output compression |
| Visual Verification | `Browser` | Headless Edge/Chrome/Chromium over CDP WebSocket (`tokio-tungstenite`) for navigate, click, type, snapshot, eval, screenshots, and console error capture |
| Web | `WebSearch`, `WebFetch` | Gateway MCP search or DuckDuckGo fallback; SSRF-protected HTTP/HTTPS fetch (`web.rs`) |
| Workflow & Agents | `TodoWrite`, `AskUserQuestion`, `Agent` | Structured session checklist, clarifying prompts, and parallel subagents |

Additional workbench capabilities:
- **Live LSP diagnostics** (`crates/ucc-tools/src/lsp.rs`): Persistent stdio JSON-RPC client for `rust-analyzer`, `typescript-language-server`, `pyright-langserver`, and `ruff`.
- **Checkpoints, diffs & Git worktrees**: SHA-256 pre/post snapshots, structured hunks (`similar`), 1-click rollback, status/diff/stage/commit, and worktree create/merge/remove.
- **ConPTY multi-terminal**: Interactive tabbed terminals powered by `portable-pty` and `@xterm/xterm`.
- **MCP host client**: Stdio and HTTP/SSE support for tools, resources, and prompts, plus `.mcp.json` and `~/.claude.json` import.
- **Memory, skills & slash commands**: Loads `CLAUDE.md`, `CLAUDE.local.md`, `AGENTS.md`, `.claude/skills/*/SKILL.md`, and `.claude/commands/*.md`.
- **Code editor & search**: CodeMirror 6 (Rust, JS/TS, Python, JSON, Markdown), virtualized views (`@tanstack/react-virtual`), and SQLite FTS5 (`turns_fts`) cross-session search with interrupted-run recovery.

## Dual Mode & Claude Code Interop

- **Standalone chat**: Click **New Chat** (no folder needed) to run general Q&A, drafting, web research, or planning without attaching a repository.
- **Project workbench**: Click **New Project** to open a workspace via the native OS folder dialog, pin favorites, organize groups, and fork conversations from any turn.
- **Two agent backends**:
  - **Native Rust** (`ucc-agent`): Streaming Anthropic `/v1/messages` loop with tool calls, interactive permission approval, hooks runner, context compaction, parallel subagents, and local semantic chunk indexing.
  - **Claude Code CLI** (`crates/ucc-tools/src/claude_cli.rs`): Spawns `claude` with `--output-format stream-json --input-format stream-json`, clean per-process gateway env vars, subagent stack tracking, and optional `PreToolUse` permission hooks.
- **8 built-in UI slash commands**: `/help`, `/compact`, `/review`, `/test`, `/fix`, `/plan`, `/explain`, `/commit`.

## Architecture

```mermaid
flowchart TB
    ui["React 19 + TypeScript + Tailwind v4 (src/)"]
    shell["Tauri v2 Desktop Shell (src-tauri/) — 124 IPC Commands"]
    agent["ucc-agent (Loop, Permissions, Hooks, Subagents, Compaction, RAG)"]
    gateway["ucc-gateway (Loopback HTTP, 26 Providers, SSE, Web, FCC Linker)"]
    tools["ucc-tools (19 Tools, tree-sitter, LSP, CDP, PTY, MCP, Git, JobObject)"]
    core["ucc-core (DTOs, SQLite WAL Schema v4 + FTS5, AES-256-GCM Vault)"]
    ext["External Optional Gateways (FreeLLMAPI :31415 / fcc-server :8082)"]

    ui --> shell
    shell --> agent
    shell --> gateway
    shell --> tools
    agent --> gateway
    agent --> tools
    agent --> core
    gateway --> core
    tools --> core
    gateway -.-> ext
```

Workspace structure:

- `crates/ucc-core/`: Shared types (`camelCase` IPC / `snake_case` Anthropic wire), SQLite WAL store (Schema v4), AES-256-GCM vault, permission rules, hooks schema, settings.
- `crates/ucc-gateway/`: Embedded loopback HTTP server, provider catalog, router & cooldown tracker, FreeLLMAPI/FCC integration, SSE streaming, web search/fetch, embeddings/rerank/multimodal clients.
- `crates/ucc-tools/`: 19 native tools, `tree-sitter` RepoMap, LSP manager, Windows Job Object sandbox & RTK compression, background tasks, headless CDP browser, ConPTY manager, MCP host, checkpoints, Git/worktrees, Claude CLI driver.
- `crates/ucc-agent/`: Agent loop runner, interactive permission gate, hooks runner, compaction, parallel subagents, semantic chunk indexing, Claude CLI runner.
- `src-tauri/`: Tauri v2 shell, system tray, native dialog/opener plugins, clipboard & attachment commands (`attachments.rs`), strict CSP, **124 IPC commands**.
- `src/`: React 19 workbench UI with **Obsidian Amber** (dark) and **Polar Daylight** (light) themes.

## Keyboard Shortcuts

| Shortcut | Action |
| --- | --- |
| `Ctrl+K` | Open Command Palette |
| `Ctrl+B` | Toggle left sidebar |
| `Ctrl+\` | Toggle right inspector |
| `Ctrl+J` | Toggle bottom ConPTY terminal |
| `F11` | Toggle fullscreen |
| `Enter` / `Ctrl+Enter` | Send message (`Shift+Enter` for newline) |
| `Escape` | Dismiss active modal or autocomplete popup |

## Build from Source

### Prerequisites
- **Rust** (`stable`)
- **Node.js** 20+ and `npm`
- **Tauri v2** OS dependencies (WebView2 on Windows, WebKitGTK on Linux, Xcode CLT on macOS)

### Commands

```bash
# Install frontend dependencies
npm install

# Type-check and build the frontend bundle
npm run build

# Run Clippy with warnings denied
cargo clippy --workspace --all-targets -- -D warnings

# Run all 85 Rust tests across 5 crates
cargo test --workspace

# Start the desktop app in development mode
npm run tauri dev

# Build the release executable
cargo build --release -p aetherforge
```

### Windows GNU / LLVM-MinGW Setup
When building on Windows without MSVC Build Tools, install and override the GNU toolchain locally and copy [`.cargo/config.toml.example`](.cargo/config.toml.example) to `.cargo/config.toml` (replacing `<USERNAME>` with your Windows username):

```powershell
rustup toolchain install stable-x86_64-pc-windows-gnu
rustup override set stable-x86_64-pc-windows-gnu
Copy-Item .cargo\config.toml.example .cargo\config.toml
```

Both `.cargo/config.toml` and `rust-toolchain.toml` are gitignored so personal paths and host toolchain pins are never committed or forced onto CI or other platforms.

## Local Storage & Privacy

| Item | Windows | macOS / Linux |
| --- | --- | --- |
| App data directory | `%APPDATA%\AetherForge` | `~/.aetherforge` |
| SQLite database (Schema v4) | `%APPDATA%\AetherForge\ucc.db` | `~/.aetherforge/ucc.db` |
| Vault master key | `%APPDATA%\AetherForge\.encryption-key` | `~/.aetherforge/.encryption-key` |
| Legacy migration source | `%APPDATA%\UltimateClaudeCode` | `~/.ultimate-claude-code` |
| Optional FreeLLMAPI data | `%APPDATA%\FreeLLMAPI` | `~/.config/FreeLLMAPI` |

Environment variables read by the Rust runtime: `APPDATA`, `LOCALAPPDATA`, `HOME`, `USERPROFILE`, `PATH`, and `SHELL`.

On first launch after migrating from the legacy `UltimateClaudeCode` data directory, `migrate_legacy_app_data_dir()` non-destructively copies `ucc.db` (plus WAL/SHM sidecars and `.encryption-key`) into `AetherForge` without removing the original files.

## Security & Contributing

- Read [SECURITY.md](SECURITY.md) for the local-first security model, vault masking policy, workspace path guards, and private vulnerability reporting.
- Read [CONTRIBUTING.md](CONTRIBUTING.md) for development conventions and pull request checks.
- See [CHANGELOG.md](CHANGELOG.md) for release notes.
- Licensed under the [MIT License](LICENSE).

---

<p align="center">
  If AetherForge is useful to your workflow, consider starring the repository on <a href="https://github.com/atomicdhruba/AetherForge">GitHub</a> or opening an <a href="https://github.com/atomicdhruba/AetherForge/issues">issue</a> with feedback.
</p>
