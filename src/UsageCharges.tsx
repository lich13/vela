import { tr } from "./i18n";
import { chargesOf, rateText } from "./usage-charges";
import { missingReason } from "./usage-format";
import {
  onSubscription,
  priceableModel,
  unpriced,
  unpricedReason,
} from "./usage-log-columns";
import { Unpriced } from "./UsageUnpriced";
import { money, numeric, tokenTotal, type Attempt } from "./usage-types";

/** What a request used, times what each costs, is what it came to. */
export default function UsageCharges({
  a,
  source,
}: {
  a: Attempt;
  source: string;
}) {
  const charges = chargesOf(a);
  const reported = a.price?.basis?.upstream_cost_usd;
  const multiplier = a.price?.multiplier;
  const mark = onSubscription(a)
    ? tr`订阅`
    : reported != null
      ? tr`上游报价`
      : null;
  if (!a.price && !unpriced(a) && !tokenTotal(a.tokens))
    return <p className="muted">{tr`没有可计费的用量`}</p>;
  return (
    <>
      <table className="usage-charges" aria-label={tr`费用明细`}>
        <thead>
          <tr>
            <th>{tr`项目`}</th>
            <th>{tr`用量`}</th>
            <th>{tr`单价`}</th>
            <th>{tr`金额`}</th>
          </tr>
        </thead>
        <tbody>
          {charges.map((c) => (
            <tr key={c.id} className={c.within ? "is-within" : undefined}>
              <th scope="row">
                {c.name}
                {c.band && <small>{c.band}</small>}
              </th>
              <td
                title={
                  c.count === "—" && c.field
                    ? missingReason(a, c.field, source)
                    : undefined
                }
              >
                {c.count}
              </td>
              <td>{c.free ? tr`未计价` : c.rate}</td>
              <td>{c.cost !== null && rateText(c.cost)}</td>
            </tr>
          ))}
          {multiplier && Number(multiplier) !== 1 && (
            <tr>
              <th scope="row">{tr`倍率`}</th>
              <td />
              <td>× {multiplier}</td>
              <td />
            </tr>
          )}
        </tbody>
        <tfoot>
          <tr>
            <th scope="row">
              {tr`合计`}
              {mark && <span className="tag">{mark}</span>}
            </th>
            <td>{numeric(tokenTotal(a.tokens))}</td>
            <td />
            <td title={a.price ? `$${a.price.cost}` : undefined}>
              {a.price ? (
                money(a.price.cost)
              ) : unpriced(a) ? (
                <Unpriced model={priceableModel(a) ?? undefined} />
              ) : (
                "—"
              )}
            </td>
          </tr>
        </tfoot>
      </table>
      {unpriced(a) && <p className="muted">{unpricedReason(a)}</p>}
    </>
  );
}
