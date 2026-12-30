import { tr } from "./i18n";
import { useEffect, useRef, useState } from "react";
import { Ban, MoreHorizontal, Pencil, Plus, RotateCcw } from "lucide-react";
import DetailsMenu, { MenuItem } from "./DetailsMenu";
import { useInstance } from "./instance";
import { useCommand } from "./pinned";
import { errorOf } from "./types";
import type { PriceEdit } from "./UsagePriceEditor";
import { extrasOf, perMillion, RATES } from "./usage-price-card";
import {
  numeric,
  type PricingSearchPage,
  type PricingView,
} from "./usage-types";
import UsageSearch from "./UsageSearch";

type Row = PricingSearchPage["rows"][number];

const heads: Record<(typeof RATES)[number][0], string> = {
  input_cost_per_token: tr`输入`,
  output_cost_per_token: tr`输出`,
  cache_read_input_token_cost: tr`缓存读取`,
  cache_creation_input_token_cost: tr`写入 5 分钟`,
  cache_creation_input_token_cost_above_1hr: tr`写入 1 小时`,
};
const sources: Record<string, string> = {
  fixed: tr`自定义`,
  sub2api: "Sub2API",
  sub2api_builtin: tr`内置`,
};

/** What each model costs: those that were used, or all there are prices of. */
export default function UsagePriceTable({
  view,
  busy,
  onEdit,
  onRestore,
  onExclude,
  onError,
}: {
  view: PricingView | null;
  busy: boolean;
  onEdit: (edit: PriceEdit) => void;
  /** Goes back to the price the sources have for a model. */
  onRestore: (model: string) => void;
  onExclude: (model: string) => void;
  onError: (message: string) => void;
}) {
  const { supports } = useInstance();
  const command = useCommand();
  // An older instance does not tell which were used.
  const told = supports("get_unpriced_usage");
  const [all, setAll] = useState(!told);
  const [query, setQuery] = useState("");
  const [page, setPage] = useState<PricingSearchPage | null>(null);
  const [loading, setLoading] = useState(false);
  const asked = useRef(0);
  const read = async (offset: number, limit: number) => {
    const id = ++asked.current;
    setLoading(true);
    try {
      const found = await command("search_pricing", {
        query,
        offset,
        limit,
        ...(all ? {} : { used: true }),
      });
      if (id !== asked.current) return;
      setPage((now) => ({
        rows: offset && now ? [...now.rows, ...found.rows] : found.rows,
        total: found.total,
      }));
    } catch (e) {
      if (id === asked.current) onError(errorOf(e).message);
    } finally {
      if (id === asked.current) setLoading(false);
    }
  };
  const prices = view && [
    view.revision,
    view.version,
    view.updatedAt,
    view.modelsDev?.version,
  ].join();
  const searched = useRef(query);
  useEffect(() => {
    if (!prices) return;
    // Typing is waited for; nothing else is.
    const wait = searched.current === query ? 0 : 200;
    searched.current = query;
    const timer = setTimeout(() => void read(0, 50), wait);
    return () => {
      clearTimeout(timer);
      asked.current++;
    };
  }, [query, all, prices, command]);

  const row = (row: Row) => {
    const { model, data } = row;
    const as = view?.config.aliases[model];
    const other = row.matchedBy === "user_alias" ? row.matchedModel : null;
    const { long, fast } = extrasOf(data);
    const own = row.source === "fixed" || as !== undefined;
    const edit = () =>
      onEdit({ model, card: data, as: other ? as : undefined });
    return (
      <tr key={model}>
        <td title={row.name ? `${row.name} · ${model}` : model}>
          <button
            type="button"
            className="usage-model-button"
            disabled={busy || !view}
            onClick={(e) => {
              e.currentTarget.focus();
              edit();
            }}
          >
            {model}
          </button>
          {other && <span className="tag">{tr`按 ${other} 计价`}</span>}
          {long && (
            <span className="tag" title={long} aria-label={long}>
              {tr`长上下文`}
            </span>
          )}
          {fast && (
            <span className="tag" title={fast} aria-label={fast}>
              fast
            </span>
          )}
        </td>
        {RATES.map(([rate]) => (
          <td key={rate} className="is-end">
            {perMillion(data[rate])}
          </td>
        ))}
        <td
          className="usage-price-from"
          title={
            row.matchedModel === model
              ? undefined
              : tr`按 ${row.matchedModel} 的价格`
          }
        >
          {sources[row.source] ?? row.source}
        </td>
        <td>
          <DetailsMenu
            label={tr`${model} 的操作`}
            summary={<MoreHorizontal size={16} />}
          >
            <MenuItem icon={Pencil} disabled={busy} onPick={edit}>
              {tr`编辑价格…`}
            </MenuItem>
            {own && (
              <MenuItem
                icon={RotateCcw}
                disabled={busy}
                onPick={() => onRestore(model)}
              >
                {tr`恢复自动价格`}
              </MenuItem>
            )}
            <MenuItem
              icon={Ban}
              disabled={busy}
              onPick={() => onExclude(model)}
            >
              {tr`不计价`}
            </MenuItem>
          </DetailsMenu>
        </td>
      </tr>
    );
  };
  const rest = page ? page.total - page.rows.length : 0;
  return (
    <section className="usage-prices" aria-label={tr`价格`}>
      <div className="usage-prices-head">
        <h2>
          {tr`价格`}
          <small>{tr`美元 / 百万 Token`}</small>
        </h2>
        {told && (
          <div className="segmented" role="group" aria-label={tr`列出的模型`}>
            <button
              type="button"
              aria-pressed={!all}
              onClick={() => setAll(false)}
            >
              {tr`用过的`}
            </button>
            <button
              type="button"
              aria-pressed={all}
              onClick={() => setAll(true)}
            >
              {tr`全部`}
            </button>
          </div>
        )}
        <UsageSearch
          label={tr`搜索价格模型`}
          placeholder={tr`搜索模型`}
          onSearch={setQuery}
        />
        <button
          type="button"
          className="secondary"
          disabled={busy || !view}
          onClick={(e) => {
            e.currentTarget.focus();
            onEdit({ model: "", card: {} });
          }}
        >
          <Plus size={15} />
          {tr`添加价格`}
        </button>
      </div>
      <table className="usage-table usage-price-table" aria-busy={loading}>
        <thead>
          <tr>
            <th>{tr`模型`}</th>
            {RATES.map(([rate]) => (
              <th key={rate} className="is-end">
                {heads[rate]}
              </th>
            ))}
            <th>{tr`来源`}</th>
            <th aria-label={tr`操作`} />
          </tr>
        </thead>
        <tbody>
          {page
            ? page.rows.map(row)
            : Array.from({ length: 8 }, (_, i) => (
                <tr key={i} aria-hidden="true">
                  {Array.from({ length: 8 }, (_, i) => (
                    <td key={i}>
                      <span className="skeleton" />
                    </td>
                  ))}
                </tr>
              ))}
        </tbody>
      </table>
      {page?.total === 0 && (
        <p className="usage-empty">
          {query
            ? tr`没有名称含“${query}”的模型`
            : all
              ? tr`没有价格，请先更新`
              : tr`用过的模型都没有价格`}
        </p>
      )}
      {page && rest > 0 && (
        <button
          type="button"
          className="usage-load-more"
          disabled={loading}
          onClick={() => void read(page.rows.length, 100)}
        >
          {tr`显示更多（${numeric(rest)}）`}
        </button>
      )}
    </section>
  );
}
