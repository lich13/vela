import { clauses, tr } from "./i18n";
import { useState, type ReactNode } from "react";
import {
  AlertTriangle,
  ArrowRightLeft,
  Check,
  Copy,
  FileInput,
  FileOutput,
  Gauge,
  Info,
  Pencil,
  RefreshCw,
  Search,
  Trash2,
  Users,
} from "lucide-react";
import { useAccountCopies } from "./AccountCopy";
import AccountQuota, {
  useQuotaRefresh,
  type QuotaClient,
} from "./AccountQuota";
import { command } from "./bridge";
import { openMenu } from "./context-menu";
import { copyText } from "./copy";
import { AccountMenu, MenuItem } from "./DetailsMenu";
import { currentInstance } from "./instance";
import type { live } from "./live";
import LoadFailure from "./LoadFailure";
import Modal, { AppModal } from "./Modal";
import NameInput, { renamedBy } from "./NameInput";
import PageBar from "./PageBar";
import { usePageRefresh } from "./page-refresh";
import Skeleton from "./Skeleton";
import { useTransientError } from "./transient-error";
import { errorOf } from "./types";
import type { TrayQuotaAccount } from "./usage-types";

// What the account pages share. Each page still decides what a row tells of
// its account and what its menu offers.

/** What the window hands each account page. */
export type AccountPageProps = {
  /** The client switch, which stands in the page's bar. */
  clients?: ReactNode;
  notify: (msg: string) => void;
  setError: (msg: string) => void;
};

/**
 * The saved accounts of one client as its page holds them, changed by one
 * operation at a time.
 */
export function useAccountLibrary<State>(
  source: ReturnType<typeof live<void, State>>,
  notify: (msg: string) => void,
  setError: (msg: string) => void,
) {
  const { value: state = null, error: readError, refresh } = source.use();
  usePageRefresh(refresh);
  const held = source.entry();
  const [busy, setBusy] = useState(false);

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
      void refresh();
      return false;
    } finally {
      setBusy(false);
    }
  };
  /** Makes a change that answers with the new state, then tells `notice`. */
  const run: Run<State> = (fn, notice, fail) =>
    attempt(async () => {
      const before = held.get();
      const next = await fn();
      // What came in the meantime may be newer than this answer, or older.
      if (held.get() === before) held.set(next);
      else void refresh();
      notify(notice(next));
    }, fail);
  /** Takes in an account file; `fn` answers nothing when its dialog was dismissed. */
  const take = <R extends { state: State }>(
    fn: () => Promise<R | null>,
    notice: (result: R) => string,
  ) =>
    attempt(async () => {
      const result = await fn();
      if (!result) return;
      held.set(result.state);
      notify(notice(result));
    });

  return { state, busy, readError, refresh, attempt, run, take };
}

type Run<State> = (
  fn: () => Promise<State>,
  notice: (next: State) => string,
  fail?: (message: string) => void,
) => Promise<boolean>;

/**
 * Gives an account the name typed over its own, and has the field it was
 * typed in tell why that was refused.
 */
export const renamedWith =
  <State,>(run: Run<State>, rename: (name: string) => Promise<State>) =>
  async (name: string) => {
    let refused = "";
    const renamed = await run(
      () => rename(name),
      () => tr`已重命名账号`,
      (message) => {
        refused = message;
      },
    );
    if (!renamed) throw new Error(refused);
  };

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
  if (added || updated)
    return clauses([
      tr`已导入 ${added} 个账号，更新 ${updated} 个`,
      skipped > 0 && tr`${skipped} 个账号本机的登录相同或更新，未改动`,
    ]);
  return skipped
    ? tr`没有可导入的账号，${skipped} 个账号本机的登录相同或更新`
    : tr`没有可导入的账号`;
}

/**
 * An account page: its bar, with the clients, the search and what is done
 * with all of the accounts, and under it the notes and the lists.
 */
export function AccountsView({
  clients,
  client,
  quotaOf,
  busy = false,
  count,
  readError,
  refreshLabel = tr`刷新 ${client} 账号`,
  onRefresh,
  search,
  onSearch,
  onImport,
  importHint = tr`从 Vela 导出的文件导入账号`,
  onExport,
  exportHint = tr`选择账号并导出为一个文件`,
  add,
  children,
}: {
  clients?: ReactNode;
  /** The client as the labels name it. */
  client: string;
  /** The client as its official quota is asked for. */
  quotaOf: QuotaClient;
  busy?: boolean;
  /** How many accounts are saved, or null before they are read. */
  count: number | null;
  /** Why the accounts could not be read, or not read again. */
  readError: string;
  refreshLabel?: string;
  /** Left out where the window reads the accounts. */
  onRefresh?: () => void;
  search: string;
  onSearch: (value: string) => void;
  onImport: () => void;
  importHint?: string;
  onExport: () => void;
  exportHint?: string;
  /** What signs in to another account, where Vela can. */
  add?: ReactNode;
  children: ReactNode;
}) {
  const quota = useQuotaRefresh(quotaOf);
  return (
    <section className="page accounts-page">
      <PageBar
        title={tr`账号`}
        end={
          <>
            <label className="search">
              <Search size={14} />
              <input
                aria-label={tr`搜索账号`}
                placeholder={tr`搜索账号`}
                value={search}
                onChange={(e) => onSearch(e.target.value)}
              />
            </label>
            {onRefresh && (
              <button
                type="button"
                className="icon-button"
                aria-label={refreshLabel}
                title={tr`刷新`}
                disabled={busy}
                onClick={onRefresh}
              >
                <RefreshCw size={15} />
              </button>
            )}
            <button
              type="button"
              className="secondary"
              aria-label={tr`刷新 ${client} 额度`}
              title={tr`向官方查询 ${client} 账号的额度`}
              disabled={quota.reading || !count}
              onClick={quota.refresh}
            >
              <Gauge size={14} />
              <span>{quota.reading ? tr`正在查询` : tr`刷新额度`}</span>
            </button>
            <div
              className="account-exchange"
              role="group"
              aria-label={tr`账号导入导出`}
            >
              <button
                type="button"
                className="secondary"
                aria-label={tr`导入 ${client} 账号`}
                title={importHint}
                disabled={busy || count == null}
                onClick={onImport}
              >
                <FileInput size={14} />
                <span>{tr`导入`}</span>
              </button>
              <button
                type="button"
                className="secondary"
                aria-label={tr`导出 ${client} 账号`}
                title={exportHint}
                disabled={busy || !count}
                onClick={onExport}
              >
                <FileOutput size={14} />
                <span>{tr`导出`}</span>
              </button>
            </div>
            {add}
          </>
        }
      >
        {clients}
      </PageBar>
      <div className="page-body">
        {readError && count != null && (
          <div className="banner error" role="alert">
            <AlertTriangle size={14} />
            <span>{readError}</span>
          </div>
        )}
        {quota.error && (
          <div className="banner error" role="alert">
            <AlertTriangle size={14} />
            <span>{quota.error}</span>
          </div>
        )}
        {children}
      </div>
    </section>
  );
}

/**
 * Says that the client's requests are not sent as the account it is signed in
 * to, whichever is chosen here; `use` has them sent so.
 */
export function NotInUse({ busy, use }: { busy: boolean; use?: () => void }) {
  return (
    <div className="banner" role="note">
      <Info size={14} />
      <span>{tr`请求未使用官方账号`}</span>
      {use && (
        <button
          type="button"
          className="text-button"
          disabled={busy}
          onClick={use}
        >
          {tr`改用官方账号`}
        </button>
      )}
    </div>
  );
}

/** Accounts under a heading that counts them. */
export function AccountList({
  title = tr`已保存账号`,
  label,
  count,
  aside,
  empty,
  children,
}: {
  title?: string;
  label: string;
  count: number | null;
  /** What is told of all of them, at the heading's end. */
  aside?: ReactNode;
  /** What stands in the rows' place while there are none. */
  empty?: ReactNode;
  children?: ReactNode;
}) {
  return (
    <section className="account-list" aria-label={label}>
      <div className="group-heading">
        <h2>
          {title} <span>{count}</span>
        </h2>
        {aside}
      </div>
      {empty || <div className="group">{children}</div>}
    </section>
  );
}

/** What stands in the list's place while it has no row to show. */
export function AccountsEmpty({
  client,
  loading,
  readError,
  retry,
  search,
  searchHint = tr`尝试其他名称或邮箱`,
  title = tr`尚无已保存的 ${client} 账号`,
  hint,
  children,
}: {
  client: string;
  /** No state has been read yet. */
  loading: boolean;
  /** Why the first read failed, when it did. */
  readError: string;
  /** Reads it again. */
  retry: () => void;
  search: string;
  searchHint?: string;
  title?: string;
  /** How an account comes to be listed. */
  hint: string;
  /** What adds the first account from here. */
  children?: ReactNode;
}) {
  if (loading && !readError)
    return <Skeleton rows={3} label={tr`正在读取 ${client} 账号…`} />;
  return (
    <div className="group">
      {loading ? (
        <LoadFailure message={readError} retry={retry} />
      ) : (
        <div className="empty">
          <Users size={24} />
          <h3>{search ? tr`没有找到匹配账号` : title}</h3>
          <p>{search ? searchHint : hint}</p>
          {!search && children}
        </div>
      )}
    </div>
  );
}

/**
 * One saved account: its name with `tags` beside it and `details` below, what
 * is left of its quota, and the switch or the mark of being in use. Its menu,
 * at its end and under the pointer, has the items given as children after
 * those every account has.
 */
export function AccountRow({
  name,
  email,
  current,
  currentLabel,
  tags,
  details,
  quota,
  switchDisabled,
  onSwitch,
  onRename,
  notify,
  setError,
  children,
}: {
  name: string;
  email: string | null;
  current: boolean;
  currentLabel: string;
  tags?: ReactNode;
  /** What tells the account apart; one that is not known is left out. */
  details: (string | null | false | undefined)[];
  quota: TrayQuotaAccount | undefined;
  switchDisabled: boolean;
  onSwitch: () => void;
  /** Rejects with why the account keeps its name. */
  onRename: (name: string) => Promise<void>;
  notify: (msg: string) => void;
  setError: (msg: string) => void;
  children: ReactNode;
}) {
  const [renaming, setRenaming] = useState(false);
  const rename = () => setRenaming(true);
  const known = details.filter((text) => !!text) as string[];
  const items = (
    <>
      {!current && (
        <MenuItem
          icon={ArrowRightLeft}
          disabled={switchDisabled}
          onPick={onSwitch}
        >
          {tr`切换`}
        </MenuItem>
      )}
      <MenuItem icon={Pencil} onPick={rename}>
        {tr`重命名`}
      </MenuItem>
      {email && (
        <MenuItem
          icon={Copy}
          onPick={() =>
            void copyText(email).then(
              () => notify(tr`已复制邮箱`),
              (e) => setError(errorOf(e).message),
            )
          }
        >
          {tr`复制邮箱`}
        </MenuItem>
      )}
      {children}
    </>
  );
  return (
    <div
      className={"group-row account-row" + (current ? " selected" : "")}
      onContextMenu={(e) => openMenu(e, items)}
    >
      <span className="account-mark">
        {current && <Check size={14} strokeWidth={2.5} aria-hidden />}
      </span>
      <div className="account-copy">
        <div className="account-title">
          {renaming ? (
            <NameInput
              value={name}
              label={tr`重命名 ${name}`}
              maxLength={100}
              save={onRename}
              done={() => setRenaming(false)}
            />
          ) : (
            <strong tabIndex={0} title={name} {...renamedBy(rename)}>
              {name}
            </strong>
          )}
          {tags}
        </div>
        {known.length > 0 && (
          <div className="account-details">
            {known.map((text, index) => (
              <span key={index} title={text}>
                {text}
              </span>
            ))}
          </div>
        )}
      </div>
      <AccountQuota account={quota} />
      <div className="account-actions">
        {current ? (
          <span className="account-current">{currentLabel}</span>
        ) : (
          <button
            type="button"
            className="secondary compact"
            disabled={switchDisabled}
            aria-label={tr`切换到 ${name}`}
            onClick={onSwitch}
          >
            {tr`切换`}
          </button>
        )}
        <AccountMenu name={name}>{items}</AccountMenu>
      </div>
    </div>
  );
}

type SavedAccount = {
  id: string;
  name: string;
  email: string | null;
  current: boolean;
};

/**
 * What a page does with its saved accounts besides switching between them:
 * a new name, the other items of an account's menu, the export of several,
 * and the dialog these open.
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
    { type: "delete"; item: Item } | { type: "export" } | null
  >(null);
  const close = () => setOpen(null);
  const copies = useAccountCopies({
    client,
    sharedLogin: shared,
    notify,
    setError,
  });
  const change = (item: Item) => ({
    id: item.id,
    expectedRevision: state!.revision,
  });
  return {
    exportAccounts: () => {
      setError("");
      setOpen({ type: "export" });
    },
    rename: (item: Item) =>
      renamedWith(
        run,
        (name) =>
          command(`rename_${client}_account`, {
            ...change(item),
            name,
          }) as Promise<unknown> as Promise<State>,
      ),
    /** The menu's items for `item`, with what only this page offers before them. */
    items: (item: Item, more?: ReactNode) => (
      <>
        {more}
        {copies(item)}
        <MenuItem
          icon={Trash2}
          danger
          disabled={shared && item.current}
          title={
            shared && item.current ? tr`正在使用中的账号无法直接删除` : undefined
          }
          onPick={() => setOpen({ type: "delete", item })}
        >
          {tr`删除`}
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
    ) : (
      <AccountConfirm
        title={tr`删除账号`}
        text={deletion(open.item)}
        action={tr`删除`}
        danger
        notice={tr`已删除账号`}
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
      <div className="modal-content account-form">
        <p>{text}</p>
        {error && (
          <p className="form-error" role="alert">
            {error}
          </p>
        )}
        <div className="modal-actions">
          <button type="button" disabled={busy} onClick={close}>
            {tr`取消`}
          </button>
          <button
            type="button"
            className={danger ? "danger-button" : "primary"}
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
    <Modal title={tr`导出账号`} close={close} busy={busy}>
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
              tr`导出的登录与本机是同一份：在另一台机器上使用后，先刷新令牌的一方会让另一方的登录失效。迁移账号后请不要在两台机器上同时使用它。`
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
        {tr`全选`}<span>{tr`已选 ${ids.length}`}</span>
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
        <button
          type="button"
          className="secondary"
          disabled={busy}
          onClick={close}
        >
          {tr`取消`}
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
              notify(tr`已导出 ${count} 个账号；文件包含登录凭据，请妥善保管`);
              close();
            }, setError);
          }}
        >
          {tr`导出所选`}
        </button>
      </div>
    </Modal>
  );
}
