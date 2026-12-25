import { useCallback, useEffect, useState } from "react";
import { Plus, Shield, Trash2, Webhook, Zap } from "lucide-react";
import type {
  HookEvent,
  HookMatcher,
  PermissionRule,
  PermissionRuleAction,
} from "../../types/ipc";
import type { HookLogEntry } from "../../types/ui";
import { randomId } from "../../lib/format";
import { ipc } from "../../lib/ipc";
import { useConfirmDelete } from "../ConfirmDeleteModal";

const HOOK_EVENTS: HookEvent[] = [
  "PreToolUse",
  "PostToolUse",
  "Notification",
  "Stop",
  "SubagentStop",
  "UserPromptSubmit",
  "PreCompact",
  "SessionStart",
];

interface HooksRulesPanelProps {
  hookLogs: HookLogEntry[];
  onNotify: (kind: "success" | "error" | "info" | "warning", title: string, detail?: string) => void;
}

export function HooksRulesPanel({ hookLogs, onNotify }: HooksRulesPanelProps) {
  const confirmDelete = useConfirmDelete();
  const [rules, setRules] = useState<PermissionRule[]>([]);
  const [hooks, setHooks] = useState<HookMatcher[]>([]);
  const [ruleFilter, setRuleFilter] = useState<PermissionRuleAction | "all">("all");

  // New rule form
  const [showRuleForm, setShowRuleForm] = useState(false);
  const [toolPattern, setToolPattern] = useState("");
  const [argPattern, setArgPattern] = useState("");
  const [ruleAction, setRuleAction] = useState<PermissionRuleAction>("allow");
  const [ruleScope, setRuleScope] = useState("user");

  // New hook form
  const [showHookForm, setShowHookForm] = useState(false);
  const [hookEvent, setHookEvent] = useState<HookEvent>("PreToolUse");
  const [hookMatcher, setHookMatcher] = useState("");
  const [hookCommand, setHookCommand] = useState("");
  const [hookTimeout, setHookTimeout] = useState(5000);

  const load = useCallback(async () => {
    try {
      const [r, h] = await Promise.all([ipc.listPermissionRules(), ipc.listHooks()]);
      setRules(r);
      setHooks(h);
    } catch {
      // ignore in preview
    }
  }, []);

  useEffect(() => {
    void load();
  }, [load]);

  const handleSaveRule = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!toolPattern.trim()) return;
    const rule: PermissionRule = {
      id: randomId("rule"),
      toolPattern: toolPattern.trim(),
      argumentPattern: argPattern.trim() || undefined,
      action: ruleAction,
      scope: ruleScope,
      createdAt: new Date().toISOString(),
    };
    try {
      const saved = await ipc.upsertPermissionRule(rule);
      setRules((prev) => [...prev, saved]);
      setToolPattern("");
      setArgPattern("");
      setShowRuleForm(false);
      onNotify("success", `Saved ${saved.action} rule for ${saved.toolPattern}`);
    } catch (err) {
      onNotify("error", "Failed to save rule", String(err));
    }
  };

  const handleDeleteRule = async (r: PermissionRule) => {
    const confirmed = await confirmDelete({
      title: "Delete permission rule?",
      itemName: `${r.action}: ${r.toolPattern}`,
    });
    if (!confirmed) return;
    try {
      await ipc.deletePermissionRule(r.id);
      setRules((prev) => prev.filter((x) => x.id !== r.id));
    } catch (err) {
      onNotify("error", "Delete rule failed", String(err));
    }
  };

  const handleSaveHook = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!hookCommand.trim()) return;
    const matcher: HookMatcher = {
      id: randomId("hook"),
      event: hookEvent,
      matcher: hookMatcher.trim() || undefined,
      hooks: [{ type: "command", command: hookCommand.trim(), timeoutMs: hookTimeout }],
      enabled: true,
    };
    try {
      const saved = await ipc.upsertHook(matcher);
      setHooks((prev) => [...prev, saved]);
      setHookMatcher("");
      setHookCommand("");
      setShowHookForm(false);
      onNotify("success", `Saved ${saved.event} hook`);
    } catch (err) {
      onNotify("error", "Failed to save hook", String(err));
    }
  };

  const handleToggleHook = async (h: HookMatcher) => {
    try {
      const updated = await ipc.upsertHook({ ...h, enabled: !h.enabled });
      setHooks((prev) => prev.map((x) => (x.id === updated.id ? updated : x)));
    } catch (err) {
      onNotify("error", "Failed to update hook", String(err));
    }
  };

  const handleDeleteHook = async (h: HookMatcher) => {
    const confirmed = await confirmDelete({
      title: "Delete hook?",
      itemName: `${h.event}${h.matcher ? ` (${h.matcher})` : ""}`,
    });
    if (!confirmed) return;
    try {
      await ipc.deleteHook(h.id);
      setHooks((prev) => prev.filter((x) => x.id !== h.id));
    } catch (err) {
      onNotify("error", "Delete hook failed", String(err));
    }
  };

  const visibleRules =
    ruleFilter === "all" ? rules : rules.filter((r) => r.action === ruleFilter);

  return (
    <div className="h-full space-y-4 overflow-y-auto p-3 text-xs">
      {/* Permission Rules */}
      <section className="space-y-2">
        <div className="flex items-center justify-between">
          <span className="flex items-center gap-1.5 text-[10.5px] font-semibold uppercase tracking-wider text-slate-500 dark:text-zinc-400">
            <Shield className="h-3.5 w-3.5 text-emerald-400" />
            <span>Permission Rules ({rules.length})</span>
          </span>
          <button
            type="button"
            onClick={() => setShowRuleForm((v) => !v)}
            className="inline-flex items-center gap-1 rounded bg-emerald-500/20 px-1.5 py-0.5 text-[10px] font-medium text-emerald-600 dark:text-emerald-300"
          >
            <Plus className="h-3 w-3" />
            <span>Rule</span>
          </button>
        </div>

        <div className="flex gap-1">
          {(["all", "allow", "ask", "deny"] as const).map((f) => (
            <button
              key={f}
              type="button"
              onClick={() => setRuleFilter(f)}
              className={`rounded px-2 py-0.5 text-[10px] capitalize ${
                ruleFilter === f
                  ? "bg-amber-500/20 font-medium text-amber-600 dark:text-amber-300"
                  : "bg-slate-100 text-slate-500 dark:bg-zinc-900 dark:text-zinc-400"
              }`}
            >
              {f}
            </button>
          ))}
        </div>

        {showRuleForm && (
          <form
            onSubmit={handleSaveRule}
            className="space-y-1.5 rounded-lg border border-slate-200 bg-white p-2.5 dark:border-zinc-700 dark:bg-zinc-900"
          >
            <input
              type="text"
              value={toolPattern}
              onChange={(e) => setToolPattern(e.target.value)}
              placeholder="Tool pattern (e.g. Bash, Edit, Read)"
              className="w-full rounded border border-slate-200 bg-slate-50 px-2 py-1 font-mono text-[10.5px] dark:border-zinc-700 dark:bg-zinc-950"
            />
            <input
              type="text"
              value={argPattern}
              onChange={(e) => setArgPattern(e.target.value)}
              placeholder="Arg glob/regex (optional, e.g. cargo *)"
              className="w-full rounded border border-slate-200 bg-slate-50 px-2 py-1 font-mono text-[10.5px] dark:border-zinc-700 dark:bg-zinc-950"
            />
            <div className="flex gap-1.5">
              <select
                value={ruleAction}
                onChange={(e) => setRuleAction(e.target.value as PermissionRuleAction)}
                className="flex-1 rounded border border-slate-200 bg-slate-50 px-2 py-1 text-[10.5px] dark:border-zinc-700 dark:bg-zinc-950"
              >
                <option value="allow">allow</option>
                <option value="ask">ask</option>
                <option value="deny">deny</option>
              </select>
              <select
                value={ruleScope}
                onChange={(e) => setRuleScope(e.target.value)}
                className="flex-1 rounded border border-slate-200 bg-slate-50 px-2 py-1 text-[10.5px] dark:border-zinc-700 dark:bg-zinc-950"
              >
                <option value="user">user</option>
                <option value="workspace">workspace</option>
              </select>
              <button
                type="submit"
                disabled={!toolPattern.trim()}
                className="rounded bg-amber-500 px-3 py-1 text-[10.5px] font-semibold text-zinc-950 disabled:opacity-40"
              >
                Add
              </button>
            </div>
          </form>
        )}

        {visibleRules.length === 0 ? (
          <p className="rounded border border-dashed border-slate-300 px-2.5 py-2 text-[11px] text-slate-400 dark:border-zinc-800 dark:text-zinc-500">
            No {ruleFilter === "all" ? "" : `${ruleFilter} `}rules configured.
          </p>
        ) : (
          <div className="space-y-1">
            {visibleRules.map((r) => (
              <div
                key={r.id}
                className="flex items-center justify-between gap-2 rounded-md border border-slate-200 bg-white px-2.5 py-1.5 dark:border-zinc-800 dark:bg-zinc-900/60"
              >
                <div className="min-w-0 flex-1">
                  <div className="flex items-center gap-1.5">
                    <span
                      className={`rounded px-1 py-0.5 font-mono text-[9px] font-bold uppercase ${
                        r.action === "allow"
                          ? "bg-emerald-500/15 text-emerald-500"
                          : r.action === "deny"
                            ? "bg-rose-500/15 text-rose-400"
                            : "bg-amber-500/15 text-amber-400"
                      }`}
                    >
                      {r.action}
                    </span>
                    <span className="truncate font-mono text-[11px] font-medium">
                      {r.toolPattern}
                    </span>
                  </div>
                  {r.argumentPattern && (
                    <div className="truncate font-mono text-[9.5px] text-slate-400">
                      arg: {r.argumentPattern}
                    </div>
                  )}
                </div>
                <button
                  type="button"
                  onClick={() => void handleDeleteRule(r)}
                  className="rounded p-1 text-slate-400 hover:text-rose-400"
                >
                  <Trash2 className="h-3 w-3" />
                </button>
              </div>
            ))}
          </div>
        )}
      </section>

      {/* Hooks */}
      <section className="space-y-2 border-t border-slate-200 pt-3 dark:border-zinc-800">
        <div className="flex items-center justify-between">
          <span className="flex items-center gap-1.5 text-[10.5px] font-semibold uppercase tracking-wider text-slate-500 dark:text-zinc-400">
            <Webhook className="h-3.5 w-3.5 text-amber-400" />
            <span>Lifecycle Hooks ({hooks.length})</span>
          </span>
          <button
            type="button"
            onClick={() => setShowHookForm((v) => !v)}
            className="inline-flex items-center gap-1 rounded bg-amber-500/20 px-1.5 py-0.5 text-[10px] font-medium text-amber-600 dark:text-amber-300"
          >
            <Plus className="h-3 w-3" />
            <span>Hook</span>
          </button>
        </div>

        {showHookForm && (
          <form
            onSubmit={handleSaveHook}
            className="space-y-1.5 rounded-lg border border-slate-200 bg-white p-2.5 dark:border-zinc-700 dark:bg-zinc-900"
          >
            <select
              value={hookEvent}
              onChange={(e) => setHookEvent(e.target.value as HookEvent)}
              className="w-full rounded border border-slate-200 bg-slate-50 px-2 py-1 text-[10.5px] dark:border-zinc-700 dark:bg-zinc-950"
            >
              {HOOK_EVENTS.map((ev) => (
                <option key={ev} value={ev}>
                  {ev}
                </option>
              ))}
            </select>
            <input
              type="text"
              value={hookMatcher}
              onChange={(e) => setHookMatcher(e.target.value)}
              placeholder="Tool matcher regex (optional, e.g. Edit|Write)"
              className="w-full rounded border border-slate-200 bg-slate-50 px-2 py-1 font-mono text-[10.5px] dark:border-zinc-700 dark:bg-zinc-950"
            />
            <input
              type="text"
              value={hookCommand}
              onChange={(e) => setHookCommand(e.target.value)}
              placeholder="Shell command to execute"
              className="w-full rounded border border-slate-200 bg-slate-50 px-2 py-1 font-mono text-[10.5px] dark:border-zinc-700 dark:bg-zinc-950"
            />
            <div className="flex items-center gap-2">
              <input
                type="number"
                value={hookTimeout}
                onChange={(e) => setHookTimeout(Number(e.target.value) || 5000)}
                className="w-24 rounded border border-slate-200 bg-slate-50 px-2 py-1 font-mono text-[10.5px] dark:border-zinc-700 dark:bg-zinc-950"
              />
              <span className="text-[10px] text-slate-400">ms timeout</span>
              <button
                type="submit"
                disabled={!hookCommand.trim()}
                className="ml-auto rounded bg-amber-500 px-3 py-1 text-[10.5px] font-semibold text-zinc-950 disabled:opacity-40"
              >
                Save
              </button>
            </div>
          </form>
        )}

        {hooks.length === 0 ? (
          <p className="rounded border border-dashed border-slate-300 px-2.5 py-2 text-[11px] text-slate-400 dark:border-zinc-800 dark:text-zinc-500">
            No lifecycle hooks configured.
          </p>
        ) : (
          <div className="space-y-1.5">
            {hooks.map((h) => (
              <div
                key={h.id}
                className="space-y-1 rounded-md border border-slate-200 bg-white p-2 dark:border-zinc-800 dark:bg-zinc-900/60"
              >
                <div className="flex items-center justify-between gap-2">
                  <div className="flex min-w-0 items-center gap-1.5">
                    <span className="rounded bg-violet-500/15 px-1.5 py-0.5 font-mono text-[9.5px] font-medium text-violet-500">
                      {h.event}
                    </span>
                    {h.matcher && (
                      <span className="truncate font-mono text-[10px] text-slate-400">
                        /{h.matcher}/
                      </span>
                    )}
                  </div>
                  <div className="flex shrink-0 items-center gap-1">
                    <button
                      type="button"
                      onClick={() => void handleToggleHook(h)}
                      className={`rounded-full px-1.5 py-0.5 text-[9px] font-semibold ${
                        h.enabled
                          ? "bg-emerald-500/15 text-emerald-500"
                          : "bg-zinc-700 text-zinc-400"
                      }`}
                    >
                      {h.enabled ? "ON" : "OFF"}
                    </button>
                    <button
                      type="button"
                      onClick={() => void handleDeleteHook(h)}
                      className="rounded p-0.5 text-slate-400 hover:text-rose-400"
                    >
                      <Trash2 className="h-3 w-3" />
                    </button>
                  </div>
                </div>
                {h.hooks.map((hh, idx) => (
                  <div
                    key={idx}
                    className="truncate rounded bg-slate-50 px-1.5 py-0.5 font-mono text-[10px] text-slate-600 dark:bg-zinc-950 dark:text-zinc-400"
                  >
                    $ {hh.command}
                  </div>
                ))}
              </div>
            ))}
          </div>
        )}
      </section>

      {/* Live Hook Execution History */}
      {hookLogs.length > 0 && (
        <section className="space-y-1.5 border-t border-slate-200 pt-3 dark:border-zinc-800">
          <div className="flex items-center gap-1.5 text-[10.5px] font-semibold uppercase tracking-wider text-slate-500 dark:text-zinc-400">
            <Zap className="h-3.5 w-3.5 text-sky-400" />
            <span>Recent Executions</span>
          </div>
          <div className="space-y-1">
            {[...hookLogs].reverse().slice(0, 12).map((hl) => (
              <div
                key={hl.id}
                className="rounded border border-slate-200 bg-white px-2 py-1 font-mono text-[10px] dark:border-zinc-800 dark:bg-zinc-950"
              >
                <div className="flex items-center justify-between">
                  <span className="font-semibold text-amber-500">{hl.result.event}</span>
                  <span className={hl.result.blocked ? "text-rose-400" : "text-emerald-400"}>
                    exit {hl.result.exitCode} · {hl.result.durationMs}ms
                  </span>
                </div>
                <div className="truncate text-slate-400">{hl.result.command}</div>
              </div>
            ))}
          </div>
        </section>
      )}
    </div>
  );
}
