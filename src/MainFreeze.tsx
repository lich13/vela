import { tr } from "./i18n";
import { createContext, use, type ReactNode } from "react";
import { Snowflake } from "lucide-react";
import { useInstance } from "./instance";
import { IceLayer, useGatewayFreeze } from "./QuickFreeze";
import "./styles/sidebar-freeze.css";

const Freeze = createContext<ReturnType<typeof useGatewayFreeze> | null>(null);

/**
 * Follows the freeze for the whole window: its sidebar freezes every platform
 * and the overview each of them, by what is read once.
 */
export function FreezeProvider({ children }: { children: ReactNode }) {
  return <Freeze value={useGatewayFreeze("main")}>{children}</Freeze>;
}

export function useFreeze() {
  const control = use(Freeze);
  if (!control) throw new Error("useFreeze is used outside of FreezeProvider");
  return control;
}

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
    toggle,
    motion,
  } = useFreeze();
  // Why a server does not answer is told once, over the page.
  const offline = instance.connection.status === "offline";
  const retry = !!readError && !offline;
  const freezes = !retry && !state?.frozen;
  return (
    <>
      <IceLayer ready={!!state?.frozen && !draining} motion={motion} />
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
          aria-label={freezes ? tr`全局冻结` : undefined}
          title={
            draining
              ? tr`进行中的请求收尾后才能解冻`
              : freezes
                ? tr`暂存所有平台的新请求，等进行中的请求收尾`
                : undefined
          }
          disabled={offline || (!state && !readError) || busy || draining}
          onClick={() => void toggle()}
        >
          {retry ? tr`重试` : freezes ? tr`冻结` : tr`解冻`}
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
