import { tr } from "./i18n";
import { useState } from "react";
import { CopyPlus } from "lucide-react";
import { command } from "./bridge";
import { confirmAction } from "./confirmation";
import { MenuItem } from "./DetailsMenu";
import { otherInstances, useInstance } from "./instance";
import { errorOf } from "./types";

/** What is told of a copy once the other instance has answered. */
const TOLD = {
  added: (name: string) => tr`已复制到「${name}」`,
  updated: (name: string) => tr`「${name}」已有此账号，已更新登录`,
  skipped: (name: string) => tr`「${name}」已有此账号，未改动`,
};

/**
 * The items of an account's menu that hand it to each of the other instances,
 * login included. It is sent there once, whatever comes of it.
 */
export function useAccountCopies({
  client,
  sharedLogin = false,
  notify,
  setError,
}: {
  client: "codex" | "claude" | "antigravity" | "pi";
  /** The copy is the very login this instance goes on using, which is asked about. */
  sharedLogin?: boolean;
  notify: (msg: string) => void;
  setError: (msg: string) => void;
}) {
  const { state } = useInstance();
  const [busy, setBusy] = useState(false);
  const copy = async (
    account: { id: string },
    target: { id: string; name: string },
  ) => {
    if (
      sharedLogin &&
      !(await confirmAction(
        tr`复制过去的登录与这里是同一份：在另一台机器上使用后，先刷新令牌的一方会让另一方的登录失效。请不要在两台机器上同时使用它。`,
        tr`复制到「${target.name}」`,
      ))
    )
      return;
    setBusy(true);
    setError("");
    notify(tr`正在复制到「${target.name}」…`);
    try {
      const result = await command("copy_account", {
        client,
        accountId: account.id,
        instance: state.active,
        target: target.id,
      });
      notify(TOLD[result](target.name));
    } catch (e) {
      notify("");
      setError(errorOf(e).message);
    } finally {
      setBusy(false);
    }
  };
  return (account: { id: string }) =>
    otherInstances(state, state.active).map((target) => (
      <MenuItem
        key={target.id}
        icon={CopyPlus}
        disabled={busy}
        onPick={() => void copy(account, target)}
      >
        {tr`复制到「${target.name}」`}
      </MenuItem>
    ));
}
