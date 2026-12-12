import { useState } from "react";
import type { GatewayEdit } from "./bridge-contracts";
import { confirmAction } from "./confirmation";
import { piDefaultNotice, piModifiedNodes, piNodeNotes } from "./pi-gateway";
import type { PiGatewayInfo } from "./types";

/** A model of one of the gateway's nodes, as the default list offers it. */
type Choice = { provider: string; model: string };
/** pi's own models by their ids, a link's as pi names them: `vela-codex/<id>`. */
const label = ({ provider, model }: Choice) =>
  provider === "vela" ? model : `${provider}/${model}`;

/**
 * pi's part of the gateway page's first row: what stands of its own files,
 * writing the nodes again once they were changed outside, and the default
 * model, of pi's own node or a link's.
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
  const choices: Choice[] = [
    ...pi.models.map((m) => ({ provider: "vela", model: m.id })),
    ...(pi.links ?? []).flatMap((link) =>
      link.models.map((m) => ({ provider: link.nodeName, model: m.id })),
    ),
  ];
  const current: Choice | null = pi.defaultModel
    ? { provider: pi.defaultProvider ?? "vela", model: pi.defaultModel }
    : null;
  // A default no longer in its node stays listed until it is changed.
  if (current && !choices.some((c) => label(c) === label(current)))
    choices.unshift(current);
  const values = choices.map(label);
  const value = current
    ? label(current)
    : values.includes(choice)
      ? choice
      : (values[0] ?? "");
  const setDefault = (next: string | null) =>
    run(async () => {
      const picked = choices.find((c) => label(c) === next) ?? null;
      await edit({
        op: "setPiDefault",
        model: picked?.model ?? null,
        // Left out for pi's own node, as an instance from before links takes it.
        ...(picked && picked.provider !== "vela"
          ? { provider: picked.provider }
          : {}),
      });
      notify(piDefaultNotice(picked && next));
    });
  const modified = piModifiedNodes(pi);
  const rewrite = async () => {
    const names = modified.join("、");
    if (
      await confirmAction(
        `用网关当前的模型覆盖 models.json 中被修改的 ${names} 节点？`,
        "重新写入",
      )
    )
      run(async () => {
        await edit({ op: "rewritePiNode" });
        notify(`已重新写入 ${names} 节点`);
      });
  };
  return (
    <>
      {piNodeNotes(pi).map((note) => (
        <span key={note} className="muted">
          {note}
        </span>
      ))}
      {running && modified.length > 0 && (
        <button className="secondary" disabled={busy} onClick={rewrite}>
          重新写入
        </button>
      )}
      {running && values.length > 0 && (
        <span className="pi-default">
          <label>
            <input
              type="checkbox"
              checked={current != null}
              disabled={busy}
              onChange={(e) => setDefault(e.target.checked ? value : null)}
            />
            设为 pi 默认模型
          </label>
          <select
            aria-label="pi 默认模型"
            value={value}
            disabled={busy}
            onChange={(e) => {
              setChoice(e.target.value);
              if (current != null) setDefault(e.target.value);
            }}
          >
            {values.map((id) => (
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
