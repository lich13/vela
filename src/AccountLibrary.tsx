import {
  useCallback,
  useEffect,
  useRef,
  useState,
  type ReactNode,
} from "react";
import {
  ArrowLeftRight,
  Check,
  FileInput,
  FileOutput,
  LoaderCircle,
  MoreHorizontal,
  RefreshCw,
  Search,
  UserRound,
  Users,
  type LucideIcon,
} from "lucide-react";
import type { EventMap } from "./bridge-contracts";
import { subscriptions } from "./subscriptions";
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
    try {
      const next = await read();
      if (id === sequence.current) setState(next);
    } catch (e) {
      if (id === sequence.current)
        (received.current ? setError : setLoadError)(errorOf(e).message);
    }
  }, [read, setError]);
  /** Takes a state that is newer than any read still on its way. */
  const accept = useCallback((next: State) => {
    sequence.current++;
    setState(next);
  }, []);

  useEffect(() => {
    void load();
    const events = subscriptions((e) => setError(errorOf(e).message));
    events.watch(event, accept);
    return () => {
      sequence.current++;
      events.dispose();
    };
  }, [event, load, accept, setError]);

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
  const run = (
    fn: () => Promise<State>,
    notice: (next: State) => string,
    fail?: (message: string) => void,
  ) => {
    const id = ++sequence.current;
    return attempt(async () => {
      const next = await fn();
      // An event that came in the meantime is newer than this answer.
      if (id === sequence.current) setState(next);
      notify(notice(next));
    }, fail);
  };

  return { state, busy, loadError, load, accept, attempt, run };
}

/**
 * The heading row of an account page, with import and export as a pair and a
 * refresh, then the count of saved accounts beside the search.
 */
export function AccountsHeading({
  heading,
  client,
  refreshLabel = `刷新 ${client} 账号`,
  exchanges,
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
  /** Whether the instance shown takes in and hands out an account file. */
  exchanges: boolean;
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
          {exchanges && (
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
          )}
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
  search,
  searchHint = "尝试其他名称或邮箱",
  hint,
}: {
  client: string;
  /** No state has been read yet. */
  loading: boolean;
  /** Why the first read failed, when it did. */
  loadError: string;
  search: string;
  searchHint?: string;
  /** How an account comes to be listed. */
  hint: string;
}) {
  if (loading)
    return loadError ? (
      <div className="empty" role="alert">
        {loadError}
      </div>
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
export function AccountMenu({
  name,
  children,
}: {
  name: string;
  children: ReactNode;
}) {
  return (
    <details className="account-menu">
      <summary aria-label={"管理 " + name}>
        <MoreHorizontal size={18} />
      </summary>
      <div className="menu-popover">{children}</div>
    </details>
  );
}

/** One item of an account's menu, which closes the menu when picked. */
export function AccountMenuItem({
  icon: Icon,
  danger = false,
  disabled,
  title,
  onPick,
  children,
}: {
  icon: LucideIcon;
  danger?: boolean;
  disabled?: boolean;
  title?: string;
  onPick: () => void;
  children: ReactNode;
}) {
  return (
    <button
      type="button"
      className={danger ? "danger" : undefined}
      disabled={disabled}
      title={title}
      onClick={(e) => {
        e.currentTarget.closest("details")?.removeAttribute("open");
        onPick();
      }}
    >
      <Icon size={14} />
      {children}
    </button>
  );
}
