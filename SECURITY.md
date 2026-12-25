# Security Policy

## Reporting a Vulnerability

If you discover a security vulnerability in **AetherForge**, please report it privately rather than opening a public issue:

1. Open a private security advisory at [`https://github.com/atomicdhruba/AetherForge/security/advisories/new`](https://github.com/atomicdhruba/AetherForge/security/advisories/new).
2. Include reproduction steps, the affected component (`ucc-core`, `ucc-gateway`, `ucc-tools`, `ucc-agent`, `src-tauri`, or `src/`), and potential impact.
3. Do **not** attach real API keys, `.encryption-key` files, or private `ucc.db` / `freeapi.db` databases.

## Security Model & Boundaries

AetherForge is built as a **local-first desktop workbench**:

- **Encrypted Key Vault (`crates/ucc-core/src/vault.rs`)**: Provider API keys are encrypted at rest with **AES-256-GCM** using a random 32-byte key stored in `.encryption-key` inside the user's app data directory (`%APPDATA%\AetherForge` on Windows, `~/.aetherforge` on Linux/macOS). Compatible with both 12-byte GCM IVs and 16-byte IVs. On Unix systems, `.encryption-key` is created with `0o600` file permissions.
- **UI Secret Masking & Reveal Guard (`src/components/FreeLlmHub.tsx`)**: Revealed provider keys automatically re-mask after **15 seconds**, revealed secret state is cleared immediately on window blur, visibility change, or tab switch, and copying a key writes to the clipboard while keeping it masked on screen. Closing or cancelling the Add/Edit Key dialog wipes in-memory secret input state.
- **Loopback-Only Embedded Server (`crates/ucc-gateway/src/embedded_server.rs`)**: Binds strictly to `127.0.0.1` (default port `31415`, ephemeral loopback fallback if occupied). Inference endpoints under `/v1/*` enforce app token authentication and **fail closed (`401`)** when no enabled `app_api_keys` exist. CORS responses allow only `localhost`, `127.0.0.1`, and `tauri.localhost` (`http`/`https`/`tauri` schemes with `Vary: origin`), never wildcard `*`.
- **Workspace Path Guards (`crates/ucc-tools/src/checkpoint.rs`)**: File reads, writes, edits, diffs, and checkpoint rollbacks normalize and canonicalize the target path and its deepest existing ancestor to prevent `..` traversal, symlinks, and Windows directory junctions from escaping the active workspace root.
- **Memory File Restrictions (`crates/ucc-tools/src/fs_tools.rs`)**: `save_claude_md` permits writing only `CLAUDE.md`, `CLAUDE.local.md`, or `AGENTS.md` inside the canonical workspace root, or the user's canonical `~/.claude/CLAUDE.md`.
- **Process Tree Isolation (`crates/ucc-tools/src/shell_tools.rs`)**: On Windows, shell and background commands run inside a Job Object configured with `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE` so timeouts and kills terminate child process trees. Optional `Docker` and `Wsl` sandbox modes are also supported.
- **SSRF Protection (`crates/ucc-gateway/src/web.rs`)**: Outbound `web_fetch` restricts schemes to `http`/`https` and validates DNS resolution against loopback, private, and link-local IP ranges.
- **Headless Browser Constraints (`crates/ucc-tools/src/browser.rs`)**: The CDP browser tool restricts navigation to `http://`, `https://`, and `about:` URLs and launches a temporary isolated `--user-data-dir` on a loopback debugging port.
- **Tauri CSP (`src-tauri/tauri.conf.json`)**: Restricts script execution to `'self'` and limits network connections to `'self'`, Tauri IPC, and loopback (`127.0.0.1` / `localhost`) endpoints.
- **Attachment & Clipboard Limits (`src-tauri/src/attachments.rs`)**: `read_local_attachment_paths` and `read_clipboard_attachments` cap each batch at `12` regular files (skipping directories and missing paths), enforce a `15 MiB` image limit, truncate UTF-8 text attachments at `512 KiB`, and return safe metadata-only summaries for binary non-image files.

## Safe Usage Checklist

- Never commit `.env`, `.encryption-key`, `*.db`, `*.log`, `rust-toolchain.toml`, or `.cargo/config.toml` to version control.
- Use scoped or disposable API keys when testing third-party providers or custom relays.
- Review permission prompts before approving `Bash`, `Write`, `Edit`, or external MCP tool calls on untrusted repositories.
- Keep `PermissionMode::BypassPermissions` disabled unless operating in an isolated container or throwaway directory.
