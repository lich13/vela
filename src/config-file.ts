import { useCallback, useEffect, useRef, useState } from "react";
import { local } from "./bridge";
import type { ConfigTreeFormat, ConfigTreeNode } from "./config-tree";
import type { ConfigTreeControl } from "./config-tree-patches";
import { useDirtyReport } from "./draft-report";
import { useDraft } from "./drafts";
import { usePageRefresh } from "./page-refresh";
import { subscriptions } from "./subscriptions";
import { useTransientError } from "./transient-error";
import { errorOf, type AppError, type ConfigClientId } from "./types";

/** What a configuration file comes with, whichever command reads it. */
type FileView = {
  text: string;
  revision: string;
  canRestore: boolean;
  readOnly?: boolean;
  /** The gateway holds some of its fields. */
  guarded?: boolean;
};
/** The structure of a draft, and the text it was read from. */
export type ReadTree = { text: string; tree: ConfigTreeNode };

/** Reads a TOML or YAML draft on this machine, whichever instance the file is on. */
export const readTree = async (
  format: ConfigTreeFormat,
  text: string,
): Promise<ReadTree> => ({
  text,
  tree: await local.command("read_config_tree", { format, text }),
});

/** `next` with the line ends `original` has: editors and patches hand back LF. */
const withLineEnds = (original: string | undefined, next: string) =>
  original?.includes("\r\n") ? next.replace(/\r?\n/g, "\r\n") : next;

/**
 * The two kinds of error a config page shows. What is wrong with the file or
 * the draft (unreadable, syntax, type; `draftCodes` and anything with a line)
 * stays until the text changes or reads cleanly; a failed action goes after a
 * while.
 */
function useDraftErrors(draftCodes: readonly string[]) {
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

/**
 * Mod+S anywhere on the page: taken from the browser always, saving when
 * `enabled`. Where `others` tells that it is meant for something else, that
 * has it.
 */
export function useSaveShortcut(
  enabled: boolean,
  save: () => void,
  others: () => boolean = () => false,
) {
  const latest = useRef({ save, others });
  latest.current = { save, others };
  useEffect(() => {
    const handler = (e: KeyboardEvent) => {
      if (
        !e.defaultPrevented &&
        (e.metaKey || e.ctrlKey) &&
        e.key.toLowerCase() === "s" &&
        !latest.current.others()
      ) {
        e.preventDefault();
        if (enabled) latest.current.save();
      }
    };
    window.addEventListener("keydown", handler);
    return () => window.removeEventListener("keydown", handler);
  }, [enabled]);
}

/**
 * One configuration file and the draft made from it: read, checked for the
 * form, saved against the revision it was read at, and watched for changes
 * made elsewhere, which leave a draft as it is and say so.
 */
export function useConfigFile<D extends FileView>(options: {
  /** Names the file: another one is read afresh. */
  id: string;
  /** Whose `config-state` notices are about this file, where there are any. */
  watched?: ConfigClientId;
  read: () => Promise<D>;
  save: (doc: D, text: string) => Promise<D>;
  /** The file as it was before the last save. */
  previous?: () => Promise<string>;
  /**
   * Refuses, with the reason, a text the form cannot be drawn from; gives its
   * structure where the form starts from one.
   */
  parse: (text: string, doc: D) => ReadTree | null | Promise<ReadTree | null>;
  /** What else a draft edited as source is held to before the form takes it. */
  validate?: (text: string) => Promise<unknown>;
  /** Codes of errors that describe the draft itself rather than an action. */
  draftCodes: readonly string[];
  /** What a save says once it is done. */
  saved: (doc: D, before: D) => string;
  onDirty: (dirty: boolean) => void;
  onMessage: (message: string) => void;
}) {
  const latest = useRef(options);
  latest.current = options;
  const { id, watched } = options;
  const [doc, setDoc] = useState<D | null>(null),
    [text, setText] = useState(""),
    [seed, setSeed] = useState<ReadTree | null>(null),
    [treePending, setTreePending] = useState(false),
    [busy, setBusy] = useState(false),
    [changed, setChanged] = useState(false),
    [visual, setVisual] = useState(true),
    [revealed, setRevealed] = useState(false);
  const { error, setProblem, setFailure, fail, clearErrors } = useDraftErrors(
    options.draftCodes,
  );
  const [shown, setShown] = useState(id);
  // Nothing of the file before is to be drawn, or saved, as this one.
  if (shown !== id) {
    setShown(id);
    setDoc(null);
    setText("");
    setSeed(null);
    setTreePending(false);
    setChanged(false);
    setRevealed(false);
    clearErrors();
  }
  const docRef = useRef(doc),
    textRef = useRef(text),
    treePendingRef = useRef(treePending),
    treeControl = useRef<ConfigTreeControl | null>(null),
    loadSeq = useRef(0),
    checkSeq = useRef(0),
    saving = useRef(false),
    // The newest revision heard while a save was running, judged once it ends.
    heard = useRef<string | null>(null),
    focused = useRef<Element | null>(null);
  docRef.current = doc;
  textRef.current = text;
  treePendingRef.current = treePending;
  const drafted = useCallback(
    () =>
      !!docRef.current &&
      !docRef.current.readOnly &&
      (treePendingRef.current || textRef.current !== docRef.current.text),
    [],
  );
  const dirty = drafted();
  useDirtyReport(dirty, options.onDirty);

  const load = useCallback(
    async (known?: D) => {
      const seq = ++loadSeq.current;
      checkSeq.current++;
      treeControl.current?.discard();
      try {
        const next = known ?? (await latest.current.read());
        // A draft the form cannot read opens in the source editor, with the reason.
        let unreadable: AppError | null = null;
        let read: ReadTree | null = null;
        try {
          if (!next.readOnly) read = await latest.current.parse(next.text, next);
        } catch (e) {
          unreadable = errorOf(e);
        }
        if (seq !== loadSeq.current) return;
        treeControl.current?.discard();
        setDoc(next);
        setText(next.text);
        setSeed(read);
        setChanged(false);
        setFailure(null);
        setProblem(unreadable);
        if (unreadable) setVisual(false);
      } catch (e) {
        // Without a document there is nothing else to show, so this stays.
        if (seq === loadSeq.current) setProblem(errorOf(e));
      }
    },
    [setFailure, setProblem],
  );
  useEffect(() => {
    void load();
    return () => {
      loadSeq.current++;
      checkSeq.current++;
    };
  }, [id, load]);

  // Notices can be stale (our own save, a poll of another file), so nothing is
  // done until the file on disk really differs from the one that was read.
  const look = useCallback(async () => {
    const seq = ++checkSeq.current;
    // An unreadable file is a change too.
    const disk = await latest.current.read().catch(() => undefined);
    if (
      seq !== checkSeq.current ||
      !docRef.current ||
      disk?.revision === docRef.current.revision
    )
      return;
    if (drafted()) setChanged(true);
    else void load(disk);
  }, [load, drafted]);
  const observe = useCallback(
    async (revision: string) => {
      if (saving.current) heard.current = revision;
      else if (docRef.current && revision !== docRef.current.revision)
        await look();
    },
    [look],
  );
  usePageRefresh(() => {
    if (!saving.current) void (docRef.current ? look() : load());
  });
  useEffect(() => {
    if (!watched) return;
    const events = subscriptions((e) => setFailure(errorOf(e)));
    events.watch("config-state", (s) => {
      if (s.clientId !== watched) return;
      setDoc((d) =>
        d?.guarded === undefined ? d : { ...d, guarded: s.guarded },
      );
      void observe(s.revision);
    });
    return () => events.dispose();
  }, [watched, observe, setFailure]);

  /**
   * Saves the draft, or writes what takes its place, and shows the file as it
   * came back. Tells whether the page holds nothing unsaved after it.
   */
  const save = useCallback(
    async (instead?: { write: (doc: D) => Promise<D>; said: string }) => {
      const before = docRef.current;
      if (!before || before.readOnly || saving.current) return false;
      // Taken before the first wait: a second save started meanwhile would send
      // the revision this one is about to replace.
      saving.current = true;
      heard.current = null;
      const field = document.activeElement;
      // What leaving a field does to the draft is saved with it.
      if (!instead && field instanceof HTMLInputElement) {
        field.blur();
        field.focus();
      }
      focused.current = field;
      setBusy(true);
      try {
        if (instead) treeControl.current?.discard();
        else if (treeControl.current)
          try {
            textRef.current = withLineEnds(
              before.text,
              await treeControl.current.flush(),
            );
          } catch {
            // The form says what it could not write.
            return false;
          }
        const sent = textRef.current;
        if (!instead && sent === before.text) return true;
        const seq = ++loadSeq.current;
        checkSeq.current++;
        clearErrors();
        const next = await (instead
          ? instead.write(before)
          : latest.current.save(before, sent));
        latest.current.onMessage(
          instead?.said ?? latest.current.saved(next, before),
        );
        if (seq !== loadSeq.current) return true;
        // What was typed meanwhile is the draft of the file as it is now.
        const kept = textRef.current !== sent;
        docRef.current = next;
        if (!kept) textRef.current = next.text;
        setDoc(next);
        setText((draft) => (draft === sent ? next.text : draft));
        setChanged(false);
        return !kept;
      } catch (e) {
        fail(e);
        return false;
      } finally {
        saving.current = false;
        setBusy(false);
        const next = heard.current;
        heard.current = null;
        if (next !== null) void observe(next);
      }
    },
    [clearErrors, fail, observe],
  );
  useSaveShortcut(dirty && !busy, () => void save());
  useDraft({
    dirty: drafted,
    save,
    discard: () => {
      treeControl.current?.discard();
      treePendingRef.current = false;
      textRef.current = docRef.current?.text ?? "";
      setText(textRef.current);
      clearErrors();
      if (changed) void load();
    },
  });
  // An editor locked while a save is out loses the focus with that.
  useEffect(() => {
    if (busy) return;
    if (
      document.activeElement === document.body &&
      focused.current instanceof HTMLElement
    )
      focused.current.focus();
    focused.current = null;
  }, [busy]);

  const update = useCallback(
    (value: string) => {
      textRef.current = withLineEnds(docRef.current?.text, value);
      setText(textRef.current);
      clearErrors();
    },
    [clearErrors],
  );
  return {
    doc,
    text,
    seed,
    dirty,
    busy,
    /** Being read, with nothing to show yet. */
    loading: !doc && !error,
    error,
    setProblem,
    setFailure,
    /** Changed elsewhere under the draft. */
    changed,
    visual,
    /** Whether the source shows its credentials. */
    revealed,
    reveal: setRevealed,
    treeControl,
    setTreePending,
    load: () => load(),
    observe,
    save,
    update,
    /** Changes a draft that parses; one that does not stays, with the reason. */
    rewrite: async (change: (text: string) => string) => {
      if (!doc) return;
      try {
        await latest.current.parse(text, doc);
        update(change(text));
      } catch (e) {
        setProblem(errorOf(e));
      }
    },
    /** Takes the file as it was before the last save into the draft. */
    restore: () => {
      const seq = loadSeq.current;
      treeControl.current?.discard();
      latest.current.previous?.().then(
        (previous) => {
          if (seq === loadSeq.current) update(previous);
        },
        (e) => setFailure(errorOf(e)),
      );
    },
    /** To the form, which takes no draft it cannot read, or to the source. */
    show: async (next: boolean) => {
      if (!doc) return;
      try {
        if (!next) await treeControl.current?.flush();
        else {
          const read = await latest.current.parse(text, doc);
          await latest.current.validate?.(text);
          setSeed(read);
          clearErrors();
        }
      } catch (e) {
        if (next) setProblem(errorOf(e));
        return;
      }
      setVisual(next);
    },
  };
}

/** What the page around a file needs of it, whichever kind it is. */
export type ConfigFile = Omit<
  ReturnType<typeof useConfigFile<FileView>>,
  "save"
> & { save: () => Promise<boolean> };
