import { said, tr } from "./i18n";
import "./styles/usage-forms.css";
import { useState } from "react";
import { Drawer } from "./Drawer";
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
  const [draft, setDraft] = useState(state.settings),
    [busy, setBusy] = useState(false),
    [error, setError] = useTransientError();
  const run = async (
    name: "set_usage_settings" | "sync_usage",
    args: { rebuild?: string } = {},
  ) => {
    if (busy) return;
    setBusy(true);
    setError("");
    try {
      if (name === "set_usage_settings") {
        const { recording, autoSync } = draft;
        onChange(await changeUsageSettings(() => ({ recording, autoSync })));
      } else {
        onChange(await command(name, args));
      }
    } catch (e) {
      setError(errorOf(e).message);
    } finally {
      setBusy(false);
    }
  };
  const dirty =
    draft.recording !== state.settings.recording ||
    draft.autoSync !== state.settings.autoSync;
  const close = async () => {
    if (busy) return;
    if (dirty && !(await confirmAction(tr`放弃未保存的设置？`))) return;
    onClose();
  };
  return (
    <Drawer title={tr`数据来源`} onClose={() => void close()}>
      <div className="group usage-source-list">
        {["proxy", "codex", "claude", "grok", "antigravity", "pi"].map((id) => (
          <div key={id}>
            <b>{id === "proxy" ? tr`网关` : clientName(id)}</b>
            <span>{tr`${numeric(counts[id] ?? 0)} 条`}</span>
            {state.reports[id] && (
              <span>
                {tr`导入 ${numeric(state.reports[id].imported)} · 合并 ${numeric(state.reports[id].merged ?? 0)} · 待核对 ${numeric(state.reports[id].pending ?? 0)}${state.syncing
                  ? ` · ${state.reports[id].files}/${state.reports[id].totalFiles ?? 0}`
                  : ""}`}
              </span>
            )}
            {!!state.reports[id]?.historicalBefore && (
              <span>{tr`历史日汇总已保留`}</span>
            )}
            {state.reports[id]?.completedAt && (
              <time>{date(state.reports[id].completedAt!)}</time>
            )}
            {!!state.reports[id]?.errors && (
              <span className="form-error">
                {state.reports[id].lastError
                  ? tr`${state.reports[id].errors} 项未同步：${said(state.reports[id].lastError)}`
                  : tr`${state.reports[id].errors} 项未同步`}
              </span>
            )}
          </div>
        ))}
      </div>
      <div className="usage-actions usage-source-actions">
        <button
          className="secondary compact"
          disabled={busy || state.syncing}
          onClick={() => void run("sync_usage")}
        >
          {tr`同步会话`}
        </button>
        <button
          className="secondary compact"
          disabled={busy || state.syncing}
          onClick={() =>
            void confirmAction(tr`重建 Codex 会话用量？网关记录和会话文件已清理的记录会保留。`, tr`重建`).then(
              (ok) => {
                if (ok) return run("sync_usage", { rebuild: "codex" });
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
              if (ok) return run("sync_usage", { rebuild: "claude" });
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
              if (ok) return run("sync_usage", { rebuild: "grok" });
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
                if (ok) return run("sync_usage", { rebuild: "pi" });
              },
            )
          }
        >
          {tr`重建 pi 用量`}
        </button>
        <button
          className="secondary compact"
          disabled={busy || state.syncing}
          onClick={() => void run("sync_usage", { rebuild: "antigravity" })}
        >
          {tr`补全 Antigravity 历史`}
        </button>
      </div>
      <form
        onSubmit={(e) => {
          e.preventDefault();
          void run("set_usage_settings");
        }}
      >
        <div className="group">
          <label className="group-row">
            <span className="row-copy">{tr`记录网关用量`}</span>
            <input
              type="checkbox"
              checked={draft.recording}
              onChange={(e) =>
                setDraft({ ...draft, recording: e.target.checked })
              }
            />
          </label>
          <label className="group-row">
            <span className="row-copy">{tr`自动同步会话`}</span>
            <input
              type="checkbox"
              checked={draft.autoSync}
              onChange={(e) => setDraft({ ...draft, autoSync: e.target.checked })}
            />
          </label>
        </div>
        {error && (
          <p role="alert" className="form-error">
            {error}
          </p>
        )}
        <div className="form-actions">
          <button
            type="button"
            className="secondary"
            disabled={busy}
            onClick={() => void close()}
          >
            {tr`关闭`}
          </button>
          <button className="primary" disabled={busy}>
            {tr`保存`}
          </button>
        </div>
      </form>
    </Drawer>
  );
}
