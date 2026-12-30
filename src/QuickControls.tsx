import { clauses, said, tr } from "./i18n";
import { subscriptions } from "./subscriptions";
import { useEffect, useRef, useState } from "react";
import { Loader2, MoreHorizontal, SquarePower, TriangleAlert } from "lucide-react";
import { command } from "./bridge";
import DetailsMenu, { MenuItem } from "./DetailsMenu";
import type { PowerState } from "./PowerSettings";
import QuickToast from "./QuickToast";
import Switch from "./Switch";
import { errorOf } from "./types";
import { useTransientError } from "./transient-error";
const clients = {
  codex: "ChatGPT / Codex",
  claude: "Claude Code",
};
type Client = keyof typeof clients;
/** At the panel's foot, what acts on this machine only. */
export default function QuickControls({
  visible,
  disabled = false,
  notify,
  error,
}: {
  visible: boolean;
  /** Another instance is being reached: this machine is left alone. */
  disabled?: boolean;
  notify: (s: string) => void;
  error: (s: string) => void;
}) {
  const [state, setState] = useState<PowerState | null>(null),
    [powerBusy, setPowerBusy] = useState(false),
    [quitBusy, setQuitBusy] = useState<Client | null>(null),
    [readError, setReadError] = useState(""),
    // A failed toggle goes after a while; the alert Rust sends after a
    // background change stays until it sends null or it is closed.
    [toggleError, setToggleError] = useTransientError(),
    [powerAlert, setPowerAlert] = useState("");
  const powerError = toggleError || powerAlert;
  const lock = useRef(false);
  useEffect(() => {
    const events = subscriptions((e) => setReadError(errorOf(e).message));
    events.watch("clamshell-state", (next) => {
      setState(next);
      setReadError("");
    });
    // Rust sends null after a power change succeeds, which also answers an
    // earlier failure.
    events.watch("clamshell-error", (next) => {
      setPowerAlert(said(next?.message) ?? "");
      if (!next) setToggleError("");
    });
    return events.dispose;
  }, []);
  // A device without the control never gains it: one answer is enough.
  const unsupported = state?.supported === false;
  useEffect(() => {
    if (!visible || unsupported) return;
    let disposed = false;
    const refresh = async () => {
      if (lock.current) return;
      try {
        const s = await command("get_clamshell_state");
        if (!disposed) {
          setState(s);
          setReadError("");
        }
      } catch (e) {
        if (!disposed) setReadError(errorOf(e).message);
      }
    };
    void refresh();
    return () => {
      disposed = true;
    };
  }, [visible, unsupported]);
  const toggle = async () => {
    if (!state || lock.current) return;
    lock.current = true;
    setPowerBusy(true);
    setToggleError("");
    setPowerAlert("");
    try {
      const next = await command("set_clamshell_awake", {
        enabled: !state.enabled,
        expectedRevision: state.revision,
      });
      setState(next);
      notify(next.enabled ? tr`已开启合盖不休眠` : tr`已恢复电池休眠设置`);
    } catch (e) {
      setToggleError(errorOf(e).message);
    } finally {
      lock.current = false;
      setPowerBusy(false);
    }
  };
  const quit = async (target: Client) => {
    setQuitBusy(target);
    try {
      const r = await command("force_quit_agent_clients", { target });
      notify(
        clauses([
          r.failed
            ? tr`已退出 ${r.terminated} 个进程，${r.failed} 个未能退出`
            : tr`已退出 ${r.terminated} 个进程`,
          !!r.terminalCleanupFailed &&
            tr`部分终端未能安全恢复，请重新打开对应终端`,
        ]),
      );
    } catch (e) {
      error(errorOf(e).message);
    } finally {
      setQuitBusy(null);
    }
  };
  return (
    <>
      {(state?.supported || readError) && (
        <span
          className="quick-power"
          title={readError || tr`用电池时合上盖子也不休眠`}
        >
          <Switch
            checked={state?.enabled ?? false}
            disabled={disabled || powerBusy || !!readError || !state}
            onChange={() => void toggle()}
          >
            {tr`合盖不休眠`}
          </Switch>
          {readError && (
            <TriangleAlert
              size={13}
              className="warning"
              role="img"
              aria-label={readError}
            />
          )}
        </span>
      )}
      <DetailsMenu
        label={quitBusy ? tr`正在退出 ${clients[quitBusy]}…` : tr`退出客户端`}
        summary={
          quitBusy ? (
            <Loader2 size={14} className="spin" />
          ) : (
            <MoreHorizontal size={16} />
          )
        }
      >
        {(Object.keys(clients) as Client[]).map((target) => (
          <MenuItem
            key={target}
            icon={SquarePower}
            disabled={disabled || quitBusy !== null}
            onPick={() => void quit(target)}
          >
            {tr`退出 ${clients[target]}`}
          </MenuItem>
        ))}
      </DetailsMenu>
      {powerError && (
        <QuickToast
          error
          closeLabel={tr`关闭电源告警`}
          close={() => {
            setToggleError("");
            setPowerAlert("");
          }}
        >
          {powerError}
        </QuickToast>
      )}
    </>
  );
}
