import { clientName } from "./usage-types";
import { piLinkNotes } from "./pi-gateway";
import type { ClientId, PiLinkInfo } from "./types";

/**
 * pi's links to the other platforms' gateways: one switch each, which hands
 * pi a key of that gateway and writes a node of its models into pi's
 * models.json while pi's gateway runs.
 */
export default function PiLinks({
  links,
  busy,
  link,
}: {
  links: PiLinkInfo[];
  busy: boolean;
  link: (clientId: Exclude<ClientId, "pi">, enabled: boolean) => void;
}) {
  if (!links.length) return null;
  return (
    <details className="advanced gateway-keys pi-links" open>
      <summary>接入其他平台</summary>
      <p className="muted pi-links-hint">
        在 pi 的 /model 选择 vela-codex 等节点的模型，请求经该平台的网关转发。上游可能拒绝非官方客户端的请求。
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
      </div>
    </details>
  );
}
