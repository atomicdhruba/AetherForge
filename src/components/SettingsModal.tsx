import { useEffect, useState } from "react";
import { CheckCircle2, Save, Terminal, X, XCircle } from "lucide-react";
import type {
  AgentBackend,
  AppSettings,
  ClaudeCliInfo,
  GatewayMode,
  PermissionMode,
  SandboxMode,
  ThemePreset,
} from "../types/ipc";
import { PERMISSION_MODE_OPTIONS } from "../lib/format";
import { THEME_PRESETS, normalizeThemePreset } from "../lib/themes";
import { BrandLogo } from "./BrandLogo";

interface SettingsModalProps {
  isOpen: boolean;
  settings: AppSettings | null;
  cliInfo: ClaudeCliInfo | null;
  onClose: () => void;
  onSave: (settings: AppSettings) => Promise<void>;
  onProbeCli: () => Promise<void>;
}

export function SettingsModal({
  isOpen,
  settings,
  cliInfo,
  onClose,
  onSave,
  onProbeCli,
}: SettingsModalProps) {
  const [draft, setDraft] = useState<AppSettings | null>(settings);
  const [saving, setSaving] = useState(false);
  const [saveError, setSaveError] = useState<string | null>(null);

  useEffect(() => {
    if (isOpen && settings) {
      setDraft(JSON.parse(JSON.stringify(settings)) as AppSettings);
      setSaveError(null);
    }
  }, [isOpen, settings]);

  if (!isOpen || !draft) return null;

  const handleSubmit = async (e: React.FormEvent) => {
    e.preventDefault();
    setSaving(true);
    setSaveError(null);
    try {
      const normalized: AppSettings = {
        ...draft,
        fontSize: Math.min(18, Math.max(11, Number(draft.fontSize) || 13)),
        gateway: {
          ...draft.gateway,
          fccBaseUrl: draft.gateway.fccBaseUrl?.trim() || undefined,
          apiKeyOverride: draft.gateway.apiKeyOverride?.trim() || undefined,
        },
      };
      await onSave(normalized);
      onClose();
    } catch (err) {
      setSaveError(String(err));
    } finally {
      setSaving(false);
    }
  };

  return (
    <div
      className="fixed inset-0 z-50 flex items-center justify-center bg-black/60 p-4 backdrop-blur-[2px]"
      onMouseDown={onClose}
    >
      <form
        onSubmit={handleSubmit}
        onMouseDown={(e) => e.stopPropagation()}
        className="flex max-h-[88vh] w-full max-w-2xl flex-col overflow-hidden rounded-xl border border-slate-200 bg-white shadow-2xl dark:border-zinc-700 dark:bg-zinc-900"
      >
        <div className="flex items-center justify-between border-b border-slate-200 px-5 py-3 dark:border-zinc-800">
          <div className="flex items-center gap-2 text-sm font-semibold">
            <BrandLogo size={24} />
            <span>AetherForge Settings</span>
          </div>
          <button
            type="button"
            onClick={onClose}
            aria-label="Close settings"
            title="Close settings (Escape)"
            className="rounded p-1 text-slate-400 hover:bg-slate-100 hover:text-slate-800 dark:hover:bg-zinc-800 dark:hover:text-zinc-100"
          >
            <X className="h-4 w-4" />
          </button>
        </div>

        <div className="flex-1 space-y-5 overflow-y-auto p-5 text-xs">
          {/* General Agent Defaults */}
          <section className="space-y-3">
            <h3 className="af-accent-text text-[11px] font-semibold uppercase tracking-wider">
              Agent Defaults
            </h3>
            <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
              <label className="space-y-1">
                <span className="text-slate-500 dark:text-zinc-400">Default Model</span>
                <input
                  type="text"
                  value={draft.defaultModel}
                  onChange={(e) => setDraft({ ...draft, defaultModel: e.target.value })}
                  className="w-full rounded-md border border-slate-200 bg-slate-50 px-2.5 py-1.5 font-mono dark:border-zinc-700 dark:bg-zinc-950"
                />
              </label>
              <label className="space-y-1">
                <span className="text-slate-500 dark:text-zinc-400">Default Backend</span>
                <select
                  value={draft.defaultBackend}
                  onChange={(e) =>
                    setDraft({ ...draft, defaultBackend: e.target.value as AgentBackend })
                  }
                  className="w-full rounded-md border border-slate-200 bg-slate-50 px-2.5 py-1.5 dark:border-zinc-700 dark:bg-zinc-950"
                >
                  <option value="native_rust">Native Rust Agent Runtime</option>
                  <option value="claude_cli">Claude Code CLI (stream-json)</option>
                </select>
              </label>
              <label className="space-y-1">
                <span className="text-slate-500 dark:text-zinc-400">Default Permission Mode</span>
                <select
                  value={draft.defaultPermissionMode}
                  onChange={(e) =>
                    setDraft({
                      ...draft,
                      defaultPermissionMode: e.target.value as PermissionMode,
                    })
                  }
                  className="w-full rounded-md border border-slate-200 bg-slate-50 px-2.5 py-1.5 dark:border-zinc-700 dark:bg-zinc-950"
                >
                  {PERMISSION_MODE_OPTIONS.map((o) => (
                    <option key={o.value} value={o.value}>
                      {o.label}
                    </option>
                  ))}
                </select>
              </label>
              <div className="space-y-1 sm:col-span-2">
                <span className="block text-slate-500 dark:text-zinc-400">Theme</span>
                <div className="grid grid-cols-1 gap-2 sm:grid-cols-2">
                  {THEME_PRESETS.map((preset) => {
                    const selected = normalizeThemePreset(draft.theme) === preset.id;
                    return (
                      <button
                        key={preset.id}
                        type="button"
                        aria-pressed={selected}
                        onClick={() =>
                          setDraft({ ...draft, theme: preset.id as ThemePreset })
                        }
                        className={`flex items-center gap-2.5 rounded-lg border px-3 py-2.5 text-left transition ${
                          selected
                            ? "af-accent-soft border"
                            : "border-slate-200 bg-slate-50 hover:border-slate-300 dark:border-zinc-700 dark:bg-zinc-950"
                        }`}
                      >
                        <div className="flex shrink-0 items-center -space-x-1">
                          <span
                            className="h-4 w-4 rounded-full border border-black/15 dark:border-white/20"
                            style={{ backgroundColor: preset.canvas }}
                          />
                          <span
                            className="h-4 w-4 rounded-full border border-black/15 dark:border-white/20"
                            style={{ backgroundColor: preset.accent }}
                          />
                        </div>
                        <div className="min-w-0">
                          <div className="truncate text-xs font-semibold">{preset.label}</div>
                          <div className="truncate text-[10.5px] opacity-75">
                            {preset.tagline}
                          </div>
                        </div>
                      </button>
                    );
                  })}
                </div>
              </div>
              <label className="space-y-1">
                <span className="text-slate-500 dark:text-zinc-400">
                  Font Size ({draft.fontSize}px)
                </span>
                <div className="flex items-center gap-2">
                  <input
                    type="range"
                    min={11}
                    max={18}
                    step={1}
                    value={Math.min(18, Math.max(11, draft.fontSize || 13))}
                    onChange={(e) =>
                      setDraft({ ...draft, fontSize: Number(e.target.value) })
                    }
                    className="flex-1 accent-[var(--af-accent)]"
                  />
                  <input
                    type="number"
                    min={11}
                    max={18}
                    value={draft.fontSize}
                    onChange={(e) =>
                      setDraft({
                        ...draft,
                        fontSize: Math.min(18, Math.max(11, Number(e.target.value) || 13)),
                      })
                    }
                    className="w-16 rounded-md border border-slate-200 bg-slate-50 px-2 py-1 text-center font-mono dark:border-zinc-700 dark:bg-zinc-950"
                  />
                </div>
              </label>
              <label className="space-y-1">
                <span className="text-slate-500 dark:text-zinc-400">Max Agent Iterations</span>
                <input
                  type="number"
                  min={1}
                  max={200}
                  value={draft.maxAgentIterations}
                  onChange={(e) =>
                    setDraft({
                      ...draft,
                      maxAgentIterations: Number(e.target.value) || 40,
                    })
                  }
                  className="w-full rounded-md border border-slate-200 bg-slate-50 px-2.5 py-1.5 font-mono dark:border-zinc-700 dark:bg-zinc-950"
                />
              </label>
              <label className="space-y-1">
                <span className="text-slate-500 dark:text-zinc-400">Max Parallel Subagents</span>
                <input
                  type="number"
                  min={1}
                  max={16}
                  value={draft.maxParallelSubagents}
                  onChange={(e) =>
                    setDraft({
                      ...draft,
                      maxParallelSubagents: Number(e.target.value) || 4,
                    })
                  }
                  className="w-full rounded-md border border-slate-200 bg-slate-50 px-2.5 py-1.5 font-mono dark:border-zinc-700 dark:bg-zinc-950"
                />
              </label>
            </div>
            <div className="flex flex-wrap gap-4 pt-1">
              <label className="flex items-center gap-2">
                <input
                  type="checkbox"
                  checked={draft.autoCheckpoint}
                  onChange={(e) => setDraft({ ...draft, autoCheckpoint: e.target.checked })}
                />
                <span>Auto-checkpoint before edits</span>
              </label>
              <label className="flex items-center gap-2">
                <input
                  type="checkbox"
                  checked={draft.autoCompact}
                  onChange={(e) => setDraft({ ...draft, autoCompact: e.target.checked })}
                />
                <span>Auto-compact near context limit</span>
              </label>
              <label className="flex items-center gap-2">
                <input
                  type="checkbox"
                  checked={draft.shellCompression ?? true}
                  onChange={(e) =>
                    setDraft({ ...draft, shellCompression: e.target.checked })
                  }
                />
                <span>RTK shell output compression</span>
              </label>
              <label className="flex items-center gap-2">
                <input
                  type="checkbox"
                  checked={draft.lspEnabled ?? true}
                  onChange={(e) => setDraft({ ...draft, lspEnabled: e.target.checked })}
                />
                <span>Live LSP diagnostics loop</span>
              </label>
              <label className="flex items-center gap-2">
                <input
                  type="checkbox"
                  checked={draft.crossGatewayFallback ?? true}
                  onChange={(e) =>
                    setDraft({ ...draft, crossGatewayFallback: e.target.checked })
                  }
                />
                <span>Cross-gateway fallback (FreeLLMAPI ↔ FCC)</span>
              </label>
            </div>
          </section>

          {/* Execution Sandbox */}
          <section className="space-y-3 border-t border-slate-200 pt-4 dark:border-zinc-800">
            <h3 className="text-[11px] font-semibold uppercase tracking-wider text-emerald-500">
              Execution Sandbox
            </h3>
            <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
              <label className="flex items-center gap-2 pt-4">
                <input
                  type="checkbox"
                  checked={draft.sandboxEnabled ?? false}
                  onChange={(e) =>
                    setDraft({ ...draft, sandboxEnabled: e.target.checked })
                  }
                />
                <span>Enable sandboxed command execution</span>
              </label>
              <label className="space-y-1">
                <span className="text-slate-500 dark:text-zinc-400">Sandbox Mode</span>
                <select
                  value={draft.sandboxMode ?? "job_object"}
                  onChange={(e) =>
                    setDraft({ ...draft, sandboxMode: e.target.value as SandboxMode })
                  }
                  className="w-full rounded-md border border-slate-200 bg-slate-50 px-2.5 py-1.5 dark:border-zinc-700 dark:bg-zinc-950"
                >
                  <option value="job_object">Windows Job Object (Kill-on-Close)</option>
                  <option value="docker">Docker Container (alpine)</option>
                  <option value="wsl">WSL2 Isolated Shell</option>
                </select>
              </label>
            </div>
          </section>

          {/* Gateway Config */}
          <section className="space-y-3 border-t border-slate-200 pt-4 dark:border-zinc-800">
            <h3 className="text-[11px] font-semibold uppercase tracking-wider text-sky-500">
              Built-in FreeLLM Engine &amp; Gateway
            </h3>
            <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
              <label className="min-w-0 space-y-1">
                <span className="text-slate-500 dark:text-zinc-400">Gateway Mode</span>
                <select
                  value={draft.gateway.mode}
                  onChange={(e) =>
                    setDraft({
                      ...draft,
                      gateway: { ...draft.gateway, mode: e.target.value as GatewayMode },
                    })
                  }
                  className="w-full min-w-0 rounded-md border border-slate-200 bg-slate-50 px-2.5 py-1.5 dark:border-zinc-700 dark:bg-zinc-950"
                >
                  <option value="built_in">Built-in Rust Engine (Recommended)</option>
                  <option value="connect">Connect (external FreeLLMAPI Desktop)</option>
                  <option value="launch">Launch (auto-start FreeLLMAPI Desktop)</option>
                  <option value="fcc_proxy">FCC Proxy (:8082)</option>
                  <option value="direct_anthropic">Direct Anthropic API</option>
                </select>
              </label>
              <label className="min-w-0 space-y-1">
                <span className="text-slate-500 dark:text-zinc-400">Auto-Compact Window (tokens)</span>
                <input
                  type="number"
                  value={draft.gateway.autoCompactWindow}
                  onChange={(e) =>
                    setDraft({
                      ...draft,
                      gateway: {
                        ...draft.gateway,
                        autoCompactWindow: Number(e.target.value) || 104857,
                      },
                    })
                  }
                  className="w-full min-w-0 rounded-md border border-slate-200 bg-slate-50 px-2.5 py-1.5 font-mono dark:border-zinc-700 dark:bg-zinc-950"
                />
              </label>
              {draft.gateway.mode === "built_in" ? (
                <>
                  <label className="flex items-center gap-2">
                    <input
                      type="checkbox"
                      checked={draft.gateway.builtinServerEnabled ?? true}
                      onChange={(e) =>
                        setDraft({
                          ...draft,
                          gateway: {
                            ...draft.gateway,
                            builtinServerEnabled: e.target.checked,
                          },
                        })
                      }
                    />
                    <span>Enable In-Process Loopback Server</span>
                  </label>
                  <label className="space-y-1">
                    <span className="text-slate-500 dark:text-zinc-400">Loopback Server Port</span>
                    <input
                      type="number"
                      min={1024}
                      max={65535}
                      value={draft.gateway.builtinServerPort ?? 31415}
                      onChange={(e) =>
                        setDraft({
                          ...draft,
                          gateway: {
                            ...draft.gateway,
                            builtinServerPort: Number(e.target.value) || 31415,
                          },
                        })
                      }
                      className="w-full rounded-md border border-slate-200 bg-slate-50 px-2.5 py-1.5 font-mono dark:border-zinc-700 dark:bg-zinc-950"
                    />
                  </label>
                </>
              ) : (
                <>
                  <label className="space-y-1 sm:col-span-2">
                    <span className="text-slate-500 dark:text-zinc-400">External Gateway Base URL (no /v1)</span>
                    <input
                      type="text"
                      value={draft.gateway.baseUrl}
                      onChange={(e) =>
                        setDraft({
                          ...draft,
                          gateway: { ...draft.gateway, baseUrl: e.target.value },
                        })
                      }
                      className="w-full rounded-md border border-slate-200 bg-slate-50 px-2.5 py-1.5 font-mono dark:border-zinc-700 dark:bg-zinc-950"
                    />
                  </label>
                  <label className="space-y-1 sm:col-span-2">
                    <span className="text-slate-500 dark:text-zinc-400">FCC Sidecar URL (optional)</span>
                    <input
                      type="text"
                      value={draft.gateway.fccBaseUrl ?? ""}
                      onChange={(e) =>
                        setDraft({
                          ...draft,
                          gateway: {
                            ...draft.gateway,
                            fccBaseUrl: e.target.value.trim() === "" ? undefined : e.target.value,
                          },
                        })
                      }
                      placeholder="http://127.0.0.1:8082"
                      className="w-full rounded-md border border-slate-200 bg-slate-50 px-2.5 py-1.5 font-mono dark:border-zinc-700 dark:bg-zinc-950"
                    />
                  </label>
                  <label className="space-y-1 sm:col-span-2">
                    <span className="text-slate-500 dark:text-zinc-400">API Key Override (optional)</span>
                    <input
                      type="password"
                      value={draft.gateway.apiKeyOverride ?? ""}
                      onChange={(e) =>
                        setDraft({
                          ...draft,
                          gateway: {
                            ...draft.gateway,
                            apiKeyOverride: e.target.value || undefined,
                          },
                        })
                      }
                      placeholder="Auto-discovered"
                      className="w-full rounded-md border border-slate-200 bg-slate-50 px-2.5 py-1.5 font-mono dark:border-zinc-700 dark:bg-zinc-950"
                    />
                  </label>
                </>
              )}
            </div>
            <div className="flex flex-wrap gap-4 pt-1">
              {draft.gateway.mode !== "built_in" && (
                <>
                  <label className="flex items-center gap-2">
                    <input
                      type="checkbox"
                      checked={draft.gateway.autoLaunchFreellmapi}
                      onChange={(e) =>
                        setDraft({
                          ...draft,
                          gateway: {
                            ...draft.gateway,
                            autoLaunchFreellmapi: e.target.checked,
                          },
                        })
                      }
                    />
                    <span>Auto-launch FreeLLMAPI</span>
                  </label>
                  <label className="flex items-center gap-2">
                    <input
                      type="checkbox"
                      checked={draft.gateway.autoEnableMcp}
                      onChange={(e) =>
                        setDraft({
                          ...draft,
                          gateway: { ...draft.gateway, autoEnableMcp: e.target.checked },
                        })
                      }
                    />
                    <span>Auto-enable Gateway MCP</span>
                  </label>
                </>
              )}
              <label className="flex items-center gap-2">
                <input
                  type="checkbox"
                  checked={draft.gateway.enableCompressionHeader}
                  onChange={(e) =>
                    setDraft({
                      ...draft,
                      gateway: {
                        ...draft.gateway,
                        enableCompressionHeader: e.target.checked,
                      },
                    })
                  }
                />
                <span>Enable prompt compression</span>
              </label>
              <label className="flex items-center gap-2">
                <input
                  type="checkbox"
                  checked={draft.gateway.exposeCcDiscoveryAliases}
                  onChange={(e) =>
                    setDraft({
                      ...draft,
                      gateway: {
                        ...draft.gateway,
                        exposeCcDiscoveryAliases: e.target.checked,
                      },
                    })
                  }
                />
                <span>Expose Claude discovery aliases</span>
              </label>
            </div>
          </section>

          {/* Claude CLI Diagnostics */}
          <section className="space-y-2 border-t border-slate-200 pt-4 dark:border-zinc-800">
            <div className="flex items-center justify-between">
              <h3 className="flex items-center gap-1.5 text-[11px] font-semibold uppercase tracking-wider text-violet-400">
                <Terminal className="h-3.5 w-3.5" />
                <span>Claude Code CLI Probe</span>
              </h3>
              <button
                type="button"
                onClick={() => void onProbeCli()}
                className="rounded border border-slate-300 px-2 py-0.5 text-[10.5px] hover:border-amber-500/50 dark:border-zinc-700"
              >
                Re-probe
              </button>
            </div>
            <div className="rounded-lg border border-slate-200 bg-slate-50 p-3 font-mono text-[11px] dark:border-zinc-800 dark:bg-zinc-950">
              <div className="flex items-center gap-2">
                {cliInfo?.found ? (
                  <CheckCircle2 className="h-3.5 w-3.5 text-emerald-400" />
                ) : (
                  <XCircle className="h-3.5 w-3.5 text-rose-400" />
                )}
                <span>{cliInfo?.found ? cliInfo.path : "Claude CLI binary not detected"}</span>
              </div>
              {cliInfo?.version && (
                <div className="mt-1 text-slate-500">version: {cliInfo.version}</div>
              )}
              <div className="mt-1 text-slate-500">
                ~/.claude/settings.json:{" "}
                {cliInfo?.settingsConfigured
                  ? `configured (${cliInfo.configuredBaseUrl || "default"})`
                  : "not configured"}
              </div>
            </div>
          </section>
        </div>

        {saveError && (
          <div className="border-t border-rose-500/30 bg-rose-500/10 px-5 py-2 text-xs text-rose-600 dark:text-rose-300">
            Failed to save settings: {saveError}
          </div>
        )}

        <div className="flex items-center justify-between gap-2 border-t border-slate-200 bg-slate-50 px-5 py-3 dark:border-zinc-800 dark:bg-zinc-950/60">
          <span className="font-mono text-[10.5px] text-slate-400 dark:text-zinc-500">
            AetherForge v0.1.0 · MIT License
          </span>
          <div className="flex items-center gap-2">
            <button
              type="button"
              onClick={onClose}
              className="rounded-md border border-slate-300 px-3 py-1.5 text-xs font-medium text-slate-600 hover:bg-slate-100 dark:border-zinc-700 dark:text-zinc-300 dark:hover:bg-zinc-800"
            >
              Cancel
            </button>
            <button
              type="submit"
              disabled={saving}
              className="af-btn-accent inline-flex items-center gap-1.5 rounded-md px-4 py-1.5 text-xs font-semibold disabled:opacity-50"
            >
              <Save className="h-3.5 w-3.5" />
              <span>{saving ? "Saving…" : "Save Settings"}</span>
            </button>
          </div>
        </div>
      </form>
    </div>
  );
}
