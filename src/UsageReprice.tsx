import { said, tr } from "./i18n";
import { useEffect, useState } from "react";
import { ModalFrame } from "./Modal";
import { useCommand } from "./pinned";
import { errorOf } from "./types";
import { dollars } from "./usage-format";
import {
  numeric,
  type PricingView,
  type RepricePreview,
  type RepriceProgress,
  type RepriceScope,
} from "./usage-types";
import "./styles/usage-forms.css";

/** What history would come to by the prices of now, before it is made to. */
export default function UsageReprice({
  scope,
  found,
  onBegun,
  onClose,
}: {
  scope: RepriceScope;
  /** The answer for `scope`, where it was asked for already. */
  found?: RepricePreview;
  onBegun: (view: PricingView) => void;
  onClose: () => void;
}) {
  const command = useCommand();
  const [preview, setPreview] = useState(found);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  useEffect(() => {
    if (preview) return;
    let dropped = false;
    void command("preview_reprice", { scope }).then(
      (preview) => {
        if (!dropped) setPreview(preview);
      },
      (e) => {
        if (!dropped) setError(errorOf(e).message);
      },
    );
    return () => {
      dropped = true;
    };
  }, [preview, scope, command]);
  const token = preview?.requests ? preview.token : null;
  const begin = async () => {
    if (!token) return;
    setBusy(true);
    setError("");
    try {
      onBegun(await command("reprice_usage", { token }));
      onClose();
    } catch (e) {
      // It holds for the prices and the records it was asked of alone.
      setError(errorOf(e).message);
      setPreview(undefined);
    } finally {
      setBusy(false);
    }
  };
  return (
    <ModalFrame
      title={tr`重算历史`}
      close={onClose}
      backdrop
      className="modal usage-reprice"
    >
      {!preview && !error && (
        <p className="muted" role="status">
          {tr`正在按当前价格试算…`}
        </p>
      )}
      {preview?.requests === 0 && <p>{tr`历史费用与当前价格一致`}</p>}
      {token && (
        <>
          <p className="usage-reprice-sum">
            <span>{tr`${numeric(preview!.requests)} 个请求`}</span>
            <strong>
              {dollars(preview!.before)} → {dollars(preview!.after)}
            </strong>
          </p>
          <div className="usage-reprice-models">
            <table className="usage-charges" aria-label={tr`各模型的变化`}>
              <thead>
                <tr>
                  <th>{tr`模型`}</th>
                  <th>{tr`请求`}</th>
                  <th>{tr`现在`}</th>
                  <th>{tr`重算后`}</th>
                </tr>
              </thead>
              <tbody>
                {preview!.models.map((one) => (
                  <tr key={one.model}>
                    <th scope="row">{one.model}</th>
                    <td>{numeric(one.requests)}</td>
                    <td>{dollars(one.before)}</td>
                    <td>{dollars(one.after)}</td>
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
        </>
      )}
      {preview && preview.archived > 0 && (
        <p className="muted">
          {tr`另有 ${numeric(preview.archived)} 个已归档的请求保持原费用`}
        </p>
      )}
      {error && (
        <p className="form-error" role="alert">
          {error}
        </p>
      )}
      <div className="modal-actions">
        <button type="button" disabled={busy} onClick={onClose}>
          {token ? tr`取消` : tr`关闭`}
        </button>
        {token && (
          <button
            type="button"
            className="primary"
            disabled={busy}
            onClick={() => void begin()}
          >
            {tr`重算`}
          </button>
        )}
      </div>
    </ModalFrame>
  );
}

/** How far history is priced anew, or how that ended. */
export function RepriceStatus({
  progress,
}: {
  progress: RepriceProgress;
}) {
  if (progress.error)
    return (
      <p role="alert" className="usage-reprice-status form-error">
        {tr`重算历史没有完成：${said(progress.error)}`}
      </p>
    );
  return (
    <div role="status" className="usage-reprice-status">
      {progress.finishedAt === null ? (
        <>
          <span>
            {tr`正在重算历史 ${numeric(progress.done)} / ${numeric(progress.total)}`}
          </span>
          <progress value={progress.done} max={progress.total || 1} />
        </>
      ) : (
        <span>{tr`已重算 ${numeric(progress.done)} 条历史记录`}</span>
      )}
    </div>
  );
}
