import { said, tr } from "./i18n";
import { useState } from "react";
import { Copy, Pencil, Plus, Trash2 } from "lucide-react";
import { command } from "./bridge";
import type { GatewayEdit } from "./bridge-contracts";
import { confirmAction } from "./confirmation";
import type { EditRevision } from "./gateway-edit";
import { currentInstance, useInstance } from "./instance";
import Modal from "./Modal";
import { errorOf, type ClientId, type EntryKey } from "./types";
import { useTransientError } from "./transient-error";
import { useWindowDialog } from "./window-dialogs";

type Save = (
  edit: GatewayEdit,
  revision?: EditRevision,
) => Promise<unknown>;

export default function GatewayKeys({
  clientId,
  keys,
  revision,
  busy,
  save,
  run,
  notify,
}: {
  clientId: ClientId;
  keys: EntryKey[];
  revision: string;
  busy: boolean;
  save: Save;
  /** Runs a page action: busy while it lasts, its failure on the page. */
  run: (fn: () => Promise<unknown>) => void;
  notify: (text: string) => void;
}) {
  const { takeover } = useInstance();
  const [editing, setEditing] = useState<Partial<EntryKey> | null>(null);
  // A client the instance cannot take over has no gateway to hand them out for.
  if (!takeover(clientId)) return null;
  const copy = (key: EntryKey) =>
    run(async () => {
      await command("copy_gateway_key", {
        clientId,
        instance: currentInstance(),
        keyId: key.id,
      });
      notify(tr`Key 已复制`);
    });
  const remove = async (key: EntryKey) => {
    if (
      await confirmAction(
        tr`删除 Key「${key.name}」？使用它的请求会立即被拒绝，已有用量记录保留。`,
        tr`删除`,
      )
    )
      run(() => save({ op: "deleteEntryKey", id: key.id }));
  };
  return (
    <section className="gateway-section" aria-label={tr`访问 Key`}>
      <div className="group-heading">
        <h3>{tr`访问 Key`}</h3>
        <button
          type="button"
          className="text-button"
          disabled={busy}
          onClick={() => setEditing({})}
        >
          <Plus size={14} />
          {tr`添加 Key`}
        </button>
      </div>
      <div className="group">
        <div className="group-row">
          <span className="row-copy">{tr`本机 Key`}</span>
          <span className="muted">{tr`默认`}</span>
        </div>
        {keys.map((key) => (
          <div className="group-row" key={key.id}>
            <span className="row-copy" title={key.name}>
              {key.origin === "pi" ? said(key.name) : key.name}
            </span>
            {key.origin === "pi" ? (
              // pi's link holds it: it changes with the link alone.
              <span
                className="muted"
                title={tr`由 pi 接入管理，请在 pi 网关页断开`}
              >
                {tr`pi 接入`}
              </span>
            ) : (
              <div className="row-actions">
                <button
                  type="button"
                  className="icon-button"
                  disabled={busy}
                  aria-label={tr`复制 ${key.name}`}
                  title={tr`复制`}
                  onClick={() => copy(key)}
                >
                  <Copy size={14} />
                </button>
                <button
                  type="button"
                  className="icon-button"
                  disabled={busy}
                  aria-label={tr`重命名 ${key.name}`}
                  title={tr`重命名`}
                  onClick={() => setEditing(key)}
                >
                  <Pencil size={14} />
                </button>
                <button
                  type="button"
                  className="icon-button"
                  disabled={busy}
                  aria-label={tr`删除 ${key.name}`}
                  title={tr`删除`}
                  onClick={() => void remove(key)}
                >
                  <Trash2 size={14} />
                </button>
              </div>
            )}
          </div>
        ))}
      </div>
      {editing && (
        <KeyDialog
          initial={editing}
          revision={revision}
          save={save}
          close={() => setEditing(null)}
        />
      )}
    </section>
  );
}

function KeyDialog({
  initial,
  revision,
  save,
  close,
}: {
  initial: Partial<EntryKey>;
  revision: string;
  save: Save;
  close: () => void;
}) {
  const [name, setName] = useState(initial.name ?? "");
  // What the dialog opened on; null after a failed save, so that the retry
  // writes against whatever is there by then.
  const [expected, setExpected] = useState<EditRevision>(revision);
  const [busy, setBusy] = useState(false),
    [error, setError] = useTransientError();
  useWindowDialog(close, busy, () => name !== (initial.name ?? ""));
  return (
    <Modal
      compact
      title={initial.id ? tr`重命名 Key` : tr`添加 Key`}
      close={close}
      busy={busy}
    >
      <form
        className="gateway-form"
        onSubmit={(e) => {
          e.preventDefault();
          if (busy) return;
          const value = name.trim();
          if (!value) {
            setError(tr`请填写名称`);
            return;
          }
          // A name saved as it is changes nothing.
          if (value === initial.name) {
            close();
            return;
          }
          setBusy(true);
          setError("");
          void save(
            {
              op: "saveEntryKey",
              ...(initial.id ? { id: initial.id } : {}),
              name: value,
            },
            expected,
          )
            .then(close)
            .catch((e) => {
              setExpected(null);
              setError(errorOf(e).message);
            })
            .finally(() => setBusy(false));
        }}
      >
        <label>
          {tr`名称`}
          <input
            value={name}
            maxLength={120}
            disabled={busy}
            onChange={(e) => setName(e.target.value)}
          />
        </label>
        {error && (
          <p className="form-error" role="alert">
            {error}
          </p>
        )}
        <div className="modal-actions">
          <button type="button" disabled={busy} onClick={close}>
            {tr`取消`}
          </button>
          <button className="primary" disabled={busy}>
            {busy ? tr`保存中…` : expected === null ? tr`重试` : tr`保存`}
          </button>
        </div>
      </form>
    </Modal>
  );
}
