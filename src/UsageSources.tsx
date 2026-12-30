import { said, tr } from "./i18n";
import "./styles/usage-forms.css";
import { useState } from "react";
import { Drawer } from "./Drawer";
import Switch from "./Switch";
import { command } from "./bridge";
import { errorOf } from "./types";
import { useTransientError } from "./transient-error";
import { confirmAction } from "./confirmation";
import { date } from "./usage-format";
import { changeUsageSettings } from "./usage-settings";
import { clientName, numeric, type UsageState } from "./usage-types";

export default function Sources({
  state,
  counts,
  onClose,
  onChange,
}: {
  state: UsageState;
  counts: Record<string, number>;
  onClose: () => void;
  onChange: (v: UsageState) => void;
}) {
  const [busy, setBusy] = useState(false);
  /** Why a switch did not hold is told here: it stays open until that is known. */
  const [saving, setSaving] = useState(false);
  const [error, setError] = useTransientError();
  const run = async (change: Promise<UsageState>) => {
    setBusy(true);
    setError("");
    try {
      onChange(await change);
    } catch (e) {
      setError(errorOf(e).message);
    } finally {
      setBusy(false);
    }
  };
  const sync = (rebuild?: string) =>
    void run(command("sync_usage", rebuild ? { rebuild } : {}));
  return (
    <Drawer title={tr`数据来源`} busy={saving} onClose={onClose}>
      <div className="group usage-source-list">
        {["proxy", "codex", "claude", "grok", "antigravity", "pi"].map((id) => {
          const report = state.reports[id];
          return (
            <div key={id}>
              <b>{id === "proxy" ? tr`网关` : clientName(id)}</b>
              <span>{tr`${numeric(counts[id] ?? 0)} 条`}</span>
              {report && state.syncing && (
                <span>
                  {report.files}/{report.totalFiles ?? 0}
                </span>
              )}
              {!!report?.pending && (
                <span>{tr`待核对 ${numeric(report.pending)}`}</span>
              )}
              {report?.completedAt && <time>{date(report.completedAt)}</time>}
              {!!report?.errors && (
                <span className="form-error">
                  {report.lastError
                    ? tr`${report.errors} 项未同步：${said(report.lastError)}`
                    : tr`${report.errors} 项未同步`}
                </span>
              )}
            </div>
          );
        })}
      </div>
      <div className="usage-actions usage-source-actions">
        <button
          className="secondary compact"
          disabled={busy || state.syncing}
          onClick={() => sync()}
        >
          {tr`同步会话`}
        </button>
        <button
          className="secondary compact"
          disabled={busy || state.syncing}
          onClick={() =>
            void confirmAction(tr`重建 Codex 会话用量？网关记录和会话文件已清理的记录会保留。`, tr`重建`).then(
              (ok) => {
                if (ok) sync("codex");
              },
            )
          }
        >
          {tr`重建 Codex 用量`}
        </button>
        <button
          className="secondary compact"
          disabled={busy || state.syncing}
          onClick={() =>
            void confirmAction(
              tr`重建 Claude Code 会话用量？网关记录和会话文件已清理的记录会保留。`,
              tr`重建`,
            ).then((ok) => {
              if (ok) sync("claude");
            })
          }
        >
          {tr`重建 Claude 用量`}
        </button>
        <button
          className="secondary compact"
          disabled={busy || state.syncing}
          onClick={() =>
            void confirmAction(
              tr`重建 Grok Build 轮次汇总？网关记录和会话文件已清理的记录会保留。`,
              tr`重建`,
            ).then((ok) => {
              if (ok) sync("grok");
            })
          }
        >
          {tr`重建 Grok 用量`}
        </button>
        <button
          className="secondary compact"
          disabled={busy || state.syncing}
          onClick={() =>
            void confirmAction(tr`重建 pi 会话用量？网关记录和会话文件已清理的记录会保留。`, tr`重建`).then(
              (ok) => {
                if (ok) sync("pi");
              },
            )
          }
        >
          {tr`重建 pi 用量`}
        </button>
        <button
          className="secondary compact"
          disabled={busy || state.syncing}
          onClick={() => sync("antigravity")}
        >
          {tr`补全 Antigravity 历史`}
        </button>
      </div>
      <div className="group">
        {(
          [
            ["recording", tr`记录网关用量`],
            ["autoSync", tr`自动同步会话`],
          ] as const
        ).map(([key, text]) => (
          <div key={key} className="group-row">
            <span className="row-copy">{text}</span>
            <Switch
              label={text}
              checked={state.settings[key]}
              disabled={busy}
              onChange={(on) => {
                setSaving(true);
                void run(changeUsageSettings(() => ({ [key]: on }))).finally(
                  () => setSaving(false),
                );
              }}
            />
          </div>
        ))}
      </div>
      {error && (
        <p role="alert" className="form-error">
          {error}
        </p>
      )}
    </Drawer>
  );
}
