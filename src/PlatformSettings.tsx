import { Fragment, useState } from "react";
import { command } from "./bridge";
import { clientName, clients, quickClientName } from "./ClientSelection";
import { hiddenClients, useQuickPreferences } from "./enabled-clients";
import { useInstance } from "./instance";
import { errorOf, type ClientId } from "./types";

/**
 * The platforms each instance has on: the quick panel and the gateway and
 * config pages show those of the instance they are on.
 */
export default function PlatformSettings({
  confirmHide,
}: {
  /** Asked before the instance shown loses a platform; `false` keeps it on. */
  confirmHide?: () => Promise<boolean>;
}) {
  const { state } = useInstance();
  const [busy, setBusy] = useState(false),
    [error, setError] = useState("");
  // A change comes back as the event every window hears.
  const prefs = useQuickPreferences((e) => setError(errorOf(e).message));
  const rows = [{ id: "local", name: "本机" }, ...state.machines];
  const set = async (instance: string, id: ClientId, on: boolean) => {
    const hidden = hiddenClients(prefs, instance);
    const next = on ? hidden.filter((c) => c !== id) : [...hidden, id];
    setBusy(true);
    setError("");
    try {
      // The pages of the instance shown leave a platform as it goes off.
      if (
        !on &&
        instance === state.active &&
        confirmHide &&
        !(await confirmHide())
      )
        return;
      await command("set_quick", { instance, hiddenClients: next });
    } catch (e) {
      setError(errorOf(e).message);
    } finally {
      setBusy(false);
    }
  };
  return (
    <fieldset
      className="quick-platform-settings"
      disabled={busy || prefs === null}
    >
      <legend>启用平台</legend>
      <div>
        <span />
        {clients.map((id) => (
          <span key={id} className="platform-name" title={clientName(id)}>
            {quickClientName(id)}
          </span>
        ))}
        {rows.map((row) => {
          const hidden = hiddenClients(prefs, row.id);
          return (
            <Fragment key={row.id}>
              <span className="instance-name" title={row.name}>
                {row.name}
              </span>
              {clients.map((id) => (
                <input
                  key={id}
                  type="checkbox"
                  aria-label={`${row.name} ${quickClientName(id)}`}
                  checked={!hidden.includes(id)}
                  onChange={(e) => void set(row.id, id, e.target.checked)}
                />
              ))}
            </Fragment>
          );
        })}
      </div>
      {error && (
        <div className="form-error" role="alert">
          {error}
        </div>
      )}
    </fieldset>
  );
}
