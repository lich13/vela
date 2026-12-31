import { tr } from "./i18n";
import {
  createContext,
  use,
  useEffect,
  useRef,
  useState,
  type CSSProperties,
  type ReactNode,
} from "react";
import { Play, Snowflake } from "lucide-react";
import { command } from "./bridge";
import type { GatewayFreeze } from "./bridge-contracts";
import { useInstance } from "./instance";
import QuickToast from "./QuickToast";
import { subscriptions } from "./subscriptions";
import { errorOf, type ClientId } from "./types";
import { useTransientError } from "./transient-error";
import "./styles/freeze-surface.css";

const FREEZE_DURATION_MS = 1500;
const THAW_DURATION_MS = 860;
const CORNERS = ["nw", "ne", "se", "sw"] as const;

type Surface = "quick" | "main";

function useGatewayFreeze(surface: Surface) {
  // A server that is back is asked again: what happened meanwhile was not told.
  const { state: instance, remote, returns } = useInstance();
  const [state, setState] = useState<GatewayFreeze | null>(null);
  const [busy, setBusy] = useState(false);
  // An unreadable state stays, with 重试, until a read or event succeeds; a
  // failed toggle is shown for a while and leaves the state as it was.
  const [readError, setReadError] = useState("");
  const [actionError, setActionError] = useTransientError();
  const error = readError || actionError;
  const [refresh, setRefresh] = useState(0);
  const [motion, setMotion] = useState<"still" | "freeze" | "thaw">("still");
  const previous = useRef<GatewayFreeze | null>(null);
  const visible = useRef(!document.hidden);
  const accept = (next: GatewayFreeze, animate: boolean) => {
    const wasReady =
      previous.current?.frozen && previous.current.draining === 0;
    const ready = next.frozen && next.draining === 0;
    const reduced = window.matchMedia?.(
      "(prefers-reduced-motion: reduce)",
    ).matches;
    if (
      animate &&
      previous.current &&
      visible.current &&
      !reduced &&
      !!wasReady !== ready
    ) {
      setMotion(ready ? "freeze" : "thaw");
    } else if (!animate || !visible.current || reduced) {
      setMotion("still");
    }
    previous.current = next;
    setState(next);
  };
  useEffect(() => {
    if (motion === "still") return;
    const timer = setTimeout(
      () => setMotion("still"),
      motion === "freeze" ? FREEZE_DURATION_MS : THAW_DURATION_MS,
    );
    return () => clearTimeout(timer);
  }, [motion]);
  const version = useRef(0);
  const locked = useRef(false);
  useEffect(() => {
    let disposed = false;
    const events = subscriptions((e) => setReadError(errorOf(e).message));
    const ready = events.watch("gateway-freeze", (next) => {
      version.current++;
      accept(next, true);
      setReadError("");
    });
    const read = () => {
      if (disposed) return;
      const initial = ++version.current;
      void command("get_gateway_freeze")
        .then((next) => {
          if (disposed || initial !== version.current) return;
          accept(next, false);
          setReadError("");
        })
        .catch((e) => {
          if (!disposed && initial === version.current)
            setReadError(errorOf(e).message);
        });
    };
    const visibility = (shown: boolean) => {
      visible.current = shown;
      version.current++;
      setMotion("still");
      if (shown) void ready.then(read);
    };
    events.watch(
      surface === "quick" ? "panel-visibility" : "app-visibility",
      visibility,
    );
    const documentVisibility = () => visibility(!document.hidden);
    document.addEventListener("visibilitychange", documentVisibility);
    void ready.then(read);
    return () => {
      disposed = true;
      events.dispose();
      document.removeEventListener("visibilitychange", documentVisibility);
    };
  }, [refresh, surface, returns]);
  const draining = !!state?.frozen && state.draining > 0;
  const tone = readError
    ? "red"
    : !state
      ? "neutral"
      : state.partial
        ? "yellow"
        : !state.frozen
          ? "green"
          : draining
            ? "yellow"
            : "ice";
  const label = readError
    ? tr`状态异常`
    : !state
      ? tr`读取状态`
      : state.partial
        ? tr`部分冻结`
        : !state.frozen
          ? tr`未冻结`
          : draining
            ? tr`等待收尾`
            : // It is not this machine that may sleep by then.
              remote
              ? tr`已冻结`
              : tr`可休眠`;
  const machine =
    remote && instance.machines.find((m) => m.id === instance.active)?.name;
  /** What the switch does, by the name of the server; "" for this machine. */
  const named = !machine
    ? ""
    : state?.frozen
      ? tr`解冻 ${machine}`
      : tr`冻结 ${machine}`;
  const edit = async (action: () => Promise<GatewayFreeze>) => {
    if (locked.current) return;
    locked.current = true;
    setBusy(true);
    const current = version.current;
    try {
      const next = await action();
      if (current === version.current) accept(next, true);
      setReadError("");
      setActionError("");
    } finally {
      locked.current = false;
      setBusy(false);
    }
  };
  const setFrozen = (frozen: boolean, clientId?: ClientId) =>
    edit(() =>
      command(
        "set_gateway_frozen",
        clientId ? { frozen, clientId } : { frozen },
      ),
    );
  const setResume = (clientId: ClientId, resumeAt: number | null) =>
    edit(() => command("set_gateway_freeze_resume", { clientId, resumeAt }));
  const retry = () => {
    setState(null);
    setReadError("");
    setActionError("");
    setRefresh((value) => value + 1);
  };
  const toggle = async () => {
    if (locked.current) return;
    if (!state || readError) {
      retry();
      return;
    }
    try {
      await setFrozen(!state.frozen);
    } catch (e) {
      setActionError(errorOf(e).message);
    }
  };
  return {
    state,
    busy,
    error,
    readError,
    actionError,
    dismiss: () => setActionError(""),
    draining,
    tone,
    label,
    named,
    remote,
    toggle,
    motion,
    setFrozen,
    setResume,
    retry,
  };
}

const Freeze = createContext<ReturnType<typeof useGatewayFreeze> | null>(null);

/**
 * Follows the freeze for a whole window: what freezes every platform and what
 * shows each of them go by what is read once.
 */
export function FreezeProvider({
  surface = "main",
  children,
}: {
  surface?: Surface;
  children: ReactNode;
}) {
  return <Freeze value={useGatewayFreeze(surface)}>{children}</Freeze>;
}

export function useFreeze() {
  const control = use(Freeze);
  if (!control) throw new Error("useFreeze is used outside of FreezeProvider");
  return control;
}

export function IceLayer({
  ready,
  motion,
}: {
  ready: boolean;
  motion: "still" | "freeze" | "thaw";
}) {
  if (!ready && motion !== "thaw") return null;
  return (
    <div className={`freeze-effect freeze-effect-${motion}`} aria-hidden="true">
      {CORNERS.map((corner, index) => (
        <svg
          key={corner}
          className={`freeze-crystal freeze-crystal-${corner}`}
          style={{ "--corner-index": index } as CSSProperties}
          viewBox="0 0 180 180"
          fill="none"
        >
          <path
            className="freeze-facet freeze-facet-deep"
            d="M0 0H176L142 11 151 28 118 24 123 49 92 38 97 71 69 60 73 96 47 85 50 126 24 110 28 149 10 136 0 176Z"
          />
          <path
            className="freeze-facet"
            d="M0 0H156L121 9 131 23 99 20 104 42 76 31 82 61 58 51 61 83 39 73 41 111 19 96 23 132 8 120 0 156Z"
          />
          <path
            className="freeze-facet freeze-facet-inner"
            d="M0 0H112L74 12 92 27 54 23 65 48 38 36 47 66 24 55 30 90 12 74 0 112Z"
          />
          <path
            className="freeze-vein"
            pathLength={100}
            d="M2 2 92 90M18 18 58 16 78 8M34 34 78 32 106 19M50 50 86 55 114 47M68 68 98 73 121 66M18 18 16 58 8 82M34 34 31 79 18 105M50 50 54 88 46 115M68 68 72 99 65 123M0 10 24 10 42 0M10 0 10 24 0 42M6 48 19 34M48 6 34 19M84 82 98 73M82 84 73 98"
          />
          <path
            className="freeze-shard freeze-shard-a"
            d="M118 7 136 12 124 20ZM96 28 114 35 101 44ZM68 58 86 67 73 76ZM32 95 45 112 29 107ZM8 118 17 137 6 129Z"
          />
          <path
            className="freeze-shard freeze-shard-b"
            d="M144 4 158 8 148 14ZM111 46 125 53 113 59ZM84 80 98 89 86 95ZM52 110 62 125 50 119ZM19 140 27 155 16 148Z"
          />
          <path
            className="freeze-glint"
            d="M26 14 30 10 34 14 30 18ZM58 26 62 21 66 26 62 31ZM26 58 31 54 36 58 31 62ZM74 52 77 48 80 52 77 56Z"
          />
        </svg>
      ))}
    </div>
  );
}

/** Every platform frozen at once, at the head of the quick panel. */
export default function QuickFreeze({
  disabled = false,
}: {
  /** Another instance is being reached: the one shown is left alone. */
  disabled?: boolean;
}) {
  const { state: instance } = useInstance();
  const {
    state,
    busy,
    readError,
    actionError,
    dismiss,
    draining,
    tone,
    label,
    named,
    remote,
    toggle,
    motion,
  } = useFreeze();
  // Why a server does not answer is told where its providers would stand.
  const away =
    instance.active !== "local" && instance.connection.status !== "connected";
  const stages = state
    ? (
        [
          [tr`接收中`, state.receiving],
          [tr`等待发送`, state.waiting],
          [tr`等待响应`, state.headers],
          [tr`传输中`, state.streaming],
          [tr`收尾中`, state.finishing],
          [tr`暂存`, state.queued],
        ] as const
      )
        .filter(([, count]) => count > 0)
        .map(([name, count]) => `${name} ${count}`)
        .join(" · ")
    : "";
  const frozen = !!state?.frozen;
  return (
    <>
      {!remote && <IceLayer ready={frozen && !draining} motion={motion} />}
      <section
        className="quick-freeze"
        data-tone={away ? "neutral" : tone}
        aria-label={tr`全局冻结`}
      >
        <i className="dot" />
        <strong role="status">{away ? tr`未连接` : label}</strong>
        {readError && !away ? (
          <span className="error" role="alert" title={readError}>
            {readError}
          </span>
        ) : (
          <span title={stages || undefined}>{!away && stages}</span>
        )}
        <button
          type="button"
          className={`compact ${frozen && !readError ? "primary" : "secondary"}`}
          disabled={
            disabled || away || (!state && !readError) || busy
          }
          title={
            readError
              ? undefined
              : frozen
                ? tr`恢复所有平台的请求`
                : tr`暂存所有平台的新请求，等进行中的请求收尾`
          }
          onClick={() => void toggle()}
        >
          {readError && !away ? null : frozen ? (
            <Play size={12} fill="currentColor" />
          ) : (
            <Snowflake size={13} />
          )}
          <span>
            {readError && !away
              ? tr`重试`
              : named || (frozen ? tr`解冻` : tr`全局冻结`)}
          </span>
        </button>
      </section>
      {actionError && (
        <QuickToast error close={dismiss}>
          {actionError}
        </QuickToast>
      )}
    </>
  );
}
