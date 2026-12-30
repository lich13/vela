import { tr } from "./i18n";
import {
  piLinkNotes,
  piWebBackendNotes,
  piWebNotes,
  piWebProviderNames,
} from "./pi-gateway";
import Switch from "./Switch";
import { clientName } from "./usage-types";
import type {
  ClientId,
  PiGatewayInfo,
  PiLinkInfo,
  PiWebProvider,
} from "./types";

/** The models of pi's web search, each provider's as now chosen. */
export type PiWebModels = Partial<Record<PiWebProvider, string>>;

/** A model of one of the gateway's nodes, as pi may start its sessions on it. */
export type PiDefault = { provider: string; model: string };
/** pi's own models by their ids, a link's as pi names them: `vela-codex/<id>`. */
const label = ({ provider, model }: PiDefault) =>
  provider === "vela" ? model : `${provider}/${model}`;
/**
 * A choice as its option's value: its node and model both, since a model id
 * may hold a `/` and pi's own `vela-codex/m` reads as the link's `m`.
 */
const optionOf = ({ provider, model }: PiDefault) =>
  JSON.stringify([provider, model]);

/**
 * The model pi's new sessions start on: one of pi's own node or a link's, or
 * none, which leaves pi's settings alone.
 */
function DefaultModel({
  pi,
  busy,
  set,
}: {
  pi: PiGatewayInfo;
  busy: boolean;
  /** `name` is the choice as it reads in the list. */
  set: (choice: PiDefault | null, name: string | null) => void;
}) {
  const choices: PiDefault[] = [
    ...pi.models.map((m) => ({ provider: "vela", model: m.id })),
    ...pi.links.flatMap((link) =>
      link.models.map((m) => ({ provider: link.nodeName, model: m.id })),
    ),
  ];
  const current: PiDefault | null = pi.defaultModel
    ? { provider: pi.defaultProvider ?? "vela", model: pi.defaultModel }
    : null;
  // A default no longer in its node stays listed until it is changed.
  const stale =
    current && !choices.some((c) => optionOf(c) === optionOf(current));
  if (stale) choices.unshift(current);
  const labels = choices.map(label);
  // Two that read alike are named by their nodes in full.
  const names = choices.map((c, i) =>
    labels.indexOf(labels[i]) !== labels.lastIndexOf(labels[i])
      ? `${c.provider}/${c.model}`
      : labels[i],
  );
  return (
    <div className="group-row">
      <div className="row-copy">
        {tr`pi 默认模型`}
        <small>{tr`pi 新会话使用的供应商与模型`}</small>
      </div>
      <select
        aria-label={tr`pi 默认模型`}
        value={current ? optionOf(current) : ""}
        disabled={busy}
        onChange={(e) => {
          const at = choices.findIndex((c) => optionOf(c) === e.target.value);
          set(choices[at] ?? null, names[at] ?? null);
        }}
      >
        <option value="">{tr`不设置`}</option>
        {choices.map((choice, i) => (
          <option key={optionOf(choice)} value={optionOf(choice)}>
            {stale && i === 0 ? tr`${names[i]}（已失效）` : names[i]}
          </option>
        ))}
      </select>
    </div>
  );
}

/**
 * pi's links to the other platforms' gateways: one switch each, which hands
 * pi a key of that gateway and writes a node of its models into pi's
 * models.json while pi's gateway runs, and then the model pi starts on of
 * those nodes and pi's own. Where pi-web-access is installed, one more switch
 * sends pi's web search through those gateways, with a row for each provider
 * a linked platform serves and the model it searches with.
 */
export default function PiLinks({
  pi,
  links,
  busy,
  link,
  setDefault,
  running,
  search,
}: {
  pi: PiGatewayInfo;
  /** Those of its links the instance can take over. */
  links: PiLinkInfo[];
  busy: boolean;
  link: (clientId: Exclude<ClientId, "pi">, enabled: boolean) => void;
  setDefault: (choice: PiDefault | null, name: string | null) => void;
  running: boolean;
  search: (enabled: boolean, models: PiWebModels, model?: boolean) => void;
}) {
  if (!links.length) return null;
  const { web } = pi;
  // There is a model for pi to start on, or one it was set to.
  const starts =
    running &&
    (!!pi.defaultModel ||
      pi.models.length > 0 ||
      pi.links.some((link) => link.models.length > 0));
  const models: PiWebModels = Object.fromEntries(
    (web?.backends ?? []).flatMap((b) => (b.model ? [[b.backend, b.model]] : [])),
  );
  // Every platform but Claude Code serves a provider of pi-web-access's.
  const platforms = links
    .filter((l) => l.clientId !== "claude")
    .map((l) => clientName(l.clientId));
  return (
    <>
      <section className="gateway-section" aria-label={tr`接入其他平台`}>
        <div className="group-heading">
          <h3>{tr`接入其他平台`}</h3>
        </div>
        <div className="group">
          {links.map((item) => {
            const name = clientName(item.clientId);
            return (
              <div className="group-row" key={item.clientId}>
                <div className="row-copy">
                  {name}
                  {piLinkNotes(item).map((note) => (
                    <small key={note}>{note}</small>
                  ))}
                </div>
                {item.enabled && item.node === "managed" && (
                  <span className="muted">{tr`${item.models.length} 个模型`}</span>
                )}
                <Switch
                  label={tr`接入 ${name}`}
                  checked={item.enabled}
                  disabled={busy}
                  onChange={(enabled) => link(item.clientId, enabled)}
                />
              </div>
            );
          })}
        </div>
        <p className="muted section-note">
          {tr`在 pi 的 /model 选择 vela-codex 等节点的模型，请求经该平台的网关、以该平台客户端记下的身份转发。`}
        </p>
      </section>
      {(starts || web) && (
        <section className="gateway-section" aria-label={tr`默认模型与网络搜索`}>
          <div className="group-heading">
            <h3>{tr`默认模型与网络搜索`}</h3>
          </div>
          <div className="group">
            {starts && <DefaultModel pi={pi} busy={busy} set={setDefault} />}
            {web && (
              <div className="group-row">
                <div className="row-copy">
                  {tr`pi 网络搜索走 Vela`}
                  <small>
                    {tr`pi-web-access 经已接入平台的官方原生搜索，排在原有搜索源之前；写入 ${web.path}，关闭、断开平台或停用 pi 网关时还原`}
                  </small>
                  <small>
                    {tr`DeepSeek 网页抓取、Gemini 视频与网页读取等共用这组设置的功能也会改走 Vela`}
                  </small>
                  {piWebNotes(web, running, platforms).map((note) => (
                    <small key={note}>{note}</small>
                  ))}
                </div>
                <Switch
                  label={tr`pi 网络搜索走 Vela`}
                  checked={web.enabled}
                  disabled={busy}
                  onChange={(enabled) => search(enabled, models)}
                />
              </div>
            )}
            {web?.enabled &&
              web.backends.map((backend) => {
                const name = tr`${piWebProviderNames[backend.backend]} 搜索`;
                return (
                  <div className="group-row" key={backend.backend}>
                    <div className="row-copy">
                      {name}
                      {piWebBackendNotes(backend).map((note) => (
                        <small key={note}>{note}</small>
                      ))}
                    </div>
                    {backend.models.length > 0 && (
                      <select
                        aria-label={tr`${name}模型`}
                        value={backend.model ?? backend.models[0]}
                        disabled={busy}
                        onChange={(e) =>
                          search(
                            true,
                            { ...models, [backend.backend]: e.target.value },
                            true,
                          )
                        }
                      >
                        {backend.models.map((model) => (
                          <option key={model} value={model}>
                            {model}
                          </option>
                        ))}
                      </select>
                    )}
                  </div>
                );
              })}
          </div>
        </section>
      )}
    </>
  );
}
