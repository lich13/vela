import { tr } from "./i18n";
import { useSyncExternalStore } from "react";
import { command, local, subscribe } from "./bridge";
import { confirmAction } from "./confirmation";
import { ownRequests, requestsOf } from "./own-requests";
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
let shown = { busy: false, waiting: false, error: "" };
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

/**
 * Whether an update is under way from here, whether it only waits for the
 * requests to be over, and why the last one stopped.
 */
export const useUpdating = () => useSyncExternalStore(listen, () => shown);

/** Ends the wait for the requests; null while there is none. */
let hurry: (() => void) | null = null;

/**
 * Resolves once no request of this machine is under way, to whether that was
 * not waited for as the button was pressed again. They are not told of while
 * no window is seen, so they are asked for as this one is again.
 */
async function requestsOver(): Promise<boolean> {
  let end!: (pressed: boolean) => void;
  const over = new Promise<boolean>((done) => {
    end = done;
  });
  hurry = () => end(true);
  show({ ...shown, waiting: true });
  const read = async () => {
    if (!(await ownRequests()).running) end(false);
  };
  const watches: (() => void)[] = [];
  try {
    watches.push(
      await local.subscribe("gateway-freeze", (now) => {
        if (!requestsOf(now).running) end(false);
      }),
    );
    watches.push(
      await subscribe("app-visibility", (seen) => {
        if (seen) void read();
      }),
    );
    // Those that were over before they were listened for.
    void read();
    return await over;
  } finally {
    hurry = null;
    show({ ...shown, waiting: false });
    for (const stop of watches) stop();
  }
}

/**
 * Restarts to install `version`, once the requests under way are over. It asks
 * only where that would still drop something: requests a freeze holds back,
 * which are over no sooner than that is, or an edit, one made meanwhile
 * included. Declined, the download stays for a later restart.
 */
async function restart(version: string) {
  let now = false;
  // What is asked may take a while to answer: everything is looked at once
  // more after it, and what was agreed to is not asked again.
  let agreed = { held: false, unsaved: false };
  for (;;) {
    const { running, held } = now
      ? { running: 0, held: 0 }
      : await ownRequests();
    if (running) {
      now = await requestsOver();
      agreed = { held: false, unsaved: false };
    } else if (held && !agreed.held) {
      if (
        !(await confirmAction(
          tr`有请求因冻结暂存，重新启动会中断它们。`,
          tr`重新启动`,
        ))
      )
        return;
      agreed.held = true;
    } else if (unsaved() && !agreed.unsaved) {
      if (
        !(await confirmAction(
          tr`更新已下载，重新启动会丢弃未保存的修改。`,
          tr`重新启动`,
        ))
      )
        return;
      agreed.unsaved = true;
    } else break;
  }
  await command("install_update", { version });
}

/**
 * Downloads `version`, unless that is done already, and restarts to install
 * it. Pressed again while it waits for the requests, it waits no longer.
 */
export async function updateTo(version: string) {
  if (hurry) return hurry();
  if (shown.busy) return;
  show({ busy: true, waiting: false, error: "" });
  let error = "";
  try {
    await command("download_update", { version });
    await restart(version);
  } catch (e) {
    error = errorOf(e).message;
  } finally {
    show({ busy: false, waiting: false, error });
  }
}
