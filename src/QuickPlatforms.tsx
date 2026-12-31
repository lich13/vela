import { tr } from "./i18n";
import { useEffect } from "react";
import { CircleAlert, Snowflake } from "lucide-react";
import { quickClientName } from "./ClientSelection";
import { gateways } from "./gateway-actions";
import { routesTo } from "./gateway-routing";
import { useFreeze } from "./QuickFreeze";
import { subscriptions } from "./subscriptions";
import type { ClientId, GatewayState, Provider } from "./types";

const stands = {
  attention: tr`需处理`,
  frozen: tr`已冻结`,
  running: tr`运行中`,
  piOnly: tr`仅为 pi 运行`,
  stopped: tr`已停用`,
};

/** Whether the provider can be sent a request as it stands: it has a key, and
 * in endless mode is asked again through any rest but a hard rejection's. */
const ready = ({ account, endlessMode, health }: Provider) =>
  account?.available !== false &&
  (health.available ||
    (endlessMode && health.cooldownReason !== "hard_rejection"));

/**
 * How a gateway stands (`platform_state` in quick_model.rs): what needs the
 * user's hand first, as one that runs with no provider to send a request to
 * now, then what holds its requests back, then what runs. A provider that is
 * only full has a request wait a little, which is nothing to see to.
 */
function standing(state: GatewayState, frozen: boolean): keyof typeof stands {
  if (
    state.error ||
    state.resumeError ||
    state.recoveryPending ||
    ((state.running || state.piOnly) &&
      !state.providers.some((p) => routesTo(p, state) && ready(p)))
  )
    return "attention";
  if (frozen) return "frozen";
  if (state.running) return "running";
  return state.piOnly ? "piOnly" : "stopped";
}

function Platform({
  id,
  chosen,
  known,
  disabled,
  select,
}: {
  id: ClientId;
  chosen: boolean;
  known: boolean;
  disabled: boolean;
  select: (id: ClientId) => void;
}) {
  const { value } = gateways.use(id);
  const { state: freeze } = useFreeze();
  const frozen = freeze?.clients.find((c) => c.clientId === id)?.frozen;
  const state = known && value ? standing(value, !!frozen) : undefined;
  return (
    <button
      type="button"
      data-client={id}
      data-client-switch
      disabled={disabled}
      aria-pressed={chosen}
      title={state && stands[state]}
      onClick={() => select(id)}
    >
      {state === "attention" ? (
        <CircleAlert size={12} className="warning" aria-hidden="true" />
      ) : state === "frozen" ? (
        <Snowflake size={12} className="quick-frozen" aria-hidden="true" />
      ) : (
        state && <i className="dot" data-state={state} />
      )}
      {quickClientName(id)}
    </button>
  );
}

/** The platforms the panel shows, and how the gateway of each stands. */
export default function QuickPlatforms({
  client,
  clients,
  known,
  disabled,
  select,
}: {
  client: ClientId;
  clients: ClientId[];
  /** The instance answers: how its gateways stand is what was read last. */
  known: boolean;
  disabled: boolean;
  select: (id: ClientId) => void;
}) {
  const others = clients.filter((id) => id !== client).join();
  useEffect(() => {
    // The one chosen is read again where it is shown.
    const events = subscriptions(() => {});
    events.watch("panel-visibility", (visible) => {
      if (visible)
        for (const id of others.split(",").filter(Boolean))
          void gateways.entry(id as ClientId).refresh();
    });
    return events.dispose;
  }, [others]);
  return (
    <nav className="segmented quick-platforms" aria-label={tr`客户端`}>
      {clients.map((id) => (
        <Platform
          key={id}
          id={id}
          chosen={id === client}
          known={known}
          disabled={disabled}
          select={select}
        />
      ))}
    </nav>
  );
}
