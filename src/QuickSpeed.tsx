import { slot, tr, woven } from "./i18n";
import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { quickClientName } from "./ClientSelection";
import { enabledClients, useQuickPreferences } from "./enabled-clients";
import { useInstance } from "./instance";
import { refit } from "./quick-height";
import Speedometer from "./Speedometer";
import type { ClientId } from "./types";
import { idleRate, speedColors, speedLabel, useUsageSpeed } from "./usage-speed";
import type { UsageRate } from "./usage-types";
import { useVisible } from "./visibility";

/** Usage names the Antigravity gateway `antigravity`; the panel's id is `agy`. */
const usageName = (id: ClientId) => (id === "agy" ? "antigravity" : id);
const spends = (rate: UsageRate) => rate.level > 0 || rate.unpriced;

/** How long the room of a reading is kept for the one that is to follow. */
const WAITED_MS = 2500;

/**
 * How fast the instance is spending right now: one line while it spends
 * nothing, and once it does every platform together on the large dial, and
 * each platform the panel shows on a small one. It reads only while the panel
 * is on screen, and is not there until something is read.
 */
export default function QuickSpeed() {
  const { state } = useInstance();
  // The panel's own state reports what fails here; a dial has nothing to add.
  const visible = useVisible("panel-visibility", () => {});
  const speed = useUsageSpeed(visible);
  const prefs = useQuickPreferences();
  // What was last read holds its place, unseen, until the panel is up again
  // and the next is read: nothing jumps as it opens.
  const [last, setLast] = useState(speed);
  if (speed && speed !== last) setLast(speed);
  useEffect(() => {
    if (speed || !visible || !last) return;
    const timer = setTimeout(() => setLast(null), WAITED_MS);
    return () => clearTimeout(timer);
  }, [speed, visible, last]);
  // The dials stay once something was spent while the panel is up.
  const [dials, setDials] = useState(false);
  const opened = useRef(true);
  useLayoutEffect(() => {
    if (!visible) opened.current = true;
    if (!visible || !speed) return;
    if (spends(speed)) setDials(true);
    else if (opened.current && dials) {
      setDials(false);
      refit();
    }
    opened.current = false;
  }, [speed, visible]);
  if (!last) return null;
  const hidden = speed ? undefined : ({ visibility: "hidden" } as const);
  if (!dials)
    return (
      <section className="quick-speed-line" aria-label={tr`实时速率`} style={hidden}>
        {woven(
          tr`总速率 ${slot(0)}`,
          <span title={`$${last.costPerHour}/h`}>{speedLabel(last)}</span>,
        )}
      </section>
    );
  return (
    <section className="quick-speed group" aria-label={tr`实时速率`} style={hidden}>
      <Speedometer
        size="large"
        rate={last}
        label={tr`总速率`}
        name={tr`总速率`}
        marks={last.dial}
      />
      <div className="quick-speed-clients">
        {enabledClients(prefs, state.active).map((id) => {
          const name = quickClientName(id);
          return (
            <Speedometer
              key={id}
              rate={last.clients.find((c) => c.id === usageName(id)) ?? idleRate}
              label={tr`${name} 速率`}
              name={name}
              color={speedColors[usageName(id)]}
            />
          );
        })}
      </div>
    </section>
  );
}
