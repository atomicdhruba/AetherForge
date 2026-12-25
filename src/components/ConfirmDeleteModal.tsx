import {
  createContext,
  useCallback,
  useContext,
  useEffect,
  useRef,
  useState,
  type ReactNode,
} from "react";
import { X } from "lucide-react";

export interface ConfirmDeleteOptions {
  title: string;
  itemName?: string;
  message?: string;
  confirmLabel?: string;
}

type ConfirmDeleteFn = (opts: ConfirmDeleteOptions) => Promise<boolean>;

const ConfirmDeleteContext = createContext<ConfirmDeleteFn | null>(null);

export function ConfirmDeleteProvider({ children }: { children: ReactNode }) {
  const [opts, setOpts] = useState<ConfirmDeleteOptions | null>(null);
  const resolverRef = useRef<((confirmed: boolean) => void) | null>(null);

  const settle = useCallback((confirmed: boolean) => {
    const resolve = resolverRef.current;
    resolverRef.current = null;
    setOpts(null);
    resolve?.(confirmed);
  }, []);

  const confirmDelete = useCallback<ConfirmDeleteFn>((nextOpts) => {
    if (resolverRef.current) {
      resolverRef.current(false);
    }
    return new Promise<boolean>((resolve) => {
      resolverRef.current = resolve;
      setOpts(nextOpts);
    });
  }, []);

  useEffect(() => {
    if (!opts) return;
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        e.preventDefault();
        e.stopPropagation();
        settle(false);
      }
    };
    window.addEventListener("keydown", onKeyDown, true);
    return () => window.removeEventListener("keydown", onKeyDown, true);
  }, [opts, settle]);

  useEffect(() => {
    return () => {
      if (resolverRef.current) {
        resolverRef.current(false);
        resolverRef.current = null;
      }
    };
  }, []);

  return (
    <ConfirmDeleteContext.Provider value={confirmDelete}>
      {children}

      {opts && (
        <div
          className="fixed inset-0 z-[100] flex items-center justify-center bg-black/55 p-4 backdrop-blur-[2px]"
          onMouseDown={() => settle(false)}
          role="dialog"
          aria-modal="true"
          aria-labelledby="confirm-delete-title"
        >
          <div
            onMouseDown={(e) => e.stopPropagation()}
            className="w-full max-w-[400px] overflow-hidden rounded-xl border border-slate-200/90 bg-white shadow-2xl dark:border-zinc-800 dark:bg-zinc-900"
          >
            <div className="space-y-2.5 p-5 pb-4">
              <div className="flex items-start justify-between gap-3">
                <h2
                  id="confirm-delete-title"
                  className="text-[14.5px] font-semibold tracking-tight text-slate-900 dark:text-zinc-100"
                >
                  {opts.title}
                </h2>
                <button
                  type="button"
                  onClick={() => settle(false)}
                  className="-mr-1 -mt-1 rounded-md p-1 text-slate-400 transition hover:bg-slate-100 hover:text-slate-700 dark:text-zinc-500 dark:hover:bg-zinc-800 dark:hover:text-zinc-200"
                  aria-label="Close"
                >
                  <X className="h-4 w-4" />
                </button>
              </div>

              {opts.itemName && (
                <div className="inline-block max-w-full truncate rounded-md bg-slate-100 px-2.5 py-1 text-[12px] font-medium text-slate-800 dark:bg-zinc-800/90 dark:text-zinc-200">
                  {opts.itemName}
                </div>
              )}

              <p className="text-[12.5px] leading-relaxed text-slate-500 dark:text-zinc-400">
                {opts.message ||
                  "Are you sure you want to delete this item? This action cannot be undone."}
              </p>
            </div>

            <div className="flex items-center justify-end gap-2 border-t border-slate-100 bg-slate-50/80 px-5 py-3 dark:border-zinc-800/80 dark:bg-zinc-950/50">
              <button
                type="button"
                onClick={() => settle(false)}
                className="rounded-lg border border-slate-200 bg-white px-3 py-1.5 text-[12px] font-medium text-slate-700 transition hover:bg-slate-100 dark:border-zinc-700/80 dark:bg-zinc-900 dark:text-zinc-300 dark:hover:bg-zinc-800"
              >
                Cancel
              </button>
              <button
                type="button"
                autoFocus
                onClick={() => settle(true)}
                className="rounded-lg bg-red-600 px-3.5 py-1.5 text-[12px] font-medium text-white shadow-xs transition hover:bg-red-500 focus:outline-none focus:ring-2 focus:ring-red-500/35"
              >
                {opts.confirmLabel || "Confirm Delete"}
              </button>
            </div>
          </div>
        </div>
      )}
    </ConfirmDeleteContext.Provider>
  );
}

export function useConfirmDelete(): ConfirmDeleteFn {
  const ctx = useContext(ConfirmDeleteContext);
  if (!ctx) {
    throw new Error("useConfirmDelete must be used inside <ConfirmDeleteProvider>");
  }
  return ctx;
}
