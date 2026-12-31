import { tr } from "./i18n";
import { useEffect, useRef, useState } from "react";
import {
  ArrowRightLeft,
  Copy,
  Pencil,
  Plug,
  Plus,
  Settings2,
  Trash2,
} from "lucide-react";
import { command } from "./bridge";
import type { Machine } from "./bridge-contracts";
import { confirmAction } from "./confirmation";
import { openMenu } from "./context-menu";
import { copyText } from "./copy";
import { MenuItem } from "./DetailsMenu";
import { useDirtyReport } from "./draft-report";
import { currentMachines, setInstanceState, useInstance } from "./instance";
import { reloadInstances, type Select } from "./InstanceSwitch";
import Modal from "./Modal";
import NameInput, { renamedBy } from "./NameInput";
import { errorOf } from "./types";
import { useWindowDialog } from "./window-dialogs";

type Draft = {
  id: string | null;
  name: string;
  kind: Machine["kind"];
  sshHost: string;
  fallbackHost: string;
  useSudo: boolean;
};
// The alias becomes an ssh argument: no option-like or shell-like values.
const validAlias = (value: string) =>
  /^[A-Za-z0-9._-]+$/.test(value) && !value.startsWith("-");

// The option that turns the list into a text box; no alias can be this.
const typeIt = ":type";

/**
 * One alias of a server. With aliases found in the SSH configuration it is a
 * list of them that can be left for a text box; without any it is the text
 * box alone.
 */
function AliasField({
  label,
  value,
  hosts,
  optional = false,
  disabled,
  onChange,
}: {
  label: string;
  value: string;
  hosts: string[];
  /** May be left empty: the list then offers not to use one. */
  optional?: boolean;
  disabled: boolean;
  onChange: (value: string) => void;
}) {
  /** Set once the user picks one of the two; until then the value decides. */
  const [typing, setTyping] = useState<boolean>();
  const fits = value === "" || hosts.includes(value);
  if (hosts.length > 0 && !typing && fits)
    return (
      <label>
        {label}
        <select
          value={value}
          disabled={disabled}
          autoFocus={typing === false}
          onChange={(e) =>
            e.target.value === typeIt
              ? setTyping(true)
              : onChange(e.target.value)
          }
        >
          {optional ? (
            <option value="">{tr`不使用`}</option>
          ) : (
            // Nothing is chosen for the user.
            value === "" && (
              <option value="" disabled hidden>
                {tr`请选择`}
              </option>
            )
          )}
          {hosts.map((host) => (
            <option key={host}>{host}</option>
          ))}
          <option value={typeIt}>{tr`手动输入…`}</option>
        </select>
      </label>
    );
  return (
    <label>
      {label}
      <span className="instance-alias">
        <input
          value={value}
          placeholder={optional ? tr`可留空` : tr`~/.ssh/config 里的 Host`}
          disabled={disabled}
          spellCheck={false}
          autoCapitalize="off"
          autoFocus={typing}
          onChange={(e) => {
            // A value typed into matching a listed alias stays a text box.
            if (hosts.length > 0) setTyping(true);
            onChange(e.target.value);
          }}
        />
        {hosts.length > 0 && (
          <button
            type="button"
            className="text-button"
            disabled={disabled}
            onClick={() => {
              setTyping(false);
              if (!fits) onChange("");
            }}
          >
            {tr`从列表选择`}
          </button>
        )}
      </span>
    </label>
  );
}

/** The servers this app can control over SSH: add, name, edit, test and delete. */
export default function InstanceManager({
  select,
  close,
  onDirtyChange,
}: {
  /** Shows another instance as choosing it in the sidebar does. */
  select: Select["select"];
  close: () => void;
  onDirtyChange?: (dirty: boolean) => void;
}) {
  const { state } = useInstance();
  const [draft, setDraft] = useState<Draft | null>(null);
  /** The server whose name is being written over. */
  const [renaming, setRenaming] = useState("");
  const [savedDraft, setSavedDraft] = useState("");
  /** What is in flight, as the status line shows it. */
  const [busy, setBusy] = useState("");
  // Stays until something else is done here.
  const [error, setError] = useState("");
  const [tested, setTested] = useState("");
  /** The aliases of this machine's SSH configuration, as last read. */
  const [hosts, setHosts] = useState<string[]>([]);
  useEffect(() => {
    void reloadInstances().catch((e) => setError(errorOf(e).message));
  }, []);
  /** Reads the list again when it turns out to have changed elsewhere. */
  const upToDate = async (fn: () => Promise<void>) => {
    try {
      await fn();
    } catch (e) {
      if (errorOf(e).code === "CONFLICT")
        await reloadInstances().catch(() => {});
      throw e;
    }
  };
  const run = async (label: string, fn: () => Promise<void>) => {
    setBusy(label);
    setError("");
    setTested("");
    try {
      await upToDate(fn);
    } catch (e) {
      setError(errorOf(e).message);
    } finally {
      setBusy("");
    }
  };
  const edit = (next: Draft | null) => {
    setDraft(next);
    setSavedDraft(next ? JSON.stringify(next) : "");
    setError("");
    setTested("");
    // Read anew for each form; without a list the aliases are typed.
    if (next) void command("list_ssh_hosts").then(setHosts, () => setHosts([]));
  };
  const draftDirty = draft !== null && JSON.stringify(draft) !== savedDraft;
  useDirtyReport(draftDirty, onDirtyChange);
  useWindowDialog(close, !!busy);
  const closeForm = async (leaveModal: boolean) => {
    if (busy) return;
    if (draftDirty && !(await confirmAction(tr`放弃未保存的修改？`))) return;
    if (leaveModal) close();
    else edit(null);
  };
  /** The connection fields of a draft that passes the alias rule. */
  const target = (d: Draft) => {
    const sshHost = d.sshHost.trim();
    const fallbackHost = d.fallbackHost.trim() || null;
    if (!validAlias(sshHost))
      throw new Error(
        tr`SSH 主机别名只能包含字母、数字、点、下划线和连字符，且不能以连字符开头`,
      );
    if (fallbackHost && !validAlias(fallbackHost))
      throw new Error(
        tr`备用别名只能包含字母、数字、点、下划线和连字符，且不能以连字符开头`,
      );
    // A Mac's app belongs to the user who logs in.
    const useSudo = d.kind === "linux" && d.useSudo;
    return { kind: d.kind, sshHost, fallbackHost, useSudo };
  };
  const remove = (machine: Machine) =>
    run(tr`正在删除…`, async () => {
      if (
        !(await confirmAction(
          machine.id === state.active
            ? tr`「${machine.name}」正在使用中，删除后会切回本机。`
            : tr`从列表删除「${machine.name}」？服务器上的 Vela 不受影响。`,
          tr`删除`,
        ))
      )
        return;
      setInstanceState(
        await command("delete_instance", {
          id: machine.id,
          expectedRevision: state.revision,
        }),
      );
    });
  /** A name on its way: a form filled in before it is there has the old one. */
  const naming = useRef<Promise<void> | null>(null);
  const rename = (machine: Machine) => (name: string) => {
    naming.current = upToDate(async () =>
      setInstanceState(
        await command("save_instance", {
          expectedRevision: state.revision,
          machine: { ...machine, name },
        }),
      ),
    ).finally(() => {
      naming.current = null;
    });
    return naming.current;
  };
  const editMachine = async ({ id }: Machine) => {
    try {
      await naming.current;
    } catch {
      // Why it was refused is told where it is edited.
      return;
    }
    const machine = currentMachines().find((m) => m.id === id);
    if (machine)
      edit({ ...machine, fallbackHost: machine.fallbackHost ?? "" });
  };
  const items = (machine: Machine) => (
    <>
      {machine.id !== state.active && (
        <MenuItem
          icon={ArrowRightLeft}
          disabled={!!busy}
          onPick={() => {
            // How that goes is told in the sidebar.
            close();
            void select(machine.id);
          }}
        >
          {tr`切换`}
        </MenuItem>
      )}
      <MenuItem
        icon={Plug}
        disabled={!!busy}
        onPick={() =>
          void run(tr`正在测试连接…`, async () => {
            const { id: _, name, ...target } = machine;
            const { version } = await command("test_instance", target);
            setTested(tr`「${name}」连接成功，服务器版本 v${version}`);
          })
        }
      >
        {tr`测试连接`}
      </MenuItem>
      <MenuItem
        icon={Pencil}
        disabled={!!busy}
        onPick={() => setRenaming(machine.id)}
      >
        {tr`重命名`}
      </MenuItem>
      <MenuItem
        icon={Settings2}
        disabled={!!busy}
        onPick={() => void editMachine(machine)}
      >
        {tr`编辑`}
      </MenuItem>
      <MenuItem
        icon={Copy}
        onPick={() => {
          setError("");
          void copyText(machine.sshHost).then(
            () => setTested(tr`已复制 ${machine.sshHost}`),
            (e) => setError(errorOf(e).message),
          );
        }}
      >
        {tr`复制 SSH 别名`}
      </MenuItem>
      <MenuItem
        icon={Trash2}
        danger
        disabled={!!busy}
        onPick={() => void remove(machine)}
      >
        {tr`删除`}
      </MenuItem>
    </>
  );
  const status = (busy || tested) && <p role="status">{busy || tested}</p>;
  if (!draft)
    return (
      <Modal title={tr`管理实例`} close={close} busy={!!busy} compact>
        {state.machines.length ? (
          <ul className="instance-machines" aria-label={tr`服务器`}>
            {state.machines.map((machine) => (
              <li
                key={machine.id}
                onContextMenu={(e) => openMenu(e, items(machine))}
              >
                <div>
                  {renaming === machine.id ? (
                    <NameInput
                      value={machine.name}
                      label={tr`重命名 ${machine.name}`}
                      maxLength={64}
                      save={rename(machine)}
                      done={() => setRenaming("")}
                    />
                  ) : (
                    <strong
                      tabIndex={0}
                      {...renamedBy(() => setRenaming(machine.id))}
                    >
                      {machine.name}
                    </strong>
                  )}
                  <span>
                    {[
                      machine.kind === "mac" && "Mac",
                      machine.sshHost,
                      machine.fallbackHost && tr`备用 ${machine.fallbackHost}`,
                    ]
                      .filter(Boolean)
                      .join(" · ")}
                  </span>
                </div>
                <button
                  type="button"
                  className="icon-button"
                  aria-label={tr`编辑 ${machine.name}`}
                  title={tr`编辑`}
                  disabled={!!busy}
                  onClick={() => void editMachine(machine)}
                >
                  <Pencil size={14} />
                </button>
                <button
                  type="button"
                  className="icon-button"
                  aria-label={tr`删除 ${machine.name}`}
                  title={tr`删除`}
                  disabled={!!busy}
                  onClick={() => void remove(machine)}
                >
                  <Trash2 size={14} />
                </button>
              </li>
            ))}
          </ul>
        ) : (
          <p className="confirmation-message">{tr`还没有服务器`}</p>
        )}
        {status}
        {error && (
          <p className="form-error" role="alert">
            {error}
          </p>
        )}
        <div className="modal-actions">
          <button
            type="button"
            className="primary"
            disabled={!!busy}
            onClick={() =>
              edit({
                id: null,
                name: "",
                kind: "linux",
                sshHost: "",
                fallbackHost: "",
                useSudo: false,
              })
            }
          >
            <Plus size={15} />
            {tr`添加服务器`}
          </button>
        </div>
      </Modal>
    );
  const change = (patch: Partial<Draft>) => {
    setDraft({ ...draft, ...patch });
    setTested("");
    setError("");
  };
  return (
    <Modal
      title={draft.id ? tr`编辑服务器` : tr`添加服务器`}
      close={() => void closeForm(true)}
      busy={!!busy}
      compact
    >
      <form
        className="gateway-form instance-form"
        noValidate
        onSubmit={(e) => {
          e.preventDefault();
          void run(tr`正在保存…`, async () => {
            const at = target(draft);
            setInstanceState(
              await command("save_instance", {
                expectedRevision: state.revision,
                machine: {
                  id: draft.id,
                  name: draft.name.trim() || at.sshHost,
                  ...at,
                },
              }),
            );
            setDraft(null);
          });
        }}
      >
        <label>
          {tr`名称`}
          {/* The dialog is open by now: it is no longer the one to focus this. */}
          <input
            autoFocus
            value={draft.name}
            placeholder={draft.sshHost.trim()}
            maxLength={64}
            disabled={!!busy}
            onChange={(e) => change({ name: e.target.value })}
          />
        </label>
        <label>
          {tr`类型`}
          <select
            value={draft.kind}
            disabled={!!busy}
            onChange={(e) =>
              change({ kind: e.target.value as Machine["kind"] })
            }
          >
            <option value="linux">{tr`Linux 服务器`}</option>
            <option value="mac">{tr`Mac（已打开的 Vela）`}</option>
          </select>
          {draft.kind === "mac" && (
            <small>
              {tr`那台 Mac 需打开 Vela，并在设置里开启“允许其他设备经 SSH 控制这台 Mac”`}
            </small>
          )}
        </label>
        <AliasField
          label={tr`SSH 主机别名`}
          value={draft.sshHost}
          hosts={hosts}
          disabled={!!busy}
          onChange={(sshHost) => change({ sshHost })}
        />
        <AliasField
          label={tr`备用别名`}
          value={draft.fallbackHost}
          hosts={hosts}
          optional
          disabled={!!busy}
          onChange={(fallbackHost) => change({ fallbackHost })}
        />
        {draft.kind === "linux" && (
          <label
            className="check-label instance-sudo"
            title={tr`登录用户不是 root 时勾选`}
          >
            <input
              type="checkbox"
              checked={draft.useSudo}
              disabled={!!busy}
              onChange={(e) => change({ useSudo: e.target.checked })}
            />
            {tr`使用 sudo`}
          </label>
        )}
        {status}
        {error && (
          <p className="form-error" role="alert">
            {error}
          </p>
        )}
        <div className="modal-actions">
          <button
            type="button"
            className="secondary"
            disabled={!!busy}
            onClick={() =>
              void run(tr`正在测试连接…`, async () => {
                const { version } = await command(
                  "test_instance",
                  target(draft),
                );
                setTested(tr`连接成功，服务器版本 v${version}`);
              })
            }
          >
            {tr`测试连接`}
          </button>
          <button
            type="button"
            className="secondary"
            disabled={!!busy}
            onClick={() => void closeForm(false)}
          >
            {tr`取消`}
          </button>
          <button className="primary" disabled={!!busy}>
            {tr`保存`}
          </button>
        </div>
      </form>
    </Modal>
  );
}
