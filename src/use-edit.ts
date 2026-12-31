import { useCallback, useRef, useState, type RefObject } from "react";
import { useDraft } from "./drafts";
import type { EditRevision } from "./gateway-edit";
import { errorOf } from "./types";

/** An edit under way: what it was begun from, and what it has come to. */
type Held<T> = { base: T; revision: EditRevision; value: T };

/** What a save is given, and tells of, where it takes more than one write. */
export type Writing<T> = Held<T> & {
  /** So much is written, at the revision that left: the rest is saved over it. */
  wrote: (left: Held<T>) => void;
};

export type Edit<T> = {
  value: T;
  dirty: boolean;
  busy: boolean;
  /** The last save failed: the next is a retry. */
  failed: boolean;
  error: string;
  setError: (message: string) => void;
  change: (patch: (value: T) => T) => void;
  discard: () => void;
  /** How often it was dropped: what was shown on request goes with it. */
  dropped: number;
  /** Saves it, and tells whether that was done. */
  submit: () => Promise<boolean>;
};

/**
 * Edits something of the gateway's that may change there meanwhile. While
 * nothing is edited it shows what is saved, as that comes. From the first
 * change on it keeps what was typed, and is saved against the revision it was
 * begun at, so that what was changed elsewhere since is told as a conflict and
 * not written over unseen.
 */
export function useEdit<T>({
  saved,
  revision,
  same,
  problem,
  save,
  retryOver = "any",
  form,
  settled = true,
}: {
  saved: T;
  revision: string;
  same: (a: T, b: T) => boolean;
  /** Why it cannot be saved as it stands; "" where it can. */
  problem?: (value: T) => string;
  save: (writing: Writing<T>) => Promise<unknown>;
  /**
   * After which failure a retry writes over what is saved by then: any, or
   * none but the conflict that told of it.
   */
  retryOver?: "any" | "conflict";
  /** Whose fields the browser checks before it is saved. */
  form?: RefObject<HTMLFormElement | null>;
  /**
   * Whether leaving the page asks what becomes of it; a dialog asks for
   * itself as it is closed.
   */
  settled?: boolean;
}): Edit<T> {
  const [held, setHeld] = useState<Held<T> | null>(null);
  const [busy, setBusy] = useState(false);
  const [failed, setFailed] = useState(false);
  const [dropped, setDropped] = useState(0);
  // It says what became of the save, and stays until something is done of it.
  const [error, setError] = useState("");
  const dirty = !!held && !same(held.base, held.value);
  // Put back as it was, it gives way to what has been saved since.
  if (held && !dirty && !busy && held.revision !== revision) {
    setHeld(null);
    setFailed(false);
  }
  const now = useRef({ saved, revision, dirty });
  now.current = { saved, revision, dirty };
  const begin = (): Held<T> => ({
    base: now.current.saved,
    revision: now.current.revision,
    value: now.current.saved,
  });
  const change = useCallback((patch: (value: T) => T) => {
    setError("");
    setHeld((old) => {
      const from = old ?? begin();
      return { ...from, value: patch(from.value) };
    });
  }, []);
  const discard = useCallback(() => {
    setHeld(null);
    setFailed(false);
    setError("");
    setDropped((n) => n + 1);
  }, []);
  const pending = useRef(false);
  const submit = async () => {
    if (pending.current) return false;
    if (form?.current && !form.current.reportValidity()) return false;
    let left = held ?? begin();
    const wrong = problem?.(left.value);
    if (wrong) {
      setError(wrong);
      return false;
    }
    pending.current = true;
    setBusy(true);
    setError("");
    try {
      await save({
        ...left,
        wrote: (next) => {
          left = next;
          setHeld(next);
        },
      });
      setHeld(null);
      setFailed(false);
      return true;
    } catch (e) {
      const { code, message } = errorOf(e);
      setHeld(
        retryOver === "any" || code === "CONFLICT"
          ? { ...left, revision: null }
          : left,
      );
      setFailed(true);
      setError(message);
      return false;
    } finally {
      pending.current = false;
      setBusy(false);
    }
  };
  useDraft({ dirty: () => settled && now.current.dirty, save: submit, discard });
  return {
    value: held ? held.value : saved,
    dirty,
    busy,
    failed,
    error,
    setError,
    change,
    discard,
    dropped,
    submit,
  };
}
