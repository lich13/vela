import { useEffect, useState } from "react";
import { Eye, EyeOff } from "lucide-react";
import { command } from "./bridge";
import type { DeepSeekKeyResult, DshDeepSeekKey } from "./bridge-contracts";
import { clientName } from "./ClientSelection";
import { useInstance } from "./instance";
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

/** Where DSH keeps the key it is set up with, and how far it is in use there. */
function origin(key: DshDeepSeekKey): string {
  const file = key.source === "env" ? ".env" : ".credentials.yaml";
  const use = {
    all: "，各 profile 的新会话都在使用",
    some: "，部分 profile 的新会话在使用",
    none: "，目前没有 profile 的新会话使用",
    unknown: "",
  }[key.inUse];
  return `读自 DSH 的 ${file}${use}。Vela 不保存这个 Key，DSH 换 Key 后自动跟随。`;
}

/**
 * DeepSeek's own key, the one DSH is set up with or one typed here, added to
 * the gateway of each platform ticked. A typed key is held only while the
 * dialog is open, and is told to nobody but the instance: no notice or error
 * repeats it.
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
  // An instance before v0.66.0 follows no key, and adds none for ordinary
  // conversations.
  const { supports } = useInstance();
  const follows = supports("get_dsh_deepseek_key");
  const [dsh, setDsh] = useState<DshDeepSeekKey | null>(null);
  const [reading, setReading] = useState(follows);
  const [unread, setUnread] = useState("");
  // Until it is chosen, DSH's key where there is one.
  const [source, setSource] = useState<"dsh" | "typed" | null>(null);
  const following = !!dsh?.available && source !== "typed";
  const [ordinary, setOrdinary] = useState(false);
  useEffect(() => {
    if (!follows) return;
    let gone = false;
    command("get_dsh_deepseek_key")
      .then((next) => {
        if (!gone) setDsh(next);
      })
      .catch((e) => {
        if (!gone) setUnread(errorOf(e).message);
      })
      .finally(() => {
        if (!gone) setReading(false);
      });
    return () => {
      gone = true;
    };
  }, [follows]);
  const [key, setKey] = useState("");
  const [shown, setShown] = useState(false);
  const [name, setName] = useState("");
  const [chosen, setChosen] = useState<readonly ClientId[]>(clients);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useTransientError();
  // The last answer that held a failure: it stays until the next attempt.
  const [results, setResults] = useState<DeepSeekKeyResult[] | null>(null);
  const failed = results?.filter((r) => r.status === "failed") ?? [];
  const ready = (following || !!key.trim()) && chosen.length > 0;
  const option = <T,>(
    group: string,
    value: T,
    chosen: T,
    choose: (value: T) => void,
    text: string,
  ) => (
    <label className="provider-option">
      <input
        type="radio"
        name={group}
        checked={value === chosen}
        disabled={busy}
        onChange={() => choose(value)}
      />
      {text}
    </label>
  );
  return (
    <Modal title="添加 DeepSeek Key" close={close} busy={busy} compact>
      <form
        className="gateway-form"
        onSubmit={(e) => {
          e.preventDefault();
          if (busy || !ready) return;
          setBusy(true);
          setError("");
          setResults(null);
          void command("add_deepseek_key", {
            // In the order the platforms are listed, whatever order they were ticked in.
            clients: clients.filter((id) => chosen.includes(id)),
            ...(following ? { followDsh: true } : { key: key.trim() }),
            name: name.trim() || null,
            ...(ordinary ? { ordinary: true } : {}),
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
        {dsh?.available && (
          <div
            className="provider-switches"
            role="radiogroup"
            aria-label="Key 来源"
          >
            {option(
              "deepseek-key-source",
              true,
              following,
              () => setSource("dsh"),
              `使用 DSH 当前的 Key（…${dsh.masked}）`,
            )}
            {following && <small className="muted">{origin(dsh)}</small>}
            {option(
              "deepseek-key-source",
              false,
              following,
              () => setSource("typed"),
              "手动输入",
            )}
          </div>
        )}
        {!following && (
          <div className="provider-switches">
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
                  onChange={(e) => {
                    setKey(e.target.value);
                    // Typed while DSH's was still being read: it stays the one.
                    setSource("typed");
                  }}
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
            {follows && !dsh?.available && (
              <small className="muted">
                {reading
                  ? "正在读取 DSH 的 Key…"
                  : `没有可跟随的 DSH Key：${unread || dsh?.message || "DSH 未设置官方 Key"}`}
              </small>
            )}
          </div>
        )}
        {follows ? (
          <div className="provider-switches" role="radiogroup" aria-label="用途">
            {option(
              "deepseek-key-use",
              false,
              ordinary,
              setOrdinary,
              "只接特殊请求（默认）",
            )}
            {option(
              "deepseek-key-use",
              true,
              ordinary,
              setOrdinary,
              "也接普通对话",
            )}
            <small className="muted">
              {ordinary
                ? "加入自动队列，与其他供应商一起处理普通对话，也承接压缩、辅助、搜索等请求"
                : "承接压缩、辅助、搜索等请求，不处理普通对话"}
            </small>
          </div>
        ) : (
          <p className="muted confirmation-message">
            会在所选平台各添加一个「仅特殊请求」的 DeepSeek
            供应商，用来承接压缩、辅助、搜索等请求，不处理普通对话。
          </p>
        )}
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
            <label key={id} className="provider-option">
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
            disabled={busy || !ready}
          >
            {busy ? "添加中…" : failed.length ? "重试" : "添加"}
          </button>
        </footer>
      </form>
    </Modal>
  );
}
