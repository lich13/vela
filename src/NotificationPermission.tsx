import { useEffect, useRef, useState } from "react";
import { command } from "./bridge";
import type { NotificationState as Permission } from "./bridge-contracts";
import { subscriptions } from "./subscriptions";
import { errorOf } from "./types";

const PERMISSION_LABELS: Record<string, string> = {
  granted: "已允许",
  denied: "系统已关闭",
  prompt: "未授权",
  unknown: "无法确认",
};

const DELIVERY_LABELS: Record<string, string> = {
  pending: "等待发送",
  accepted: "系统已接受",
  failed: "发送失败",
  idle: "",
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

  const permissionLabel =
    PERMISSION_LABELS[state?.permission ?? ""] ?? "读取中";
  const deliveryLabel =
    state?.permission === "granted"
      ? (DELIVERY_LABELS[state.delivery ?? "idle"] ?? "")
      : "";

  return (
    <div className="notification-controls">
      <div className="setting-row">
        <span>通知权限</span>
        <div className="permission-value">
          <span role="status">
            {state?.error ??
              `${permissionLabel}${deliveryLabel ? ` · ${deliveryLabel}` : ""}`}
          </span>
          {state?.permission === "prompt" && (
            <button
              type="button"
              className="text-button"
              disabled={busy}
              onClick={() =>
                void run("notification_permission", { request: true })
              }
            >
              授权
            </button>
          )}
        </div>
      </div>
      <div className="usage-actions">
        <button
          type="button"
          disabled={busy || state?.delivery === "pending"}
          onClick={() => void run("test_notification")}
        >
          发送测试通知
        </button>
        <button
          type="button"
          disabled={busy}
          onClick={() => void run("open_notification_settings")}
        >
          系统通知设置
        </button>
      </div>
    </div>
  );
}
