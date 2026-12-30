import { tr } from "./i18n";
import { Suspense, lazy } from "react";
import ClientSelection from "./ClientSelection";
import CodexAccounts from "./CodexAccounts";
import PageBar from "./PageBar";
import { usePreferredClient } from "./preferred-client";
import Skeleton from "./Skeleton";
import type { ViewState } from "./types";
import "./styles/accounts.css";

const CLIENTS = ["codex", "claude", "antigravity", "pi"] as const;
const pages = {
  antigravity: lazy(() => import("./AntigravityAccounts")),
  claude: lazy(() => import("./ClaudeAccounts")),
  pi: lazy(() => import("./PiAccounts")),
};

/** The logins saved for each platform that has accounts of its own. */
export default function AccountsPage({
  state,
  setState,
  loadError,
  retry,
  notify,
  setError,
  onDirtyChange,
}: {
  /** Codex's accounts, which the window holds; null until they are read. */
  state: ViewState | null;
  setState: (state: ViewState) => void;
  loadError: string;
  retry: () => void;
  notify: (message: string) => void;
  setError: (message: string) => void;
  onDirtyChange: (dirty: boolean) => void;
}) {
  const [client = "codex", select] = usePreferredClient(CLIENTS);
  const clients = (
    <ClientSelection
      client={client}
      select={select}
      visibleClients={CLIENTS}
    />
  );
  const shared = { clients, notify, setError };
  if (client === "codex")
    return (
      <CodexAccounts
        {...shared}
        state={state}
        setState={setState}
        loadError={loadError}
        retry={retry}
        onDirtyChange={onDirtyChange}
      />
    );
  const Page = pages[client];
  return (
    <Suspense
      key={client}
      fallback={
        <section className="page accounts-page">
          <PageBar title={tr`账号`}>{clients}</PageBar>
          <div className="page-body">
            <Skeleton rows={3} />
          </div>
        </section>
      }
    >
      <Page {...shared} />
    </Suspense>
  );
}
