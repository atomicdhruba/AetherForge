# Changelog

All notable changes to **AetherForge** are documented in this file.

## [0.1.0] - 2026-12-25

Initial public release of AetherForge.

### Added
- **5-crate Rust workspace + Tauri v2 shell** (`ucc-core`, `ucc-gateway`, `ucc-tools`, `ucc-agent`, `aetherforge`) exposing **124 Tauri IPC commands** and a React 19 + TypeScript + Tailwind CSS v4 frontend.
- **Built-in FreeLLM Engine & AES-256-GCM Vault**:
  - In-process `hyper` loopback router on `127.0.0.1:31415` (ephemeral fallback if occupied) serving `/api/ping`, `/health`, `/api/health`, `/v1/models`, `/v1/messages`, and `/v1/chat/completions`.
  - Fail-closed `/v1/*` auth when no enabled `app_api_keys` exist, loopback-only CORS allowlist (`localhost`, `127.0.0.1`, `tauri.localhost`), and `0o600` Unix permissions on `.encryption-key`.
  - **26 provider catalog entries**: 17 API-key/account LLM providers, 3 keyless providers (Kilo Gateway, OVH AI Endpoints, AI Horde), 4 web search providers (Tavily, Exa, Firecrawl, Brave Search), and 2 custom OpenAI/Anthropic-compatible templates.
  - 15-second auto-re-masking on revealed keys, instant clear on blur/visibility/tab switch, and clipboard copy without displaying plaintext.
  - Monthly per-model token budget tracking (`model_monthly_usage`, Schema v4) and live tokens used/remaining display.
  - Optional interop with FreeLLMAPI Desktop (`127.0.0.1:31415`) and `free-claude-code` (`fcc-server` on `127.0.0.1:8082`).
- **Dual Mode (Standalone Chat & Coding Workbench)**:
  - Standalone folderless conversations (**New Chat**) and repository workspaces (**New Project**) with native OS folder picker, pinned/grouped projects, and conversation forking.
  - **New Project** / **Open Project Folder** promoted as primary CTAs with refined confirmation modal styling.
  - Provider-grouped Model Picker with unkeyed-model preview, inline missing-key warning banner, hard send guard, and direct FreeLLM Hub Add Key launcher.
- **19 Native Agent Tools & IDE Features**:
  - `Read`, `Write`, `Edit`, `MultiEdit`, `LS`, `Glob`, `Grep`, `RepoMap`, `SymbolSearch`, `Bash`, `BashBackground`, `TaskOutput`, `TaskKill`, `Browser`, `TodoWrite`, `WebSearch`, `WebFetch`, `AskUserQuestion`, `Agent`, plus dynamic MCP tools (`mcp__<server>__<tool>`).
  - Embedded `tree-sitter` AST parsing (Rust, TypeScript, TSX, JavaScript, Python) and persistent stdio LSP diagnostics (`rust-analyzer`, `typescript-language-server`, `pyright-langserver`, `ruff`).
  - Windows Job Object (`JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`) process-tree cleanup, optional `Docker`/`Wsl` sandbox modes, and RTK-style shell output compression.
  - Headless Chromium/Edge CDP visual verification tool (`Browser`) with isolated temp profile and console error capture.
  - Checkpoints with SHA-256 snapshots, structured diffs (`similar`), 1-click rollback, Git status/diff/stage/commit, and worktree create/merge/remove.
  - Embedded ConPTY tabbed terminals (`portable-pty` + `@xterm/xterm`), CodeMirror 6 editor, and SQLite FTS5 (`turns_fts`) search with interrupted-run recovery.
  - Native Windows clipboard (`CF_HDROP`, `PNG`, `CF_DIB`) and drag-and-drop image/file attachments with safety caps (`12` files, `15 MiB` image, `512 KiB` UTF-8 text).
  - Optional Claude Code CLI subprocess driver (`--output-format stream-json --input-format stream-json`) with `PreToolUse` permission hooks.
- **Themes & Shortcuts**: **Obsidian Amber** (dark) and **Polar Daylight** (light) themes, `Ctrl+K`, `Ctrl+B`, `Ctrl+\`, `Ctrl+J`, and `F11` fullscreen toggle.
- **GitHub Hygiene & CI**: MIT License, `SECURITY.md`, `CONTRIBUTING.md`, `.github/workflows/ci.yml` (hygiene, frontend build, Clippy `-D warnings`, tests), and `.github/workflows/release.yml`.
- **Verification**: 85 passing Rust tests across all 5 crates.
