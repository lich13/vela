import type { OfficialQuota } from "./bridge-contracts";
import type { TrayQuotaAccount } from "./usage-types";

/** `?quota=partial` has one platform's quota fail to be read, `none` none read yet. */
const shown = new URLSearchParams(location.search).get("quota");
const HOUR = 3_600_000;
const now = Date.now;

const account = (
  id: string,
  name: string,
  plan: string,
  [session, week]: [string, string],
  more: Partial<TrayQuotaAccount> = {},
): TrayQuotaAccount => ({
  id,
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
    asked: true,
    accounts: [
      account("personal", "日常开发", "Plus", ["62", "41"]),
      account("work", "工作空间", "Business", ["8", "73"], { current: false }),
    ],
    error: null,
  },
  {
    client: "claude",
    reading: false,
    asked: true,
    accounts:
      shown === "partial"
        ? []
        : // Claude's is known by the email of the login in use alone.
          [account("", "d@example.invalid", "Max 20x", ["88", "54"])],
    error: shown === "partial" ? "额度查询失败：连接超时" : null,
  },
  {
    client: "antigravity",
    reading: false,
    asked: true,
    accounts: [
      account("ag-oauth-1", "Antigravity OAuth", "Pro", ["100", "96"], {
        tracks: ["Gemini", "Claude / GPT"].map((name, index) => ({
          name,
          periods: [
            { label: "5H", remaining: index ? "21" : "100", bounds: null },
            { label: "7D", remaining: index ? "64" : "96", bounds: null },
          ],
        })),
      }),
    ],
    error: null,
  },
  { client: "grok", reading: false, asked: true, accounts: [], error: null },
  {
    client: "pi",
    reading: false,
    asked: true,
    accounts: [
      account("pi-anthropic-work", "工作账号", "Max", ["71", "18"]),
      account("pi-codex-team", "团队账号", "Plus", ["95", "80"]),
    ],
    error: null,
  },
];
const unread = (): OfficialQuota["clients"] =>
  read().map((entry) => ({
    ...entry,
    asked: false,
    accounts: [],
    error: null,
  }));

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
  const asked = ({ client }: OfficialQuota["clients"][number]) =>
    !args.client || client === args.client;
  clients = clients.map((entry) =>
    asked(entry) ? { ...entry, reading: true, error: null } : entry,
  );
  emit("official-quota", state());
  setTimeout(() => {
    const answers = read();
    clients = clients.map((entry, i) => (asked(entry) ? answers[i] : entry));
    emit("official-quota", state());
  }, 900);
}
