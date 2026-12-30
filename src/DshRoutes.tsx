import { said, tr } from "./i18n";
import { dshRouteLabel } from "./dsh-profile";
import type { DshProfileCurrent } from "./types";

const NAME = tr`各 profile 新会话线路`;

/**
 * Where each DSH profile's new sessions start, a row to a profile: in the
 * attach dialog as its preview reads them, and on the gateway page, as a
 * `section` of its settings, as the gateway's state tells them. Nothing where
 * there is no profile to name.
 */
export default function DshRoutes({
  routes,
  section = false,
}: {
  routes?: DshProfileCurrent[] | null;
  section?: boolean;
}) {
  if (!routes?.length) return null;
  const list = (
    <ul className="dsh-results" aria-label={NAME}>
      {routes.map(({ profile, current }) => (
        <li key={profile}>
          <span>{profile}</span>
          {/* The ones that go elsewhere are the ones to notice. */}
          <span className={current.kind === "gateway" ? "muted" : undefined}>
            {dshRouteLabel(current)}
          </span>
          {current.kind === "unknown" && current.reason && (
            <span className="form-error">{said(current.reason)}</span>
          )}
        </li>
      ))}
    </ul>
  );
  return section ? (
    <section className="gateway-section" aria-label={NAME}>
      <div className="group-heading">
        <h3>{NAME}</h3>
      </div>
      <div className="group">{list}</div>
    </section>
  ) : (
    <div className="dsh-routes">
      <span className="muted">{NAME}</span>
      {list}
    </div>
  );
}
