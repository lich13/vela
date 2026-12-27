import { useState } from "react";
import { AlertTriangle } from "lucide-react";
import { command } from "./bridge";
import { otherInstances, useInstance } from "./instance";
import Modal from "./Modal";
import { errorOf } from "./types";
import { useWindowDialog } from "./window-dialogs";

type Client = "codex" | "claude" | "antigravity" | "pi";

/** What the instance shown hands an account of each client out with. */
const EXPORTS = {
  codex: "export_account_documents",
  claude: "export_claude_account_document",
  antigravity: "export_antigravity_account_document",
  pi: "export_pi_account_document",
} as const;

/**
 * Whether an account of `client` can be copied from the instance shown: there
 * is another instance to take it, and this one hands its accounts out.
 */
export function useAccountCopies(client: Client) {
  const { state, supports } = useInstance();
  return (
    otherInstances(state, state.active).length > 0 && supports(EXPORTS[client])
  );
}

/** What is told of a copy once the other instance has answered. */
const TOLD = {
  added: (name: string) => `已复制到「${name}」`,
  updated: (name: string) => `「${name}」已有此账号，已更新登录`,
  skipped: (name: string) => `「${name}」已有此账号，未改动`,
};

/**
 * Asks which other instance an account goes to, login included, and sends it
 * there once. It stays open while the copy is out, and a failure is told here.
 */
export default function AccountCopy({
  client,
  account,
  sharedLogin = false,
  notify,
  close,
}: {
  client: Client;
  account: { id: string; name: string };
  /** The copy is the very login this instance goes on using. */
  sharedLogin?: boolean;
  notify: (msg: string) => void;
  close: () => void;
}) {
  const { state } = useInstance();
  const [busy, setBusy] = useState(false);
  // Nothing is sent again by itself, so why a copy failed stays until the next.
  const [error, setError] = useState("");
  useWindowDialog(close, busy);
  const copy = async (target: { id: string; name: string }) => {
    setBusy(true);
    setError("");
    try {
      const result = await command("copy_account", {
        client,
        accountId: account.id,
        instance: state.active,
        target: target.id,
      });
      notify(TOLD[result](target.name));
      close();
    } catch (e) {
      setError(errorOf(e).message);
    } finally {
      setBusy(false);
    }
  };
  return (
    <Modal title="复制账号" close={close} busy={busy} compact>
      {error && (
        <div className="inline-error" role="alert">
          {error}
        </div>
      )}
      <p className="confirmation-message">
        把「{account.name}」连同登录凭据复制到：
      </p>
      {sharedLogin && (
        <div className="banner warning" role="note">
          <AlertTriangle size={14} />
          <span>
            {
              "复制过去的登录与这里是同一份：在另一台机器上使用后，先刷新令牌的一方会让另一方的登录失效。请不要在两台机器上同时使用它。"
            }
          </span>
        </div>
      )}
      <div className="copy-targets">
        {otherInstances(state, state.active).map((target) => (
          <button
            key={target.id}
            type="button"
            className="secondary"
            disabled={busy}
            onClick={() => void copy(target)}
          >
            {target.name}
          </button>
        ))}
      </div>
    </Modal>
  );
}
