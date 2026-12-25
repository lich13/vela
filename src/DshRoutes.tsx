import { dshRouteLabel } from "./dsh-profile";
import type { DshProfileCurrent } from "./types";

/**
 * Where each DSH profile's new sessions start, a row to a profile: in the
 * attach dialog as its preview reads them, and on the gateway page as the
 * gateway's state tells them. Nothing where there is no profile to name.
 */
export default function DshRoutes({
  routes,
}: {
  routes?: DshProfileCurrent[] | null;
}) {
  if (!routes?.length) return null;
  return (
    <div className="dsh-routes">
      <span className="muted">各 profile 新会话线路</span>
      <ul className="dsh-results" aria-label="各 profile 新会话线路">
        {routes.map(({ profile, current }) => (
          <li key={profile}>
            <span>{profile}</span>
            {/* The ones that go elsewhere are the ones to notice. */}
            <span className={current.kind === "gateway" ? "muted" : undefined}>
              {dshRouteLabel(current)}
            </span>
            {current.kind === "unknown" && current.reason && (
              <span className="form-error">{current.reason}</span>
            )}
          </li>
        ))}
      </ul>
    </div>
  );
}
