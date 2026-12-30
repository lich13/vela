import { tr } from "./i18n";
import { Fragment, useState } from "react";
import { command } from "./bridge";
import { clientName, clients, quickClientName } from "./ClientSelection";
import { hiddenClients, useQuickPreferences } from "./enabled-clients";
import { useInstance } from "./instance";
import SettingsGroup from "./SettingsGroup";
import { errorOf, type ClientId } from "./types";
import { useTransientError } from "./transient-error";

/**
 * The platforms each instance has on: the quick panel and the gateway and
 * config pages show those of the instance they are on.
 */
export default function PlatformSettings({
  confirmChange,
}: {
  /** Asked before the platforms of the instance shown change; `false` leaves them. */
  confirmChange?: () => Promise<boolean>;
}) {
  const { state } = useInstance();
  const [busy, setBusy] = useState(false),
    [error, setError] = useTransientError();
  // A change comes back as the event every window hears.
  const prefs = useQuickPreferences((e) => setError(errorOf(e).message));
  const rows = [{ id: "local", name: tr`本机` }, ...state.machines];
  const set = async (instance: string, id: ClientId, on: boolean) => {
    const hidden = hiddenClients(prefs, instance);
    const next = on ? hidden.filter((c) => c !== id) : [...hidden, id];
    setBusy(true);
    setError("");
    try {
      // The pages of the instance shown may move to another platform: off
      // the one that goes off, or back to the one chosen as it comes on.
      if (
        instance === state.active &&
        confirmChange &&
        !(await confirmChange())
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
    <SettingsGroup title={tr`启用平台`} disabled={busy || prefs === null}>
      <div className="platform-table">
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
        <p className="form-error" role="alert">
          {error}
        </p>
      )}
    </SettingsGroup>
  );
}
