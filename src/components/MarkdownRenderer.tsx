import React, { useMemo, useState } from "react";
import { Check, Copy, ExternalLink } from "lucide-react";
import { copyToClipboard } from "../lib/format";
import { openExternalUrl } from "../lib/ipc";

interface CodeBlockProps {
  language: string;
  code: string;
}

function CodeBlock({ language, code }: CodeBlockProps) {
  const [copied, setCopied] = useState(false);

  const handleCopy = async () => {
    const ok = await copyToClipboard(code);
    if (ok) {
      setCopied(true);
      setTimeout(() => setCopied(false), 1600);
    }
  };

  return (
    <div className="my-2.5 overflow-hidden rounded-lg border border-slate-200 bg-slate-900 dark:border-zinc-800 dark:bg-zinc-950">
      <div className="flex items-center justify-between border-b border-slate-700/60 bg-slate-800/90 px-3 py-1.5 text-[11px] dark:border-zinc-800 dark:bg-zinc-900/80">
        <span className="font-mono font-medium uppercase tracking-wider text-slate-300 dark:text-zinc-400">
          {language || "text"}
        </span>
        <button
          type="button"
          onClick={handleCopy}
          className="inline-flex items-center gap-1 rounded px-1.5 py-0.5 text-slate-300 transition hover:bg-slate-700 hover:text-white dark:text-zinc-400 dark:hover:bg-zinc-800 dark:hover:text-zinc-100"
          title="Copy code"
        >
          {copied ? (
            <>
              <Check className="h-3 w-3 text-emerald-400" />
              <span className="text-emerald-400">Copied</span>
            </>
          ) : (
            <>
              <Copy className="h-3 w-3" />
              <span>Copy</span>
            </>
          )}
        </button>
      </div>
      <pre className="overflow-x-auto p-3 text-[12.5px] leading-relaxed text-slate-100 dark:text-zinc-200">
        <code className="font-mono">{code}</code>
      </pre>
    </div>
  );
}

function renderInline(text: string, keyPrefix: string): React.ReactNode[] {
  const nodes: React.ReactNode[] = [];
  // Order matters: inline code, links, bold+italic, bold, italic, strike
  const tokenRegex =
    /(`[^`\n]+`)|(\[([^\]]+)\]\((https?:\/\/[^\s)]+)\))|(\*\*\*[^*]+\*\*\*)|(\*\*[^*]+\*\*)|(\*[^*\n]+\*)|(~~[^~]+~~)|(https?:\/\/[^\s<>()]+)/g;

  let lastIndex = 0;
  let match: RegExpExecArray | null;
  let idx = 0;

  while ((match = tokenRegex.exec(text)) !== null) {
    if (match.index > lastIndex) {
      nodes.push(text.slice(lastIndex, match.index));
    }
    const key = `${keyPrefix}-${idx++}`;
    if (match[1]) {
      nodes.push(
        <code
          key={key}
          className="rounded border border-slate-200 bg-slate-100 px-1 py-0.5 font-mono text-[0.88em] text-amber-700 dark:border-zinc-700/80 dark:bg-zinc-800/80 dark:text-amber-300"
        >
          {match[1].slice(1, -1)}
        </code>,
      );
    } else if (match[2] && match[3] && match[4]) {
      const url = match[4];
      nodes.push(
        <button
          key={key}
          type="button"
          onClick={() => void openExternalUrl(url)}
          className="inline-flex items-center gap-0.5 text-sky-600 underline decoration-sky-500/40 underline-offset-2 transition hover:text-sky-500 dark:text-sky-400 dark:hover:text-sky-300"
        >
          <span>{match[3]}</span>
          <ExternalLink className="inline h-2.5 w-2.5" />
        </button>,
      );
    } else if (match[5]) {
      nodes.push(
        <strong key={key} className="font-semibold italic">
          {match[5].slice(3, -3)}
        </strong>,
      );
    } else if (match[6]) {
      nodes.push(
        <strong key={key} className="font-semibold text-slate-900 dark:text-zinc-50">
          {match[6].slice(2, -2)}
        </strong>,
      );
    } else if (match[7]) {
      nodes.push(
        <em key={key} className="italic">
          {match[7].slice(1, -1)}
        </em>,
      );
    } else if (match[8]) {
      nodes.push(
        <del key={key} className="opacity-60">
          {match[8].slice(2, -2)}
        </del>,
      );
    } else if (match[9]) {
      const url = match[9];
      nodes.push(
        <button
          key={key}
          type="button"
          onClick={() => void openExternalUrl(url)}
          className="inline-flex items-center gap-0.5 text-sky-600 underline decoration-sky-500/40 underline-offset-2 transition hover:text-sky-500 dark:text-sky-400 dark:hover:text-sky-300"
        >
          <span>{url}</span>
          <ExternalLink className="inline h-2.5 w-2.5" />
        </button>,
      );
    }
    lastIndex = tokenRegex.lastIndex;
  }

  if (lastIndex < text.length) {
    nodes.push(text.slice(lastIndex));
  }
  return nodes;
}

type BlockNode =
  | { type: "code"; language: string; code: string }
  | { type: "heading"; level: number; text: string }
  | { type: "hr" }
  | { type: "blockquote"; lines: string[] }
  | { type: "list"; ordered: boolean; items: { text: string; checked?: boolean }[] }
  | { type: "table"; headers: string[]; rows: string[][] }
  | { type: "paragraph"; text: string };

function parseBlocks(markdown: string): BlockNode[] {
  const lines = markdown.replace(/\r\n/g, "\n").split("\n");
  const blocks: BlockNode[] = [];
  let i = 0;

  while (i < lines.length) {
    const line = lines[i];

    // Fenced code block
    const fenceMatch = line.match(/^```([\w.+-]*)\s*$/);
    if (fenceMatch) {
      const language = fenceMatch[1] || "";
      const codeLines: string[] = [];
      i++;
      while (i < lines.length && !lines[i].match(/^```\s*$/)) {
        codeLines.push(lines[i]);
        i++;
      }
      if (i < lines.length) i++;
      blocks.push({ type: "code", language, code: codeLines.join("\n") });
      continue;
    }

    // Blank line
    if (!line.trim()) {
      i++;
      continue;
    }

    // Horizontal rule
    if (/^(\*{3,}|-{3,}|_{3,})\s*$/.test(line.trim())) {
      blocks.push({ type: "hr" });
      i++;
      continue;
    }

    // Heading
    const headingMatch = line.match(/^(#{1,4})\s+(.*)$/);
    if (headingMatch) {
      blocks.push({
        type: "heading",
        level: headingMatch[1].length,
        text: headingMatch[2],
      });
      i++;
      continue;
    }

    // Table
    if (
      line.includes("|") &&
      i + 1 < lines.length &&
      /^\s*\|?[\s:-]+\|[\s|:-]+\|?\s*$/.test(lines[i + 1])
    ) {
      const splitRow = (r: string) =>
        r
          .trim()
          .replace(/^\|/, "")
          .replace(/\|$/, "")
          .split("|")
          .map((c) => c.trim());
      const headers = splitRow(line);
      i += 2;
      const rows: string[][] = [];
      while (i < lines.length && lines[i].includes("|") && lines[i].trim() !== "") {
        rows.push(splitRow(lines[i]));
        i++;
      }
      blocks.push({ type: "table", headers, rows });
      continue;
    }

    // Blockquote
    if (line.trimStart().startsWith(">")) {
      const qLines: string[] = [];
      while (i < lines.length && lines[i].trimStart().startsWith(">")) {
        qLines.push(lines[i].replace(/^\s*>\s?/, ""));
        i++;
      }
      blocks.push({ type: "blockquote", lines: qLines });
      continue;
    }

    // Unordered or task list
    if (/^\s*[-*+]\s+/.test(line)) {
      const items: { text: string; checked?: boolean }[] = [];
      while (i < lines.length && /^\s*[-*+]\s+/.test(lines[i])) {
        const rawItem = lines[i].replace(/^\s*[-*+]\s+/, "");
        const checkMatch = rawItem.match(/^\[( |x|X)\]\s+(.*)$/);
        if (checkMatch) {
          items.push({
            checked: checkMatch[1].toLowerCase() === "x",
            text: checkMatch[2],
          });
        } else {
          items.push({ text: rawItem });
        }
        i++;
      }
      blocks.push({ type: "list", ordered: false, items });
      continue;
    }

    // Ordered list
    if (/^\s*\d+\.\s+/.test(line)) {
      const items: { text: string }[] = [];
      while (i < lines.length && /^\s*\d+\.\s+/.test(lines[i])) {
        items.push({ text: lines[i].replace(/^\s*\d+\.\s+/, "") });
        i++;
      }
      blocks.push({ type: "list", ordered: true, items });
      continue;
    }

    // Paragraph
    const pLines: string[] = [];
    while (
      i < lines.length &&
      lines[i].trim() !== "" &&
      !lines[i].startsWith("```") &&
      !/^(#{1,4})\s+/.test(lines[i]) &&
      !lines[i].trimStart().startsWith(">") &&
      !/^\s*[-*+]\s+/.test(lines[i]) &&
      !/^\s*\d+\.\s+/.test(lines[i]) &&
      !/^(\*{3,}|-{3,}|_{3,})\s*$/.test(lines[i].trim())
    ) {
      pLines.push(lines[i]);
      i++;
    }
    blocks.push({ type: "paragraph", text: pLines.join("\n") });
  }

  return blocks;
}

interface MarkdownRendererProps {
  content: string;
  streaming?: boolean;
  className?: string;
}

export const MarkdownRenderer = React.memo(function MarkdownRenderer({
  content,
  streaming = false,
  className = "",
}: MarkdownRendererProps) {
  const blocks = useMemo(() => parseBlocks(content), [content]);

  if (!content) return null;

  return (
    <div
      className={`space-y-2 text-[13.5px] leading-relaxed text-slate-800 dark:text-zinc-200 ${className}`}
    >
      {blocks.map((block, idx) => {
        const isLast = idx === blocks.length - 1;
        const cursorClass = streaming && isLast && block.type === "paragraph" ? "ucc-stream-cursor" : "";

        switch (block.type) {
          case "code":
            return (
              <CodeBlock key={idx} language={block.language} code={block.code} />
            );
          case "heading": {
            const cls =
              block.level === 1
                ? "mt-3 text-base font-semibold text-slate-950 dark:text-zinc-50 border-b border-slate-200 dark:border-zinc-800 pb-1"
                : block.level === 2
                  ? "mt-2.5 text-[15px] font-semibold text-slate-900 dark:text-zinc-100"
                  : block.level === 3
                    ? "mt-2 text-sm font-semibold text-slate-900 dark:text-zinc-100"
                    : "mt-1.5 text-[13px] font-semibold uppercase tracking-wide text-slate-600 dark:text-zinc-300";
            return (
              <div key={idx} className={cls}>
                {renderInline(block.text, `h-${idx}`)}
              </div>
            );
          }
          case "hr":
            return (
              <hr
                key={idx}
                className="my-3 border-slate-200 dark:border-zinc-800"
              />
            );
          case "blockquote":
            return (
              <blockquote
                key={idx}
                className="border-l-2 border-amber-500/60 bg-slate-100/70 py-1.5 pl-3 pr-2 text-slate-600 dark:bg-zinc-900/50 dark:text-zinc-300"
              >
                {block.lines.map((l, li) => (
                  <p key={li}>{renderInline(l, `q-${idx}-${li}`)}</p>
                ))}
              </blockquote>
            );
          case "list":
            if (block.ordered) {
              return (
                <ol key={idx} className="list-decimal space-y-1 pl-5">
                  {block.items.map((item, ii) => (
                    <li key={ii}>{renderInline(item.text, `ol-${idx}-${ii}`)}</li>
                  ))}
                </ol>
              );
            }
            return (
              <ul key={idx} className="space-y-1 pl-4">
                {block.items.map((item, ii) =>
                  item.checked !== undefined ? (
                    <li key={ii} className="-ml-4 flex items-start gap-2">
                      <span
                        className={`mt-1 inline-flex h-3.5 w-3.5 shrink-0 items-center justify-center rounded border text-[9px] ${
                          item.checked
                            ? "border-emerald-500/60 bg-emerald-500/20 text-emerald-500"
                            : "border-slate-300 dark:border-zinc-600"
                        }`}
                      >
                        {item.checked ? "✓" : ""}
                      </span>
                      <span className={item.checked ? "line-through opacity-70" : ""}>
                        {renderInline(item.text, `chk-${idx}-${ii}`)}
                      </span>
                    </li>
                  ) : (
                    <li key={ii} className="list-disc">
                      {renderInline(item.text, `ul-${idx}-${ii}`)}
                    </li>
                  ),
                )}
              </ul>
            );
          case "table":
            return (
              <div
                key={idx}
                className="my-2 overflow-x-auto rounded-lg border border-slate-200 dark:border-zinc-800"
              >
                <table className="w-full border-collapse text-left text-xs">
                  <thead className="bg-slate-100 text-slate-700 dark:bg-zinc-900 dark:text-zinc-300">
                    <tr>
                      {block.headers.map((h, hi) => (
                        <th
                          key={hi}
                          className="border-b border-slate-200 px-3 py-1.5 font-semibold dark:border-zinc-800"
                        >
                          {renderInline(h, `th-${idx}-${hi}`)}
                        </th>
                      ))}
                    </tr>
                  </thead>
                  <tbody>
                    {block.rows.map((row, ri) => (
                      <tr
                        key={ri}
                        className="odd:bg-white even:bg-slate-50/70 dark:odd:bg-zinc-950/50 dark:even:bg-zinc-900/30"
                      >
                        {row.map((cell, ci) => (
                          <td
                            key={ci}
                            className="border-b border-slate-200/70 px-3 py-1.5 align-top dark:border-zinc-800/70"
                          >
                            {renderInline(cell, `td-${idx}-${ri}-${ci}`)}
                          </td>
                        ))}
                      </tr>
                    ))}
                  </tbody>
                </table>
              </div>
            );
          case "paragraph":
            return (
              <p key={idx} className={`whitespace-pre-wrap break-words ${cursorClass}`}>
                {renderInline(block.text, `p-${idx}`)}
              </p>
            );
        }
      })}
      {streaming && blocks[blocks.length - 1]?.type !== "paragraph" && (
        <span className="ucc-stream-cursor inline-block" />
      )}
    </div>
  );
});
