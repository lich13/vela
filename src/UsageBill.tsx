import { tr } from "./i18n";
import "./styles/usage-forms.css";
import { useState } from "react";
import Modal from "./Modal";
import { command } from "./bridge";
import { errorOf } from "./types";
import { useTransientError } from "./transient-error";
import { localSecond } from "./usage-format";
import type { BillExport } from "./usage-types";

export function billTime(value: string, bound: "start" | "end" = "start") {
  const trimmed = value.trim().replace(" ", "T");
  const normalized = /^\d{4}-\d{2}-\d{2}$/.test(trimmed)
    ? `${trimmed}T${bound === "end" ? "23:59:59" : "00:00:00"}`
    : /^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}$/.test(trimmed)
      ? `${trimmed}:${bound === "end" ? "59" : "00"}`
      : trimmed;
  const at = new Date(normalized).getTime();
  return Number.isFinite(at) && localSecond(at) === normalized ? at : null;
}
export default function UsageBill({
  client,
  start,
  end,
  close,
  saved,
}: {
  /** The platform the page is narrowed to, if it is. */
  client?: string;
  start?: number;
  end?: number;
  close: () => void;
  saved: (result: BillExport) => void;
}) {
  const [clients, setClients] = useState(() =>
    // The others have no bill of their own to export.
    client && ["claude", "antigravity", "pi"].includes(client) ? client : "all",
  );
  const [from, setFrom] = useState(localSecond(start ?? 0));
  const [to, setTo] = useState(localSecond(end ?? Date.now()));
  const [clean, setClean] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useTransientError();
  const zone = Intl.DateTimeFormat().resolvedOptions().timeZone;
  const first = billTime(from, "start"),
    last = billTime(to, "end");
  const valid = first !== null && last !== null && first >= 0 && last >= first;
  const display = (value: string) => value.replace("T", " ");
  return (
    <Modal
      title={tr`导出账单`}
      close={close}
      busy={busy}
      className="usage-bill-modal"
    >
      <form
        className="usage-bill-form"
        onSubmit={async (event) => {
          event.preventDefault();
          if (!valid || busy) return;
          setBusy(true);
          setError("");
          try {
            const result = await command("export_usage_bill", {
              request: {
                clients:
                  clients === "all"
                    ? ["claude", "antigravity", "pi"]
                    : clients === "both"
                      ? ["claude", "antigravity"]
                      : [clients],
                start: first!,
                end: last!,
                timezone: zone,
                clean,
              },
            });
            if (result) saved(result);
          } catch (e) {
            setError(errorOf(e).message);
          } finally {
            setBusy(false);
          }
        }}
      >
        <label>
          {tr`客户端`}
          <select
            value={clients}
            disabled={busy}
            onChange={(e) => setClients(e.target.value)}
          >
            <option value="all">{tr`Claude Code、Antigravity 与 pi`}</option>
            <option value="both">{tr`Claude Code 与 Antigravity`}</option>
            <option value="claude">Claude Code</option>
            <option value="antigravity">Antigravity</option>
            <option value="pi">pi</option>
          </select>
        </label>
        <div className="usage-bill-times">
          <label>
            {tr`开始`}
            <input
              type="datetime-local"
              step="1"
              value={from}
              disabled={busy}
              onChange={(e) =>
                setFrom(
                  e.target.value.length === 16
                    ? `${e.target.value}:00`
                    : e.target.value,
                )
              }
              required
            />
          </label>
          <label>
            {tr`结束`}
            <input
              type="datetime-local"
              step="1"
              value={to}
              disabled={busy}
              onChange={(e) =>
                setTo(
                  e.target.value.length === 16
                    ? `${e.target.value}:59`
                    : e.target.value,
                )
              }
              required
            />
          </label>
        </div>
        <label className="usage-bill-clean">
          <input
            type="checkbox"
            checked={clean}
            disabled={busy}
            onChange={(e) => setClean(e.target.checked)}
          />
          <span>{tr`删除历史记录用量`}</span>
        </label>
        <dl className="usage-bill-scope">
          <dt>{tr`时区`}</dt>
          <dd>{zone}</dd>
          {clean && (
            <>
              <dt>{tr`清理范围`}</dt>
              <dd>
                {tr`所选客户端 ${display(from)} 至 ${display(to)} 的已导出明细与统计汇总。`}
              </dd>
            </>
          )}
        </dl>
        {error && (
          <p role="alert" className="form-error">
            {error}
          </p>
        )}
        <div className="modal-actions">
          <button type="button" disabled={busy} onClick={close}>
            {tr`取消`}
          </button>
          <button className="primary" disabled={busy || !valid}>
            {busy ? tr`正在导出…` : clean ? tr`导出并清理` : tr`开始导出`}
          </button>
        </div>
      </form>
    </Modal>
  );
}
