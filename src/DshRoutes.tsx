import { dshRouteLabel } from "./dsh-profile";
import type { DshProfileCurrent } from "./types";

const NAME = "各 profile 新会话线路";

/** How many profiles go by each route, in the order they are first met. */
function counts(routes: DshProfileCurrent[]): string {
  const by = new Map<string, number>();
  for (const { current } of routes) {
    const label =
      current.kind === "unknown" ? "无法判断" : dshRouteLabel(current);
    by.set(label, (by.get(label) ?? 0) + 1);
  }
  return [...by].map(([label, n]) => `${label} ${n}`).join(" · ");
}

/**
 * Where each DSH profile's new sessions start, a row to a profile: in the
 * attach dialog as its preview reads them, and on the gateway page, `folded`
 * to a line that counts them, as the gateway's state tells them. Nothing
 * where there is no profile to name.
 */
export default function DshRoutes({
  routes,
  folded = false,
}: {
  routes?: DshProfileCurrent[] | null;
  folded?: boolean;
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
            <span className="form-error">{current.reason}</span>
          )}
        </li>
      ))}
    </ul>
  );
  if (!folded)
    return (
      <div className="dsh-routes">
        <span className="muted">{NAME}</span>
        {list}
      </div>
    );
  return (
    <details className="dsh-routes">
      <summary>
        {NAME}
        <span className="muted">{counts(routes)}</span>
      </summary>
      {list}
    </details>
  );
}
