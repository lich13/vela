import { said, tr } from "./i18n";
import {
  Suspense,
  lazy,
  useCallback,
  useEffect,
  useState,
  type ReactNode,
} from "react";
import {
  Check,
  ChevronsUpDown,
  Monitor,
  RefreshCw,
  Server,
  Settings2,
  X,
} from "lucide-react";
import { command } from "./bridge";
import { openMenu } from "./context-menu";
import DetailsMenu, { MenuItem } from "./DetailsMenu";
import { instanceKey, setInstanceState, useInstance } from "./instance";
import { errorOf } from "./types";
const InstanceManager = lazy(() => import("./InstanceManager"));

/** The store follows the list again after another window changed it. */
export const reloadInstances = async () =>
  setInstanceState(await command("get_instances"));

/**
 * `select` connects before the store names the new instance; choosing the
 * current one again retries a lost connection.
 */
export function useInstanceSelect(confirm?: () => Promise<boolean>) {
  const { state, remote, key } = useInstance();
  const [pending, setPending] = useState<string | null>(null);
  // Why the last switch failed. It is over once another instance is shown, or
  // the one that was lost is back.
  const [failed, setFailed] = useState({ why: "", at: key });
  const failure = failed.at === key ? failed.why : "";
  const dismiss = useCallback(() => setFailed({ why: "", at: "" }), []);
  const offline = remote && state.connection.status === "offline";
  // Why the connection itself is lost is told elsewhere, and changes there.
  const told = offline && failure === said(state.connection.error);
  useEffect(() => {
    if (told) dismiss();
  }, [told, dismiss]);
  const select = async (id: string) => {
    if (pending || (id === state.active && !offline)) return;
    if (id !== state.active && confirm && !(await confirm())) return;
    setPending(id);
    dismiss();
    try {
      setInstanceState(
        await command("select_instance", {
          id,
          expectedRevision: state.revision,
        }),
      );
    } catch (e) {
      setFailed({ why: errorOf(e).message, at: instanceKey() });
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
    /** Another instance is being reached: nothing is done to the one shown. */
    switching: pending !== null && pending !== state.active,
    select,
    options: [
      { id: "local", name: tr`本机` },
      ...state.machines.map(({ id, name }) => ({ id, name })),
    ],
    status: connecting
      ? ("connecting" as const)
      : remote
        ? state.connection.status
        : ("local" as const),
    failure: told ? "" : failure,
    dismiss,
  };
}
const statusLabel = {
  connecting: tr`连接中`,
  connected: tr`已连接`,
  offline: tr`离线`,
  local: "",
};

export type Select = ReturnType<typeof useInstanceSelect>;

/** The instances as a menu under the current one. */
export function InstanceMenu({
  state,
  pending,
  select,
  options,
  at = state.active,
  connected = false,
  children,
}: Pick<Select, "state" | "pending" | "select" | "options"> & {
  /** The one it is named after, where that is not the one shown yet. */
  at?: string;
  /** Marks the server shown as one that answers. */
  connected?: boolean;
  /** What follows the instances in the menu. */
  children?: ReactNode;
}) {
  const current = options.find((o) => o.id === at)?.name ?? at;
  return (
    <DetailsMenu
      className="instance-menu"
      label={tr`当前实例：${current}`}
      summary={
        <>
          {at === "local" ? <Monitor size={15} /> : <Server size={15} />}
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
  instances,
  managing,
  onManaging,
  onDirtyChange,
}: {
  instances: Select;
  /** Whether the machine list is open. */
  managing: boolean;
  onManaging: (open: boolean) => void;
  /** Reports whether the server management form holds unsaved edits. */
  onDirtyChange?: (dirty: boolean) => void;
}) {
  const { state, pending, select, status, failure, dismiss } = instances;
  const manage = (
    <MenuItem icon={Settings2} onPick={() => onManaging(true)}>
      {tr`管理实例`}
    </MenuItem>
  );
  return (
    <>
      <div
        className="instance-switch"
        onContextMenu={(e) =>
          openMenu(
            e,
            <>
              {status === "offline" && (
                <MenuItem
                  icon={RefreshCw}
                  onPick={() => void select(state.active)}
                >
                  {tr`重试连接`}
                </MenuItem>
              )}
              {manage}
            </>,
          )
        }
      >
        <InstanceMenu
          {...instances}
          at={pending ?? state.active}
          connected={status === "connected"}
        >
          {manage}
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
                {tr`重试`}
              </button>
            )}
          </div>
        )}
        {failure && (
          <div className="instance-failure">
            <p className="form-error" role="alert">
              {failure}
            </p>
            <button
              type="button"
              className="icon-button"
              aria-label={tr`关闭提示`}
              title={tr`关闭提示`}
              onClick={dismiss}
            >
              <X size={13} />
            </button>
          </div>
        )}
      </div>
      {managing && (
        <Suspense fallback={null}>
          <InstanceManager
            select={select}
            close={() => onManaging(false)}
            onDirtyChange={onDirtyChange}
          />
        </Suspense>
      )}
    </>
  );
}
