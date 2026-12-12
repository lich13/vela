import { useEffect, useRef, useState } from "react";
import { command } from "./bridge";
import type {
  PiImportItem,
  PiImportPreview,
  PiImportResult,
  PiImportSource,
} from "./bridge-contracts";
import { protocolNames } from "./client-protocols";
import Modal from "./Modal";
import { useTransientError } from "./transient-error";
import { errorOf, type GatewayState } from "./types";
import "./styles/pi-import.css";

const sources: [PiImportSource, string][] = [
  ["pi", "pi 配置"],
  ["ccswitch", "CC Switch"],
];
// An instance before v0.60.0 lists the other platforms' providers too; they
// are neither shown, chosen nor imported.
const supported = (item: PiImportItem) =>
  sources.some(([source]) => source === item.source);
const badges: Partial<Record<PiImportItem["status"], string>> = {
  imported: "已导入",
  needsKey: "需填写 Key",
  unsupported: "无法导入",
};
const outcomes: Record<PiImportResult["results"][number]["status"], string> = {
  success: "已导入",
  failed: "失败",
  skipped: "已跳过",
};
const selectable = (item: PiImportItem) =>
  item.status === "ready" || item.status === "needsKey";

/**
 * Brings providers from outside Vela into pi's gateway, as
 * `preview_pi_import` finds them: pi's own and CC Switch's. The keys stay in
 * Rust; only what is typed for an item that needs one comes from here.
 */
export default function PiImport({
  close,
  update,
}: {
  close: () => void;
  update: (state: GatewayState) => void;
}) {
  const [preview, setPreview] = useState<PiImportPreview | null>(null);
  const [selected, setSelected] = useState<string[]>([]);
  const [keys, setKeys] = useState<Record<string, string>>({});
  const [results, setResults] = useState<PiImportResult["results"] | null>(
    null,
  );
  const [busy, setBusy] = useState(false);
  const [error, setError] = useTransientError();
  // Without a preview there is nothing to import, so its failure stays until
  // the next read.
  const [previewError, setPreviewError] = useState("");
  const generation = useRef(0),
    token = useRef<string | null>(null);
  const forget = () => {
    if (token.current)
      void command("cancel_pi_import", { token: token.current }).catch(
        () => {},
      );
    token.current = null;
  };
  async function load() {
    const current = ++generation.current;
    forget();
    setPreview(null);
    setSelected([]);
    setResults(null);
    setBusy(true);
    setError("");
    setPreviewError("");
    try {
      const next = await command("preview_pi_import");
      if (current !== generation.current) {
        if (next.token)
          await command("cancel_pi_import", { token: next.token });
        return;
      }
      token.current = next.token;
      setPreview(next);
    } catch (e) {
      if (current === generation.current) setPreviewError(errorOf(e).message);
    } finally {
      if (current === generation.current) setBusy(false);
    }
  }
  useEffect(() => {
    void load();
    return () => {
      ++generation.current;
      forget();
    };
  }, []);
  const items = (preview?.items ?? []).filter(supported);
  const groups = sources
    .map(([source, label]) => ({
      source,
      label,
      items: items.filter((item) => item.source === source),
      note: preview?.notes?.[source],
    }))
    .filter((group) => group.items.length || group.note);
  const ready = items.filter((item) => item.status === "ready").map((i) => i.id);
  const missingKey = items.some(
    (item) =>
      item.status === "needsKey" &&
      selected.includes(item.id) &&
      !keys[item.id]?.trim(),
  );
  const toggle = (id: string, on: boolean) =>
    setSelected((s) => (on ? [...s, id] : s.filter((other) => other !== id)));
  const commit = () => {
    if (!preview?.token) return;
    setBusy(true);
    setError("");
    void command("commit_pi_import", {
      token: preview.token,
      selected,
      keys: Object.fromEntries(
        Object.entries(keys).filter(([id]) => selected.includes(id)),
      ),
      expectedRevision: preview.revision,
    })
      .then((result) => {
        token.current = null;
        update(result.state);
        setResults(result.results);
      })
      .catch((e) => setError(errorOf(e).message))
      .finally(() => setBusy(false));
  };
  const name = (id: string) =>
    items.find((item) => item.id === id)?.name ?? id;
  const failure = error || previewError || preview?.error;
  return (
    <Modal title="导入供应商" close={close} busy={busy}>
      {results ? (
        <ul className="dsh-results" aria-label="导入结果">
          {results.map((r) => (
            <li key={r.id}>
              <span>{name(r.id)}</span>
              <span
                className={r.status === "failed" ? "pi-import-failed" : "muted"}
              >
                {outcomes[r.status]}
                {r.error && ` · ${r.error}`}
              </span>
            </li>
          ))}
        </ul>
      ) : !preview ? (
        !previewError && <div className="empty">正在读取可导入的供应商…</div>
      ) : !groups.length ? (
        <div className="empty">没有可导入的供应商</div>
      ) : (
        <>
          {items.length > 0 && (
            <label className="exchange-select-all">
              <input
                type="checkbox"
                disabled={busy || !ready.length}
                checked={
                  ready.length > 0 && ready.every((id) => selected.includes(id))
                }
                onChange={(e) =>
                  setSelected((s) =>
                    e.target.checked
                      ? [...new Set([...s, ...ready])]
                      : s.filter((id) => !ready.includes(id)),
                  )
                }
              />
              全选可导入<span>已选 {selected.length}</span>
            </label>
          )}
          <div className="exchange-list">
            {groups.map((group) => (
              <section
                key={group.source}
                className="pi-import-group"
                aria-label={group.label}
              >
                <h3>{group.label}</h3>
                {group.note && <p className="pi-import-note">{group.note}</p>}
                {group.items.map((item) => (
                  <Row
                    key={item.id}
                    item={item}
                    busy={busy}
                    checked={selected.includes(item.id)}
                    toggle={(on) => toggle(item.id, on)}
                    typed={keys[item.id] ?? ""}
                    type={(key) => {
                      setKeys((k) => ({ ...k, [item.id]: key }));
                      if (key.trim() && !selected.includes(item.id))
                        toggle(item.id, true);
                    }}
                  />
                ))}
              </section>
            ))}
          </div>
        </>
      )}
      {failure && (
        <p className="form-error" role="alert">
          {failure}
        </p>
      )}
      <footer className="modal-actions">
        {results ? (
          <button className="primary" onClick={close}>
            完成
          </button>
        ) : (
          <>
            <button
              className="secondary"
              disabled={busy}
              onClick={() => void load()}
            >
              重新读取
            </button>
            <button className="secondary" disabled={busy} onClick={close}>
              取消
            </button>
            <button
              className="primary"
              disabled={
                busy || !preview?.token || !selected.length || missingKey
              }
              onClick={commit}
            >
              导入所选
            </button>
          </>
        )}
      </footer>
    </Modal>
  );
}

function Row({
  item,
  busy,
  checked,
  toggle,
  typed,
  type,
}: {
  item: PiImportItem;
  busy: boolean;
  checked: boolean;
  toggle: (on: boolean) => void;
  typed: string;
  type: (key: string) => void;
}) {
  // No address is given where the gateway would not take it.
  const detail = [
    item.app,
    item.baseUrl,
    protocolNames[item.protocol],
    item.models.length ? `${item.models.length} 个模型` : "全部模型",
  ]
    .filter(Boolean)
    .join(" · ");
  const badge = badges[item.status];
  return (
    <div className="pi-import-row">
      <label>
        <input
          type="checkbox"
          disabled={busy || !selectable(item)}
          checked={checked}
          onChange={(e) => toggle(e.target.checked)}
        />
        <span>
          <strong title={item.name}>{item.name}</strong>
          <span title={detail}>{detail}</span>
          {item.reason && item.status !== "ready" && (
            <span className="exchange-error">{item.reason}</span>
          )}
        </span>
      </label>
      {badge && (
        <span className="pi-import-badge" data-status={item.status}>
          {badge}
        </span>
      )}
      {item.status === "needsKey" && (
        <input
          className="pi-import-key"
          type="password"
          autoComplete="off"
          spellCheck={false}
          placeholder="API Key"
          aria-label={`${item.name} 的 API Key`}
          disabled={busy}
          value={typed}
          onChange={(e) => type(e.target.value)}
        />
      )}
    </div>
  );
}
