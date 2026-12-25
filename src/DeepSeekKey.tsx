import { useState } from "react";
import { Eye, EyeOff } from "lucide-react";
import { command } from "./bridge";
import type { DeepSeekKeyResult } from "./bridge-contracts";
import { clientName } from "./ClientSelection";
import Modal from "./Modal";
import { errorOf, type ClientId } from "./types";
import { useTransientError } from "./transient-error";

/** The platforms told by name, as a notice lists them. */
const named = (results: DeepSeekKeyResult[], status: DeepSeekKeyResult["status"]) =>
  results
    .filter((r) => r.status === status)
    .map((r) => clientName(r.clientId))
    .join("、");
/** What went well of one answer: the platforms added to, then those that had the key. */
function summary(results: DeepSeekKeyResult[]) {
  const added = named(results, "added"),
    exists = named(results, "exists");
  return [added && `已添加到 ${added}`, exists && `${exists} 已存在`]
    .filter(Boolean)
    .join("；");
}

/**
 * DeepSeek's own key, typed once and added to the gateway of each platform
 * ticked. The key is held only while the dialog is open, and is told to
 * nobody but the instance: no notice or error repeats it.
 */
export default function DeepSeekKey({
  clients,
  close,
  notify,
  refresh,
}: {
  /** The platforms offered, all ticked to begin with. */
  clients: readonly ClientId[];
  close: () => void;
  notify: (text: string) => void;
  /** Reads the page's gateway again: a provider may have been added to it. */
  refresh: () => void;
}) {
  const [key, setKey] = useState("");
  const [shown, setShown] = useState(false);
  const [name, setName] = useState("");
  const [chosen, setChosen] = useState<readonly ClientId[]>(clients);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useTransientError();
  // The last answer that held a failure: it stays until the next attempt.
  const [results, setResults] = useState<DeepSeekKeyResult[] | null>(null);
  const failed = results?.filter((r) => r.status === "failed") ?? [];
  return (
    <Modal title="添加 DeepSeek Key" close={close} busy={busy} compact>
      <form
        className="gateway-form"
        onSubmit={(e) => {
          e.preventDefault();
          if (busy || !key.trim() || !chosen.length) return;
          setBusy(true);
          setError("");
          setResults(null);
          void command("add_deepseek_key", {
            // In the order the platforms are listed, whatever order they were ticked in.
            clients: clients.filter((id) => chosen.includes(id)),
            key: key.trim(),
            name: name.trim() || null,
          })
            .then((answer) => {
              refresh();
              // A platform that failed keeps the dialog and the key for
              // another attempt; those already added answer `exists` then.
              if (answer.some((r) => r.status === "failed")) {
                setResults(answer);
                return;
              }
              notify(summary(answer));
              close();
            })
            .catch((e) => setError(errorOf(e).message))
            .finally(() => setBusy(false));
        }}
      >
        <p className="muted confirmation-message">
          会在所选平台各添加一个「仅特殊请求」的 DeepSeek
          供应商，用来承接压缩、辅助、搜索等请求，不处理普通对话。
        </p>
        <label>
          DeepSeek API Key
          <span className="provider-token-input">
            <input
              required
              type={shown ? "text" : "password"}
              autoComplete="new-password"
              spellCheck={false}
              value={key}
              disabled={busy}
              onChange={(e) => setKey(e.target.value)}
              placeholder="输入 Key"
            />
            <button
              type="button"
              className="icon-button"
              aria-label={shown ? "隐藏 Key" : "显示 Key"}
              aria-pressed={shown}
              onClick={() => setShown(!shown)}
            >
              {shown ? (
                <EyeOff size={16} aria-hidden="true" />
              ) : (
                <Eye size={16} aria-hidden="true" />
              )}
            </button>
          </span>
        </label>
        <label>
          名称（可选）
          <input
            value={name}
            maxLength={120}
            disabled={busy}
            onChange={(e) => setName(e.target.value)}
            placeholder="DeepSeek"
          />
        </label>
        <div className="provider-switches" role="group" aria-label="添加到的平台">
          {clients.map((id) => (
            <label key={id} className="provider-search-setting">
              <input
                type="checkbox"
                checked={chosen.includes(id)}
                disabled={busy}
                onChange={(e) =>
                  setChosen((all) =>
                    e.target.checked
                      ? [...all, id]
                      : all.filter((other) => other !== id),
                  )
                }
              />
              {clientName(id)}
            </label>
          ))}
        </div>
        {results && summary(results) && (
          <p className="muted confirmation-message" role="status">
            {summary(results)}
          </p>
        )}
        {failed.length > 0 && (
          <div className="form-error" role="alert">
            {failed.map((r) => (
              <div key={r.clientId}>
                {clientName(r.clientId)}：{r.message || "添加失败"}
              </div>
            ))}
          </div>
        )}
        {error && (
          <p className="form-error" role="alert">
            {error}
          </p>
        )}
        <footer className="modal-actions">
          <button
            type="button"
            className="secondary"
            disabled={busy}
            onClick={close}
          >
            取消
          </button>
          <button
            className="primary"
            disabled={busy || !key.trim() || !chosen.length}
          >
            {busy ? "添加中…" : failed.length ? "重试" : "添加"}
          </button>
        </footer>
      </form>
    </Modal>
  );
}
