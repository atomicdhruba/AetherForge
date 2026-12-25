# Contributing to AetherForge

Thanks for contributing to [AetherForge](https://github.com/atomicdhruba/AetherForge).

## Prerequisites

- **Rust** (`stable`)
- **Node.js** (20+ recommended) and `npm`
- **Tauri v2 system prerequisites**:
  - **Windows**: WebView2 Runtime (preinstalled on Windows 11) + either MSVC Build Tools **or** LLVM-MinGW. If building with LLVM-MinGW (no MSVC linker), run:
    ```powershell
    rustup toolchain install stable-x86_64-pc-windows-gnu
    rustup override set stable-x86_64-pc-windows-gnu
    Copy-Item .cargo\config.toml.example .cargo\config.toml
    ```
    Then replace `<USERNAME>` in `.cargo/config.toml` with your Windows username. Both `.cargo/config.toml` and `rust-toolchain.toml` are gitignored.
  - **Linux**: WebKitGTK and standard Tauri v2 development libraries.
  - **macOS**: Xcode Command Line Tools.

## Workspace Layout

```text
Cargo.toml                 # Rust workspace root (edition 2021, MIT)
crates/
  ucc-core/                # Shared DTOs, SQLite WAL store (Schema v4 + FTS5 + model_monthly_usage), AES-256-GCM vault, permissions, hooks, settings
  ucc-gateway/             # Built-in loopback HTTP server, FreeLLMAPI/FCC integration, 26-provider catalog, SSE streaming, web tools
  ucc-tools/               # 19 native tools, tree-sitter RepoMap, LSP client, ConPTY, MCP host, Git/worktrees, CDP browser
  ucc-agent/               # Native agent loop, permission gate, hooks runner, compaction, parallel subagents, semantic RAG, Claude CLI runner
src-tauri/                 # Tauri v2 shell, tray icon, dialogs, attachment/clipboard commands, 124 Tauri IPC handlers
src/                       # React 19 + TypeScript + Tailwind CSS v4 + Vite 6 workbench UI
```

## Development Workflow

```bash
# Install frontend dependencies
npm install

# Run frontend typecheck + production bundle
npm run build

# Run all 85 Rust unit and async tests across 5 crates
cargo test --workspace

# Run Clippy with warnings denied
cargo clippy --workspace --all-targets -- -D warnings

# Launch desktop app in dev mode
npm run tauri dev

# Build release desktop executable
cargo build --release -p aetherforge
```

## Conventions & Hygiene

- **Serde casing**: App/IPC DTOs use `camelCase`; Anthropic `/v1/messages` wire types and `ContentBlock` use `snake_case`. Keep `crates/ucc-core/src/types.rs` and `src/types/ipc.ts` in sync.
- **Security**: Never commit API keys, `.encryption-key`, `.env`, `*.db*`, `*.log`, `rust-toolchain.toml`, or machine-local `.cargo/config.toml`. Always validate workspace paths through `resolve_workspace_path`.
- **Tests**: Add focused unit tests in the crate you modify (`#[test]` / `#[tokio::test]`). Before opening a PR, verify:
  - `npm run build` exits `0`
  - `cargo test --workspace` passes with `0` failures
  - `cargo clippy --workspace --all-targets -- -D warnings` exits `0`
- **Grounded accuracy**: Keep docs, comments, and PR descriptions strictly aligned with implemented behavior and verified test output.
