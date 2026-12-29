import { useEffect, useMemo, useState } from "react";
import { command } from "./bridge";
import { limitLabel } from "./limit-labels";
import {
  offered,
  splitRiskCodes,
  type ChangeValues,
  type ProviderValues,
} from "./provider-draft";
import type { ClientId, Provider } from "./types";

/** A cap on what a provider is sent, as the gateway takes it; 0 is none. */
const CAP = { min: "0", max: "100000", unit: "0 不限" };
type Met = { status: number; count: number; basis: string | null };

/** How a provider's responses are handed over, and how it is tried again. */
export default function ProviderReliability({
  clientId,
  item,
  values,
  change,
  busy,
  moreWaits,
  setMoreWaits,
}: {
  clientId: ClientId;
  item: Provider;
  values: ProviderValues;
  change: ChangeValues;
  busy: boolean;
  /** Whether the rarer waits of endless mode are unfolded. */
  moreWaits: boolean;
  setMoreWaits: (open: boolean) => void;
}) {
  const has = offered(clientId, values.protocol);
  const { endlessMode, checkedCodes, riskCodes } = values;
  // The error statuses the providers on this host have answered with.
  const [met, setMet] = useState<Met[]>([]);
  // The codes that were listed for this provider, met or not.
  const [listed, setListed] = useState<number[]>([]);
  const providerId = item.id;
  const waiting = endlessMode && has.endless;
  useEffect(() => {
    if (!waiting) return;
    let gone = false;
    void command("get_provider_seen_statuses", { clientId, providerId })
      .then((seen) => {
        if (!gone && seen?.length) setMet(seen);
      })
      // The codes stay typeable without the list.
      .catch(() => {});
    return () => {
      gone = true;
    };
  }, [clientId, providerId, waiting]);
  // Typed codes that are error statuses move to the list, ticked.
  useEffect(() => {
    if (!met.length || checkedCodes) return;
    const { codes, rest } = splitRiskCodes(riskCodes);
    setListed((old) => [...new Set([...old, ...codes])]);
    change({ checkedCodes: codes, riskCodes: rest });
  }, [met, checkedCodes, riskCodes, change]);
  const options = useMemo(
    (): Met[] =>
      met.length
        ? [
            ...met,
            ...listed
              .filter((status) => !met.some((o) => o.status === status))
              .map((status) => ({ status, count: 0, basis: null })),
          ]
        : [],
    [met, listed],
  );
  type Switches = "bufferCompleteResponse" | "endOnMessageStop" | "filterCountTokens" | "endlessMode";
  const option = (label: string, field: Switches, title?: string) => (
    <label className="provider-option" title={title}>
      <input
        type="checkbox"
        checked={values[field]}
        disabled={busy}
        onChange={(e) => change({ [field]: e.target.checked })}
      />
      <span>{label}</span>
    </label>
  );
  type Numbers = "upstreamRetrySeconds" | "limitRetrySeconds" | "limitRestSeconds" | "normalRetrySeconds" | "retryIntensity" | "maxConcurrency" | "maxRpm";
  const numberField = (
    name: string,
    title: string,
    field: Numbers,
    {
      min = "1",
      max,
      unit = "秒",
    }: { min?: string; max?: string; unit?: string } = {},
  ) => (
    <label className="provider-retry-setting" title={title}>
      <span>{name}</span>
      <input
        type="number"
        min={min}
        max={max}
        step="1"
        required
        value={values[field]}
        disabled={busy}
        onChange={(e) => change({ [field]: e.target.value })}
      />
      <span>{unit}</span>
    </label>
  );
  return (
    <>
      <div className="provider-retry-settings">
        {numberField(
          "并发上限",
          "同时交给本供应商的请求数上限，超出的排队等待；0 为不限",
          "maxConcurrency",
          CAP,
        )}
        {numberField(
          "RPM 上限",
          "每分钟交给本供应商的请求数上限，超出的排队等待；0 为不限",
          "maxRpm",
          CAP,
        )}
      </div>
      {option(
        "完整响应后发送",
        "bufferCompleteResponse",
        "开启后，网关收完整个响应才交给客户端：中途断开或未收完整的响应会丢弃，并向本供应商重新请求；等待期间保持连接",
      )}
      {clientId === "claude" && (
        <>
          {option("收到 message_stop 后立即结束响应", "endOnMessageStop")}
          {option("过滤 Token 计数请求", "filterCountTokens")}
        </>
      )}
      {has.endless && option("无尽模式", "endlessMode")}
      {waiting && (
        <div className="provider-retry-settings">
          {numberField(
            "风控重试",
            "上游状态码在风控代码内时的重试间隔",
            "upstreamRetrySeconds",
          )}
          {numberField(
            "限流重试",
            "上游返回 429（余额不足等永久拒绝除外），或内容判定为限流的拒绝时的重试间隔",
            "limitRetrySeconds",
          )}
          <details
            className="provider-more-waits"
            open={moreWaits}
            onToggle={(e) => setMoreWaits(e.currentTarget.open)}
          >
            <summary>风控代码与其他等待</summary>
            <div className="provider-retry-settings">
              {options.length > 0 && (
                <fieldset
                  className="provider-risk-options"
                  disabled={busy}
                  title="勾选后，该状态码按风控重试处理；列出的是同域名供应商近 7 天遇到过的上游报错"
                >
                  <legend>风控代码</legend>
                  {options.map(({ status, count, basis }) => (
                    <label key={status}>
                      <input
                        type="checkbox"
                        checked={!!checkedCodes?.includes(status)}
                        onChange={(e) =>
                          change({
                            checkedCodes: e.target.checked
                              ? [...(checkedCodes ?? []), status]
                              : (checkedCodes ?? []).filter(
                                  (code) => code !== status,
                                ),
                          })
                        }
                      />
                      <span>
                        {[
                          status,
                          count ? `${count} 次` : "未遇到",
                          limitLabel({ errorBasis: basis }),
                        ]
                          .filter(Boolean)
                          .join(" · ")}
                      </span>
                    </label>
                  ))}
                </fieldset>
              )}
              <label
                className="provider-retry-setting provider-risk-codes"
                title="按风控重试处理的上游状态码（400–599），以空格或逗号分隔，最多 16 个，可留空"
              >
                <span>{options.length ? "其他代码" : "风控代码"}</span>
                <input
                  type="text"
                  inputMode="numeric"
                  spellCheck={false}
                  value={riskCodes}
                  disabled={busy}
                  placeholder="无"
                  onChange={(e) => change({ riskCodes: e.target.value })}
                />
              </label>
              {!options.length && (
                <small className="muted provider-risk-options">
                  暂无已遇到的报错
                </small>
              )}
              {numberField(
                "限流静默",
                "供应商返回 429 等限流后，至少隔这么多秒才向它发出下一个请求：重试和新请求都等待，期间再次限流则重新计时；0 为不限制",
                "limitRestSeconds",
                { min: "0", max: "86400" },
              )}
              {numberField(
                "普通重试",
                "其余会重试的失败（连接失败、超时、5xx 等）的重试间隔",
                "normalRetrySeconds",
              )}
              {numberField(
                "动态强度",
                "风控与限流重试的间隔随该供应商处理中与等待重试的请求数变化的幅度：0 为固定间隔；5 时 3 个以内约为设定值的 1/5，6～7 个为设定值，10 个以上为 5/3；数值越大变化越陡。大于 0 时每次重试的间隔和限流静默另随机延长 0–20%，只延长不缩短",
                "retryIntensity",
                { min: "0", max: "10", unit: "0–10" },
              )}
            </div>
          </details>
        </div>
      )}
    </>
  );
}
