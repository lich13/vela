import {
  useCallback,
  useEffect,
  useRef,
  useState,
  type ReactNode,
} from "react";
import {
  AlertTriangle,
  ArrowLeftRight,
  Check,
  Copy,
  FileInput,
  FileOutput,
  LoaderCircle,
  MoreHorizontal,
  Pencil,
  RefreshCw,
  Search,
  Trash2,
  UserRound,
  Users,
} from "lucide-react";
import AccountCopy, { useAccountCopies } from "./AccountCopy";
import { AppModal } from "./AppDialogs";
import { command } from "./bridge";
import type { EventMap } from "./bridge-contracts";
import { confirmAction } from "./confirmation";
import { useDirtyReport } from "./draft-report";
import DetailsMenu, { MenuItem } from "./DetailsMenu";
import { currentInstance } from "./instance";
import LoadFailure from "./LoadFailure";
import Modal from "./Modal";
import { subscriptions } from "./subscriptions";
import { useTransientError } from "./transient-error";
import { errorOf } from "./types";

// What the Claude Code, Antigravity and pi account pages share. Each page
// still decides what a row tells of its account and what its menu offers.

type AccountEvent =
  | "claude-auth-state"
  | "antigravity-auth-state"
  | "pi-auth-state";

/**
 * The saved accounts of one client as its page holds them: read once, kept
 * current by the client's `event`, and changed by one operation at a time.
 * `read` has to stay the same function from one render to the next.
 */
export function useAccountLibrary<K extends AccountEvent>(
  event: K,
  read: () => Promise<EventMap[K]>,
  notify: (msg: string) => void,
  setError: (msg: string) => void,
) {
  type State = EventMap[K];
  const [state, setState] = useState<State | null>(null);
  const [busy, setBusy] = useState(false);
  // Without a first state the list has nothing to show, so a failed first
  // read stays in its place; later failures go to the banner.
  const [loadError, setLoadError] = useState("");
  const sequence = useRef(0);
  const received = useRef(false);
  received.current = state !== null;

  const load = useCallback(async () => {
    const id = ++sequence.current;
    setLoadError("");
    try {
      const next = await read();
      if (id === sequence.current) setState(next);
    } catch (e) {
      if (id === sequence.current)
        (received.current ? setError : setLoadError)(errorOf(e).message);
    }
  }, [read, setError]);

  useEffect(() => {
    void load();
    const events = subscriptions((e) => setError(errorOf(e).message));
    // An event is newer than a read that is still on its way.
    events.watch(event, (next) => {
      sequence.current++;
      setState(next);
    });
    return () => {
      sequence.current++;
      events.dispose();
    };
  }, [event, load, setError]);

  /**
   * Runs one operation and resolves to whether it went through. A failure is
   * told through `fail`, which is the banner unless a dialog shows its own,
   * and the accounts are read again.
   */
  const attempt = async (
    fn: () => Promise<void>,
    fail: (message: string) => void = setError,
  ) => {
    setBusy(true);
    setError("");
    try {
      await fn();
      return true;
    } catch (e) {
      fail(errorOf(e).message);
      void load();
      return false;
    } finally {
      setBusy(false);
    }
  };
  /** Makes a change that answers with the new state, then tells `notice`. */
  const run: Run<State> = (fn, notice, fail) => {
    const id = ++sequence.current;
    return attempt(async () => {
      const next = await fn();
      // An event that came in the meantime is newer than this answer.
      if (id === sequence.current) setState(next);
      notify(notice(next));
    }, fail);
  };
  /** Takes in an account file; `fn` answers nothing when its dialog was dismissed. */
  const take = <R extends { state: State }>(
    fn: () => Promise<R | null>,
    notice: (result: R) => string,
  ) =>
    attempt(async () => {
      const result = await fn();
      if (!result) return;
      sequence.current++;
      setState(result.state);
      notify(notice(result));
    });

  return { state, busy, loadError, load, attempt, run, take };
}

type Run<State> = (
  fn: () => Promise<State>,
  notice: (next: State) => string,
  fail?: (message: string) => void,
) => Promise<boolean>;

/** What an import that also renews the logins already held tells of its result. */
export function importNotice({
  added,
  updated,
  skipped,
}: {
  added: number;
  updated: number;
  skipped: number;
}) {
  const kept = skipped ? `${skipped} 个账号本机的登录相同或更新` : "";
  return added || updated
    ? `已导入 ${added} 个账号，更新 ${updated} 个` +
        (kept && `；${kept}，未改动`)
    : `没有可导入的账号${kept && `，${kept}`}`;
}

/**
 * The heading row of an account page, with import and export as a pair and a
 * refresh, then the count of saved accounts beside the search.
 */
export function AccountsHeading({
  heading,
  client,
  refreshLabel = `刷新 ${client} 账号`,
  busy,
  count,
  search,
  onSearch,
  onImport,
  onExport,
  onRefresh,
}: {
  /** The page title and client switch, which open the heading row. */
  heading?: ReactNode;
  /** The client as the labels name it. */
  client: string;
  refreshLabel?: string;
  busy: boolean;
  /** How many accounts are saved, or null before they are read. */
  count: number | null;
  search: string;
  onSearch: (value: string) => void;
  onImport: () => void;
  onExport: () => void;
  onRefresh: () => void;
}) {
  return (
    <>
      <div className="page-heading">
        {heading}
        <div className="account-actions">
          <div
            className="exchange-button-group"
            role="group"
            aria-label="账号导入导出"
          >
            <button
              type="button"
              className="exchange-button"
              aria-label={`导入 ${client} 账号`}
              title="从 Vela 导出的文件导入账号"
              disabled={busy || count == null}
              onClick={onImport}
            >
              <FileInput size={16} />
              导入
            </button>
            <button
              type="button"
              className="exchange-button"
              aria-label={`导出 ${client} 账号`}
              title="选择账号并导出为一个文件"
              disabled={busy || !count}
              onClick={onExport}
            >
              <FileOutput size={16} />
              导出
            </button>
          </div>
          <button
            type="button"
            className="exchange-button"
            aria-label={refreshLabel}
            disabled={busy}
            onClick={onRefresh}
          >
            <RefreshCw size={16} />
            刷新
          </button>
        </div>
      </div>
      <div className="list-tools">
        <h2>
          已保存账号 <span>{count ?? 0}</span>
        </h2>
        <label className="search">
          <Search size={15} />
          <input
            aria-label="搜索账号"
            placeholder="搜索账号"
            value={search}
            onChange={(e) => onSearch(e.target.value)}
          />
        </label>
      </div>
    </>
  );
}

/** What stands in the list's place while it has no row to show. */
export function AccountsEmpty({
  client,
  loading,
  loadError,
  retry,
  search,
  searchHint = "尝试其他名称或邮箱",
  hint,
}: {
  client: string;
  /** No state has been read yet. */
  loading: boolean;
  /** Why the first read failed, when it did. */
  loadError: string;
  /** Reads it again. */
  retry: () => void;
  search: string;
  searchHint?: string;
  /** How an account comes to be listed. */
  hint: string;
}) {
  if (loading)
    return loadError ? (
      <LoadFailure message={loadError} retry={retry} />
    ) : (
      <div className="empty">
        <LoaderCircle className="spin" />
        正在读取 {client} 账号…
      </div>
    );
  return (
    <div className="empty">
      <Users size={30} />
      <h3>{search ? "没有找到匹配账号" : `尚无已保存的 ${client} 账号`}</h3>
      <p>{search ? searchHint : hint}</p>
    </div>
  );
}

/** The plan an account is on, in the colour of its tier. */
export function PlanBadge({ plan }: { plan: string | null }) {
  if (!plan) return null;
  return (
    <span className="account-plan" data-plan={plan.split(" ")[0].toLowerCase()}>
      {plan}
    </span>
  );
}

/**
 * One saved account: its name with `badges` beside it and `meta` below, the
 * switch or the mark of being in use, and a menu of the items given as
 * children.
 */
export function AccountRow({
  name,
  current,
  currentLabel,
  badges,
  meta,
  switchDisabled,
  onSwitch,
  children,
}: {
  name: string;
  current: boolean;
  currentLabel: string;
  badges?: ReactNode;
  meta?: ReactNode;
  switchDisabled: boolean;
  onSwitch: () => void;
  children: ReactNode;
}) {
  return (
    <div className={"account-row" + (current ? " selected" : "")}>
      <div className="avatar">
        <UserRound size={20} />
      </div>
      <div className="account-copy">
        <div className="account-title">
          <strong title={name}>{name}</strong>
          {badges}
        </div>
        {meta}
      </div>
      <div className="account-actions">
        {current ? (
          <span className="current-badge">
            <Check size={13} />
            {currentLabel}
          </span>
        ) : (
          <button
            type="button"
            className="switch-button"
            disabled={switchDisabled}
            aria-label={"切换到 " + name}
            onClick={onSwitch}
          >
            切换
            <ArrowLeftRight size={13} />
          </button>
        )}
        <AccountMenu name={name}>{children}</AccountMenu>
      </div>
    </div>
  );
}

/** The menu at the end of an account's row; its children are its items. */
export const AccountMenu = ({
  name,
  children,
}: {
  name: string;
  children: ReactNode;
}) => (
  <DetailsMenu
    label={"管理 " + name}
    summary={<MoreHorizontal size={18} />}
  >
    {children}
  </DetailsMenu>
);

type SavedAccount = {
  id: string;
  name: string;
  email: string | null;
  current: boolean;
};

/**
 * What a page does with its saved accounts besides switching between them:
 * the items of an account's menu, the export of several, and the dialog
 * either opens.
 */
export function useAccountActions<
  State extends { revision: string },
  Item extends SavedAccount,
>({
  client,
  state,
  accounts,
  busy,
  run,
  attempt,
  notify,
  setError,
  onDirtyChange,
  detail = (item) => item.email,
  deletion,
  shared = true,
}: {
  client: "antigravity" | "claude" | "pi";
  state: State | null;
  accounts: Item[];
  busy: boolean;
  run: Run<State>;
  attempt: ReturnType<typeof useAccountLibrary>["attempt"];
  notify: (msg: string) => void;
  setError: (msg: string) => void;
  onDirtyChange?: (dirty: boolean) => void;
  /** What an account is told apart by among those to export. */
  detail?: (item: Item) => string | null;
  /** What the question before an account is deleted says. */
  deletion: (item: Item) => string;
  /**
   * An account is the very login this machine goes on using, which a copy or
   * an export warns of, and the one in use cannot be deleted. Without it the
   * account in use is refused where it is kept, not here.
   */
  shared?: boolean;
}) {
  const [open, setOpen] = useState<
    { type: "rename" | "copy" | "delete"; item: Item } | { type: "export" } | null
  >(null);
  const close = () => setOpen(null);
  const copies = useAccountCopies();
  const change = (item: Item) => ({
    id: item.id,
    expectedRevision: state!.revision,
  });
  return {
    exportAccounts: () => {
      setError("");
      setOpen({ type: "export" });
    },
    /** The menu's items for `item`, with what only this page offers after the rename. */
    items: (item: Item, more?: ReactNode) => (
      <>
        <MenuItem icon={Pencil} onPick={() => setOpen({ type: "rename", item })}>
          重命名
        </MenuItem>
        {more}
        {copies && (
          <MenuItem icon={Copy} onPick={() => setOpen({ type: "copy", item })}>
            复制到其他实例
          </MenuItem>
        )}
        <MenuItem
          icon={Trash2}
          danger
          disabled={shared && item.current}
          title={
            shared && item.current ? "正在使用中的账号无法直接删除" : undefined
          }
          onPick={() => setOpen({ type: "delete", item })}
        >
          删除
        </MenuItem>
      </>
    ),
    dialog: !open || !state ? null : open.type === "export" ? (
      <AccountExport
        accounts={accounts.map((item) => ({
          id: item.id,
          name: item.name,
          detail: detail(item),
        }))}
        sharedLogin={shared}
        busy={busy}
        attempt={attempt}
        notify={notify}
        close={close}
        write={(ids) =>
          command(`export_${client}_accounts`, {
            instance: currentInstance(),
            ids,
            expectedRevision: state.revision,
          })
        }
      />
    ) : open.type === "copy" ? (
      <AccountCopy
        client={client}
        account={open.item}
        sharedLogin={shared}
        notify={notify}
        close={close}
      />
    ) : open.type === "rename" ? (
      <AccountRename
        name={open.item.name}
        busy={busy}
        close={close}
        onDirtyChange={onDirtyChange}
        run={run}
        rename={(name) =>
          command(`rename_${client}_account`, {
            ...change(open.item),
            name,
          }) as Promise<unknown> as Promise<State>
        }
      />
    ) : (
      <AccountConfirm
        title="删除账号"
        text={deletion(open.item)}
        action="删除"
        danger
        notice="已删除账号"
        busy={busy}
        close={close}
        run={run}
        change={() =>
          command(
            `delete_${client}_account`,
            change(open.item),
          ) as Promise<unknown> as Promise<State>
        }
      />
    ),
  };
}

/** The rename form of an account, which asks before a changed name is dropped. */
function AccountRename<State>({
  name: saved,
  busy,
  run,
  rename,
  close,
  onDirtyChange,
}: {
  /** The name the account has. */
  name: string;
  busy: boolean;
  run: Run<State>;
  /** Gives the account its new name, and answers with the accounts after it. */
  rename: (name: string) => Promise<State>;
  close: () => void;
  onDirtyChange?: (dirty: boolean) => void;
}) {
  const [name, setName] = useState(saved);
  const [error, setError] = useTransientError();
  const dirty = name !== saved;
  useDirtyReport(dirty, onDirtyChange);
  const requestClose = async () => {
    if (busy) return;
    if (dirty && !(await confirmAction("放弃未保存的修改？"))) return;
    close();
  };
  return (
    <AppModal title="重命名账号" onClose={() => void requestClose()}>
      <form
        className="modal-content ag-account-form"
        onSubmit={(e) => {
          e.preventDefault();
          setError("");
          void run(() => rename(name), () => "已重命名账号", setError).then(
            (done) => done && close(),
          );
        }}
      >
        <label className="field">
          新名称
          <input
            required
            value={name}
            onChange={(e) => setName(e.target.value)}
          />
        </label>
        {error && (
          <p className="ag-form-error" role="alert">
            {error}
          </p>
        )}
        <div className="modal-actions">
          <button type="button" onClick={() => void requestClose()}>
            取消
          </button>
          <button type="submit" className="primary" disabled={busy}>
            保存
          </button>
        </div>
      </form>
    </AppModal>
  );
}

/**
 * Asks before an account is deleted or split. It stays open while the request
 * is out, so that a failure is told here.
 */
export function AccountConfirm<State>({
  title,
  text,
  action,
  danger = false,
  notice,
  busy,
  run,
  change,
  close,
}: {
  title: string;
  text: string;
  /** What the button that goes ahead says. */
  action: string;
  danger?: boolean;
  /** What is told once the change is made. */
  notice: string;
  busy: boolean;
  run: Run<State>;
  /** Makes the change, and answers with the accounts after it. */
  change: () => Promise<State>;
  close: () => void;
}) {
  const [error, setError] = useTransientError();
  return (
    <AppModal
      title={title}
      onClose={() => {
        if (!busy) close();
      }}
    >
      <div className="modal-content ag-account-form">
        <p>{text}</p>
        {error && (
          <p className="ag-form-error" role="alert">
            {error}
          </p>
        )}
        <div className="modal-actions">
          <button type="button" disabled={busy} onClick={close}>
            取消
          </button>
          <button
            type="button"
            className={danger ? "danger" : "primary"}
            disabled={busy}
            onClick={() => {
              setError("");
              void run(change, () => notice, setError).then(
                (done) => done && close(),
              );
            }}
          >
            {action}
          </button>
        </div>
      </div>
    </AppModal>
  );
}

/**
 * Picks which accounts go into one export file, all of them to start with,
 * and has `write` save it.
 */
function AccountExport({
  accounts,
  sharedLogin = false,
  busy,
  attempt,
  write,
  notify,
  close,
}: {
  accounts: { id: string; name: string; detail?: string | null }[];
  /** The file holds the very login this machine goes on using. */
  sharedLogin?: boolean;
  busy: boolean;
  attempt: (
    fn: () => Promise<void>,
    fail: (message: string) => void,
  ) => Promise<boolean>;
  /** Resolves to how many accounts were written, or to null when the save dialog was dismissed. */
  write: (ids: string[]) => Promise<number | null>;
  notify: (msg: string) => void;
  close: () => void;
}) {
  const [checked, setChecked] = useState(() => accounts.map((a) => a.id));
  const [error, setError] = useTransientError();
  // Accounts removed while the picker is open drop out of the selection.
  const ids = accounts.map((a) => a.id).filter((id) => checked.includes(id));
  return (
    <Modal title="导出账号" close={close} busy={busy}>
      {error && (
        <div className="inline-error" role="alert">
          {error}
        </div>
      )}
      {sharedLogin && (
        <div className="banner warning" role="note">
          <AlertTriangle size={14} />
          <span>
            {
              "导出的登录与本机是同一份：在另一台机器上使用后，先刷新令牌的一方会让另一方的登录失效。迁移账号后请不要在两台机器上同时使用它。"
            }
          </span>
        </div>
      )}
      <label className="exchange-select-all">
        <input
          type="checkbox"
          disabled={busy || !accounts.length}
          checked={accounts.length > 0 && ids.length === accounts.length}
          onChange={(e) =>
            setChecked(e.target.checked ? accounts.map((a) => a.id) : [])
          }
        />
        全选<span>已选 {ids.length}</span>
      </label>
      <div className="exchange-list">
        {accounts.map((item) => (
          <label key={item.id} className="exchange-row">
            <input
              type="checkbox"
              disabled={busy}
              checked={ids.includes(item.id)}
              onChange={(e) =>
                setChecked(
                  e.target.checked
                    ? [...ids, item.id]
                    : ids.filter((id) => id !== item.id),
                )
              }
            />
            <span>
              <strong title={item.name}>{item.name}</strong>
              {item.detail && <span title={item.detail}>{item.detail}</span>}
            </span>
          </label>
        ))}
      </div>
      <div className="form-actions exchange-actions">
        <button type="button" disabled={busy} onClick={close}>
          取消
        </button>
        <button
          type="button"
          className="primary"
          disabled={busy || !ids.length}
          onClick={() => {
            setError("");
            void attempt(async () => {
              const count = await write(ids);
              // The save dialog was dismissed: keep the picker open.
              if (count == null) return;
              notify(`已导出 ${count} 个账号；文件包含登录凭据，请妥善保管`);
              close();
            }, setError);
          }}
        >
          导出所选
        </button>
      </div>
    </Modal>
  );
}
