import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import CodeMirror from "@uiw/react-codemirror";
import { oneDark } from "@codemirror/theme-one-dark";
import { rust } from "@codemirror/lang-rust";
import { javascript } from "@codemirror/lang-javascript";
import { python } from "@codemirror/lang-python";
import { json } from "@codemirror/lang-json";
import { markdown } from "@codemirror/lang-markdown";
import type { Extension } from "@codemirror/state";
import { EditorView } from "@codemirror/view";
import { getLanguageFromPath } from "../lib/format";

interface CodeMirrorEditorProps {
  value: string;
  filePath: string;
  theme: "dark" | "light";
  onChange: (value: string) => void;
  fontSize?: number;
  jumpLine?: number;
}

export default function CodeMirrorEditor({
  value,
  filePath,
  theme,
  onChange,
  fontSize = 12,
  jumpLine,
}: CodeMirrorEditorProps) {
  const [editorView, setEditorView] = useState<EditorView | null>(null);
  const jumpedForRef = useRef<string>("");

  const extensions = useMemo<Extension[]>(() => {
    const lang = getLanguageFromPath(filePath);
    const list: Extension[] = [];
    if (lang === "rust") list.push(rust());
    else if (lang === "typescript" || lang === "tsx") {
      list.push(javascript({ typescript: true, jsx: lang === "tsx" }));
    } else if (lang === "javascript" || lang === "jsx") {
      list.push(javascript({ jsx: lang === "jsx" }));
    } else if (lang === "python") list.push(python());
    else if (lang === "json") list.push(json());
    else if (lang === "markdown") list.push(markdown());
    return list;
  }, [filePath]);

  const applyJump = useCallback(
    (view: EditorView | null, targetLine?: number) => {
      if (!view || !targetLine || targetLine < 1) return;
      const key = `${filePath}:${targetLine}`;
      if (jumpedForRef.current === key) return;
      const clampedLine = Math.min(targetLine, view.state.doc.lines);
      const lineInfo = view.state.doc.line(clampedLine);
      view.dispatch({
        selection: { anchor: lineInfo.from },
        effects: EditorView.scrollIntoView(lineInfo.from, { y: "center" }),
      });
      jumpedForRef.current = key;
    },
    [filePath],
  );

  useEffect(() => {
    applyJump(editorView, jumpLine);
  }, [editorView, jumpLine, applyJump, value]);

  return (
    <div
      className="h-full w-full overflow-auto"
      style={{ fontSize: `${fontSize}px` }}
    >
      <CodeMirror
        value={value}
        height="100%"
        theme={theme === "dark" ? oneDark : "light"}
        extensions={extensions}
        onChange={onChange}
        onCreateEditor={(view) => {
          setEditorView(view);
          applyJump(view, jumpLine);
        }}
        basicSetup={{
          lineNumbers: true,
          highlightActiveLineGutter: true,
          highlightSpecialChars: true,
          foldGutter: true,
          bracketMatching: true,
          closeBrackets: true,
          autocompletion: true,
          highlightActiveLine: true,
          indentOnInput: true,
        }}
        className="h-full font-mono"
      />
    </div>
  );
}
