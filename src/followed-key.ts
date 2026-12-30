import { said, tr } from "./i18n";
import type { Provider } from "./types";

/**
 * What is said of a provider that sends the key DSH is set up with at the
 * time: the key's last characters, or why there is none to send. Nothing for
 * one with a key of its own.
 */
export function followedKey(
  provider: Provider,
): { text: string; failing: boolean } | null {
  if (!provider.keyFrom) return null;
  const status = provider.account;
  return status?.available
    ? { text: tr`跟随 DSH · …${status.label}`, failing: false }
    : {
        text: tr`跟随 DSH · ${said(status?.message) ?? tr`DSH 当前没有可用的 Key`}`,
        failing: true,
      };
}
