import { clientName } from "./usage-types";
import {
  piLinkNotes,
  piWebBackendNotes,
  piWebNotes,
  piWebProviderNames,
} from "./pi-gateway";
import type { ClientId, PiLinkInfo, PiWebInfo, PiWebProvider } from "./types";

/** The models of pi's web search, each provider's as now chosen. */
export type PiWebModels = Partial<Record<PiWebProvider, string>>;

/**
 * pi's links to the other platforms' gateways: one switch each, which hands
 * pi a key of that gateway and writes a node of its models into pi's
 * models.json while pi's gateway runs. Where pi-web-access is installed, one
 * more switch sends pi's web search through those gateways, with a row for
 * each provider a linked platform serves and the model it searches with.
 */
export default function PiLinks({
  links,
  busy,
  link,
  web,
  running,
  search,
}: {
  links: PiLinkInfo[];
  busy: boolean;
  link: (clientId: Exclude<ClientId, "pi">, enabled: boolean) => void;
  web?: PiWebInfo | null;
  running: boolean;
  search: (enabled: boolean, models: PiWebModels, model?: boolean) => void;
}) {
  if (!links.length) return null;
  const models: PiWebModels = Object.fromEntries(
    (web?.backends ?? []).flatMap((b) => (b.model ? [[b.backend, b.model]] : [])),
  );
  // Every platform but Claude Code serves a provider of pi-web-access's.
  // An instance before v0.63.1 tells nothing of identities and sends pi as
  // it came.
  const identified = links.some((l) => l.identityMissing !== undefined);
  const platforms = links
    .filter((l) => l.clientId !== "claude")
    .map((l) => clientName(l.clientId));
  return (
    <details className="advanced gateway-keys pi-links" open>
      <summary>接入其他平台</summary>
      <p className="muted pi-links-hint">
        在 pi 的 /model 选择 vela-codex 等节点的模型，请求经该平台的网关
        {identified
          ? "、以该平台客户端记下的身份转发。"
          : "转发。上游可能拒绝非官方客户端的请求。"}
      </p>
      <div className="policy-parameters">
        {links.map((item) => {
          const name = clientName(item.clientId);
          const notes = piLinkNotes(item);
          return (
            <div className="policy-parameter" key={item.clientId}>
              <div className="pi-link-name">
                <span>{name}</span>
                {notes.map((note) => (
                  <span key={note} className="muted">
                    {note}
                  </span>
                ))}
              </div>
              <div className="gateway-key-side">
                {item.enabled && item.node === "managed" && (
                  <span className="muted">{`${item.models.length} 个模型`}</span>
                )}
                <input
                  type="checkbox"
                  aria-label={`接入 ${name}`}
                  checked={item.enabled}
                  disabled={busy}
                  onChange={(e) => link(item.clientId, e.target.checked)}
                />
              </div>
            </div>
          );
        })}
        {web && (
          <div className="policy-parameter">
            <div className="pi-link-name">
              <span>pi 网络搜索走 Vela</span>
              <span className="muted">
                {`pi-web-access 经已接入平台的官方原生搜索，排在原有搜索源之前；写入 ${web.path}，关闭、断开平台或停用 pi 网关时还原`}
              </span>
              <span className="muted">
                DeepSeek 网页抓取、Gemini 视频与网页读取等共用这组设置的功能也会改走 Vela
              </span>
              {piWebNotes(web, running, platforms).map((note) => (
                <span key={note} className="muted">
                  {note}
                </span>
              ))}
            </div>
            <div className="gateway-key-side">
              <input
                type="checkbox"
                aria-label="pi 网络搜索走 Vela"
                checked={web.enabled}
                disabled={busy}
                onChange={(e) => search(e.target.checked, models)}
              />
            </div>
          </div>
        )}
        {web?.enabled &&
          web.backends.map((backend) => {
            const name = `${piWebProviderNames[backend.backend]} 搜索`;
            return (
              <div className="policy-parameter" key={backend.backend}>
                <div className="pi-link-name">
                  <span>{name}</span>
                  {piWebBackendNotes(backend).map((note) => (
                    <span key={note} className="muted">
                      {note}
                    </span>
                  ))}
                </div>
                <div className="gateway-key-side">
                  {backend.models.length > 0 && (
                    <select
                      className="pi-web-model"
                      aria-label={`${name}模型`}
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
              </div>
            );
          })}
      </div>
    </details>
  );
}
