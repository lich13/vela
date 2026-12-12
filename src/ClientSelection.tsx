import { flushTestPrompt } from "./provider-test-prompt";
import { useCallback, useState } from "react";
import { GATEWAY_CLIENTS, type ClientId, type ConfigClientId } from "./types";
import { confirmAction } from "./confirmation";
import { clientName } from "./usage-types";

export { clientName };
export const clients: ClientId[] = [...GATEWAY_CLIENTS];
export const quickClientName = (client: ConfigClientId) =>
  ({
    codex: "Codex",
    claude: "Claude",
    agy: "agy",
    grok: "Grok",
    dsh: "DSH",
    pi: "pi",
    antigravity: "Antigravity",
  } satisfies Record<ConfigClientId, string>)[client];
export function useClientSelection(
  surface: "config",
): readonly [
  ConfigClientId,
  (next: ConfigClientId, dirty?: boolean) => Promise<boolean>,
];
export function useClientSelection(
  surface: "main" | "quick",
): readonly [
  ClientId,
  (next: ConfigClientId, dirty?: boolean) => Promise<boolean>,
];
export function useClientSelection(surface: "main" | "quick" | "config") {
  const key = `vela.${surface}.client`;
  const [client, setClient] = useState<ConfigClientId>(() => {
    try {
      const stored = localStorage.getItem(key);
      return stored === "claude" ||
        stored === "grok" ||
        stored === "dsh" ||
        stored === "pi" ||
        stored === (surface === "config" ? "antigravity" : "agy")
        ? stored
        : "codex";
    } catch {
      return "codex";
    }
  });
  const select = useCallback(
    async (next: ConfigClientId, dirty = false) => {
      if (next === client) return true;
      if (!(await flushTestPrompt())) return false;
      if (
        (dirty || document.querySelector("[data-provider-draft]")) &&
        !(await confirmAction("切换客户端会丢弃未保存的修改。"))
      )
        return false;
      try {
        localStorage.setItem(key, next);
      } catch {
        /* Selection remains usable without storage. */
      }
      setClient(next);
      return true;
    },
    [client, key],
  );
  return [client, select] as const;
}
export default function ClientSelection(props: {
  client: ClientId;
  select: (id: ClientId) => void;
  disabled?: boolean;
  visibleClients?: readonly ClientId[];
  label?: (id: ClientId) => string;
}): React.JSX.Element;
export default function ClientSelection<C extends ConfigClientId>(props: {
  client: C;
  select: (id: C) => void;
  disabled?: boolean;
  visibleClients: readonly C[];
  label?: (id: C) => string;
}): React.JSX.Element;
export default function ClientSelection<C extends ConfigClientId = ClientId>({
  client,
  select,
  disabled = false,
  visibleClients,
  label = clientName,
}: {
  client: C;
  select: (id: C) => void;
  disabled?: boolean;
  visibleClients?: readonly C[];
  label?: (id: C) => string;
}) {
  const items: readonly ConfigClientId[] = visibleClients ?? GATEWAY_CLIENTS;
  return (
    <nav className="segmented client-selection" aria-label="客户端">
      {items.map((id) => (
        <button
          key={id}
          type="button"
          data-client={id}
          data-client-switch
          disabled={disabled}
          aria-pressed={id === client}
          onClick={() => select(id as C)}
        >
          {label(id as C)}
        </button>
      ))}
    </nav>
  );
}
