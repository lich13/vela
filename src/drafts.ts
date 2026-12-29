import { useEffect, useRef, type RefObject } from "react";
import { confirmAction, confirmSave } from "./confirmation";

/** Something being edited on a page, and what becomes of it on leaving. */
export type Draft = {
  dirty: () => boolean;
  /**
   * Saves it and tells whether that was done. Where it was not, as with a
   * value that is refused or a file that has changed since, what went wrong
   * is told where it is edited, and the window stays there.
   */
  save?: () => Promise<boolean>;
  discard: () => void;
};
const held = new Set<RefObject<Draft>>();

/** Names an edit for as long as the component is shown. */
export function useDraft(draft: Draft) {
  const ref = useRef(draft);
  ref.current = draft;
  useEffect(() => {
    held.add(ref);
    return () => {
      held.delete(ref);
    };
  }, []);
}

const unsaved = () =>
  [...held].map(({ current }) => current).filter((draft) => draft.dirty());
export const hasDrafts = () => unsaved().length > 0;

/**
 * Asks what becomes of the edits before something else is shown: stay, drop
 * them, or save them first where all of them can be. Resolves to whether to
 * go on.
 */
export async function settleDrafts(question: string): Promise<boolean> {
  const drafts = unsaved();
  if (!drafts.length) return true;
  if (drafts.some((draft) => !draft.save)) {
    if (!(await confirmAction(question))) return false;
  } else {
    const choice = await confirmSave(question);
    if (choice === "cancel") return false;
    if (choice === "save") {
      for (const draft of drafts) if (!(await draft.save!())) return false;
      return true;
    }
  }
  for (const draft of drafts) draft.discard();
  return true;
}
