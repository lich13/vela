import { said, tr } from "./i18n";
import { useEffect, useRef, useState } from "react";
import { command } from "./bridge";
import type { NotificationState as Permission } from "./bridge-contracts";
import { subscriptions } from "./subscriptions";
import { errorOf } from "./types";

/** What stands in the way of notifications; that nothing does is not said. */
const PROBLEMS: Record<string, string> = {
  denied: tr`系统已关闭`,
  prompt: tr`未授权`,
  unknown: tr`无法确认`,
};

export default function NotificationPermission() {
  const [state, setState] = useState<Permission | null>(null);
  const [busy, setBusy] = useState(false);
  const mounted = useRef(true);

  useEffect(() => {
    mounted.current = true;
    const events = subscriptions((e) =>
      setState((s) => ({
        permission: s?.permission ?? "unknown",
        error: errorOf(e).message,
      })),
    );
    void command("notification_permission")
      .then((s) => {
        if (mounted.current) setState(s);
      })
      .catch((e) => {
        if (mounted.current)
          setState({ permission: "unknown", error: errorOf(e).message });
      });
    events.watch("notification-state", setState);
    return () => {
      mounted.current = false;
      events.dispose();
    };
  }, []);

  const run = async (
    name:
      | "notification_permission"
      | "test_notification"
      | "open_notification_settings",
    args: { request?: boolean } = {},
  ) => {
    setBusy(true);
    try {
      const result = await command(name, args);
      if (mounted.current && result) setState(result);
    } catch (e) {
      if (mounted.current)
        setState((s) => ({
          permission: s?.permission ?? "unknown",
          error: errorOf(e).message,
        }));
    } finally {
      if (mounted.current) setBusy(false);
    }
  };

  const problem =
    state &&
    (said(state.error) ||
      PROBLEMS[state.permission] ||
      (state.delivery === "failed" && tr`发送失败`));

  return (
    <div className="group-row">
      <span className="row-copy">
        <span>{tr`通知权限`}</span>
        {problem && <small role="status">{problem}</small>}
      </span>
      {state?.permission === "prompt" && (
        <button
          type="button"
          className="secondary"
          disabled={busy}
          onClick={() => void run("notification_permission", { request: true })}
        >
          {tr`授权`}
        </button>
      )}
      <button
        type="button"
        className="secondary"
        disabled={busy || state?.delivery === "pending"}
        onClick={() => void run("test_notification")}
      >
        {tr`发送测试通知`}
      </button>
      <button
        type="button"
        className="secondary"
        disabled={busy}
        onClick={() => void run("open_notification_settings")}
      >
        {tr`系统通知设置`}
      </button>
    </div>
  );
}
