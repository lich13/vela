import { localeTag, said, tr } from "./i18n";
import type {
  ClientId,
  GatewayAccounts,
  Provider,
  ProviderKind,
} from "./types";

export const ACCOUNT_KIND_NAMES: Record<ProviderKind, string> = {
  chatgpt_account: tr`ChatGPT 账号`,
  deepseek_account: tr`DeepSeek 账号`,
};

const KIND_CLIENT: Record<ProviderKind, ClientId> = {
  chatgpt_account: "codex",
  deepseek_account: "dsh",
};

/** The account kinds the instance offers for a client's providers. */
export const accountKinds = (clientId: ClientId, accounts?: GatewayAccounts) =>
  (accounts?.kinds ?? []).filter((kind) => KIND_CLIENT[kind] === clientId);

/** What a provider row shows of an account in place of its address. */
export function accountSummary(provider: Provider): string {
  if (!provider.kind) return "";
  const status = provider.account;
  if (status && !status.available)
    return said(status.message) ?? tr`账号不可用`;
  if (provider.kind === "deepseek_account") return tr`DeepSeek Harness 当前登录`;
  return status?.label || ACCOUNT_KIND_NAMES[provider.kind];
}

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

const expiry = (seconds: number) =>
  new Date(seconds * 1000).toLocaleString(localeTag(), { hourCycle: "h23" });

/** The fields of an account provider: the login it sends as, and how that
 *  login stands. It has no address or key of its own. */
export default function AccountProviderFields({
  kind,
  accounts,
  account,
  onAccountChange,
  disabled,
}: {
  kind: ProviderKind;
  accounts?: GatewayAccounts;
  /** The account of the list a ChatGPT account is bound to; "" for none. */
  account: string;
  onAccountChange: (id: string) => void;
  disabled?: boolean;
}) {
  if (kind === "deepseek_account") {
    const login = accounts?.deepseek;
    return (
      <p className="muted account-provider-status" role="status">
        {login?.available
          ? tr`使用 DeepSeek Harness 当前登录的账号，只承接搜索、抓取、语音识别和语音合成`
          : (said(login?.message) ?? tr`请在 DeepSeek Harness 中重新登录`)}
      </p>
    );
  }
  const logins = accounts?.chatgpt ?? [];
  const bound = logins.find((login) => login.id === account);
  const status = !account
    ? logins.length
      ? tr`使用账号列表中保存的登录转发到 ChatGPT，不续期，也不代为登录`
      : tr`账号列表中没有 ChatGPT 账号，请先在账号页登录或导入`
    : !bound
      ? tr`绑定的 ChatGPT 账号已不在账号列表中，请重新选择`
      : !bound.available
        ? (said(bound.message) ?? tr`该账号的登录已不可用`)
        : bound.expiresAt
          ? tr`登录有效至 ${expiry(bound.expiresAt)}，过期后不续期`
          : tr`登录有效，过期后不续期`;
  const failing = Boolean(account) && (!bound || !bound.available);
  return (
    <label>
      {tr`绑定账号`}
      <select
        required
        value={account}
        disabled={disabled}
        onChange={(e) => onAccountChange(e.target.value)}
      >
        <option value="" disabled>
          {tr`选择 ChatGPT 账号`}
        </option>
        {logins.map(
          (login) =>
            login.id && (
              <option key={login.id} value={login.id}>
                {login.available ? login.label : tr`${login.label}（已过期）`}
              </option>
            ),
        )}
        {account && !bound && <option value={account}>{tr`已不在账号列表中`}</option>}
      </select>
      <small
        className={`account-provider-status ${failing ? "inline-error" : "muted"}`}
        role="status"
      >
        {status}
      </small>
    </label>
  );
}
