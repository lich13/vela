import {
  useCallback,
  useEffect,
  useMemo,
  useRef,
  useState,
  type MutableRefObject,
} from "react";
import { local } from "./bridge";
import type { Path } from "./claude-settings";
import type { Editing } from "./config-controls";
import {
  edited,
  leaf,
  nodeAt,
  plain,
  type ConfigTreeFormat,
  type ConfigTreeNode,
  type ConfigTreeValue,
} from "./config-tree";
import { errorOf } from "./types";

export type ConfigTreeControl = {
  flush: () => Promise<string>;
  discard: () => void;
};

type PendingPatch = {
  id: number;
  key: string;
  path: Path;
  value: ConfigTreeValue | null;
};

function isArrayRemoval(path: Path, value: ConfigTreeValue | null): boolean {
  return typeof path.at(-1) === "number" && value === null;
}

function pathsOverlap(a: Path, b: Path): boolean {
  const len = Math.min(a.length, b.length);
  for (let i = 0; i < len; i++) {
    if (a[i] !== b[i]) return false;
  }
  return true;
}

/**
 * Whether `between`, queued after an edit of `path`, removes the item the
 * path points at or one before it: the items after it move up, so a later
 * edit of the same path lands on another item than the earlier one did.
 */
function moves(between: PendingPatch, path: Path): boolean {
  if (!isArrayRemoval(between.path, between.value)) return false;
  const at = between.path.length - 1;
  const index = path[at];
  return (
    pathsOverlap(between.path.slice(0, at), path) &&
    !(typeof index === "number" && index < (between.path[at] as number))
  );
}

/** The queued edit a new edit of `path` can take the place of, if any. */
function replaceable(
  list: PendingPatch[],
  key: string,
  path: Path,
): PendingPatch | undefined {
  for (let i = list.length - 1; i >= 0; i--) {
    const prev = list[i];
    if (prev.key === key && !isArrayRemoval(prev.path, prev.value)) return prev;
    if (moves(prev, path)) return undefined;
  }
}

function coalescePatches(items: PendingPatch[]): PendingPatch[] {
  const merged: PendingPatch[] = [];
  for (const item of items) {
    if (!isArrayRemoval(item.path, item.value)) {
      const existing = replaceable(merged, item.key, item.path);
      if (existing) {
        existing.id = item.id;
        existing.path = item.path;
        existing.value = item.value;
        continue;
      }
    }
    merged.push({ ...item });
  }
  return merged;
}

/**
 * The structure of a TOML or YAML draft, and the edits made to it. Rust reads
 * and patches the text, on this machine whichever instance the file is on:
 * both only take the text.
 */
export function useTreePatches({
  format,
  text,
  initialTree = null,
  onChange,
  guarded = false,
  controlRef,
  onPendingChange,
}: {
  format: ConfigTreeFormat;
  text: string;
  initialTree?: { text: string; tree: ConfigTreeNode } | null;
  onChange: (text: string) => void;
  guarded?: boolean;
  controlRef?: MutableRefObject<ConfigTreeControl | null>;
  onPendingChange?: (pending: boolean) => void;
}) {
  const [tree, setTree] = useState<ConfigTreeNode | null>(() =>
      initialTree && initialTree.text === text ? initialTree.tree : null,
    ),
    [unreadable, setUnreadable] = useState(""),
    [error, setError] = useState(""),
    // The edits `tree` was read without, oldest first: queued, on their way,
    // or written to a draft whose tree has not come back yet.
    [ahead, setAhead] = useState<PendingPatch[]>([]);
  // What the form shows is the draft with every edit made, so a row's index
  // is the one its patch will find and a value never falls back to the old one.
  const live = useMemo(
    () =>
      tree &&
      ahead.reduce((node, edit) => edited(node, edit.path, edit.value), tree),
    [tree, ahead],
  );
  // Patches run one after another, each on the text the one before it produced.
  const latest = useRef(text),
    textPropRef = useRef(text),
    treeTextRef = useRef<string | null>(
      initialTree && initialTree.text === text ? text : null,
    ),
    initialTreeRef = useRef(initialTree),
    epochRef = useRef(0),
    patchSeq = useRef(0),
    inFlightIds = useRef<Set<number>>(new Set()),
    lastFlushError = useRef<unknown>(null),
    queue = useRef(Promise.resolve()),
    changed = useRef(onChange),
    pendingCb = useRef(onPendingChange),
    pendingList = useRef<PendingPatch[]>([]),
    // Patches written since `tree` was read.
    settled = useRef<PendingPatch[]>([]),
    timerRef = useRef<number | undefined>(undefined);
  textPropRef.current = text;
  changed.current = onChange;
  pendingCb.current = onPendingChange;
  initialTreeRef.current = initialTree;
  const redraw = useCallback(
    () =>
      setAhead([
        ...settled.current,
        ...pendingList.current.map((edit) => ({ ...edit })),
      ]),
    [],
  );
  const stopTimer = () => {
    window.clearTimeout(timerRef.current);
    timerRef.current = undefined;
  };
  /** Stops what is queued or on its way from being written. */
  const drop = useCallback(() => {
    epochRef.current += 1;
    stopTimer();
    pendingList.current = [];
    inFlightIds.current.clear();
    // The dropped queue must not leave the parent thinking a change is pending.
    pendingCb.current?.(false);
  }, []);
  /** Drops the queue and what it showed; the draft is the text as given. */
  const discardPending = useCallback(() => {
    drop();
    settled.current = [];
    lastFlushError.current = null;
    latest.current = textPropRef.current;
    setAhead((prev) => (prev.length ? [] : prev));
    setError("");
  }, [drop]);
  const flushPending = useCallback((): Promise<string> => {
    stopTimer();
    const epoch = epochRef.current;
    const run = queue.current.then(async () => {
      // Changes made while a batch is applied join the next round; flushing
      // only ends once nothing is left, so callers see every queued change.
      for (;;) {
        if (epoch !== epochRef.current) return latest.current;
        if (pendingList.current.length === 0) {
          if (lastFlushError.current !== null) {
            throw lastFlushError.current;
          }
          return latest.current;
        }
        const snapshot = coalescePatches(pendingList.current);
        pendingList.current = snapshot.map((item) => ({ ...item }));
        const activeIds = new Set(snapshot.map((item) => item.id));
        inFlightIds.current = activeIds;
        let cur = latest.current;
        const appliedIds = new Set<number>();
        let failedItem: PendingPatch | null = null;
        const syncApplied = () => {
          if (appliedIds.size === 0) return;
          // The form keeps showing them until the tree of this draft is read.
          settled.current.push(
            ...snapshot.filter((item) => appliedIds.has(item.id)),
          );
          pendingList.current = pendingList.current.filter(
            (item) => !appliedIds.has(item.id),
          );
          latest.current = cur;
          changed.current(cur);
        };
        try {
          for (const item of snapshot) {
            if (epoch !== epochRef.current) return latest.current;
            failedItem = item;
            cur = await local.command("patch_config_tree", {
              format,
              text: cur,
              path: item.path,
              value: item.value,
            });
            failedItem = null;
            appliedIds.add(item.id);
          }
          if (epoch !== epochRef.current) return latest.current;
          syncApplied();
          lastFlushError.current = null;
          setError("");
          if (pendingList.current.length === 0) {
            pendingCb.current?.(false);
            return cur;
          }
        } catch (e) {
          if (epoch === epochRef.current) {
            syncApplied();
            const superseded =
              failedItem !== null &&
              !isArrayRemoval(failedItem.path, failedItem.value) &&
              pendingList.current.some(
                (p) =>
                  p.id > failedItem!.id &&
                  p.key === failedItem!.key &&
                  !isArrayRemoval(p.path, p.value),
              );
            if (superseded && failedItem !== null) {
              pendingList.current = pendingList.current.filter(
                (p) => p.id !== failedItem!.id,
              );
              redraw();
            } else {
              lastFlushError.current = e;
              setError(errorOf(e).message);
            }
          }
          throw e;
        } finally {
          if (inFlightIds.current === activeIds) {
            inFlightIds.current = new Set();
          }
        }
      }
    });
    queue.current = run.then(
      () => undefined,
      () => undefined,
    );
    return run;
  }, [format, redraw]);

  useEffect(() => {
    const ctrl: ConfigTreeControl = {
      flush: flushPending,
      discard: discardPending,
    };
    if (controlRef) controlRef.current = ctrl;
    return () => {
      if (controlRef?.current === ctrl) controlRef.current = null;
      // A flush still waited for hands back what was written: `latest` stays.
      drop();
    };
  }, [controlRef, flushPending, discardPending, drop]);

  useEffect(() => {
    if (latest.current !== text) {
      // The draft given back with CRLF line ends is still the one patched.
      if (latest.current.replace(/\r?\n/g, "\r\n") === text)
        latest.current = text;
      else discardPending();
    }
    // This tree has every patch written so far; what is queued stays ahead of it.
    const show = (next: ConfigTreeNode) => {
      treeTextRef.current = text;
      settled.current = [];
      redraw();
      setTree(next);
      setUnreadable("");
    };
    const seed = initialTreeRef.current;
    if (seed && seed.text === text) {
      if (treeTextRef.current !== text) show(seed.tree);
      return;
    }
    let stale = false;
    local.command("read_config_tree", { format, text }).then(
      // A draft patched again since is read again; its tree is the one to show.
      (next) => stale || latest.current !== text || show(next),
      // The last tree that was read stays on screen.
      (e) => stale || setUnreadable(errorOf(e).message),
    );
    return () => {
      stale = true;
    };
  }, [format, text, redraw, discardPending]);
  /** Writes what is queued: now, or once typing has paused. */
  const schedule = (debounced?: boolean) => {
    stopTimer();
    if (debounced) timerRef.current = window.setTimeout(schedule, 180);
    else void flushPending().catch(() => {});
  };
  const editing: Editing = {
    guarded,
    get: (path) => {
      const node = live && nodeAt(live, path);
      return node ? plain(node) : undefined;
    },
    secret: (path) => (live && nodeAt(live, path))?.kind === "secret",
    kept: (path) => {
      const node = live && nodeAt(live, path);
      return !(
        node &&
        (leaf(node) || (node.kind === "array" && node.items.every(leaf)))
      );
    },
    flush: () => schedule(),
    change: (path, value, debounced) => {
      const key = JSON.stringify(path);
      const normalized =
        value === undefined ? null : (value as ConfigTreeValue | null);
      const display = value as ConfigTreeValue | undefined;
      const list = pendingList.current;
      const removable = isArrayRemoval(path, normalized);
      const replaced = removable ? undefined : replaceable(list, key, path);
      const existing =
        replaced && !inFlightIds.current.has(replaced.id)
          ? replaced
          : undefined;
      const checkPath =
        typeof path.at(-1) === "number" ? path.slice(0, -1) : path;
      // A value equal to the file's (1 typed as 01) is no change: it drops a
      // queued edit of the same field, or is never queued at all.
      if (
        !removable &&
        inFlightIds.current.size === 0 &&
        tree !== null &&
        treeTextRef.current === latest.current &&
        !list.some(
          (p) =>
            (existing ? p.key !== key : true) &&
            pathsOverlap(p.path, checkPath),
        )
      ) {
        const committedNode = nodeAt(tree, path);
        const matchesCommitted =
          committedNode === undefined
            ? display === undefined
            : leaf(committedNode) &&
              display !== undefined &&
              typeof display !== "object" &&
              Object.is(committedNode.value, display);
        if (matchesCommitted && !existing) return;
        if (matchesCommitted && existing) {
          pendingList.current = list.filter((p) => p.id !== existing.id);
          redraw();
          lastFlushError.current = null;
          setError("");
          if (pendingList.current.length === 0) {
            stopTimer();
            pendingCb.current?.(false);
          } else schedule(debounced);
          return;
        }
      }
      const nextId = ++patchSeq.current;
      if (existing) {
        existing.id = nextId;
        existing.path = path;
        existing.value = normalized;
      } else {
        list.push({ id: nextId, key, path, value: normalized });
      }
      redraw();
      pendingCb.current?.(true);
      schedule(debounced);
    },
  };
  return { tree: live, editing, unreadable, error };
}
