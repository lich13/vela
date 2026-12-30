import { tr } from "./i18n";
import { useEffect, useState } from "react";
import { command } from "./bridge";
import { errorOf, type StartupState } from "./types";
import { useTransientError } from "./transient-error";
import Switch from "./Switch";

export default function StartupSettings() {
  const [state, setState] = useState<StartupState | null>(null);
  const [error, setError] = useTransientError();
  // Without the first state there is nothing to change, so its failure stays.
  const [readError, setReadError] = useState("");
  const [busy, setBusy] = useState(false);
  useEffect(() => {
    let disposed = false;
    void command("get_startup")
      .then((s) => {
        if (!disposed) setState(s);
      })
      .catch((e) => {
        if (!disposed) setReadError(errorOf(e).message);
      });
    return () => {
      disposed = true;
    };
  }, []);
  const update = async (enabled: boolean) => {
    if (!state) return;
    setBusy(true);
    setError("");
    try {
      setState(
        await command("set_startup", {
          enabled,
        }),
      );
    } catch (e) {
      setError(errorOf(e).message);
    } finally {
      setBusy(false);
    }
  };
  return (
    <>
      <div className="group-row settings-switch">
        <Switch
          checked={state?.launchOnBoot ?? false}
          disabled={busy || !state}
          onChange={(enabled) => void update(enabled)}
        >
          {tr`开机静默启动`}
        </Switch>
      </div>
      {(error || (!state && readError)) && (
        <p className="form-error" role="alert">
          {error || readError}
        </p>
      )}
    </>
  );
}
