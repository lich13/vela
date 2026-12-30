import { tr } from "./i18n";
import type { CurrentConnection } from "./types";

const key = "dsh-preferred-profile";
/**
 * Where a DSH profile's new sessions start, as the attach dialog names it:
 * the gateway, DeepSeek's own service with a key or with the account signed
 * in, or anything else by the name it goes by.
 */
export function dshRouteLabel(current: CurrentConnection): string {
  if (current.kind === "gateway") return tr`网关`;
  if (current.kind === "official") return tr`官方 Key`;
  if (current.kind === "officialAccount") return tr`官方账号`;
  const name = current.providerName || current.host;
  if (name) return tr`其他（${name}）`;
  return current.kind === "unknown" ? tr`无法判断` : tr`其他`;
}
export function preferredDshProfile() {
  try {
    return localStorage.getItem(key) || "desktop";
  } catch {
    return "desktop";
  }
}
export function rememberDshProfile(profile: string) {
  try {
    localStorage.setItem(key, profile);
  } catch {
    /* Storage may be unavailable. */
  }
}
