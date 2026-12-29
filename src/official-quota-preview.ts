import type { OfficialQuota } from "./bridge-contracts";
import type { TrayQuotaAccount } from "./usage-types";

/** `?quota=partial` has one platform's quota fail to be read, `none` none read yet. */
const shown = new URLSearchParams(location.search).get("quota");
const HOUR = 3600;
const now = () => Math.floor(Date.now() / 1000);

const account = (
  name: string,
  plan: string,
  [session, week]: [string, string],
  more: Partial<TrayQuotaAccount> = {},
): TrayQuotaAccount => ({
  id: name,
  name,
  plan,
  current: true,
  refreshedAt: now(),
  tracks: [
    {
      name: null,
      periods: [
        {
          label: "5H",
          remaining: session,
          bounds: { kind: "until", end: now() + 2 * HOUR },
        },
        {
          label: "7D",
          remaining: week,
          bounds: { kind: "until", end: now() + 80 * HOUR },
        },
      ],
    },
  ],
  note: null,
  expired: false,
  ...more,
});
const read = (): OfficialQuota["clients"] => [
  {
    client: "codex",
    reading: false,
    accounts: [
      account("工作账号", "Pro", ["62", "41"]),
      account("备用账号", "Plus", ["8", "73"], { current: false }),
    ],
    error: null,
  },
  {
    client: "claude",
    reading: false,
    accounts:
      shown === "partial" ? [] : [account("dev@example.invalid", "Max", ["88", "54"])],
    error: shown === "partial" ? "额度查询失败：连接超时" : null,
  },
  {
    client: "antigravity",
    reading: false,
    accounts: [account("dev@example.invalid", "Pro", ["100", "96"])],
    error: null,
  },
  { client: "grok", reading: false, accounts: [], error: null },
  { client: "pi", reading: false, accounts: [], error: null },
];
const unread = (): OfficialQuota["clients"] =>
  read().map((entry) => ({ ...entry, accounts: [], error: null }));

let clients = shown === "none" ? unread() : read();
export const officialQuotaCommands = [
  "get_official_quota",
  "refresh_official_quota",
  "get_tray_quota",
];
export function officialQuotaPreview(
  name: string,
  args: Record<string, unknown>,
  emit: (event: string, payload: unknown) => void,
): unknown {
  if (name === "get_tray_quota")
    return {
      accounts: read().find(({ client }) => client === args.client)?.accounts ?? [],
      partial: false,
    };
  const instance = String(args.instance);
  const state = (): OfficialQuota => ({ instance, clients });
  if (name === "get_official_quota") return state();
  clients = clients.map((entry) => ({ ...entry, reading: true, error: null }));
  emit("official-quota", state());
  setTimeout(() => {
    clients = read();
    emit("official-quota", state());
  }, 900);
}
