import { useCallback, useEffect, useRef, useState, type ReactNode } from "react";
import {
  AlertTriangle,
  Check,
  LoaderCircle,
  RefreshCw,
  UserRound,
  Users,
} from "lucide-react";
import { command } from "./bridge";
import type { PiAuthState } from "./bridge-contracts";
import { subscriptions } from "./subscriptions";
import { errorOf } from "./types";

type Props = {
  /** The page title and client switch, which open this page's heading row. */
  heading?: ReactNode;
  setError: (msg: string) => void;
};

/**
 * pi's logins, one list for each of pi's providers. Read only: switching,
 * renaming, deleting, splitting and the account file come with the accounts
 * work.
 */
export default function PiAccounts({ heading, setError }: Props) {
  const [state, setState] = useState<PiAuthState | null>(null);
  const [busy, setBusy] = useState(false);
  // Without a first state the list has nothing to show, so a failed first
  // read stays in its place; later failures go to the banner.
  const [loadError, setLoadError] = useState("");
  const sequence = useRef(0);
  const received = useRef(false);
  received.current = state !== null;

  const load = useCallback(async () => {
    const id = ++sequence.current;
    setBusy(true);
    try {
      const next = await command("get_pi_auth_state");
      if (id === sequence.current) setState(next);
    } catch (e) {
      if (id === sequence.current)
        (received.current ? setError : setLoadError)(errorOf(e).message);
    } finally {
      if (id === sequence.current) setBusy(false);
    }
  }, [setError]);

  useEffect(() => {
    void load();
    const events = subscriptions((e) => setError(errorOf(e).message));
    // An event is newer than a read that is still on its way.
    events.watch("pi-auth-state", (next) => {
      sequence.current++;
      setBusy(false);
      setState(next);
    });
    return () => {
      sequence.current++;
      events.dispose();
    };
  }, [load, setError]);

  const groups = (state?.groups ?? []).filter((g) => g.accounts.length);

  return (
    <>
      <div className="page-heading">
        {heading}
        <div className="account-actions">
          <button
            type="button"
            className="exchange-button"
            aria-label="刷新 pi 账号"
            disabled={busy}
            onClick={() => void load()}
          >
            <RefreshCw size={16} />
            刷新
          </button>
        </div>
      </div>

      {state?.unreadable && (
        <div className="banner warning" role="note">
          <AlertTriangle size={14} />
          <span>auth.json 无法完整读取，暂不保存也不能切换账号。</span>
        </div>
      )}

      {!state ? (
        <div className="account-list" aria-label="pi 账号列表">
          {loadError ? (
            <div className="empty" role="alert">
              {loadError}
            </div>
          ) : (
            <div className="empty">
              <LoaderCircle className="spin" />
              正在读取 pi 账号…
            </div>
          )}
        </div>
      ) : groups.length === 0 ? (
        <div className="account-list" aria-label="pi 账号列表">
          <div className="empty">
            <Users size={30} />
            <h3>尚无已保存的 pi 账号</h3>
            <p>在终端运行 pi 并用 /login 登录后，Vela 会自动识别并加入列表。</p>
          </div>
        </div>
      ) : (
        groups.map((group) => (
          <section key={group.provider} aria-label={group.label}>
            <div className="list-tools">
              <h2>
                {group.label} <span>{group.accounts.length}</span>
              </h2>
            </div>
            <div className="account-list">
              {group.accounts.map((item) => (
                <div
                  key={item.id}
                  className={"account-row" + (item.current ? " selected" : "")}
                >
                  <div className="avatar">
                    <UserRound size={20} />
                  </div>
                  <div className="account-copy">
                    <div className="account-title">
                      <strong title={item.name}>{item.name}</strong>
                      {item.plan && (
                        <span className="account-plan">{item.plan}</span>
                      )}
                      <span className="account-plan">
                        {item.kind === "oauth" ? "OAuth" : "API Key"}
                      </span>
                      {item.stale && (
                        <span className="account-plan warning">待刷新</span>
                      )}
                    </div>
                    {item.email && (
                      <div className="claude-account-meta">
                        <span title={item.email}>{item.email}</span>
                      </div>
                    )}
                  </div>
                  {item.current && (
                    <div className="account-actions">
                      <span className="current-badge">
                        <Check size={13} />
                        当前登录
                      </span>
                    </div>
                  )}
                </div>
              ))}
            </div>
          </section>
        ))
      )}
    </>
  );
}
