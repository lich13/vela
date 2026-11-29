import { useEffect, useMemo, useState } from "react";
import { command } from "./bridge";
import { errorOf, type ClientId, type GatewayState } from "./types";
import { formatBytes } from "./usage-format";
const phases: Record<string, string> = {
  admission: "等待准入",
  headers: "等待首字节",
  buffering: "缓冲响应",
  capacity: "容量等待",
  retry: "等待重试",
  ws_wait: "等待重连",
  compaction: "压缩中",
  frozen: "已暂存",
  held: "断网暂存",
};
export default function QuickWaits({
  gateway,
  clientId,
  visible,
  notify,
  error,
}: {
  gateway: GatewayState;
  clientId: ClientId;
  visible: boolean;
  notify: (s: string) => void;
  error: (s: string) => void;
}) {
  const [now, setNow] = useState(Date.now()),
    [busy, setBusy] = useState<string[]>([]);
  const receivedAt = useMemo(() => Date.now(), [gateway.pendingRequests]);
  const elapsed = (phase: string) =>
    phase === "frozen" ? 0 : Math.max(0, Math.floor((now - receivedAt) / 1000));
  useEffect(() => {
    const active = gateway.pendingRequests.filter((r) => r.phase !== "frozen");
    if (!visible || !active.length) return;
    const maxInitial = Math.max(...active.map((r) => r.elapsedSeconds));
    let interval: ReturnType<typeof setInterval> | undefined;
    const startTicking = () => {
      setNow(Date.now());
      interval = setInterval(() => setNow(Date.now()), 1000);
    };
    const remainingMs =
      (60 - maxInitial) * 1000 - Math.max(0, Date.now() - receivedAt);
    if (remainingMs <= 0) {
      startTicking();
      return () => clearInterval(interval);
    }
    const timeout = setTimeout(startTicking, remainingMs);
    return () => {
      clearTimeout(timeout);
      clearInterval(interval);
    };
  }, [visible, gateway.pendingRequests, receivedAt]);
  const requests = gateway.pendingRequests.filter(
    (r) => r.elapsedSeconds + elapsed(r.phase) >= 60,
  );
  if (!requests.length) return null;
  return (
    <section className="quick-long-waits" aria-label="长时间等待">
      {requests.map((r) => (
        <div className="quick-wait-row" key={r.requestId}>
          <div className="quick-wait-identity">
            <strong
              title={gateway.providers.find((p) => p.id === r.providerId)?.name}
            >
              {gateway.providers.find((p) => p.id === r.providerId)?.name ??
                "等待供应商"}
            </strong>
            <span title={r.model ?? undefined}>{r.model ?? "未指定模型"}</span>
          </div>
          <button
            className="secondary"
            disabled={busy.includes(r.requestId)}
            onClick={async () => {
              setBusy((v) => [...v, r.requestId]);
              try {
                const outcome = await command("cancel_gateway_wait", {
                  clientId,
                  requestId: r.requestId,
                });
                notify(
                  outcome === "resent"
                    ? "已打断并重发"
                    : outcome === "ended"
                      ? "回应已开始交付，已中止，需由客户端重试"
                      : "等待已结束",
                );
              } catch (e) {
                error(errorOf(e).message);
              } finally {
                setBusy((v) => v.filter((id) => id !== r.requestId));
              }
            }}
          >
            {busy.includes(r.requestId) ? "重发中…" : "重发"}
          </button>
          <div className="quick-wait-timing">
            <time>
              {new Date(r.startedAt * 1000).toLocaleTimeString("zh-CN", {
                hour12: false,
              })}
            </time>
            <span>{phases[r.phase] ?? r.phase}</span>
          </div>
          <div className="quick-wait-timing">
            <span>
              本次 {r.attemptSeconds + elapsed(r.phase)} 秒 · 总计{" "}
              {r.elapsedSeconds + elapsed(r.phase)} 秒
              {r.remainingSeconds != null &&
                ` · 剩余 ${Math.max(0, r.remainingSeconds - elapsed(r.phase))} 秒`}
            </span>
          </div>
          {r.receivedBytes != null && (
            <div className="quick-wait-transfer">
              <span>已收 {formatBytes(r.receivedBytes)}</span>
              <span>
                {(r.silentSeconds != null
                  ? r.silentSeconds + elapsed(r.phase)
                  : 0) >= 5
                  ? `静默 ${(r.silentSeconds ?? 0) + elapsed(r.phase)} 秒`
                  : `${formatBytes(r.bytesPerSecond ?? 0)}/s`}
              </span>
            </div>
          )}
        </div>
      ))}
    </section>
  );
}
