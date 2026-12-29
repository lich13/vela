import { Suspense, lazy, useState, type ReactNode } from "react";
import {
  Check,
  ChevronsUpDown,
  Monitor,
  Server,
  Settings2,
} from "lucide-react";
import { command } from "./bridge";
import DetailsMenu, { MenuItem } from "./DetailsMenu";
import { setInstanceState, useInstance } from "./instance";
import { errorOf } from "./types";
import { useTransientError } from "./transient-error";
const InstanceManager = lazy(() => import("./InstanceManager"));

/** The store follows the list again after another window changed it. */
export const reloadInstances = async () =>
  setInstanceState(await command("get_instances"));

/**
 * `select` connects before the store names the new instance; choosing the
 * current one again retries a lost connection.
 */
function useInstanceSelect(confirm?: () => Promise<boolean>) {
  const { state, remote } = useInstance();
  const [pending, setPending] = useState<string | null>(null);
  // A failed switch goes after a while; an offline connection's error stays
  // with the offline status and leaves once it reconnects.
  const [failure, setFailure] = useTransientError();
  const offline = remote && state.connection.status === "offline";
  const select = async (id: string) => {
    if (pending || (id === state.active && !offline)) return;
    if (id !== state.active && confirm && !(await confirm())) return;
    setPending(id);
    setFailure("");
    try {
      setInstanceState(
        await command("select_instance", {
          id,
          expectedRevision: state.revision,
        }),
      );
    } catch (e) {
      setFailure(errorOf(e).message);
      if (errorOf(e).code === "CONFLICT")
        await reloadInstances().catch(() => {});
    } finally {
      setPending(null);
    }
  };
  const connecting =
    (pending !== null && pending !== "local") ||
    (remote && state.connection.status === "connecting");
  return {
    state,
    remote,
    pending,
    select,
    options: [
      { id: "local", name: "本机" },
      ...state.machines.map(({ id, name }) => ({ id, name })),
    ],
    status: connecting
      ? ("connecting" as const)
      : remote
        ? state.connection.status
        : ("local" as const),
    error: failure || (offline ? (state.connection.error ?? "") : ""),
    /** What failed other than the connection itself, where that is told elsewhere. */
    failure: offline && failure === state.connection.error ? "" : failure,
  };
}
const statusLabel = {
  connecting: "连接中",
  connected: "已连接",
  offline: "离线",
  local: "",
};

type Select = ReturnType<typeof useInstanceSelect>;

/** The instances as a menu under the current one. */
function InstanceMenu({
  state,
  remote,
  pending,
  select,
  options,
  connected = false,
  children,
}: Pick<Select, "state" | "remote" | "pending" | "select" | "options"> & {
  /** Marks the server shown as one that answers. */
  connected?: boolean;
  /** What follows the instances in the menu. */
  children?: ReactNode;
}) {
  const current =
    options.find((o) => o.id === state.active)?.name ?? state.active;
  return (
    <DetailsMenu
      className="instance-menu"
      label={`当前实例：${current}`}
      summary={
        <>
          {remote ? <Server size={15} /> : <Monitor size={15} />}
          <span>{current}</span>
          {connected && <i className="dot" title={statusLabel.connected} />}
          <ChevronsUpDown size={13} />
        </>
      }
    >
      {options.map(({ id, name }) => (
        <MenuItem
          key={id}
          pressed={id === state.active}
          disabled={pending !== null}
          onPick={() => void select(id)}
        >
          <span>{name}</span>
          {id === state.active && <Check size={13} />}
        </MenuItem>
      ))}
      {children}
    </DetailsMenu>
  );
}

/**
 * Sidebar: which Vela the pages show, the connection to it and the machine
 * list. Why a server does not answer stands over the page, not here as well.
 */
export default function InstanceSwitch({
  confirm,
  onDirtyChange,
}: {
  /** Asked before another instance replaces the pages and their drafts. */
  confirm: () => Promise<boolean>;
  /** Reports whether the server management form holds unsaved edits. */
  onDirtyChange?: (dirty: boolean) => void;
}) {
  const instances = useInstanceSelect(confirm);
  const { state, select, status, failure } = instances;
  const [managing, setManaging] = useState(false);
  return (
    <div className="instance-switch">
      <InstanceMenu {...instances} connected={status === "connected"}>
        <MenuItem icon={Settings2} onPick={() => setManaging(true)}>
          管理实例
        </MenuItem>
      </InstanceMenu>
      {status === "connected" && (
        <span className="sr-only" role="status">
          {statusLabel.connected}
        </span>
      )}
      {(status === "connecting" || status === "offline") && (
        <div className="instance-status">
          <span
            className={`status-pill${status === "offline" ? " error" : ""}`}
            role="status"
          >
            <span className="dot" />
            {statusLabel[status]}
          </span>
          {status === "offline" && (
            <button
              type="button"
              className="text-button"
              onClick={() => void select(state.active)}
            >
              重试
            </button>
          )}
        </div>
      )}
      {failure && (
        <p className="form-error" role="alert">
          {failure}
        </p>
      )}
      {managing && (
        <Suspense fallback={null}>
          <InstanceManager
            close={() => setManaging(false)}
            onDirtyChange={onDirtyChange}
          />
        </Suspense>
      )}
    </div>
  );
}

/** Quick panel: the same menu in a row of its own, shown once a server exists. */
export function QuickInstances() {
  const instances = useInstanceSelect();
  const { state, select, status, error } = instances;
  if (!state.machines.length) return null;
  return (
    <div className="quick-instances">
      <InstanceMenu {...instances} />
      {status === "connecting" && (
        <span className="quick-instance-status" role="status">
          {statusLabel.connecting}…
        </span>
      )}
      {status === "offline" && (
        <button
          type="button"
          className="text-button"
          onClick={() => void select(state.active)}
        >
          重试
        </button>
      )}
      {(error || status === "offline") && (
        <div className="quick-feedback error" role="alert">
          {status === "offline"
            ? [statusLabel.offline, error].filter(Boolean).join("：")
            : error}
        </div>
      )}
    </div>
  );
}
