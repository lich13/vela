import { said, tr } from "./i18n";
import { Download, RotateCw } from "lucide-react";
import { updateTo, useUpdating } from "./app-update";
import type { AppInstall } from "./types";

type Release = {
  version: string;
  /** Where an install of Vela stands, as the app keeps it. */
  install: AppInstall | null;
};

const megabytes = (bytes: number) => (bytes / 1024 / 1024).toFixed(1);

/** Whether the app is taken up with an install, of whichever version. */
export const installing = (install: AppInstall | null) =>
  install?.phase === "downloading" || install?.phase === "installing";

/** Why the update did not go through, until it is tried again. */
export function UpdateError({ version, install }: Release) {
  const { busy, error } = useUpdating();
  const failed =
    install?.phase === "failed" && install.version === version
      ? said(install.error)
      : "";
  if (busy || !(error || failed)) return null;
  return (
    <p className="form-error" role="alert">
      {error || failed}
    </p>
  );
}

/**
 * Updates Vela to `version` with one press: downloads it, waits for the
 * requests under way, which a second press does not, installs it and restarts.
 * How far that is stands in the button.
 */
export default function UpdateButton({ version, install }: Release) {
  const { busy, waiting, error } = useUpdating();
  const at = install?.version === version ? install.phase : null;
  let label = tr`更新到 v${version}`;
  if (install?.phase === "downloading")
    label = install.total
      ? tr`正在下载 ${Math.min(100, Math.floor((install.received / install.total) * 100))}%`
      : tr`已下载 ${megabytes(install.received)} MB`;
  else if (install?.phase === "installing") label = tr`正在重新启动…`;
  else if (waiting) label = tr`等请求结束后重启`;
  else if (at === "downloaded") label = tr`重新启动`;
  else if (!busy && (error || at === "failed")) label = tr`重试更新`;
  const Icon = at === "downloaded" || at === "installing" ? RotateCw : Download;
  return (
    <button
      type="button"
      className="primary update-button"
      disabled={(busy && !waiting) || installing(install)}
      title={
        waiting
          ? tr`立即重新启动，进行中的请求会中断`
          : tr`等进行中的请求结束后重新启动`
      }
      onClick={() => void updateTo(version)}
    >
      <Icon size={14} />
      <span>{label}</span>
      {install?.phase === "downloading" && (
        <progress
          aria-label={tr`下载进度`}
          value={install.total ? install.received : undefined}
          max={install.total ?? undefined}
        />
      )}
    </button>
  );
}
