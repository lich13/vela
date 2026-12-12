import type { PiFileView } from "./bridge-contracts";
import { piObject } from "./PiSettings";

const count = (value: unknown) => (Array.isArray(value) ? value.length : 0);

/**
 * The providers in pi's models.json: each one's address and how many models
 * it lists, with the gateway's own node marked. Read only; adding, editing
 * and removing providers and models come with the configuration work.
 */
export default function PiModels({ doc }: { doc: PiFileView }) {
  const file = piObject(doc.text);
  const found = file?.providers;
  const providers =
    found && typeof found === "object" && !Array.isArray(found)
      ? (found as Record<string, unknown>)
      : {};
  const ids = Object.keys(providers);
  return (
    <div className="claude-settings">
      <div className="settings-content" aria-label="pi 模型">
        {!file ? (
          <div className="empty">models.json 无法解析，请在 JSON 中查看</div>
        ) : ids.length === 0 ? (
          <div className="empty">models.json 暂无 provider</div>
        ) : (
          ids.map((id) => {
            const provider =
              providers[id] && typeof providers[id] === "object"
                ? (providers[id] as Record<string, unknown>)
                : {};
            const address =
              typeof provider.baseUrl === "string" ? provider.baseUrl : "";
            return (
              <div key={id} className="setting-row">
                <span>
                  {id}
                  {doc.managedNode && id === "vela" && (
                    <span className="muted"> · 网关管理</span>
                  )}
                </span>
                <div className="setting-value">
                  <code title={address}>{address}</code>
                  <span className="muted">{count(provider.models)} 个模型</span>
                </div>
              </div>
            );
          })
        )}
      </div>
    </div>
  );
}
