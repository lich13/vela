import { cjk, localeTag, said, slot, tr, woven } from "./i18n";
import { dateTime } from "./short-time";
import { subscriptions } from "./subscriptions";
import { useInstance } from "./instance";
import { useVisible } from "./visibility";
import { useCallback, useEffect, useRef, useState } from "react";
import { RefreshCw } from "lucide-react";
import Modal from "./Modal";
import { command } from "./bridge";
import type { GatewayFreeze } from "./bridge-contracts";
import { compact as compactNumber } from "./usage-types";
import {
  errorOf,
  type ClientId,
  type Provider,
  type ProviderQuota,
  type QuotaPlan,
} from "./types";
import "./styles/providers.css";

export function useProviderQuota(
  providers: Provider[],
  active: boolean,
  visibilityEvent: "app-visibility" | "panel-visibility",
  clientId: ClientId,
  refreshSeconds: number,
  onError?: (message: string) => void,
) {
  const { returns } = useInstance();
  const failure = useRef(onError);
  failure.current = onError;
  const latest = useRef(providers);
  latest.current = providers;
  const [values, setValues] = useState<Record<string, ProviderQuota>>({});
  const visible = useVisible(visibilityEvent, (message) =>
    failure.current?.(message),
  );
  const [freeze, setFreeze] = useState<{
    clientId: ClientId;
    frozen: boolean;
  } | null>(null);
  // Read again once its server is back, as nothing is told of while it is away.
  useEffect(() => {
    setFreeze(null);
    if (!visible) return;
    let disposed = false;
    let version = 0;
    const accept = (state: GatewayFreeze) => {
      const frozen =
        state.clients.find((c) => c.clientId === clientId)?.frozen ?? false;
      setFreeze((previous) =>
        previous?.clientId === clientId && previous.frozen === frozen
          ? previous
          : { clientId, frozen },
      );
    };
    const events = subscriptions((e) => failure.current?.(errorOf(e).message));
    const ready = events.watch("gateway-freeze", (state) => {
      version++;
      accept(state);
    });
    void ready.then(async () => {
      if (disposed) return;
      const request = version;
      try {
        const state = await command("get_gateway_freeze");
        if (!disposed && version === request) accept(state);
      } catch (e) {
        if (!disposed) failure.current?.(errorOf(e).message);
      }
    });
    return () => {
      disposed = true;
      events.dispose();
    };
  }, [clientId, visible, returns]);
  const frozen = freeze?.clientId === clientId ? freeze.frozen : true;
  const flights = useRef(new Map<string, Promise<void>>());
  const snapshots = useRef<Record<string, ProviderQuota>>({});
  const mounted = useRef(true);
  const accept = useCallback((q: ProviderQuota) => {
    if (
      !mounted.current ||
      !q ||
      !latest.current.some(
        (p) => p.id === q.providerId && p.quotaVersion === q.version,
      )
    )
      return;
    snapshots.current = {...snapshots.current, [q.providerId]: q};
    setValues((v) => ({ ...v, [q.providerId]: q }));
  }, []);
  useEffect(() => {
    mounted.current = true;
    const events = subscriptions((e) => failure.current?.(errorOf(e).message));
    events.watch("provider-quota", (e) => {
      if (e.clientId === clientId) accept(e.quota);
    });
    return () => {
      mounted.current = false;
      events.dispose();
    };
  }, [accept, clientId]);
  const refresh = useCallback(
    (id: string, force = true): Promise<void> => {
      const provider = latest.current.find((p) => p.id === id);
      // A provider whose quota is switched off is asked nothing.
      if (!provider || provider.quotaOff) return Promise.resolve();
      const flight = `${clientId}:${id}:${provider.quotaVersion}`;
      const existing = flights.current.get(flight);
      if (existing) return existing;
      const promise = Promise.resolve()
        .then(async () => {
          try {
            accept(
              await command("query_provider_quota", {
                clientId,
                providerId: id,
                force,
              }),
            );
          } catch (e) {
            const err = errorOf(e);
            if (
              err.code !== "STALE" &&
              mounted.current &&
              latest.current.some(
                (p) => p.id === id && p.quotaVersion === provider.quotaVersion,
              )
            ) {
              const cached = snapshots.current[id];
              const previous =
                cached?.version === provider.quotaVersion
                  ? cached
                  : (provider.quota ?? emptyQuota(provider));
              accept({
                ...previous,
                state: "error",
                stale: Boolean(previous.successAt),
                error: err.message,
                nextRefreshAt:
                  refreshSeconds > 0 ? Date.now() / 1000 + refreshSeconds : null,
              });
            }
          }
        })
        .finally(() => {
          flights.current.delete(flight);
        });
      flights.current.set(flight, promise);
      return promise;
    },
    [accept, clientId, refreshSeconds],
  );
  // The schedule is made of the providers whose quota is asked for.
  const identity = providers
    .filter((p) => !p.quotaOff)
    .map((p) => p.id + p.quotaVersion)
    .join("|");
  const quotaFor = (p: Provider) => {
    const q = values[p.id];
    const known = p.quota ?? undefined;
    if (q?.version !== p.quotaVersion) return known;
    // The gateway was read again since, as after its server was away.
    return (known?.checkedAt ?? 0) > (q.checkedAt ?? 0) ? known : q;
  };
  const delayFor = (q: ProviderQuota | null | undefined) =>
    q?.state === "unsupported"
      ? Math.max(refreshSeconds, 86_400)
      : refreshSeconds;
  let earliestDeadline = Infinity;
  for (const p of providers) {
    if (p.quotaOff) continue;
    const q = quotaFor(p);
    const at = Math.max(
      q?.nextRefreshAt ?? (q?.checkedAt ? q.checkedAt + delayFor(q) : 0),
      q?.retryAt ?? 0,
    );
    if (at < earliestDeadline) earliestDeadline = at;
  }
  const nextDeadline = Number.isFinite(earliestDeadline)
    ? earliestDeadline
    : null;
  useEffect(() => {
    if (!active || !visible || frozen || !identity || refreshSeconds === 0) return;
    let cancelled = false;
    let timer: number;
    const tick = async () => {
      const now = Date.now() / 1000;
      let next = Infinity;
      const due: Promise<void>[] = [];
      for (const p of latest.current) {
        if (p.quotaOff) continue;
        const cached = snapshots.current[p.id];
        const q = cached?.version === p.quotaVersion ? cached : p.quota;
        const at = Math.max(
          q?.nextRefreshAt ?? (q?.checkedAt ? q.checkedAt + delayFor(q) : 0),
          q?.retryAt ?? 0,
        );
        if (at <= now) due.push(refresh(p.id, false));
        else next = Math.min(next, at);
      }
      await Promise.all(due);
      if (!cancelled) {
        const afterNow = Date.now() / 1000;
        next = Infinity;
        for (const p of latest.current) {
          if (p.quotaOff) continue;
          const cached = snapshots.current[p.id];
          const q = cached?.version === p.quotaVersion ? cached : p.quota;
          const fallback = afterNow + delayFor(q);
          const at = Math.max(q?.nextRefreshAt ?? fallback, q?.retryAt ?? 0);
          next = Math.min(next, at);
        }
        if (!Number.isFinite(next)) next = afterNow + refreshSeconds;
        timer = window.setTimeout(
          tick,
          Math.min(2_147_483_647, Math.max(1000, (next - afterNow) * 1000)),
        );
      }
    };
    void tick();
    return () => { cancelled = true; window.clearTimeout(timer); };
  }, [active, visible, frozen, identity, nextDeadline, refreshSeconds, refresh]);
  return { quotaFor, refresh };
}
/** Where a quota was read from, as the details name it. */
const QUOTA_SOURCES: Record<NonNullable<ProviderQuota["source"]>, string> = {
  sub2api: "Sub2API",
  newapi: "New API",
  deepseek: "DeepSeek",
};
function emptyQuota(p: Provider): ProviderQuota {
  return {
    providerId: p.id,
    version: p.quotaVersion,
    state: "idle",
    source: null,
    checkedAt: null,
    successAt: null,
    retryAt: null,
    stale: false,
    error: null,
    keyStatus: null,
    plans: [],
    expiresAt: null,
    expiresAtUnix: null,
    today: null,
    totalUsage: null,
  };
}
const number = (n: number) =>
  n.toLocaleString(localeTag(), { maximumFractionDigits: 3 });
// A capsule shows whole units from 1 up and two decimals below, cut off rather
// than rounded so it never overstates the balance. Micro-units come first:
// 0.29 * 100 on its own would be cut to 0.28.
const capsuleNumber = (n: number) => {
  const micro = Math.round(n * 1e6);
  const fine = Math.abs(micro) < 1e6;
  return (
    fine ? Math.trunc(micro / 1e4) / 100 : Math.trunc(micro / 1e6)
  ).toLocaleString(
    localeTag(),
    fine
      ? { minimumFractionDigits: 2, maximumFractionDigits: 2 }
      : { maximumFractionDigits: 0 },
  );
};
const amount = (p: QuotaPlan) =>
  p.unlimited
    ? tr`无限制`
    : p.remaining == null
      ? tr`未返回剩余额度`
      : `${number(p.remaining)} ${said(p.unit)}`;
const capsuleAmount = (p: QuotaPlan, missing = tr`未返回剩余额度`) =>
  p.unlimited
    ? tr`无限制`
    : p.remaining == null
      ? missing
      : `${capsuleNumber(p.remaining)} ${said(p.unit)}`;
/** Whether it is what a New API key has left, and not the account's balance. */
const ofKey = (p: QuotaPlan) =>
  p.kind ? p.kind === "key" : p.name === cjk`Key 额度`;
const isWalletPlaceholderName = (name?: string | null) =>
  !name ||
  /^(钱包余额|账户余额|余额|钱包|未识别套餐|订阅|wallet(\s*balance)?|account\s*balance|balance)$/i.test(
    name.trim(),
  );
const pad2 = (n: number) => String(n).padStart(2, "0");
const date = (value: string | number) => {
  const d = new Date(value);
  return Number.isNaN(d.valueOf()) ? "" : dateTime(d);
};
const shortDate = (value: string | number) => {
  const d = new Date(value);
  return Number.isNaN(d.valueOf()) ? "" : d.toLocaleDateString(localeTag());
};
const resetTime = (value: string | number) => {
  const d = new Date(value);
  if (Number.isNaN(d.valueOf())) return "";
  const md = `${pad2(d.getMonth() + 1)}/${pad2(d.getDate())} ${pad2(d.getHours())}:${pad2(d.getMinutes())}:${pad2(d.getSeconds())}`;
  return d.getFullYear() === new Date().getFullYear()
    ? md
    : `${d.getFullYear()}/${md}`;
};
const refreshedTime = (unixSecs: number) => {
  const d = new Date(unixSecs * 1000);
  if (Number.isNaN(d.valueOf())) return "";
  const now = new Date();
  const hms = `${pad2(d.getHours())}:${pad2(d.getMinutes())}:${pad2(d.getSeconds())}`;
  if (
    d.getFullYear() === now.getFullYear() &&
    d.getMonth() === now.getMonth() &&
    d.getDate() === now.getDate()
  ) {
    return hms;
  }
  const md = `${pad2(d.getMonth() + 1)}/${pad2(d.getDate())} ${hms}`;
  return d.getFullYear() === now.getFullYear()
    ? md
    : `${d.getFullYear()}/${md}`;
};
const samePlan = (a: QuotaPlan, b: QuotaPlan) =>
  a.name === b.name && a.unit === b.unit && a.remaining === b.remaining &&
  a.used === b.used && a.total === b.total && a.unlimited === b.unlimited &&
  a.resetAt === b.resetAt;

function isQuotaExpired(quota: ProviderQuota): boolean {
  if (quota.expiresAtUnix != null && quota.expiresAtUnix > 0) {
    return quota.expiresAtUnix * 1000 <= Date.now();
  }
  if (quota.expiresAt) {
    const parsed = Date.parse(quota.expiresAt);
    if (!Number.isNaN(parsed)) return parsed <= Date.now();
  }
  return false;
}

/** How much of a plan is left, from 0 to 1; null where it does not say. */
const shareLeft = (p: QuotaPlan) => {
  if (p.unlimited || p.remaining == null) return null;
  const total = p.total || (p.used == null ? 0 : p.used + p.remaining);
  return total > 0 ? p.remaining / total : null;
};

/**
 * What goes with the one amount a quota is told by: the cycle there is least
 * left of and when it starts over, or what went wrong with asking.
 */
export function quotaNote(quota?: ProviderQuota) {
  if (!quota) return "";
  if (quota.error) return said(quota.error);
  const [tightest] = [
    ...(quota.subscriptions ?? [])
      .filter((s) => s.active !== false)
      .flatMap((s) => s.plans),
    // Those of a kind are an amount in all: what is left has no cycle.
    ...quota.plans.filter((p) => !p.kind),
  ]
    .flatMap((plan) => {
      const share = shareLeft(plan);
      return share == null ? [] : [{ plan, share }];
    })
    .sort((a, b) => a.share - b.share);
  const headline = quota.plans[0];
  const cycle = tightest?.plan;
  return [
    headline && said(quota.keyStatus),
    cycle && said(cycle.name),
    cycle &&
      (cycle.remaining !== headline?.remaining ||
        cycle.unit !== headline.unit) &&
      tr`剩余 ${capsuleAmount(cycle)}`,
    cycle?.resetAt &&
      tr`${resetTime(cycle.resetAt) || cycle.resetAt} 重置`,
  ]
    .filter(Boolean)
    .join(" · ");
}

function quotaTone(
  quota?: ProviderQuota,
): "good" | "normal" | "warn" | "critical" | "neutral" {
  if (
    !quota ||
    quota.state === "idle" ||
    quota.state === "loading" ||
    quota.state === "unsupported"
  )
    return "neutral";
  if (
    (quota.state === "error" && quota.plans.length === 0) ||
    isQuotaExpired(quota)
  )
    return "critical";
  const primary = quota.plans[0];
  if (!primary) return "neutral";
  if (primary.unlimited) return "good";
  if (primary.remaining == null) return "neutral";
  if (primary.remaining <= 0) return "critical";
  const share = shareLeft(primary);
  if (share != null) {
    if (share <= 0.1) return "critical";
    if (share <= 0.2) return "warn";
    if (share >= 0.6) return "good";
  }
  return "normal";
}

function QuotaPlans({ plans, label = tr`周期` }: { plans: QuotaPlan[]; label?: string }) {
  if (!plans.length) return null;
  const unit = plans.every((p) => p.unit === plans[0].unit) ? plans[0].unit : null;
  const value = (n: number | null, p: QuotaPlan) =>
    n == null ? "—" : `${number(n)}${unit ? "" : ` ${said(p.unit)}`}`;
  return <table className="quota-plan-table">
    <thead><tr><th scope="col">{label}{unit && <span className="quota-unit">{said(unit)}</span>}</th><th scope="col">{tr`剩余`}</th><th scope="col">{tr`已用 / 上限`}</th></tr></thead>
    <tbody>{plans.map((p, i) => <tr key={i}>
      <th scope="row"><span>{said(p.name)}</span>{p.resetAt && <time title={date(p.resetAt) || p.resetAt}>{tr`${resetTime(p.resetAt) || p.resetAt} 重置`}</time>}</th>
      <td>{p.unlimited ? tr`无限制` : value(p.remaining, p)}</td>
      <td>{value(p.used, p)}<span className="quota-separator"> / </span>{p.unlimited ? "∞" : value(p.total, p)}</td>
    </tr>)}</tbody>
  </table>;
}
export function QuotaInfo({
  provider,
  quota,
  refresh,
  compact = false,
  terse = false,
  named = true,
  details,
}: {
  provider: Provider;
  quota?: ProviderQuota;
  refresh: () => void;
  compact?: boolean;
  terse?: boolean;
  /** Says the plan's name before what is left of it. */
  named?: boolean;
  details?: () => void;
}) {
  const [showDetails, setShowDetails] = useState(false);
  const [, updateRetry] = useState(0);
  const retryAt = quota?.retryAt;
  useEffect(() => {
    if (!retryAt) return;
    let timer: number | undefined;
    const arm = () => {
      const remaining = retryAt * 1000 - Date.now();
      if (remaining <= 0) {
        updateRetry((value) => value + 1);
        return;
      }
      timer = window.setTimeout(
        arm,
        Math.min(2_147_483_647, Math.max(0, remaining)),
      );
    };
    if (retryAt * 1000 > Date.now()) arm();
    return () => {
      if (timer !== undefined) window.clearTimeout(timer);
    };
  }, [retryAt]);
  const loading = quota?.state === "loading";
  const keyStatus = said(quota?.keyStatus);
  const failure = said(quota?.error);
  const first = quota?.plans[0];
  const keyOnly = quota?.source === "newapi" && !!first && ofKey(first);
  const formatHeadline = (fmt: (p: QuotaPlan) => string) =>
    first
      ? keyOnly
        ? first.unlimited
          ? tr`Key 配额无限制`
          : tr`Key 剩余 ${fmt(first)}`
        : first.unlimited
          ? fmt(first)
          : tr`剩余 ${fmt(first)}`
      : (keyStatus ??
        (quota?.state === "unsupported"
          ? tr`不可查询`
          : quota?.state === "error"
            ? tr`查询失败`
            : loading
              ? tr`查询中…`
              : tr`未查询`));
  const headline = formatHeadline(amount);
  const compactHeadline = terse && first
    ? capsuleAmount(first, tr`未返回额度`)
    : formatHeadline(capsuleAmount);
  const source = quota?.source ? QUOTA_SOURCES[quota.source] : "";
  const expiry = quota?.expiresAtUnix
    ? shortDate(quota.expiresAtUnix * 1000)
    : quota?.expiresAt
      ? shortDate(quota.expiresAt)
      : "";
  const expiryTitle = quota?.expiresAtUnix
    ? date(quota.expiresAtUnix * 1000)
    : quota?.expiresAt
      ? date(quota.expiresAt)
      : "";
  const subscriptions = quota?.subscriptions ?? [];
  const activeSubscriptions = subscriptions.filter((s) => s.active === true);
  const currentSubscription = activeSubscriptions.length === 1 ? activeSubscriptions[0] : subscriptions.length === 1 ? subscriptions[0] : null;
  const subscriptionName =
    currentSubscription?.name && !isWalletPlaceholderName(currentSubscription.name)
      ? currentSubscription.name
      : null;
  const subscriptionLabel = subscriptionName || (subscriptions.length > 1 ? tr`${subscriptions.length} 个套餐` : null);
  const repeatedSubscriptionSummary = subscriptions.length === 1 &&
    subscriptions[0].plans.length > 0 && !!first &&
    (first.kind
      ? first.kind === "subscription"
      : quota?.source === "sub2api" && first.name === (subscriptions[0].name ?? cjk`订阅`));
  const standalonePlans = (quota?.plans ?? []).filter((plan, index) => {
    // The summary of a single subscription repeats one of its windows, or
    // combines two of them in Sub2API's case. It belongs only in the headline,
    // never as a second, misleading cycle row.
    if (!repeatedSubscriptionSummary) return true;
    return index !== 0 && !subscriptions[0].plans.some((p) => samePlan(p, plan));
  });
  const tone = quotaTone(quota);
  if (compact)
    return (
      <>
      <div
        className="quota-compact"
        data-tone={tone}
        aria-label={tr`${provider.name} 额度`}
      >
        {named && subscriptionLabel && <span className="quota-subscription" title={subscriptionLabel}>{subscriptionLabel}</span>}
          <button className="quota-value" title={headline} onClick={details ?? (() => setShowDetails(true))}>
            {quota?.plans.length ? compactHeadline : (keyStatus ?? "—")}
          </button>
        <button
          className={`icon-button${failure ? " quota-query-error" : ""}`}
          title={failure ?? tr`刷新额度`}
          disabled={
            loading ||
            Boolean(quota?.retryAt && quota.retryAt > Date.now() / 1000)
          }
          onClick={refresh}
          aria-label={tr`刷新 ${provider.name} 额度`}
        >
          <RefreshCw size={13} className={loading ? "spin" : ""} />
        </button>
      </div>
      {showDetails && (
        <Modal
          compact
          title={tr`${provider.name} 额度`}
          close={() => setShowDetails(false)}
        >
          <QuotaInfo provider={provider} quota={quota} refresh={refresh} />
        </Modal>
      )}
      </>
    );
  return (
    <div className="quota-area" aria-label={tr`${provider.name} 额度`}>
      {keyOnly && <div className="quota-key-status">{tr`账户余额未开放`}</div>}
      <div className="quota-summary">
        <strong className="quota-headline">{headline}</strong>
        <div className="quota-freshness">
        {source && <span>{source}</span>}
        {quota?.successAt != null && (
          <time dateTime={new Date(quota.successAt * 1000).toISOString()} title={tr`更新于 ${date(quota.successAt * 1000)}`}>
            {refreshedTime(quota.successAt)}
          </time>
        )}
        <button
          className="icon-button"
          disabled={loading || Boolean(quota?.retryAt && quota.retryAt > Date.now() / 1000)}
          onClick={refresh}
          aria-label={tr`刷新 ${provider.name} 额度`}
          title={tr`刷新额度`}
        >
          <RefreshCw size={14} className={loading ? "spin" : ""} />
        </button>
        </div>
      </div>
      {keyStatus && quota && quota.plans.length > 0 && <div className="quota-notices">
        <span className="quota-warning">{keyStatus}</span>
      </div>}
      {failure && (
        <div className="quota-error" role="status">
          {retryAt
            ? tr`${failure} · ${date(retryAt * 1000)} 后重试`
            : failure}
        </div>
      )}
      {subscriptions.map((subscription, i) => <section className="quota-subscription-detail" key={i} aria-label={subscription.name ?? tr`未识别套餐`}>
        <div className="quota-subscription-heading">
          <strong>{subscription.name ?? tr`未识别套餐`}</strong>
          {subscription.status && subscription.status !== "active" && <span className="quota-warning">{({ expired: tr`已到期`, disabled: tr`已禁用`, cancelled: tr`已取消`, canceled: tr`已取消` } as Record<string, string>)[subscription.status] ?? subscription.status}</span>}
          {subscription.expiresAt && <time title={tr`套餐到期 ${date(subscription.expiresAt)}`}>{tr`到期 ${shortDate(subscription.expiresAt)}`}</time>}
        </div>
        <QuotaPlans plans={subscription.plans} />
      </section>)}
      {standalonePlans.length > 0 && <section className="quota-subscription-detail" aria-label={tr`额度窗口`}><QuotaPlans plans={standalonePlans} label={tr`额度`} /></section>}
      {expiry && <div className="quota-key-expiry">{woven(tr`Key 到期 ${slot(0)}`, <time title={expiryTitle || undefined}>{expiry}</time>)}</div>}
      {quota && (quota.today || quota.totalUsage) && <details className="quota-usage">
        <summary>{tr`用量统计`}</summary>
        <table><thead><tr><th scope="col">{tr`时间`}</th><th scope="col">{tr`请求`}</th><th scope="col">{tr`Token`}</th><th scope="col">{tr`费用`}</th></tr></thead>
          <tbody>{([[tr`今日`, quota.today], [tr`累计`, quota.totalUsage]] as const).map(([label, usage]) => usage && <tr key={label}>
            <th scope="row">{label}</th>
            {[usage.requests, usage.tokens, usage.cost].map((n, index) => <td key={index}><span tabIndex={n == null ? undefined : 0} title={n == null ? undefined : number(n)}>{index === 2 ? n == null ? "—" : number(n) : compactNumber(n)}</span></td>)}
          </tr>)}</tbody>
        </table>
      </details>}
    </div>
  );
}
