import { sentences, tr } from "./i18n";
import { command } from "./bridge";
import { confirmAction } from "./confirmation";

const RESTART = tr`会停止网关并重新启动 Vela，进行中的请求会中断。`;
const DROPPED = tr`未保存的修改会丢失。`;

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

/**
 * Restarts to install the downloaded `version`. Asked first when `ask` is
 * set or when something unsaved would be lost, edits made while the download
 * ran included; declined, the download stays for a later restart.
 */
async function restart(version: string, ask: boolean) {
  const drafts = unsaved();
  if (
    (ask || drafts) &&
    !(await confirmAction(
      sentences([tr`更新已下载。`, RESTART, drafts && DROPPED]),
      tr`重新启动`,
    ))
  )
    return;
  await command("install_update", { version });
}

/**
 * Downloads `version` once the restart is agreed to, then restarts. The app
 * refuses a second download or install while one runs.
 */
export async function downloadAndRestart(version: string) {
  if (
    !(await confirmAction(
      sentences([RESTART, unsaved() && DROPPED]),
      tr`下载并重新启动`,
    ))
  )
    return;
  await command("download_update", { version });
  await restart(version, false);
}

/** Restarts to install a `version` downloaded before. */
export const restartToInstall = (version: string) => restart(version, true);
