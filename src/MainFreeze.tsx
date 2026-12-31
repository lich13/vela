import { tr } from "./i18n";
import { Snowflake } from "lucide-react";
import { useInstance } from "./instance";
import { IceLayer, useFreeze } from "./QuickFreeze";
import "./styles/sidebar-freeze.css";
export { FreezeProvider, useFreeze } from "./QuickFreeze";

/** Every platform frozen at once, in a row at the foot of the sidebar. */
export default function SidebarFreeze() {
  const { state: instance } = useInstance();
  const {
    state,
    busy,
    error,
    readError,
    draining,
    tone,
    label,
    named,
    remote,
    toggle,
    motion,
  } = useFreeze();
  // Why a server does not answer is told once, over the page.
  const offline = instance.connection.status === "offline";
  const retry = !!readError && !offline;
  const freezes = !retry && !state?.frozen;
  return (
    <>
      {!remote && (
        <IceLayer ready={!!state?.frozen && !draining} motion={motion} />
      )}
      <section
        className="sidebar-freeze"
        data-tone={offline ? "neutral" : tone}
        aria-label={tr`全局冻结`}
      >
        <Snowflake size={16} aria-hidden="true" />
        <span role="status">{offline ? tr`全局冻结` : label}</span>
        <button
          type="button"
          className="secondary compact"
          aria-label={freezes && !named ? tr`全局冻结` : undefined}
          title={
            retry
              ? undefined
              : freezes
                ? tr`暂存所有平台的新请求，等进行中的请求收尾`
                : tr`恢复所有平台的请求`
          }
          disabled={offline || (!state && !readError) || busy}
          onClick={() => void toggle()}
        >
          <span>
            {retry ? tr`重试` : named || (freezes ? tr`冻结` : tr`解冻`)}
          </span>
        </button>
        {error && !offline && (
          <p role="alert" title={error}>
            {error}
          </p>
        )}
      </section>
    </>
  );
}
