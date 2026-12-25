import { useEffect, useRef, useState } from "react";
import { Terminal as XTerm } from "@xterm/xterm";
import { FitAddon } from "@xterm/addon-fit";
import {
  ChevronDown,
  Eraser,
  Maximize2,
  Minimize2,
  Plus,
  TerminalSquare,
  X,
} from "lucide-react";
import type { PtySessionInfo, ThemePreset } from "../types/ipc";
import { getThemeMeta } from "../lib/themes";
import {
  ipc,
  isTauriRuntime,
  listenPtyExit,
  listenPtyOutput,
} from "../lib/ipc";

interface BottomTerminalProps {
  workspacePath: string;
  isOpen: boolean;
  isMaximized: boolean;
  onToggleMaximize: () => void;
  onClose: () => void;
  theme: "dark" | "light";
  themePreset?: ThemePreset;
  onError: (msg: string) => void;
}

const SHELL_PRESETS: { label: string; shell: string; title: string }[] = [
  { label: "PowerShell", shell: "powershell.exe", title: "PowerShell" },
  { label: "Claude CLI", shell: "claude", title: "Claude CLI" },
  { label: "fcc-claude", shell: "fcc-claude", title: "fcc-claude" },
  { label: "Command Prompt", shell: "cmd.exe", title: "cmd" },
];

export function BottomTerminal({
  workspacePath,
  isOpen,
  isMaximized,
  onToggleMaximize,
  onClose,
  theme,
  themePreset,
  onError,
}: BottomTerminalProps) {
  const activeMeta = themePreset ? getThemeMeta(themePreset) : null;
  const [tabs, setTabs] = useState<PtySessionInfo[]>([]);
  const [activeId, setActiveId] = useState<string | null>(null);
  const [menuOpen, setMenuOpen] = useState(false);

  const containerRef = useRef<HTMLDivElement>(null);
  const termMapRef = useRef<Map<string, { term: XTerm; fit: FitAddon; el: HTMLDivElement }>>(
    new Map(),
  );
  const menuRef = useRef<HTMLDivElement>(null);

  // Hydrate existing PTYs when opened
  useEffect(() => {
    if (!isOpen) return;
    let mounted = true;
    void (async () => {
      try {
        const list = await ipc.ptyList();
        if (!mounted) return;
        if (list.length > 0) {
          setTabs(list);
          setActiveId((prev) => prev || list[0].id);
        }
      } catch {
        // ignore if empty
      }
    })();
    return () => {
      mounted = false;
    };
  }, [isOpen]);

  // Subscribe to PTY output & exit events
  useEffect(() => {
    let unsubOut: (() => void) | undefined;
    let unsubExit: (() => void) | undefined;
    let active = true;

    void (async () => {
      unsubOut = await listenPtyOutput((ev) => {
        if (!active) return;
        termMapRef.current.get(ev.id)?.term.write(ev.data);
      });
      unsubExit = await listenPtyExit((ev) => {
        if (!active) return;
        const entry = termMapRef.current.get(ev.id);
        entry?.term.writeln(
          `\r\n\x1b[90m[process exited${ev.exitCode !== undefined ? ` with code ${ev.exitCode}` : ""}]\x1b[0m`,
        );
        setTabs((prev) =>
          prev.map((t) => (t.id === ev.id ? { ...t, alive: false } : t)),
        );
      });
    })();

    return () => {
      active = false;
      unsubOut?.();
      unsubExit?.();
    };
  }, []);

  // Click outside new-tab dropdown
  useEffect(() => {
    const close = (e: MouseEvent) => {
      if (menuRef.current && !menuRef.current.contains(e.target as Node)) {
        setMenuOpen(false);
      }
    };
    document.addEventListener("mousedown", close);
    return () => document.removeEventListener("mousedown", close);
  }, []);

  const ensureXTerm = (tab: PtySessionInfo) => {
    if (termMapRef.current.has(tab.id)) return termMapRef.current.get(tab.id)!;
    const el = document.createElement("div");
    el.style.width = "100%";
    el.style.height = "100%";
    el.style.display = "none";

    const term = new XTerm({
      cursorBlink: true,
      fontSize: 12.5,
      fontFamily:
        '"JetBrains Mono", "Cascadia Code", "Fira Code", Consolas, monospace',
      theme: activeMeta
        ? {
            background: activeMeta.canvas,
            foreground: activeMeta.text,
            cursor: activeMeta.xtermCursor,
            selectionBackground: activeMeta.accentSoft,
          }
        : theme === "dark"
          ? {
              background: "#09090b",
              foreground: "#e4e4e7",
              cursor: "#f59e0b",
              selectionBackground: "rgba(245, 158, 11, 0.25)",
            }
          : {
              background: "#ffffff",
              foreground: "#0f172a",
              cursor: "#d97706",
              selectionBackground: "rgba(245, 158, 11, 0.25)",
            },
    });
    const fit = new FitAddon();
    term.loadAddon(fit);

    term.onData((data) => {
      if (isTauriRuntime()) {
        void ipc.ptyWrite({ id: tab.id, data }).catch(() => {});
      } else {
        // Local echo in browser preview
        term.write(data === "\r" ? "\r\n" : data);
      }
    });

    if (containerRef.current) {
      containerRef.current.appendChild(el);
      term.open(el);
    }

    if (!isTauriRuntime()) {
      term.writeln(
        "\x1b[33m[Browser preview mode]\x1b[0m Launch via Tauri (`npm run tauri dev`) for live Windows ConPTY sessions.",
      );
    }

    const record = { term, fit, el };
    termMapRef.current.set(tab.id, record);
    return record;
  };

  // Switch visible xterm instance & resize observer
  useEffect(() => {
    if (!isOpen || !containerRef.current) return;

    for (const [id, rec] of termMapRef.current.entries()) {
      rec.el.style.display = id === activeId ? "block" : "none";
    }

    const activeTab = tabs.find((t) => t.id === activeId);
    if (!activeTab) return;

    const rec = ensureXTerm(activeTab);
    rec.el.style.display = "block";
    if (!rec.el.parentElement) {
      containerRef.current.appendChild(rec.el);
      rec.term.open(rec.el);
    }

    const doFit = () => {
      try {
        rec.fit.fit();
        if (isTauriRuntime() && activeTab.alive) {
          void ipc
            .ptyResize({
              id: activeTab.id,
              cols: rec.term.cols,
              rows: rec.term.rows,
            })
            .catch(() => {});
        }
      } catch {
        // ignore fit before layout
      }
    };

    const raf = requestAnimationFrame(doFit);
    const ro = new ResizeObserver(doFit);
    ro.observe(containerRef.current);

    return () => {
      cancelAnimationFrame(raf);
      ro.disconnect();
    };
  }, [activeId, tabs, isOpen, isMaximized, theme]);

  // Update theme colors on existing terminals
  useEffect(() => {
    const xTheme = activeMeta
      ? {
          background: activeMeta.canvas,
          foreground: activeMeta.text,
          cursor: activeMeta.xtermCursor,
          selectionBackground: activeMeta.accentSoft,
        }
      : theme === "dark"
        ? {
            background: "#09090b",
            foreground: "#e4e4e7",
            cursor: "#f59e0b",
          }
        : {
            background: "#ffffff",
            foreground: "#0f172a",
            cursor: "#d97706",
          };
    for (const rec of termMapRef.current.values()) {
      rec.term.options.theme = xTheme;
    }
  }, [theme, activeMeta]);

  // Cleanup on unmount
  useEffect(() => {
    return () => {
      for (const rec of termMapRef.current.values()) {
        rec.term.dispose();
        rec.el.remove();
      }
      termMapRef.current.clear();
    };
  }, []);

  const handleSpawn = async (preset = SHELL_PRESETS[0]) => {
    setMenuOpen(false);
    try {
      const info = await ipc.ptyCreate({
        title: preset.title,
        shell: preset.shell,
        cwd: workspacePath || ".",
        cols: 110,
        rows: 24,
      });
      setTabs((prev) => [...prev, info]);
      setActiveId(info.id);
    } catch (err) {
      onError(`Failed to spawn terminal (${preset.title}): ${String(err)}`);
    }
  };

  const handleKill = async (id: string) => {
    try {
      await ipc.ptyKill(id);
    } catch {
      // ignore if already exited
    }
    const rec = termMapRef.current.get(id);
    if (rec) {
      rec.term.dispose();
      rec.el.remove();
      termMapRef.current.delete(id);
    }
    setTabs((prev) => {
      const next = prev.filter((t) => t.id !== id);
      if (activeId === id) {
        setActiveId(next[next.length - 1]?.id ?? null);
      }
      return next;
    });
  };

  const handleClear = () => {
    if (!activeId) return;
    termMapRef.current.get(activeId)?.term.clear();
  };

  if (!isOpen) return null;

  return (
    <div className="flex h-full flex-col border-t border-slate-200 bg-white dark:border-zinc-800 dark:bg-zinc-950">
      {/* Terminal Tab Header */}
      <div className="flex h-8 shrink-0 items-center justify-between gap-2 border-b border-slate-200 bg-slate-50 px-2 select-none dark:border-zinc-800 dark:bg-zinc-900/70">
        <div className="flex min-w-0 flex-1 items-center gap-1 overflow-x-auto">
          <span className="mr-1 flex shrink-0 items-center gap-1 text-[10.5px] font-semibold uppercase tracking-wider text-slate-500 dark:text-zinc-400">
            <TerminalSquare className="h-3.5 w-3.5 text-amber-400" />
            <span>Terminal</span>
          </span>

          {tabs.map((tab) => (
            <div
              key={tab.id}
              onClick={() => setActiveId(tab.id)}
              className={`group flex shrink-0 cursor-pointer items-center gap-1.5 rounded px-2 py-0.5 text-[11px] transition ${
                tab.id === activeId
                  ? "bg-white text-slate-900 shadow-sm ring-1 ring-slate-200 dark:bg-zinc-950 dark:text-zinc-100 dark:ring-zinc-700"
                  : "text-slate-500 hover:bg-slate-200/70 dark:text-zinc-400 dark:hover:bg-zinc-800"
              }`}
            >
              <span
                className={`h-1.5 w-1.5 rounded-full ${
                  tab.alive ? "bg-emerald-400" : "bg-zinc-500"
                }`}
              />
              <span className="font-mono">{tab.title}</span>
              <button
                type="button"
                onClick={(e) => {
                  e.stopPropagation();
                  void handleKill(tab.id);
                }}
                className="rounded p-0.5 text-slate-400 hover:bg-rose-500/20 hover:text-rose-400"
                title="Kill terminal tab"
              >
                <X className="h-2.5 w-2.5" />
              </button>
            </div>
          ))}

          {/* New Terminal Dropdown */}
          <div className="relative" ref={menuRef}>
            <div className="flex items-center">
              <button
                type="button"
                onClick={() => void handleSpawn(SHELL_PRESETS[0])}
                className="rounded-l p-1 text-slate-500 hover:bg-slate-200 hover:text-slate-900 dark:text-zinc-400 dark:hover:bg-zinc-800 dark:hover:text-zinc-100"
                title="New PowerShell tab"
              >
                <Plus className="h-3.5 w-3.5" />
              </button>
              <button
                type="button"
                onClick={() => setMenuOpen((v) => !v)}
                className="rounded-r p-0.5 text-slate-500 hover:bg-slate-200 dark:text-zinc-400 dark:hover:bg-zinc-800"
                title="Choose shell preset"
              >
                <ChevronDown className="h-3 w-3" />
              </button>
            </div>
            {menuOpen && (
              <div className="absolute bottom-full left-0 z-50 mb-1 w-44 rounded-lg border border-slate-200 bg-white p-1 shadow-xl dark:border-zinc-700 dark:bg-zinc-900">
                {SHELL_PRESETS.map((preset) => (
                  <button
                    key={preset.label}
                    type="button"
                    onClick={() => void handleSpawn(preset)}
                    className="flex w-full items-center justify-between rounded px-2 py-1 text-left text-xs hover:bg-slate-100 dark:hover:bg-zinc-800"
                  >
                    <span>{preset.label}</span>
                    <span className="font-mono text-[9.5px] text-slate-400">
                      {preset.shell}
                    </span>
                  </button>
                ))}
              </div>
            )}
          </div>
        </div>

        <div className="flex shrink-0 items-center gap-1">
          <button
            type="button"
            onClick={handleClear}
            className="rounded p-1 text-slate-400 hover:bg-slate-200 hover:text-slate-900 dark:hover:bg-zinc-800 dark:hover:text-zinc-100"
            title="Clear active terminal"
          >
            <Eraser className="h-3 w-3" />
          </button>
          <button
            type="button"
            onClick={onToggleMaximize}
            className="rounded p-1 text-slate-400 hover:bg-slate-200 hover:text-slate-900 dark:hover:bg-zinc-800 dark:hover:text-zinc-100"
            title={isMaximized ? "Restore height" : "Maximize terminal"}
          >
            {isMaximized ? (
              <Minimize2 className="h-3 w-3" />
            ) : (
              <Maximize2 className="h-3 w-3" />
            )}
          </button>
          <button
            type="button"
            onClick={onClose}
            className="rounded p-1 text-slate-400 hover:bg-slate-200 hover:text-slate-900 dark:hover:bg-zinc-800 dark:hover:text-zinc-100"
            title="Close Terminal (Ctrl+J)"
          >
            <X className="h-3.5 w-3.5" />
          </button>
        </div>
      </div>

      {/* Terminal Body */}
      <div className="relative min-h-0 flex-1 overflow-hidden">
        <div ref={containerRef} className="h-full w-full" />
        {tabs.length === 0 && (
          <div className="absolute inset-0 flex flex-col items-center justify-center gap-2 text-xs text-slate-400 dark:text-zinc-500">
            <div className="flex flex-wrap justify-center gap-2">
              {SHELL_PRESETS.map((preset) => (
                <button
                  key={preset.label}
                  type="button"
                  onClick={() => void handleSpawn(preset)}
                  className="rounded-md border border-slate-300 bg-slate-50 px-3 py-1.5 font-mono text-[11px] text-slate-700 transition hover:border-amber-500/50 hover:text-amber-500 dark:border-zinc-700 dark:bg-zinc-900 dark:text-zinc-200"
                >
                  + {preset.label}
                </button>
              ))}
            </div>
          </div>
        )}
      </div>
    </div>
  );
}
