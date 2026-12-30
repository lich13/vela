import { localeTag, tr } from "./i18n";
import { useEffect, useMemo, useState } from "react";
import { command } from "./bridge";
import { errorOf, type ClientId, type GatewayState } from "./types";
import { refit } from "./quick-height";
import { formatBytes } from "./usage-format";
/** How long this attempt has gone on, all of them, and what is left. */
const timing = (attempt: number, total: number, left: number | null) =>
  left == null
    ? tr`本次 ${attempt} 秒 · 总计 ${total} 秒`
    : tr`本次 ${attempt} 秒 · 总计 ${total} 秒 · 剩余 ${left} 秒`;
/** How many are listed until all of them are asked for. */
const FEW = 2;
const phases: Record<string, string> = {
  admission: tr`等待准入`,
  headers: tr`等待首字节`,
  buffering: tr`缓冲响应`,
  capacity: tr`容量等待`,
  retry: tr`等待重试`,
  ws_wait: tr`等待重连`,
  compaction: tr`压缩中`,
  frozen: tr`已暂存`,
  held: tr`断网暂存`,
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
    [busy, setBusy] = useState<string[]>([]),
    [all, setAll] = useState(false);
  // Opened for a look, not for good.
  useEffect(() => {
    if (!visible) setAll(false);
  }, [visible]);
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
  const resend = async (requestId: string) => {
    setBusy((v) => [...v, requestId]);
    try {
      const outcome = await command("cancel_gateway_wait", {
        clientId,
        requestId,
      });
      notify(
        outcome === "resent"
          ? tr`已打断并重发`
          : outcome === "ended"
            ? tr`回应已开始交付，已中止，需由客户端重试`
            : tr`等待已结束`,
      );
    } catch (e) {
      error(errorOf(e).message);
    } finally {
      setBusy((v) => v.filter((id) => id !== requestId));
    }
  };
  return (
    <section className="quick-long-waits group" aria-label={tr`长时间等待`}>
      {(all ? requests : requests.slice(0, FEW)).map((r) => {
        const provider =
          gateway.providers.find((p) => p.id === r.providerId)?.name ??
          tr`等待供应商`;
        const silent =
          r.silentSeconds != null ? r.silentSeconds + elapsed(r.phase) : 0;
        return (
          <div className="quick-wait-row" key={r.requestId}>
            <div className="quick-wait-says">
              <div className="quick-wait-identity">
                <strong title={provider}>{provider}</strong>
                <span title={r.model ?? undefined}>
                  {r.model ?? tr`未指定模型`}
                </span>
                <time>
                  {new Date(r.startedAt * 1000).toLocaleTimeString(
                    localeTag(),
                    { hourCycle: "h23" },
                  )}
                </time>
              </div>
              <div className="quick-wait-timing">
                <span>{phases[r.phase] ?? r.phase}</span>
                <span>
                  {timing(
                    r.attemptSeconds + elapsed(r.phase),
                    r.elapsedSeconds + elapsed(r.phase),
                    r.remainingSeconds == null
                      ? null
                      : Math.max(0, r.remainingSeconds - elapsed(r.phase)),
                  )}
                </span>
              </div>
              {r.receivedBytes != null && (
                <div className="quick-wait-transfer">
                  <span>{tr`已收 ${formatBytes(r.receivedBytes)}`}</span>
                  <span>
                    {silent >= 5
                      ? tr`静默 ${silent} 秒`
                      : `${formatBytes(r.bytesPerSecond ?? 0)}/s`}
                  </span>
                </div>
              )}
            </div>
            <button
              type="button"
              className="secondary compact"
              disabled={busy.includes(r.requestId)}
              onClick={() => void resend(r.requestId)}
            >
              {busy.includes(r.requestId) ? tr`重发中…` : tr`重发`}
            </button>
          </div>
        );
      })}
      {requests.length > FEW && (
        <button
          type="button"
          className="text-button"
          aria-expanded={all}
          onClick={() => {
            setAll(!all);
            refit();
          }}
        >
          {all ? tr`收起` : tr`其余 ${requests.length - FEW} 个请求`}
        </button>
      )}
    </section>
  );
}
