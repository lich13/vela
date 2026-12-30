import { said, tr } from "./i18n";
import { subscriptions } from "./subscriptions";
import { useEffect, useState } from "react";
import { command } from "./bridge";
import SettingsGroup from "./SettingsGroup";
import { errorOf } from "./types";
import { useTransientError } from "./transient-error";
export type PowerState = {
  supported: boolean;
  enabled: boolean;
  batterySleep: number;
  revision: string;
  helper: string;
};
const labels: Record<string, string> = {
  ready: tr`已就绪`,
  notInstalled: tr`未安装`,
  needsRepair: tr`需要修复`,
  isolated: tr`隔离运行`,
  unsupported: tr`不支持`,
};
export default function PowerSettings() {
  const [state, setState] = useState<PowerState | null>(null),
    [error, setError] = useTransientError(),
    // A first read that failed leaves nothing to show, and Rust's alert after a
    // background change stays until it sends null: both stay.
    [readError, setReadError] = useState(""),
    [alert, setAlert] = useState(""),
    [busy, setBusy] = useState(false);
  const shownError = error || alert || (state ? "" : readError);
  useEffect(() => {
    let disposed = false;
    const events = subscriptions((e) => setError(errorOf(e).message));
    void command("get_clamshell_state")
      .then((s) => {
        if (!disposed) setState(s);
      })
      .catch((e) => {
        if (!disposed) setReadError(errorOf(e).message);
      });
    events.watch("clamshell-state", (next) => {
      setState(next);
    });
    // Rust sends null after a power change succeeds, which also answers an
    // earlier failure.
    events.watch("clamshell-error", (next) => {
      setAlert(said(next?.message) ?? "");
      if (!next) setError("");
    });
    return () => {
      disposed = true;
      events.dispose();
    };
  }, []);
  const action = async (op: "install_power_helper" | "remove_power_helper") => {
    setBusy(true);
    setError("");
    setAlert("");
    try {
      setState(await command(op));
    } catch (e) {
      setError(errorOf(e).message);
    } finally {
      setBusy(false);
    }
  };
  if (state && !state.supported) return null;
  return (
    <SettingsGroup
      title={tr`电源`}
      disabled={busy || !state || state.helper === "isolated"}
    >
      <div className="group-row">
        <span className="row-copy">
          <span>{tr`电源助手`}</span>
          <small>{tr`“合盖不休眠”由它执行`}</small>
        </span>
        <span className="settings-value" role="status">
          {busy ? tr`正在处理…` : (labels[state?.helper ?? ""] ?? tr`正在读取…`)}
        </span>
        <button
          type="button"
          className="secondary"
          onClick={() => void action("install_power_helper")}
        >
          {state?.helper === "notInstalled" ? tr`安装` : tr`修复`}
        </button>
        <button
          type="button"
          className="secondary"
          disabled={state?.helper === "notInstalled"}
          onClick={() => void action("remove_power_helper")}
        >
          {tr`移除`}
        </button>
      </div>
      {shownError && (
        <p className="form-error" role="alert">
          {shownError}
        </p>
      )}
    </SettingsGroup>
  );
}
