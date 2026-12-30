import { tr } from "./i18n";
import {
  useCallback,
  useEffect,
  useRef,
  useState,
  type ReactNode,
} from "react";
import AccountProviderFields, {
  ACCOUNT_KIND_NAMES,
  accountKinds,
  followedKey,
} from "./AccountProviderFields";
import { command } from "./bridge";
import { clientProtocols, protocolNames } from "./client-protocols";
import { useInstance } from "./instance";
import {
  offered,
  type ChangeValues,
  type ProviderValues,
} from "./provider-draft";
import SecretInput from "./SecretInput";
import { subscriptions } from "./subscriptions";
import {
  errorOf,
  type ClientId,
  type GatewayAccounts,
  type Provider,
  type ProviderKind,
} from "./types";
import {
  parseVertexUrl,
  VERTEX_REGIONS,
  vertexPublisher,
  vertexUrl,
  type VertexPlace,
} from "./vertex";

/** A saved credential shown in its field on request. `read` fetches it
 *  from this machine's store and is absent where the field holds what was
 *  typed, or nothing is saved. What was read is dropped whenever the form
 *  is hidden or stands on other state. */
function useReveal(
  read: (() => Promise<string>) | null,
  revision: string,
  fail: (message: string) => void,
) {
  const [shown, setShown] = useState(false);
  const [revealed, setRevealed] = useState<{
    value: string;
    revision: string;
  } | null>(null);
  const [busy, setBusy] = useState(false);
  const sequence = useRef(0);
  const current = useRef(revision);
  current.current = revision;
  const hide = useCallback(() => {
    sequence.current += 1;
    setShown(false);
    setRevealed(null);
    setBusy(false);
  }, []);
  /** The field was typed in: what was read no longer stands in it. */
  const edited = () => {
    sequence.current += 1;
    setRevealed(null);
    setBusy(false);
  };
  const toggle = async () => {
    if (shown) {
      hide();
      return;
    }
    fail("");
    setShown(true);
    if (!read) return;
    const turn = ++sequence.current;
    const live = () =>
      turn === sequence.current && current.current === revision;
    setBusy(true);
    try {
      const value = await read();
      if (live()) setRevealed({ value, revision });
    } catch (e) {
      if (live()) {
        setShown(false);
        fail(errorOf(e).message);
      }
    } finally {
      if (turn === sequence.current) setBusy(false);
    }
  };
  return {
    shown,
    busy,
    value: shown && revealed?.revision === revision ? revealed.value : null,
    hide,
    edited,
    toggle,
  };
}

/** What is said of showing each credential, and of one saved elsewhere. */
const TOKEN = {
  show: tr`显示 Token`,
  hide: tr`隐藏 Token`,
  kept: tr`服务器上保存的 Token 不能在本机显示`,
};
const ACCESS_TOKEN = {
  show: tr`显示访问令牌`,
  hide: tr`隐藏访问令牌`,
  kept: tr`服务器上保存的访问令牌不能在本机显示`,
};

/** A credential's field, with the button that shows what stands in it. */
function SecretField({
  label,
  names,
  secret,
  value,
  required,
  disabled,
  placeholder,
  kept,
  onChange,
  children,
}: {
  label: string;
  names: typeof TOKEN;
  secret: ReturnType<typeof useReveal>;
  value: string;
  required?: boolean;
  disabled: boolean;
  placeholder: string;
  /** It stands for one saved on another machine, which is not shown here. */
  kept: boolean;
  onChange: (value: string) => void;
  children?: ReactNode;
}) {
  return (
    <label>
      {label}
      <SecretInput
        names={names}
        shown={secret.shown}
        toggle={() => void secret.toggle()}
        busy={secret.busy}
        locked={kept ? names.kept : undefined}
        required={required}
        disabled={disabled}
        value={secret.value ?? value}
        onChange={(e) => {
          secret.edited();
          onChange(e.target.value);
        }}
        placeholder={placeholder}
      >
        {children}
      </SecretInput>
    </label>
  );
}

/** What the provider's address and key are called where the client keeps them. */
const addressLabel = (clientId: ClientId) =>
  clientId === "claude"
    ? "ANTHROPIC_BASE_URL"
    : clientId === "pi"
      ? "baseUrl"
      : "base_url";
const keyLabel = (clientId: ClientId, mode: "bearer" | "apiKey") =>
  ({
    claude: "ANTHROPIC_AUTH_TOKEN",
    grok: "api_key",
    dsh: "api_key",
    pi: "apiKey",
    agy: "API Key",
    codex: mode === "apiKey" ? "OPENAI_API_KEY" : "experimental_bearer_token",
  })[clientId];
const ADDRESS_LIKE: Partial<Record<ClientId, string>> = {
  claude: "https://api.example.invalid",
  agy: "https://generativelanguage.googleapis.com",
  dsh: "https://api.deepseek.com/v1",
};

/** What a provider is called and reached by, and whether its quota is asked for. */
export default function ProviderConnection({
  clientId,
  connectionMode,
  item,
  accounts,
  revision,
  values,
  change,
  busy,
  fail,
}: {
  clientId: ClientId;
  connectionMode: "bearer" | "apiKey";
  item?: Provider;
  /** What the instance offers to add as an account. */
  accounts?: GatewayAccounts;
  revision: string;
  values: ProviderValues;
  change: ChangeValues;
  busy: boolean;
  fail: (message: string) => void;
}) {
  const { remote } = useInstance();
  const { kind, protocol, vertex, token, quotaAccessToken, quotaAsked } =
    values;
  // What a provider is stays as it was made.
  const kinds = accountKinds(clientId, accounts);
  const has = offered(clientId, protocol);
  // Claude and Antigravity providers can be reached through Vertex AI, whose
  // address is built from a region and a project instead of typed.
  const publisher = vertexPublisher(clientId);
  const pickVertex = (patch: Partial<VertexPlace>) =>
    change(({ vertex, baseUrl }) => {
      if (!publisher) return {};
      const place = {
        ...(vertex ??
          parseVertexUrl(publisher, baseUrl) ?? {
            region: "global",
            project: "",
            custom: false,
          }),
        ...patch,
      };
      return { vertex: place, baseUrl: vertexUrl(publisher, place) };
    });
  const reveal = (quotaAccess: boolean) => () =>
    command("reveal_provider_token", {
      clientId,
      providerId: item!.id,
      expectedRevision: revision,
      ...(quotaAccess ? { quotaAccess } : {}),
    });
  const secret = useReveal(
    item && !token ? reveal(false) : null,
    revision,
    fail,
  );
  const access = useReveal(
    item?.hasQuotaAccessToken && quotaAccessToken === undefined
      ? reveal(true)
      : null,
    revision,
    fail,
  );
  const hideSecret = secret.hide,
    hideAccess = access.hide;
  useEffect(() => {
    const hide = () => {
      hideSecret();
      hideAccess();
    };
    hide();
    const events = subscriptions((e) => fail(errorOf(e).message));
    const visibility = () => {
      if (document.visibilityState === "hidden") hide();
    };
    document.addEventListener("visibilitychange", visibility);
    events.watch("app-visibility", (visible) => {
      if (!visible) hide();
    });
    return () => {
      hide();
      events.dispose();
      document.removeEventListener("visibilitychange", visibility);
    };
  }, [clientId, item?.id, revision, hideSecret, hideAccess, fail]);
  // A key that follows DSH's is sent to DeepSeek alone: neither the address
  // nor a key of its own is set here.
  const followed = item && followedKey(item);
  return (
    <>
      <label>
        {tr`名称`}
        <input
          type="text"
          maxLength={120}
          required={!!item}
          value={values.name}
          disabled={busy}
          onChange={(e) => change({ name: e.target.value })}
          placeholder={item ? undefined : tr`可选`}
        />
      </label>
      {(kinds.length > 0 || kind) && (
        <label>
          {tr`类型`}
          <select
            value={kind ?? ""}
            disabled={busy || !!item}
            title={item ? tr`供应商类型创建后不能修改` : undefined}
            onChange={(e) =>
              change({ kind: (e.target.value || null) as ProviderKind | null })
            }
          >
            <option value="">{tr`普通供应商`}</option>
            {[...new Set([...kinds, ...(kind ? [kind] : [])])].map((id) => (
              <option key={id} value={id}>
                {ACCOUNT_KIND_NAMES[id]}
              </option>
            ))}
          </select>
        </label>
      )}
      {kind && (
        <AccountProviderFields
          kind={kind}
          accounts={accounts}
          account={values.account}
          onAccountChange={(account) => change({ account })}
          disabled={busy}
        />
      )}
      {has.protocol && (
        <label>
          {tr`API 协议`}
          <select
            value={protocol}
            disabled={busy}
            onChange={(e) =>
              change({ protocol: e.target.value as typeof protocol })
            }
          >
            {clientProtocols[clientId].map((id) => (
              <option key={id} value={id}>
                {protocolNames[id]}
              </option>
            ))}
          </select>
        </label>
      )}
      {has.auth && (
        <div className="segmented" role="group" aria-label={tr`认证方式`}>
          <button
            type="button"
            aria-pressed={values.messagesAuth !== "bearer"}
            disabled={busy}
            onClick={() => change({ messagesAuth: "apiKey" })}
          >
            x-api-key
          </button>
          <button
            type="button"
            aria-pressed={values.messagesAuth === "bearer"}
            disabled={busy}
            onClick={() => change({ messagesAuth: "bearer" })}
          >
            Authorization: Bearer
          </button>
        </div>
      )}
      {publisher && !followed && (
        <div className="segmented" role="group" aria-label={tr`接入方式`}>
          <button
            type="button"
            aria-pressed={!vertex}
            disabled={busy}
            onClick={() => change({ vertex: null })}
          >
            {tr`普通端点`}
          </button>
          <button
            type="button"
            aria-pressed={!!vertex}
            disabled={busy}
            onClick={() => pickVertex({})}
          >
            Vertex AI
          </button>
        </div>
      )}
      {vertex && (
        <>
          <label>
            {tr`区域`}
            <select
              value={vertex.custom ? "" : vertex.region}
              disabled={busy}
              onChange={(e) =>
                pickVertex({ region: e.target.value, custom: !e.target.value })
              }
            >
              {VERTEX_REGIONS.map((region) => (
                <option key={region} value={region}>
                  {region}
                </option>
              ))}
              <option value="">{tr`自定义…`}</option>
            </select>
          </label>
          {vertex.custom && (
            <label>
              {tr`自定义区域`}
              <input
                type="text"
                required
                spellCheck={false}
                value={vertex.region}
                disabled={busy}
                placeholder="us-east5"
                onChange={(e) => pickVertex({ region: e.target.value })}
              />
            </label>
          )}
          <label>
            {tr`项目 ID`}
            <input
              type="text"
              spellCheck={false}
              value={vertex.project}
              disabled={busy}
              placeholder={tr`可选；留空使用不分区域的 express 端点`}
              onChange={(e) => pickVertex({ project: e.target.value })}
            />
          </label>
        </>
      )}
      {!kind && (
        <label>
          <span className="field-label-row">
            <span>{addressLabel(clientId)}</span>
            {clientId === "dsh" && !item && (
              <button
                type="button"
                className="text-button"
                onClick={() =>
                  change(({ name }) => ({
                    ...(name.trim() ? {} : { name: "DeepSeek Official" }),
                    baseUrl: "https://api.deepseek.com/v1",
                  }))
                }
              >
                {tr`填入 DeepSeek 官方地址`}
              </button>
            )}
          </span>
          <input
            required
            type="url"
            autoFocus={!item}
            readOnly={!!vertex || !!followed}
            value={values.baseUrl}
            disabled={busy}
            onChange={(e) => change({ baseUrl: e.target.value })}
            placeholder={ADDRESS_LIKE[clientId] ?? "https://api.example.com/v1"}
          />
        </label>
      )}
      {followed && (
        <div className="provider-followed">
          <span>API Key</span>
          <span
            className={followed.failing ? "inline-error" : undefined}
            role="status"
          >
            {followed.text}
          </span>
          <small className="muted">
            {tr`每次请求都取 DSH 当时的 Key，在 DSH 里更换后自动跟随；Vela 不保存它`}
          </small>
        </div>
      )}
      {!kind && !followed && (
        <SecretField
          label={
            vertex ? "Google API Key" : keyLabel(clientId, connectionMode)
          }
          names={TOKEN}
          secret={secret}
          value={token}
          required={!item}
          disabled={busy}
          placeholder={item ? tr`留空保留当前 Token` : tr`输入 Token`}
          // A saved token is revealed from this machine's store only.
          kept={remote && !token && !!item}
          onChange={(token) => change({ token })}
        />
      )}
      {!kind && (
        <label className="provider-option">
          <input
            type="checkbox"
            checked={quotaAsked}
            disabled={busy}
            onChange={(e) => {
              // The token's field goes with it, and what was read into it.
              if (!e.target.checked) access.hide();
              change({ quotaAsked: e.target.checked });
            }}
          />
          <span>{tr`查询额度`}</span>
        </label>
      )}
      {/* While the quota is not asked for, the token for asking is neither
          shown nor sent, and the saved one stays. */}
      {!kind && !followed && quotaAsked && (
        <SecretField
          label={tr`账号访问令牌（可选）`}
          names={ACCESS_TOKEN}
          secret={access}
          value={quotaAccessToken ?? ""}
          disabled={busy}
          placeholder={
            quotaAccessToken === ""
              ? tr`保存后清除`
              : item?.hasQuotaAccessToken
                ? tr`已配置，留空保留`
                : tr`用于 New API 账户余额查询`
          }
          kept={
            remote &&
            quotaAccessToken === undefined &&
            !!item?.hasQuotaAccessToken
          }
          onChange={(value) =>
            change({ quotaAccessToken: value || undefined })
          }
        >
          {(item?.hasQuotaAccessToken || quotaAccessToken) && (
            <button
              type="button"
              className="text-button"
              onClick={() => {
                access.edited();
                change({ quotaAccessToken: "" });
              }}
            >
              {tr`清除`}
            </button>
          )}
        </SecretField>
      )}
    </>
  );
}
