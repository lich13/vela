import { useCallback, useEffect, useRef, useState } from "react";
import { LogIn, RefreshCw } from "lucide-react";
import { command } from "./bridge";
import type {
  ClaudeLoginState as Login,
  ClaudeProfileState as Profile,
} from "./bridge-contracts";
import { useInstance } from "./instance";
import { subscriptions } from "./subscriptions";
import { errorOf } from "./types";

export default function ClaudeProfile({
  disabled = false,
  beforeChange,
  onChanged,
  notify,
}: {
  disabled?: boolean;
  beforeChange?: () => Promise<boolean>;
  onChanged?: () => void;
  notify: (text: string) => void;
}) {
  // The official sign-in runs a browser on this machine: a server's is done on the server.
  const { remote } = useInstance();
  const [profile, setProfile] = useState<Profile | null>(null);
  const [login, setLogin] = useState<Login | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const mounted = useRef(true);

  useEffect(() => {
    mounted.current = true;
    return () => {
      mounted.current = false;
    };
  }, []);

  const reload = useCallback(async () => {
    try {
      const next = await command("get_claude_profile");
      if (mounted.current) setProfile(next);
    } catch (e) {
      if (mounted.current) setError(errorOf(e).message);
    }
  }, []);

  useEffect(() => {
    const events = subscriptions((e) => setError(errorOf(e).message));
    void reload();
    events.watch("claude-profile-state", setProfile);
    if (!remote) events.watch("claude-login-state", setLogin);
    events.watch("config-state", (s) => {
      if (s.clientId === "claude") void reload();
    });
    return () => {
      events.dispose();
    };
  }, [reload, remote]);

  useEffect(() => {
    let gone = false;
    if (remote || profile?.mode !== "official") {
      setLogin(null);
      return;
    }
    void command("claude_login_status")
      .then((s) => {
        if (!gone) setLogin(s);
      })
      .catch((e) => {
        if (!gone) setError(errorOf(e).message);
      });
    return () => {
      gone = true;
    };
  }, [profile?.mode, remote]);

  const run = async (fn: () => Promise<void>) => {
    if (busy) return;
    setBusy(true);
    setError("");
    try {
      await fn();
    } catch (e) {
      if (mounted.current) setError(errorOf(e).message);
      await reload();
    } finally {
      if (mounted.current) setBusy(false);
    }
  };

  const switchMode = async (mode: Profile["mode"]) => {
    if (!profile || profile.mode === mode) return;
    if (beforeChange && !(await beforeChange())) return;
    await run(async () => {
      const next = await command("switch_claude_profile", {
        mode,
        expectedRevision: profile.revision,
      });
      if (!mounted.current) return;
      setProfile(next);
      onChanged?.();
      notify(
        `Claude ${mode === "official" ? "官方" : "API"}配置已启用，请重新打开 Claude Code`,
      );
    });
  };

  const waiting = login?.phase === "waiting" || login?.phase === "cancelling";
  return (
    <div className="claude-profile">
      <div className="claude-profile-controls">
        <div className="segmented" aria-label="Claude 配置来源">
          {(
            [
              ["official", "官方"],
              ["api", "API"],
            ] as const
          ).map(([mode, label]) => (
            <button
              key={mode}
              type="button"
              aria-pressed={profile?.mode === mode}
              disabled={disabled || busy || waiting || !profile || !!profile.conflict}
              onClick={() => void switchMode(mode)}
            >
              {label}
            </button>
          ))}
        </div>
        {profile?.mode === "official" && remote && (
          <span className="muted">官方登录请在服务器上完成</span>
        )}
        {profile?.mode === "official" &&
          !remote &&
          (waiting ? (
            <button
              type="button"
              disabled={login?.phase === "cancelling"}
              onClick={() =>
                void run(async () => {
                  await command("cancel_claude_login");
                  if (mounted.current)
                    setLogin((s) => (s ? { ...s, phase: "cancelling" } : s));
                })
              }
            >
              取消登录
            </button>
          ) : (
            <button
              type="button"
              disabled={busy || disabled || !!profile.conflict}
              onClick={() =>
                void run(async () => {
                  const next = await command("start_claude_login");
                  if (mounted.current) setLogin(next);
                })
              }
            >
              <LogIn size={15} />
              {login?.authenticated ? "已登录官方账号" : "官方登录"}
            </button>
          ))}
        {profile?.mode === "official" && !remote && (
          <button
            className="icon-button"
            type="button"
            disabled={busy || waiting}
            aria-label="刷新官方登录状态"
            onClick={() =>
              void run(async () => {
                const next = await command("claude_login_status");
                if (mounted.current) setLogin(next);
              })
            }
          >
            <RefreshCw size={15} />
          </button>
        )}
        {waiting && <span role="status">等待浏览器授权</span>}
        {profile?.conflict && (
          <button
            type="button"
            disabled={busy || disabled}
            onClick={() =>
              void run(async () => {
                const next = await command("recover_claude_profile");
                if (!mounted.current) return;
                setProfile(next);
                onChanged?.();
              })
            }
          >
            恢复事务
          </button>
        )}
      </div>
      {(error ||
        profile?.conflict ||
        (profile?.mode === "official" && login?.error)) && (
        <p role="alert" className="form-error">
          {error || profile?.conflict || login?.error}
        </p>
      )}
      {!!profile?.warnings.length && (
        <div className="claude-profile-warning">
          <span>检测到外部覆盖 · {profile.warnings.length}</span>
          <ul>
            {profile.warnings.map((w) => (
              <li key={w}>{w}</li>
            ))}
          </ul>
        </div>
      )}
    </div>
  );
}
