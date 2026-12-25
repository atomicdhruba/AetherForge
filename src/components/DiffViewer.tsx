import { useMemo, useState } from "react";
import { Check, Columns2, Copy, Rows2 } from "lucide-react";
import type { DiffLine, FileDiff } from "../types/ipc";
import type { DiffViewMode } from "../types/ui";
import { copyToClipboard, parseUnifiedDiff } from "../lib/format";

interface DiffViewerProps {
  diff?: FileDiff;
  unifiedText?: string;
  filePath?: string;
  defaultMode?: DiffViewMode;
  maxHeightClass?: string;
  compact?: boolean;
}

interface SplitRow {
  left?: DiffLine;
  right?: DiffLine;
}

function buildSplitRows(lines: DiffLine[]): SplitRow[] {
  const rows: SplitRow[] = [];
  let i = 0;
  while (i < lines.length) {
    const line = lines[i];
    if (line.kind === "context") {
      rows.push({ left: line, right: line });
      i++;
    } else if (line.kind === "removed") {
      const removed: DiffLine[] = [];
      const added: DiffLine[] = [];
      while (i < lines.length && lines[i].kind === "removed") {
        removed.push(lines[i]);
        i++;
      }
      while (i < lines.length && lines[i].kind === "added") {
        added.push(lines[i]);
        i++;
      }
      const max = Math.max(removed.length, added.length);
      for (let k = 0; k < max; k++) {
        rows.push({ left: removed[k], right: added[k] });
      }
    } else {
      rows.push({ right: line });
      i++;
    }
  }
  return rows;
}

export function DiffViewer({
  diff: propDiff,
  unifiedText,
  filePath,
  defaultMode = "unified",
  maxHeightClass = "max-h-96",
  compact = false,
}: DiffViewerProps) {
  const [mode, setMode] = useState<DiffViewMode>(defaultMode);
  const [copied, setCopied] = useState(false);

  const diff = useMemo(() => {
    if (propDiff && propDiff.hunks.length > 0) return propDiff;
    if (propDiff?.unified) return parseUnifiedDiff(propDiff.unified, propDiff.path || filePath);
    if (unifiedText) return parseUnifiedDiff(unifiedText, filePath);
    return propDiff ?? null;
  }, [propDiff, unifiedText, filePath]);

  if (!diff || (diff.hunks.length === 0 && !diff.unified)) {
    return (
      <div className="rounded border border-slate-200 bg-slate-50 px-3 py-2 text-xs text-slate-500 dark:border-zinc-800 dark:bg-zinc-900/50 dark:text-zinc-500">
        No textual diff available.
      </div>
    );
  }

  const handleCopy = async () => {
    const ok = await copyToClipboard(diff.unified || "");
    if (ok) {
      setCopied(true);
      setTimeout(() => setCopied(false), 1500);
    }
  };

  return (
    <div className="overflow-hidden rounded-lg border border-slate-200 bg-white text-xs dark:border-zinc-800 dark:bg-zinc-950">
      <div className="flex items-center justify-between gap-2 border-b border-slate-200 bg-slate-100/90 px-2.5 py-1.5 dark:border-zinc-800 dark:bg-zinc-900/80">
        <div className="flex min-w-0 items-center gap-2">
          <span
            className="truncate font-mono text-[11px] font-medium text-slate-800 dark:text-zinc-200"
            title={diff.path}
          >
            {diff.path || filePath || "diff"}
          </span>
          {diff.isNew && (
            <span className="rounded bg-emerald-500/15 px-1.5 py-0.5 text-[9.5px] font-medium text-emerald-600 dark:text-emerald-400">
              new
            </span>
          )}
          {diff.isDeleted && (
            <span className="rounded bg-rose-500/15 px-1.5 py-0.5 text-[9.5px] font-medium text-rose-600 dark:text-rose-400">
              deleted
            </span>
          )}
          <span className="font-mono text-[10px] tabular-nums text-emerald-600 dark:text-emerald-400">
            +{diff.additions}
          </span>
          <span className="font-mono text-[10px] tabular-nums text-rose-600 dark:text-rose-400">
            -{diff.deletions}
          </span>
        </div>

        <div className="flex shrink-0 items-center gap-1">
          {!compact && (
            <div className="inline-flex overflow-hidden rounded border border-slate-300 dark:border-zinc-700">
              <button
                type="button"
                onClick={() => setMode("unified")}
                className={`inline-flex items-center gap-1 px-1.5 py-0.5 text-[10px] transition ${
                  mode === "unified"
                    ? "bg-amber-500/20 text-amber-700 dark:text-amber-300"
                    : "text-slate-500 hover:bg-slate-200 dark:text-zinc-400 dark:hover:bg-zinc-800"
                }`}
                title="Unified diff"
              >
                <Rows2 className="h-3 w-3" />
                <span>Uni</span>
              </button>
              <button
                type="button"
                onClick={() => setMode("split")}
                className={`inline-flex items-center gap-1 border-l border-slate-300 px-1.5 py-0.5 text-[10px] transition dark:border-zinc-700 ${
                  mode === "split"
                    ? "bg-amber-500/20 text-amber-700 dark:text-amber-300"
                    : "text-slate-500 hover:bg-slate-200 dark:text-zinc-400 dark:hover:bg-zinc-800"
                }`}
                title="Side-by-side diff"
              >
                <Columns2 className="h-3 w-3" />
                <span>Split</span>
              </button>
            </div>
          )}
          <button
            type="button"
            onClick={handleCopy}
            className="rounded p-1 text-slate-500 hover:bg-slate-200 hover:text-slate-900 dark:text-zinc-400 dark:hover:bg-zinc-800 dark:hover:text-zinc-100"
            title="Copy patch"
          >
            {copied ? (
              <Check className="h-3 w-3 text-emerald-400" />
            ) : (
              <Copy className="h-3 w-3" />
            )}
          </button>
        </div>
      </div>

      <div className={`overflow-auto font-mono text-[11.5px] leading-[1.45] ${maxHeightClass}`}>
        {diff.hunks.length === 0 ? (
          <pre className="p-2.5 text-slate-600 dark:text-zinc-300">{diff.unified}</pre>
        ) : mode === "unified" ? (
          <table className="w-full border-collapse">
            <tbody>
              {diff.hunks.map((hunk, hi) => (
                <HunkUnifiedRows key={hi} hunk={hunk} />
              ))}
            </tbody>
          </table>
        ) : (
          <table className="w-full border-collapse table-fixed">
            <tbody>
              {diff.hunks.map((hunk, hi) => {
                const splitRows = buildSplitRows(hunk.lines);
                return (
                  <HunkSplitRows key={hi} header={hunk.header} rows={splitRows} />
                );
              })}
            </tbody>
          </table>
        )}
      </div>
    </div>
  );
}

function HunkUnifiedRows({ hunk }: { hunk: FileDiff["hunks"][number] }) {
  return (
    <>
      <tr className="bg-sky-500/10 text-sky-700 dark:bg-sky-500/10 dark:text-sky-300">
        <td colSpan={4} className="px-2.5 py-0.5 text-[10.5px] select-none">
          {hunk.header}
        </td>
      </tr>
      {hunk.lines.map((line, li) => {
        const bg =
          line.kind === "added"
            ? "bg-emerald-500/12 text-emerald-900 dark:bg-emerald-500/14 dark:text-emerald-200"
            : line.kind === "removed"
              ? "bg-rose-500/12 text-rose-900 dark:bg-rose-500/14 dark:text-rose-200"
              : "text-slate-700 dark:text-zinc-300";
        const marker = line.kind === "added" ? "+" : line.kind === "removed" ? "-" : " ";
        const markerColor =
          line.kind === "added"
            ? "text-emerald-600 dark:text-emerald-400"
            : line.kind === "removed"
              ? "text-rose-600 dark:text-rose-400"
              : "text-slate-400 dark:text-zinc-600";
        return (
          <tr key={li} className={bg}>
            <td className="w-9 select-none pr-1.5 text-right text-[10px] text-slate-400 dark:text-zinc-600">
              {line.oldLine ?? ""}
            </td>
            <td className="w-9 select-none border-r border-slate-200 pr-1.5 text-right text-[10px] text-slate-400 dark:border-zinc-800/70 dark:text-zinc-600">
              {line.newLine ?? ""}
            </td>
            <td className={`w-4 select-none text-center ${markerColor}`}>{marker}</td>
            <td className="whitespace-pre pr-3">{line.content}</td>
          </tr>
        );
      })}
    </>
  );
}

function HunkSplitRows({
  header,
  rows,
}: {
  header: string;
  rows: SplitRow[];
}) {
  return (
    <>
      <tr className="bg-sky-500/10 text-sky-700 dark:text-sky-300">
        <td colSpan={4} className="px-2.5 py-0.5 text-[10.5px] select-none">
          {header}
        </td>
      </tr>
      {rows.map((row, ri) => (
        <tr key={ri}>
          <td
            className={`w-9 select-none pr-1.5 text-right text-[10px] text-slate-400 dark:text-zinc-600 ${
              row.left?.kind === "removed" ? "bg-rose-500/15" : ""
            }`}
          >
            {row.left?.oldLine ?? ""}
          </td>
          <td
            className={`w-1/2 overflow-hidden whitespace-pre border-r border-slate-200 px-2 dark:border-zinc-800 ${
              row.left?.kind === "removed"
                ? "bg-rose-500/12 text-rose-900 dark:text-rose-200"
                : "text-slate-700 dark:text-zinc-300"
            }`}
          >
            {row.left?.content ?? ""}
          </td>
          <td
            className={`w-9 select-none pr-1.5 text-right text-[10px] text-slate-400 dark:text-zinc-600 ${
              row.right?.kind === "added" ? "bg-emerald-500/15" : ""
            }`}
          >
            {row.right?.newLine ?? ""}
          </td>
          <td
            className={`w-1/2 overflow-hidden whitespace-pre px-2 ${
              row.right?.kind === "added"
                ? "bg-emerald-500/12 text-emerald-900 dark:text-emerald-200"
                : "text-slate-700 dark:text-zinc-300"
            }`}
          >
            {row.right?.content ?? ""}
          </td>
        </tr>
      ))}
    </>
  );
}
