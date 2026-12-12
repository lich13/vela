import { useState } from "react";
import type { GatewayEdit } from "./bridge-contracts";
import { confirmAction } from "./confirmation";
import { piDefaultNotice, piNodeNotes } from "./pi-gateway";
import type { PiGatewayInfo } from "./types";

/**
 * pi's part of the gateway page's first row: what stands of its own files,
 * writing the node again once it was changed outside, and the default model.
 */
export default function PiGatewayControls({
  pi,
  running,
  busy,
  syncError,
  run,
  edit,
  notify,
}: {
  pi: PiGatewayInfo | null | undefined;
  running: boolean;
  busy: boolean;
  /** Why the node could not be brought up to date. */
  syncError: string | null | undefined;
  run: (fn: () => Promise<void>) => void;
  edit: (payload: GatewayEdit) => Promise<void>;
  notify: (message: string) => void;
}) {
  const [choice, setChoice] = useState("");
  if (!pi) return null;
  const ids = pi.models.map((m) => m.id);
  // A default no longer in the node stays listed until it is changed.
  if (pi.defaultModel && !ids.includes(pi.defaultModel))
    ids.unshift(pi.defaultModel);
  const model =
    pi.defaultModel ?? (ids.includes(choice) ? choice : (ids[0] ?? ""));
  const setDefault = (next: string | null) =>
    run(async () => {
      await edit({ op: "setPiDefault", model: next });
      notify(piDefaultNotice(next));
    });
  const rewrite = async () => {
    if (
      await confirmAction(
        "用网关当前的模型覆盖 models.json 中被修改的 vela 节点？",
        "重新写入",
      )
    )
      run(async () => {
        await edit({ op: "rewritePiNode" });
        notify("已重新写入 vela 节点");
      });
  };
  return (
    <>
      {piNodeNotes(pi).map((note) => (
        <span key={note} className="muted">
          {note}
        </span>
      ))}
      {running && pi.node === "modified" && (
        <button className="secondary" disabled={busy} onClick={rewrite}>
          重新写入
        </button>
      )}
      {running && ids.length > 0 && (
        <span className="pi-default">
          <label>
            <input
              type="checkbox"
              checked={pi.defaultModel != null}
              disabled={busy}
              onChange={(e) => setDefault(e.target.checked ? model : null)}
            />
            设为 pi 默认模型
          </label>
          <select
            aria-label="pi 默认模型"
            value={model}
            disabled={busy}
            onChange={(e) => {
              setChoice(e.target.value);
              if (pi.defaultModel != null) setDefault(e.target.value);
            }}
          >
            {ids.map((id) => (
              <option key={id} value={id}>
                {id}
              </option>
            ))}
          </select>
        </span>
      )}
      {running && syncError && (
        <span className="form-error" role="alert">
          {syncError}
        </span>
      )}
    </>
  );
}
