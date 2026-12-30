import { said, tr } from "./i18n";
import UsageFold from "./UsageFold";
import { Unpriced } from "./UsageUnpriced";
import { dollars } from "./usage-format";
import {
  clientName,
  compact,
  numeric,
  type AntigravityUsageStats,
} from "./usage-types";

/** pi's nodes that reach another client's providers through Vela. */
const linked: Record<string, string> = {
  "vela-codex": "codex",
  "vela-claude": "claude",
  "vela-agy": "agy",
  "vela-grok": "grok",
  "vela-dsh": "dsh",
};
type Part = {
  id: string;
  label: string;
  requests: number;
  tokens: number;
  reasoningTokens: number;
  reasoningReported?: boolean;
  costUsd: string;
  unpricedRequests?: number;
  sharePercent: number;
};
/**
 * How a client's own page groups what it used, where that is no way the rest
 * of the page groups it: Antigravity by the model's family, and pi by its own
 * providers. What went through Vela is one of those and what reached another
 * client's providers through a node one for each; what went to a provider
 * directly is this machine's sessions, under the provider and the account
 * where Vela keeps one.
 */
function partsOf(client: string, stats: AntigravityUsageStats): Part[] {
  if (client === "antigravity")
    return stats.families.map((one) => ({
      ...one,
      id: one.family,
      label: said(one.label),
    }));
  if (client !== "pi") return [];
  return (stats.providers ?? []).map((one) => ({
    ...one,
    label:
      one.id === "vela"
        ? tr`经 Vela`
        : linked[one.id]
          ? tr`经 Vela · 接入 ${clientName(linked[one.id])}`
          : tr`本机会话 · ${one.label ?? one.id}`,
  }));
}

/** What the tokens of a client with a history of its own were. */
export default function UsageTokenMix({
  client,
  stats,
}: {
  client: string;
  stats: AntigravityUsageStats;
}) {
  const mix = stats.tokenMix;
  // What went in, then what came out, each from the dearest to the cheapest.
  const kinds = [
    { key: "input", label: tr`新输入`, value: mix.input },
    { key: "cacheWrite", label: tr`缓存写入`, value: mix.cacheWrite },
    { key: "cacheRead", label: tr`缓存读取`, value: mix.cacheRead },
    ...(mix.reasoningReported === false
      ? [{ key: "visibleOutput", label: tr`输出`, value: mix.output }]
      : [
          {
            key: "visibleOutput",
            label: tr`可见输出`,
            value: mix.visibleOutput,
          },
          { key: "reasoning", label: tr`思考输出`, value: mix.reasoning },
        ]),
  ];
  const whole = kinds.reduce((sum, { value }) => sum + value, 0);
  const parts = partsOf(client, stats);
  const parted = client === "pi" ? tr`供应商分布` : tr`模型家族分布`;
  return (
    <UsageFold
      title={tr`Token 构成`}
      label={tr`Token 构成与缓存节省`}
      line={
        <>
          {mix.thinkingSharePercent != null && (
            <span>{tr`思考占输出 ${mix.thinkingSharePercent.toFixed(1)}%`}</span>
          )}
          {Number(mix.cacheSavingsUsd) > 0 && (
            <span title={`$${mix.cacheSavingsUsd}`}>
              {tr`缓存约省 ${dollars(mix.cacheSavingsUsd)}`}
            </span>
          )}
        </>
      }
    >
      <div className="usage-mix">
        <div
          className="usage-mix-bar"
          role="img"
          aria-label={tr`Token 构成：总计 ${numeric(mix.total)}`}
        >
          {kinds
            .filter(({ value }) => value > 0)
            .map(({ key, label, value }) => (
              <span
                key={key}
                data-segment={key}
                style={{ flexGrow: value / whole }}
                title={tr`${label}：${numeric(value)}`}
              />
            ))}
        </div>
        <ul className="usage-mix-legend">
          {kinds.map(({ key, label, value }) => (
            <li key={key}>
              <i data-segment={key} aria-hidden="true" />
              <span>{label}</span>
              <b title={numeric(value)}>{compact(value)}</b>
            </li>
          ))}
        </ul>
        {parts.length > 0 && (
          <table className="usage-parts" aria-label={parted}>
            <tbody>
              {parts.map((one) => (
                <tr key={one.id}>
                  <th scope="row" title={one.label}>
                    {one.label}
                  </th>
                  <td>{one.sharePercent.toFixed(1)}%</td>
                  <td title={numeric(one.requests)}>
                    {tr`${compact(one.requests)} 请求`}
                  </td>
                  <td title={numeric(one.tokens)}>{tr`${compact(one.tokens)} Token`}</td>
                  <td>
                    {tr`思考 ${one.reasoningReported === false ? "—" : compact(one.reasoningTokens)}`}
                  </td>
                  <td title={`$${one.costUsd}`}>
                    {Number(one.costUsd) === 0 &&
                    (one.unpricedRequests ?? 0) > 0 ? (
                      <Unpriced />
                    ) : (
                      dollars(one.costUsd)
                    )}
                  </td>
                </tr>
              ))}
            </tbody>
          </table>
        )}
      </div>
    </UsageFold>
  );
}
