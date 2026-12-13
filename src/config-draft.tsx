import { useCallback, useEffect, useRef, useState } from "react";
import { ListChecks } from "lucide-react";
import { changes, type Path } from "./claude-settings";
import Modal from "./Modal";
import { useTransientError } from "./transient-error";
import { errorOf, type AppError } from "./types";

/** `next` with the line ends `original` has: editors and patches hand back LF. */
export const withLineEnds = (original: string | undefined, next: string) =>
  original?.includes("\r\n") ? next.replace(/\r?\n/g, "\r\n") : next;

/**
 * The two kinds of error a config page shows. What is wrong with the file or
 * the draft (unreadable, syntax, type; `draftCodes` and anything with a line)
 * stays until the text changes or reads cleanly; a failed action goes after a
 * while.
 */
export function useDraftErrors(draftCodes: readonly string[]) {
  const [problem, setProblem] = useState<AppError | null>(null),
    [failure, setFailure] = useTransientError<AppError | null>(null);
  const fail = useCallback(
    (e: unknown) => {
      const found = errorOf(e);
      if (found.line != null || draftCodes.includes(found.code))
        setProblem(found);
      else setFailure(found);
    },
    [draftCodes, setFailure],
  );
  const clearErrors = useCallback(() => {
    setProblem(null);
    setFailure(null);
  }, [setFailure]);
  return { error: failure ?? problem, setProblem, setFailure, fail, clearErrors };
}

/** Mod+S anywhere on the page: taken from the browser always, saving when `enabled`. */
export function useSaveShortcut(enabled: boolean, save: () => void) {
  const latest = useRef(save);
  latest.current = save;
  useEffect(() => {
    const handler = (e: KeyboardEvent) => {
      if (
        !e.defaultPrevented &&
        (e.metaKey || e.ctrlKey) &&
        e.key.toLowerCase() === "s"
      ) {
        e.preventDefault();
        if (enabled) latest.current();
      }
    };
    window.addEventListener("keydown", handler);
    return () => window.removeEventListener("keydown", handler);
  }, [enabled]);
}

/**
 * What a JSON draft changes in its file: the button that asks, and the list
 * it opens. A draft that does not parse is `refuse`d instead.
 */
export function useChangesPreview(
  before: string | undefined,
  after: string,
  refuse: (error: AppError) => void,
  secret?: (path: Path) => boolean,
  jsonc?: boolean,
) {
  const [open, setOpen] = useState(false);
  let delta: ReturnType<typeof changes> = [];
  if (open && before !== undefined)
    try {
      delta = changes(before, after, secret, jsonc);
    } catch {
      /* Invalid drafts remain in the source editor. */
    }
  return {
    button: (
      <button
        className="icon-button"
        aria-label="查看改动"
        title="查看改动"
        onClick={() => {
          try {
            changes(before!, after, secret, jsonc);
            setOpen(true);
          } catch (e) {
            // Only a draft that does not parse fails here.
            refuse(errorOf(e));
          }
        }}
      >
        <ListChecks size={16} />
      </button>
    ),
    modal: open && (
      <Modal title="配置改动" close={() => setOpen(false)}>
        <div className="config-diff">
          {delta.map((d) => (
            <div key={d.path}>
              <strong>{d.path}</strong>
              <del>{d.before}</del>
              <ins>{d.after}</ins>
            </div>
          ))}
        </div>
      </Modal>
    ),
  };
}
