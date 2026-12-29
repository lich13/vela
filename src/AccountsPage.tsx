import { Suspense, lazy, useRef } from "react";
import CodexAccounts from "./CodexAccounts";
import { confirmAction } from "./confirmation";
import { usePreferredClient } from "./preferred-client";
import type { ViewState } from "./types";
import "./styles/accounts.css";

const CLIENTS = ["codex", "claude", "antigravity", "pi"] as const;
type AccountClient = (typeof CLIENTS)[number];
const NAMES: Record<AccountClient, string> = {
  codex: "Codex",
  claude: "Claude Code",
  antigravity: "Antigravity",
  pi: "pi",
};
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
  const dirty = useRef(false);
  const changed = useRef((value: boolean) => {
    dirty.current = value;
    onDirtyChange(value);
  }).current;
  const choose = async (next: AccountClient) => {
    if (next === client) return;
    if (
      dirty.current &&
      !(await confirmAction("切换客户端会丢弃未保存的表单。"))
    )
      return;
    select(next);
  };
  const heading = (
    <div className="inline">
      <h1>账号</h1>
      <div className="segmented" role="group" aria-label="账号客户端">
        {CLIENTS.map((id) => (
          <button
            key={id}
            type="button"
            data-client={id}
            aria-pressed={client === id}
            onClick={() => void choose(id)}
          >
            {NAMES[id]}
          </button>
        ))}
      </div>
    </div>
  );
  const shared = { heading, notify, setError, onDirtyChange: changed };
  const Page = client === "codex" ? null : pages[client];
  return (
    <section className="accounts-page">
      {Page ? (
        <Suspense
          key={client}
          fallback={<div className="page-heading">{heading}</div>}
        >
          <Page {...shared} />
        </Suspense>
      ) : (
        <CodexAccounts
          {...shared}
          state={state}
          setState={setState}
          loadError={loadError}
          retry={retry}
        />
      )}
    </section>
  );
}
