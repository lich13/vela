import { subscriptions } from "./subscriptions";
import { useEffect, useRef, useState } from "react";
import { Moon, SquarePower, X } from "lucide-react";
import { command } from "./bridge";
import { errorOf } from "./types";
import { useTransientError } from "./transient-error";
type State = {
  supported: boolean;
  enabled: boolean;
  batterySleep: number;
  revision: string;
};
export default function QuickControls({
  visible,
  notify,
  error,
}: {
  visible: boolean;
  notify: (s: string) => void;
  error: (s: string) => void;
}) {
  const [state, setState] = useState<State | null>(null),
    [powerBusy, setPowerBusy] = useState(false),
    [quitBusy, setQuitBusy] = useState<"codex" | "claude" | null>(null),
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
      setPowerAlert(next?.message ?? "");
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
      notify(next.enabled ? "已开启合盖不休眠" : "已恢复电池休眠设置");
    } catch (e) {
      setToggleError(errorOf(e).message);
    } finally {
      lock.current = false;
      setPowerBusy(false);
    }
  };
  const quit = async (target: "codex" | "claude") => {
    setQuitBusy(target);
    try {
      const r = await command("force_quit_agent_clients", { target });
      notify(
        `已退出 ${r.terminated} 个进程${r.failed ? `，${r.failed} 个未能退出` : ""}${r.terminalCleanupFailed ? "；部分终端未能安全恢复，请重新打开对应终端" : ""}`,
      );
    } catch (e) {
      error(errorOf(e).message);
    } finally {
      setQuitBusy(null);
    }
  };
  return (
    <div className="quick-controls">
      {powerError && (
        <div className="quick-feedback error quick-power-error" role="alert">
          <span>{powerError}</span>
          <button
            type="button"
            aria-label="关闭电源告警"
            onClick={() => {
              setToggleError("");
              setPowerAlert("");
            }}
          >
            <X size={16} />
          </button>
        </div>
      )}
      {(state?.supported || readError) && (
        <div className="quick-power">
          <label>
            <Moon size={14} />
            合盖不休眠
            <input
              aria-label="合盖不休眠"
              type="checkbox"
              role="switch"
              checked={state?.enabled ?? false}
              disabled={powerBusy || !!readError || !state}
              onChange={() => void toggle()}
            />
          </label>
          {readError && <span role="alert">{readError}</span>}
        </div>
      )}
      <div className="quick-quit-actions">
        {(
          [
            ["codex", "ChatGPT / Codex"],
            ["claude", "Claude Code"],
          ] as const
        ).map(([target, label]) => (
          <button
            key={target}
            className="quick-force"
            disabled={quitBusy !== null}
            onClick={() => void quit(target)}
          >
            <SquarePower size={14} />
            {quitBusy === target ? "正在退出…" : `退出 ${label}`}
          </button>
        ))}
      </div>
    </div>
  );
}
