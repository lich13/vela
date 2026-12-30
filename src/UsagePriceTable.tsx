import { sense, tr } from "./i18n";
import { useEffect, useRef, useState, type ReactNode } from "react";
import {
  Ban,
  Copy,
  Equal,
  ListFilter,
  MoreHorizontal,
  Pencil,
  Plus,
  RotateCcw,
} from "lucide-react";
import { openMenu } from "./context-menu";
import { copyText } from "./copy";
import DetailsMenu, { MenuItem, MenuLine } from "./DetailsMenu";
import { useInstance } from "./instance";
import { useCommand } from "./pinned";
import { errorOf } from "./types";
import type { PriceEdit } from "./UsagePriceEditor";
import { extrasOf, perMillion, RATES } from "./usage-price-card";
import { momentText } from "./usage-format";
import {
  clientName,
  compact,
  numeric,
  tokenTotal,
  type PricingSearchPage,
  type PricingView,
  type UnpricedModel,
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

type List = "used" | "all" | "unpriced";

/**
 * What each model costs: those that were used, or all there are prices of; and
 * those that were used with none.
 */
export default function UsagePriceTable({
  view,
  busy,
  unpriced,
  first,
  onEdit,
  onPrice,
  onRestore,
  onExclude,
  onRequests,
  onError,
}: {
  view: PricingView | null;
  busy: boolean;
  /** The models used with no price; null until they are read. */
  unpriced: UnpricedModel[] | null;
  /** The list it opens on, other than those that were used. */
  first?: List;
  onEdit: (edit: PriceEdit) => void;
  /** Gives a model that has none a price, of its own or `as` another. */
  onPrice: (model: string, as?: string) => void;
  /** Goes back to the price the sources have for a model. */
  onRestore: (model: string) => void;
  onExclude: (model: string) => void;
  onRequests?: (model: string) => void;
  onError: (message: string) => void;
}) {
  const { supports } = useInstance();
  const command = useCommand();
  // An older instance does not tell which were used.
  const told = supports("get_unpriced_usage");
  const [picked, setPicked] = useState<List>(first ?? "used");
  const list = !told
    ? "all"
    : // The last of them was priced.
      picked === "unpriced" && unpriced?.length === 0
      ? "used"
      : picked;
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
        ...(list === "all" ? {} : { used: true }),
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
    if (!prices || list === "unpriced") return;
    // Typing is waited for; nothing else is.
    const wait = searched.current === query ? 0 : 200;
    searched.current = query;
    const timer = setTimeout(() => void read(0, 50), wait);
    return () => {
      clearTimeout(timer);
      asked.current++;
    };
  }, [query, list, prices, command]);

  const copy = (text: string) =>
    void copyText(text).catch((e) => onError(errorOf(e).message));
  /** What can be done with a model, whether it has a price or not. */
  const actions = (
    model: string,
    {
      edit,
      other,
      own = false,
    }: { edit: () => void; other?: () => void; own?: boolean },
  ) => (
    <>
      <MenuItem icon={Pencil} disabled={busy || !view} onPick={edit}>
        {tr`编辑价格…`}
      </MenuItem>
      {other && (
        <MenuItem icon={Equal} disabled={busy || !view} onPick={other}>
          {tr`按另一个模型计价…`}
        </MenuItem>
      )}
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
        disabled={busy || !view}
        onPick={() => onExclude(model)}
      >
        {tr`不计价`}
      </MenuItem>
      <MenuLine />
      {onRequests && (
        <MenuItem icon={ListFilter} onPick={() => onRequests(model)}>
          {tr`查看该模型的请求`}
        </MenuItem>
      )}
      <MenuItem icon={Copy} onPick={() => copy(model)}>
        {tr`复制模型 ID`}
      </MenuItem>
    </>
  );
  /** A model's row: its name, or two presses anywhere on it, open its price. */
  const line = (
    model: string,
    title: string,
    edit: () => void,
    items: ReactNode,
    beside: ReactNode,
    cells: ReactNode,
  ) => (
    <tr
      key={model}
      onContextMenu={(e) => openMenu(e, items)}
      onDoubleClick={(e) => {
        if (busy || !view || (e.target as Element).closest("button, details"))
          return;
        // The two presses selected the word under them.
        getSelection()?.removeAllRanges();
        edit();
      }}
    >
      <td title={title}>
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
        {beside}
      </td>
      {cells}
      <td>
        <DetailsMenu
          label={tr`${model} 的操作`}
          summary={<MoreHorizontal size={16} />}
        >
          {items}
        </DetailsMenu>
      </td>
    </tr>
  );
  const row = (row: Row) => {
    const { model, data } = row;
    const as = view?.config.aliases[model];
    const other = row.matchedBy === "user_alias" ? row.matchedModel : null;
    const { long, fast } = extrasOf(data);
    const edit = () =>
      onEdit({ model, card: data, as: other ? as : undefined });
    return line(
      model,
      row.name ? `${row.name} · ${model}` : model,
      edit,
      actions(model, {
        edit,
        other: other
          ? undefined
          : () => onEdit({ model, card: data, as: "" }),
        own: row.source === "fixed" || as !== undefined,
      }),
      <>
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
      </>,
      <>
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
      </>,
    );
  };
  const unpricedRow = ({
    model,
    clients,
    requests,
    tokens,
    lastAt,
  }: UnpricedModel) => {
    const edit = () => onPrice(model);
    return line(
      model,
      model,
      edit,
      actions(model, { edit, other: () => onPrice(model, "") }),
      null,
      <>
        <td>{clients.map(clientName).join(tr`、`)}</td>
        <td className="is-end">{numeric(requests)}</td>
        <td className="is-end" title={numeric(tokenTotal(tokens))}>
          {compact(tokenTotal(tokens))}
        </td>
        <td className="is-end usage-price-from">{momentText(lastAt)}</td>
      </>,
    );
  };
  const wanted = query.trim().toLowerCase();
  const rows = list === "unpriced"
    ? unpriced
        ?.filter(({ model }) => model.toLowerCase().includes(wanted))
        .map(unpricedRow)
    : page?.rows.map(row);
  const columns = list === "unpriced"
    ? [
        [tr`平台${sense}`],
        [tr`请求`, "is-end"],
        [tr`Token`, "is-end"],
        [tr`最近使用`, "is-end"],
      ]
    : [...RATES.map(([rate]) => [heads[rate], "is-end"]), [tr`来源`]];
  const rest = page && list !== "unpriced" ? page.total - page.rows.length : 0;
  return (
    <section className="usage-prices" aria-label={tr`价格`}>
      <div className="usage-prices-head">
        <h2>
          {tr`价格`}
          <small>{tr`美元 / 百万 Token`}</small>
        </h2>
        {told && (
          <div className="segmented" role="group" aria-label={tr`列出的模型`}>
            {(
              [
                ["used", tr`用过的`],
                ["all", tr`全部`],
                // Not one of them is no choice to offer.
                ...(unpriced?.length
                  ? [["unpriced", tr`未定价 ${numeric(unpriced.length)}`]]
                  : []),
              ] as [List, string][]
            ).map(([id, text]) => (
              <button
                key={id}
                type="button"
                aria-pressed={list === id}
                onClick={() => setPicked(id)}
              >
                {text}
              </button>
            ))}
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
      <table
        className="usage-table usage-price-table"
        aria-busy={list === "unpriced" ? !unpriced : loading}
      >
        <thead>
          <tr>
            <th>{tr`模型`}</th>
            {columns.map(([name, side]) => (
              <th key={name} className={side}>
                {name}
              </th>
            ))}
            <th aria-label={tr`操作`} />
          </tr>
        </thead>
        <tbody>
          {rows ??
            Array.from({ length: 8 }, (_, i) => (
              <tr key={i} aria-hidden="true">
                {Array.from({ length: columns.length + 2 }, (_, i) => (
                  <td key={i}>
                    <span className="skeleton" />
                  </td>
                ))}
              </tr>
            ))}
        </tbody>
      </table>
      {rows?.length === 0 && (
        <p className="usage-empty">
          {query
            ? tr`没有名称含“${query}”的模型`
            : list === "all"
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
