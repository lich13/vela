import { tr } from "./i18n";
import { useSyncExternalStore } from "react";
import { command } from "./bridge";
import { confirmAction } from "./confirmation";
import { errorOf } from "./types";

let unsaved: () => boolean = () => false;

/**
 * Has updates ask what the window holds unsaved before the app restarts.
 * The window that registers last is asked; its cleanup lets it go.
 */
export function watchDrafts(check: () => boolean) {
  unsaved = check;
  return () => {
    if (unsaved === check) unsaved = () => false;
  };
}

/** Every button of the update shows the same, whichever was pressed. */
let shown = { busy: false, error: "" };
const listeners = new Set<() => void>();
const show = (next: typeof shown) => {
  shown = next;
  for (const fn of listeners) fn();
};
const listen = (fn: () => void) => {
  listeners.add(fn);
  return () => {
    listeners.delete(fn);
  };
};

/** Whether an update is under way from here, and why the last one stopped. */
export const useUpdating = () => useSyncExternalStore(listen, () => shown);

/**
 * Downloads `version`, unless that is done already, and restarts to install
 * it. The restart is asked about only where it would drop something unsaved,
 * an edit made while the download ran included; declined, the download stays
 * for a later one.
 */
export async function updateTo(version: string) {
  if (shown.busy) return;
  show({ busy: true, error: "" });
  let error = "";
  try {
    await command("download_update", { version });
    if (
      !unsaved() ||
      (await confirmAction(
        tr`更新已下载，重新启动会丢弃未保存的修改。`,
        tr`重新启动`,
      ))
    )
      await command("install_update", { version });
  } catch (e) {
    error = errorOf(e).message;
  } finally {
    show({ busy: false, error });
  }
}
