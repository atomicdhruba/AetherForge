## Summary

<!-- Describe what this PR changes and why. -->

## Affected Areas

- [ ] `crates/ucc-core` (DTOs, SQLite schema, vault, settings)
- [ ] `crates/ucc-gateway` (embedded server, providers, routing, web tools)
- [ ] `crates/ucc-tools` (tools, AST, LSP, browser, PTY, MCP, Git)
- [ ] `crates/ucc-agent` (loop, permissions, hooks, subagents, RAG)
- [ ] `src-tauri` (IPC commands, shell, attachments)
- [ ] `src` (React UI, themes, IPC types)
- [ ] Docs / CI

## Verification

- [ ] `npm run build` exits `0`
- [ ] `cargo clippy --workspace --all-targets -- -D warnings` exits `0`
- [ ] `cargo test --workspace` passes with `0` failures
- [ ] No secrets, `.encryption-key`, `.env`, `*.db*`, `*.log`, `rust-toolchain.toml`, or `.cargo/config.toml` committed
- [ ] UI changes verified in both **Obsidian Amber** (dark) and **Polar Daylight** (light) themes
