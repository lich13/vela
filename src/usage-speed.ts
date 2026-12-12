import { useEffect, useState } from "react";
import { command } from "./bridge";
import { useInstance } from "./instance";
import type { UsageRate, UsageSpeed } from "./usage-types";

/** What a dial reads of something that is spending nothing. */
export const idleRate: UsageRate = {
  costPerHour: "0",
  level: 0,
  unpriced: false,
};

/** The colour each client's dial is lit in, by the name usage knows it by. */
export const speedColors: Record<string, string> = {
  codex: "var(--accent)",
  claude: "var(--accent-blue)",
  antigravity: "var(--accent-violet)",
  grok: "var(--accent-amber)",
  dsh: "var(--accent-emerald)",
  pi: "var(--accent-fuchsia)",
};

/**
 * A rate in figures: the more it is, the fewer decimals it is given, so a
 * reading stays about as wide whatever it reads.
 */
export function speedLabel(rate: UsageRate): string {
  if (rate.unpriced) return "未定价";
  const raw = Number(rate.costPerHour);
  const perHour = Number.isFinite(raw) && raw > 0 ? raw : 0;
  const digits = perHour >= 99.95 ? 0 : perHour >= 9.995 ? 1 : 2;
  return `$${perHour.toFixed(digits)}/h`;
}

function sameRate(a: UsageRate, b: UsageRate): boolean {
  return (
    a.costPerHour === b.costPerHour &&
    a.level === b.level &&
    a.unpriced === b.unpriced
  );
}

function sameSpeed(a: UsageSpeed | null, b: UsageSpeed | null): boolean {
  if (a === b) return true;
  if (!a || !b) return false;
  if (!sameRate(a, b)) return false;
  if (a.dial.length !== b.dial.length) return false;
  for (let i = 0; i < a.dial.length; i++) {
    if (
      a.dial[i].label !== b.dial[i].label ||
      a.dial[i].level !== b.dial[i].level
    )
      return false;
  }
  if (a.clients.length !== b.clients.length) return false;
  for (let i = 0; i < a.clients.length; i++) {
    if (
      a.clients[i].id !== b.clients[i].id ||
      !sameRate(a.clients[i], b.clients[i])
    )
      return false;
  }
  if (a.accounts.length !== b.accounts.length) return false;
  for (let i = 0; i < a.accounts.length; i++) {
    const aa = a.accounts[i];
    const ba = b.accounts[i];
    if (aa.id !== ba.id || aa.tracks.length !== ba.tracks.length) return false;
    for (let j = 0; j < aa.tracks.length; j++) {
      if (
        aa.tracks[j].id !== ba.tracks[j].id ||
        !sameRate(aa.tracks[j], ba.tracks[j])
      )
        return false;
    }
  }
  return true;
}

/**
 * How fast the instance shown is spending, read at once and then every two
 * seconds for as long as `active`. Null until it is read, where a reading
 * fails and once it is no longer asked for: a dial reads what is being spent
 * now, or is not there. A server that is not connected is not asked: asking
 * is what reaches for it again, and the dials are no reason to.
 */
export function useUsageSpeed(wanted: boolean): UsageSpeed | null {
  const { key: instance, remote, state } = useInstance();
  const active = wanted && (!remote || state.connection.status === "connected");
  // The reading, and the instance it was asked of.
  const [read, setRead] = useState<{
    instance: string;
    speed: UsageSpeed | null;
  } | null>(null);
  useEffect(() => {
    if (!active) return;
    let stopped = false;
    let asking = false;
    const ask = async () => {
      // A reading slower than the turns is waited for, not asked for again.
      if (asking) return;
      asking = true;
      let speed: UsageSpeed | null = null;
      try {
        speed = await command("get_usage_speed");
      } catch {
        // A failure every two seconds is no news to keep telling: the dials
        // go, and come back with the next reading.
      }
      asking = false;
      if (!stopped)
        setRead((prev) =>
          prev && prev.instance === instance && sameSpeed(prev.speed, speed)
            ? prev
            : { instance, speed },
        );
    };
    void ask();
    const timer = setInterval(() => void ask(), 2000);
    return () => {
      stopped = true;
      clearInterval(timer);
      setRead(null);
    };
  }, [active, instance]);
  // What was read while it was asked for and of this instance: the render
  // that stops the asking already shows nothing.
  return active && read?.instance === instance ? read.speed : null;
}
