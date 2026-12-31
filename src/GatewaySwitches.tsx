import { tr } from "./i18n";
import { Pi, Power } from "lucide-react";
import type { gatewayActions } from "./gateway-actions";
import type { GatewayState } from "./types";

/** Whom a gateway runs for, and how it picks a provider. */
export default function GatewaySwitches({
  state,
  actions: { current, runs, turn, stop, mode },
  name,
  busy,
  takeover,
}: {
  state: GatewayState;
  actions: ReturnType<typeof gatewayActions>;
  /** The platform, where several stand on one page. */
  name?: string;
  busy: boolean;
  takeover: boolean;
}) {
  const label = (what: string) => (name ? `${name} ${what}` : what);
  return (
    <>
      {!state.running && state.recoveryPending ? (
        <button
          type="button"
          className="primary"
          disabled={busy || !takeover}
          onClick={stop}
        >
          <Power size={15} />
          {tr`恢复配置`}
        </button>
      ) : (
        <div
          className="segmented"
          role="group"
          aria-label={label(tr`运行状态`)}
        >
          {runs.map(([to, text, title]) => (
            <button
              key={to}
              type="button"
              disabled={busy || !takeover}
              aria-pressed={current === to}
              title={title}
              onClick={() => turn(to)}
            >
              {to === "pi" ? <Pi size={14} /> : to === "on" && <Power size={14} />}
              {text}
            </button>
          ))}
        </div>
      )}
      <div className="segmented" role="group" aria-label={label(tr`路由模式`)}>
        {(
          [
            ["manual", tr`手动`],
            ["auto", tr`自动`],
          ] as const
        ).map(([to, text]) => (
          <button
            key={to}
            type="button"
            disabled={busy}
            aria-pressed={state.mode === to}
            onClick={() => mode(to)}
          >
            {text}
          </button>
        ))}
      </div>
    </>
  );
}
