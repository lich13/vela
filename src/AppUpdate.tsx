import { useEffect, useState } from "react";
import { Download, ExternalLink } from "lucide-react";
import { channel, command } from "./bridge";
import { confirmAction } from "./confirmation";
import { errorOf, type UpdateInfo, type UpdateProgress } from "./types";

type Phase =
  | { step: "idle" }
  | { step: "downloading"; received: number; total: number | null }
  | { step: "installing" };

const megabytes = (bytes: number) => (bytes / 1024 / 1024).toFixed(1);

/**
 * The release the last check found: its notes, and installing it in place.
 * The app restarts once the download is verified; a failure leaves the way
 * to the release page.
 */
export default function AppUpdate({
  update,
  onBusyChange,
}: {
  update: UpdateInfo;
  /** Told while a download or install runs, and when it stopped. */
  onBusyChange?: (busy: boolean) => void;
}) {
  const [phase, setPhase] = useState<Phase>({ step: "idle" });
  const [error, setError] = useState("");
  const version = update.latestVersion ?? "";
  const busy = phase.step !== "idle";
  useEffect(() => onBusyChange?.(busy), [busy, onBusyChange]);
  useEffect(() => () => onBusyChange?.(false), [onBusyChange]);
  const install = async () => {
    if (
      !(await confirmAction(
        "会停止网关并重新启动 Vela，进行中的请求会中断。",
        "下载并重新启动",
      ))
    )
      return;
    setError("");
    setPhase({ step: "downloading", received: 0, total: null });
    try {
      await command("install_update", {
        version,
        channel: channel<UpdateProgress>((progress) =>
          setPhase(
            progress.phase === "installing"
              ? { step: "installing" }
              : {
                  step: "downloading",
                  received: progress.received,
                  total: progress.total,
                },
          ),
        ),
      });
      // The app is restarting.
      setPhase({ step: "installing" });
    } catch (e) {
      setPhase({ step: "idle" });
      setError(errorOf(e).message);
    }
  };
  const openRelease = () => {
    void command("open_update_release").catch((e) =>
      setError(errorOf(e).message),
    );
  };
  return (
    <section className="app-update" aria-label={`v${version} 更新`}>
      {update.notes && <div className="app-update-notes">{update.notes}</div>}
      {phase.step === "downloading" && (
        <div className="app-update-progress">
          {phase.total ? (
            <>
              <progress
                aria-label="下载进度"
                value={phase.received}
                max={phase.total}
              />
              <span>
                {Math.min(100, Math.floor((phase.received / phase.total) * 100))}
                %
              </span>
            </>
          ) : (
            <>
              <progress aria-label="下载进度" />
              <span>已下载 {megabytes(phase.received)} MB</span>
            </>
          )}
        </div>
      )}
      {phase.step === "installing" && (
        <p className="settings-update-status" role="status">
          正在安装并重新启动…
        </p>
      )}
      {error && (
        <p className="form-error" role="alert">
          {error}
        </p>
      )}
      <div className="app-update-actions">
        <button
          type="button"
          className="primary"
          disabled={busy}
          onClick={() => void install()}
        >
          <Download size={15} />
          下载并重新启动
        </button>
        <button type="button" className="secondary" onClick={openRelease}>
          <ExternalLink size={15} />
          在 GitHub 查看
        </button>
      </div>
    </section>
  );
}
