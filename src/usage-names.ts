import { tr } from "./i18n";
import { useCallback, useMemo } from "react";
import { gatewayDirectory } from "./gateway-directory";
import { antigravityAuth } from "./usage-readings";
import { usageClient } from "./usage-types";

/** The gateways that hand keys out, in the order the page lists their keys. */
const keyGateways = ["codex", "claude", "grok", "dsh", "agy", "pi"] as const;

type Names = Record<string, string>;
const names = (items: { id: string; name: string }[] = []): Names =>
  Object.fromEntries(items.map(({ id, name }) => [id, name]));

/** What usage calls the providers and the keys its records name by id. */
export function useUsageNames(visible: boolean) {
  const directory = gatewayDirectory.use(undefined, visible);
  const accounts = antigravityAuth.use(undefined, visible);
  const gateways = directory.value;
  const signedIn = accounts.value?.accounts;
  const antigravity = useMemo(() => names(signedIn), [signedIn]);
  const claude = useMemo(
    () => names(gateways?.find((one) => one.clientId === "claude")?.providers),
    [gateways],
  );
  const providers = useMemo<Names>(
    () =>
      Object.assign(
        {},
        ...(gateways ?? []).map((one) => names(one.providers)),
        antigravity,
      ),
    [gateways, antigravity],
  );
  // Every key handed out, under the name usage knows its client by.
  const keys = useMemo(
    () =>
      keyGateways.flatMap((clientId) =>
        (
          gateways?.find((one) => one.clientId === clientId)?.entryKeys ?? []
        ).map((key) => ({
          ...key,
          client: usageClient(clientId),
        })),
      ),
    [gateways],
  );
  const name = useCallback(
    (id: string | null) =>
      id ? providers[id] || tr`供应商 ${id.slice(0, 8)}` : tr`本机会话`,
    [providers],
  );
  const gatewayOf = useCallback(
    (provider: string | null, client?: string) => {
      const having = (gateways ?? []).filter((one) =>
        one.providers.some(({ id }) => id === provider),
      );
      return (
        having.find((one) => usageClient(one.clientId) === client) ?? having[0]
      )?.clientId;
    },
    [gateways],
  );
  return {
    providers,
    claude,
    antigravity,
    keys,
    name,
    /** The platform whose gateway has a provider, `client`'s own first. */
    gatewayOf,
    /** Antigravity's accounts as read since the page came into view. */
    accounts,
    /** Reads the names again: another window may have changed them since. */
    refresh: directory.refresh,
  };
}
