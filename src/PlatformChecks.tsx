import { said, tr } from "./i18n";
import { clientName } from "./ClientSelection";
import type { ClientId } from "./types";

/** The platforms something is added to, ticked one by one. */
export default function PlatformChecks({
  platforms,
  checked,
  held = () => false,
  disabled,
  toggle,
}: {
  platforms: readonly ClientId[];
  checked: (id: ClientId) => boolean;
  /** Which of them cannot be ticked or unticked. */
  held?: (id: ClientId) => boolean;
  disabled: boolean;
  toggle: (id: ClientId, on: boolean) => void;
}) {
  return (
    <div
      className="provider-switches"
      role="group"
      aria-label={tr`添加到的平台`}
    >
      {platforms.map((id) => (
        <label key={id} className="provider-option">
          <input
            type="checkbox"
            checked={checked(id)}
            disabled={disabled || held(id)}
            onChange={(e) => toggle(id, e.target.checked)}
          />
          {clientName(id)}
        </label>
      ))}
    </div>
  );
}

export type PlatformFailure = { clientId: ClientId; message?: string | null };

/** The platforms it could not be added to, each with why. */
export function PlatformFailures({
  failed,
}: {
  failed: readonly PlatformFailure[];
}) {
  return (
    failed.length > 0 && (
      <div className="form-error" role="alert">
        {failed.map((r) => (
          <div key={r.clientId}>
            {tr`${clientName(r.clientId)}：${said(r.message) || tr`添加失败`}`}
          </div>
        ))}
      </div>
    )
  );
}
