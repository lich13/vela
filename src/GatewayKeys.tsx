import { said, tr } from "./i18n";
import { useState } from "react";
import { Copy, Link2, Pencil, Plus, Route, Trash2 } from "lucide-react";
import { command } from "./bridge";
import type { GatewayEdit } from "./bridge-contracts";
import { confirmAction } from "./confirmation";
import { openMenu } from "./context-menu";
import type { EditRevision } from "./gateway-edit";
import { currentInstance, useInstance } from "./instance";
import { MenuItem, MenuLine } from "./menu";
import Modal from "./Modal";
import NameInput, { renamedBy } from "./NameInput";
import {
  errorOf,
  type ClientId,
  type EntryKey,
  type GatewayState,
} from "./types";
import { useTransientError } from "./transient-error";
import { useWindowDialog } from "./window-dialogs";

type Save = (
  edit: GatewayEdit,
  revision?: EditRevision,
) => Promise<GatewayState | undefined>;

export default function GatewayKeys({
  clientId,
  keys,
  revision,
  busy,
  save,
  run,
  copyAddress,
  toPi,
  notify,
}: {
  clientId: ClientId;
  keys: EntryKey[];
  revision: string;
  busy: boolean;
  save: Save;
  /** Runs a page action: busy while it lasts, its failure on the page. */
  run: (fn: () => Promise<unknown>) => void;
  copyAddress: () => void;
  /** Goes to where pi's links are made, where the instance has pi on. */
  toPi?: () => void;
  notify: (text: string) => void;
}) {
  const { takeover } = useInstance();
  const [adding, setAdding] = useState(false);
  // Whose name is being edited, and the button that asked for it.
  const [naming, setNaming] = useState<{
    id: string;
    from?: HTMLElement;
  } | null>(null);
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
  const named = () => {
    setNaming(null);
    // The field takes the focus with it.
    requestAnimationFrame(() => {
      if (document.activeElement === document.body)
        naming?.from?.focus({ preventScroll: true });
    });
  };
  const menu = (key: EntryKey) =>
    key.origin === "pi" ? (
      <MenuItem icon={Link2} disabled={!toPi} onPick={() => toPi?.()}>
        {tr`前往 pi 接入`}
      </MenuItem>
    ) : (
      <>
        <MenuItem icon={Copy} disabled={busy} onPick={() => copy(key)}>
          {tr`复制 Key`}
        </MenuItem>
        <MenuItem icon={Route} onPick={copyAddress}>
          {tr`复制网关地址`}
        </MenuItem>
        <MenuLine />
        <MenuItem
          icon={Pencil}
          disabled={busy}
          onPick={() => setNaming({ id: key.id })}
        >
          {tr`重命名`}
        </MenuItem>
        <MenuLine />
        <MenuItem
          icon={Trash2}
          danger
          disabled={busy}
          onPick={() => void remove(key)}
        >
          {tr`删除`}
        </MenuItem>
      </>
    );
  return (
    <section className="gateway-section" aria-label={tr`访问 Key`}>
      <div className="group-heading">
        <h3>{tr`访问 Key`}</h3>
        <button
          type="button"
          className="text-button"
          disabled={busy}
          onClick={() => setAdding(true)}
        >
          <Plus size={14} />
          {tr`添加 Key`}
        </button>
      </div>
      {keys.length > 0 && (
        <div className="group">
          {keys.map((key) => (
            <div
              className="group-row"
              key={key.id}
              onContextMenu={(e) => openMenu(e, menu(key))}
            >
              {key.origin === "pi" ? (
                <>
                  <span className="row-copy">{said(key.name)}</span>
                  {/* pi's link holds it: it changes with the link alone. */}
                  <span
                    className="muted"
                    title={tr`由 pi 接入管理，请在 pi 网关页断开`}
                  >
                    {tr`pi 接入`}
                  </span>
                </>
              ) : (
                <>
                  {naming?.id === key.id ? (
                    <NameInput
                      value={key.name}
                      label={tr`重命名 ${key.name}`}
                      maxLength={120}
                      save={(name) =>
                        save({ op: "saveEntryKey", id: key.id, name })
                      }
                      done={named}
                    />
                  ) : (
                    <span
                      className="row-copy"
                      title={key.name}
                      tabIndex={0}
                      {...renamedBy(() => setNaming({ id: key.id }))}
                    >
                      {key.name}
                    </span>
                  )}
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
                      onClick={(e) =>
                        setNaming({ id: key.id, from: e.currentTarget })
                      }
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
                </>
              )}
            </div>
          ))}
        </div>
      )}
      {adding && (
        <NewKey
          clientId={clientId}
          revision={revision}
          save={save}
          notify={notify}
          close={() => setAdding(false)}
        />
      )}
    </section>
  );
}

/** Asks for a new key's name, hands the key out and puts it on the clipboard. */
function NewKey({
  clientId,
  revision,
  save,
  notify,
  close,
}: {
  clientId: ClientId;
  revision: string;
  save: Save;
  notify: (text: string) => void;
  close: () => void;
}) {
  const [name, setName] = useState("");
  // What the dialog opened on; null after a failed save, so that the retry
  // writes against whatever is there by then.
  const [expected, setExpected] = useState<EditRevision>(revision);
  // The key once it is there, and the instance it is on: from then on there is
  // only its copy left to make, and no second key.
  const [made, setMade] = useState<{ instance: string; keyId: string }>();
  const [busy, setBusy] = useState(false),
    [error, setError] = useTransientError();
  useWindowDialog(close, busy, () => !made && !!name);
  const submit = async () => {
    const value = name.trim();
    if (busy) return;
    if (!value) return setError(tr`请填写名称`);
    setBusy(true);
    setError("");
    let key = made;
    try {
      if (!key) {
        const instance = currentInstance();
        const next = await save({ op: "saveEntryKey", name: value }, expected);
        // No two of them have one name.
        const added = next?.entryKeys.find((key) => key.name === value);
        if (!added) return close();
        setMade((key = { instance, keyId: added.id }));
      }
      await command("copy_gateway_key", { clientId, ...key });
      notify(tr`Key 已创建并复制`);
      close();
    } catch (e) {
      const { message } = errorOf(e);
      if (!key) setExpected(null);
      setError(key ? tr`Key 已创建，但没有复制：${message}` : message);
    } finally {
      setBusy(false);
    }
  };
  return (
    <Modal compact title={tr`添加 Key`} close={close} busy={busy}>
      <form
        className="gateway-form"
        onSubmit={(e) => {
          e.preventDefault();
          void submit();
        }}
      >
        <label>
          {tr`名称`}
          <input
            data-autofocus
            value={name}
            maxLength={120}
            disabled={busy || !!made}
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
            {made ? tr`关闭` : tr`取消`}
          </button>
          <button className="primary" disabled={busy}>
            {busy
              ? tr`创建中…`
              : made
                ? tr`重试复制`
                : expected === null
                  ? tr`重试`
                  : tr`创建并复制`}
          </button>
        </div>
      </form>
    </Modal>
  );
}
