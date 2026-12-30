import { said, tr } from "./i18n";
import { useState } from "react";
import { Download, ExternalLink, RotateCw } from "lucide-react";
import { downloadAndRestart, restartToInstall } from "./app-update";
import { command } from "./bridge";
import { errorOf, type AppInstall, type UpdateInfo } from "./types";

const megabytes = (bytes: number) => (bytes / 1024 / 1024).toFixed(1);

/**
 * The release the last check found: its notes, and installing it in place.
 * Where the install stands comes from the app, so closing and reopening the
 * settings shows it as it is; a failure leaves the way to the release page.
 */
export default function AppUpdate({
  update,
  install,
}: {
  update: UpdateInfo;
  install: AppInstall | null;
}) {
  const [error, setError] = useState("");
  const version = update.latestVersion ?? "";
  const busy =
    install?.phase === "downloading" || install?.phase === "installing";
  const downloaded =
    install?.phase === "downloaded" && install.version === version;
  const failure =
    install?.phase === "failed" && install.version === version
      ? said(install.error)
      : "";
  const act = (action: (version: string) => Promise<void>) => {
    setError("");
    void action(version).catch((e) => setError(errorOf(e).message));
  };
  const openRelease = () => {
    void command("open_update_release").catch((e) =>
      setError(errorOf(e).message),
    );
  };
  const shownError = error || failure;
  return (
    <section className="app-update" aria-label={tr`v${version} 更新`}>
      {update.notes && <div className="app-update-notes">{update.notes}</div>}
      {install?.phase === "downloading" && (
        <div className="app-update-progress">
          {install.total ? (
            <>
              <progress
                aria-label={tr`下载进度`}
                value={install.received}
                max={install.total}
              />
              <span>
                {Math.min(
                  100,
                  Math.floor((install.received / install.total) * 100),
                )}
                %
              </span>
            </>
          ) : (
            <>
              <progress aria-label={tr`下载进度`} />
              <span>{tr`已下载 ${megabytes(install.received)} MB`}</span>
            </>
          )}
        </div>
      )}
      {install?.phase === "installing" && (
        <p className="settings-update-status" role="status">
          {tr`正在安装并重新启动…`}
        </p>
      )}
      {downloaded && (
        <p className="settings-update-status" role="status">
          {tr`已下载，重新启动后完成更新`}
        </p>
      )}
      {shownError && (
        <p className="form-error" role="alert">
          {shownError}
        </p>
      )}
      <div className="app-update-actions">
        {downloaded ? (
          <button
            type="button"
            className="primary"
            onClick={() => act(restartToInstall)}
          >
            <RotateCw size={15} />
            {tr`重新启动并安装`}
          </button>
        ) : (
          <button
            type="button"
            className="primary"
            disabled={busy}
            onClick={() => act(downloadAndRestart)}
          >
            <Download size={15} />
            {tr`下载并重新启动`}
          </button>
        )}
        <button type="button" className="secondary" onClick={openRelease}>
          <ExternalLink size={15} />
          {tr`在 GitHub 查看`}
        </button>
      </div>
    </section>
  );
}
