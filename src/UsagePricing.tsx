import { tr } from "./i18n";
import "./styles/usage-forms.css";
import { subscriptions } from "./subscriptions";
import { useEffect, useMemo, useRef, useState } from "react";
import {
  Download,
  FolderOpen,
  MoreHorizontal,
  Plus,
  RefreshCw,
  Trash2,
  Upload,
  X,
} from "lucide-react";
import { command } from "./bridge";
import { useDirtyReport } from "./draft-report";
import { useInstance } from "./instance";
import { errorOf } from "./types";
import { useCommand } from "./pinned";
import { useTransientError } from "./transient-error";
import { confirmAction } from "./confirmation";
import ProviderPriceMappings from "./ProviderPriceMappings";
import UsageCostCalculator from "./UsageCostCalculator";
import { Drawer } from "./Drawer";
import UsageSearch from "./UsageSearch";
import DetailsMenu, { MenuItem } from "./DetailsMenu";
import { changeUsageSettings } from "./usage-settings";
import type {
  ModelsDevState,
  PriceComparison,
  PricingConfig,
  PricingView,
  PricingSearchPage,
  UsageFilter,
} from "./usage-types";
const fields = [
  ["input_cost_per_token", tr`输入`],
  ["output_cost_per_token", tr`输出`],
  ["cache_read_input_token_cost", tr`缓存读取`],
  ["cache_creation_input_token_cost", tr`缓存写入`],
];
function shiftDecimal(raw: unknown, shift: number): string | null {
  if (raw == null) return null;
  const text = String(raw).trim();
  if (!text) return null;
  const match = /^(\d+)(?:\.(\d+))?(?:[eE]([+-]?\d+))?$/.exec(text);
  if (!match) return null;
  const [, intPart, fracPart = "", expStr] = match;
  const digits = (intPart + fracPart).replace(/^0+/, "");
  if (!digits) return "0";
  const exp = (expStr ? Number(expStr) : 0) - fracPart.length + shift;
  if (!Number.isSafeInteger(exp)) return null;
  if (exp >= 0) return digits + "0".repeat(exp);
  const pos = digits.length + exp;
  if (pos > 0) {
    const frac = digits.slice(pos).replace(/0+$/, "");
    return frac ? `${digits.slice(0, pos)}.${frac}` : digits.slice(0, pos);
  }
  const frac = ("0".repeat(-pos) + digits).replace(/0+$/, "");
  return frac ? `0.${frac}` : "0";
}
function millions(v: unknown) {
  if (v == null) return "—";
  const shifted = shiftDecimal(v, 6);
  if (shifted == null)
    return (Number(v) * 1e6).toLocaleString("zh-CN", {
      maximumFractionDigits: 8,
    });
  const [whole, frac] = shifted.split(".");
  const grouped = whole.replace(/\B(?=(\d{3})+(?!\d))/g, ",");
  return frac ? `${grouped}.${frac.slice(0, 8)}` : grouped;
}
/** What a drawer is told of prices that are no longer the ones it opened on. */
const changedElsewhere = {
  code: "CONFLICT",
  message: tr`价格已在别处修改，你的输入已保留；再次保存会写到最新的价格上`,
};
/**
 * The prices a drawer's changes are made to: the ones it opened on, so that
 * what was changed elsewhere since is refused instead of written over unseen.
 * Once `tell` has told of that, they are made to the prices as they are now.
 */
function useBaseline(view: PricingView, fail: (message: string) => void) {
  const [opened] = useState(view);
  const [told, setTold] = useState(false);
  return {
    baseline: told ? view : opened,
    tell: (e: unknown) => {
      if (e === changedElsewhere) setTold(true);
      fail(errorOf(e).message);
    },
  };
}
export default function Pricing({
  onDirtyChange,
  filter = {},
}: {
  onDirtyChange?: (dirty: boolean) => void;
  filter?: UsageFilter;
}) {
  const [view, setView] = useState<PricingView | null>(null),
    [catalog, setCatalog] = useState<ModelsDevState | null>(null),
    [comparison, setComparison] = useState<string | null>(null),
    [search, setSearch] = useState(""),
    [editor, setEditor] = useState<string | null>(null),
    [sync, setSync] = useState(false),
    [mapping, setMapping] = useState(false),
    [billing, setBilling] = useState(false),
    [calculator, setCalculator] = useState(false),
    [error, setError] = useTransientError(),
    // Without the prices the page has nothing to show, so a failed read
    // stays until one succeeds.
    [readError, setReadError] = useState(""),
    [busy, setBusy] = useState(false),
    [page, setPage] = useState<PricingSearchPage>({ rows: [], total: 0 }),
    [loading, setLoading] = useState(false);
  const { remote } = useInstance();
  const command = useCommand();
  const priceFile = useRef<HTMLInputElement>(null);
  const searchGeneration = useRef(0);
  useEffect(() => {
    let disposed = false;
    const events = subscriptions((e) => setError(errorOf(e).message));
    const read = () => {
      void command("get_models_dev")
        .then((v) => !disposed && setCatalog(v))
        .catch((e) => !disposed && setError(errorOf(e).message));
      void command("get_pricing")
        .then((s) => {
          if (!disposed) {
            setView(s);
            setReadError("");
          }
        })
        .catch((e) => !disposed && setReadError(errorOf(e).message));
    };
    read();
    events.watch("pricing-state", read);
    return () => {
      disposed = true;
      events.dispose();
    };
  }, []);
  const prevSearch = useRef(search);
  const viewRevision = view?.revision;
  const viewVersion = view?.version;
  const viewUpdatedAt = view?.updatedAt;
  useEffect(() => {
    if (!viewRevision) return;
    const searchChanged = prevSearch.current !== search;
    prevSearch.current = search;
    const generation = ++searchGeneration.current;
    const runSearch = () => {
      setLoading(true);
      void command("search_pricing", { query: search, offset: 0, limit: 50 })
        .then((result) => {
          if (generation === searchGeneration.current) setPage(result);
        })
        .catch((e) => {
          if (generation === searchGeneration.current)
            setError(errorOf(e).message);
        })
        .finally(() => {
          if (generation === searchGeneration.current) setLoading(false);
        });
    };
    if (!searchChanged) {
      runSearch();
      return () => {
        searchGeneration.current++;
      };
    }
    const timer = window.setTimeout(runSearch, 200);
    return () => {
      window.clearTimeout(timer);
      searchGeneration.current++;
    };
  }, [search, viewRevision, viewVersion, viewUpdatedAt, catalog?.version]);
  const loadMore = async () => {
    const generation = searchGeneration.current;
    setLoading(true);
    try {
      const next = await command("search_pricing", {
        query: search,
        offset: page.rows.length,
        limit: 100,
      });
      if (generation === searchGeneration.current)
        setPage((current) => ({
          rows: [...current.rows, ...next.rows],
          total: next.total,
        }));
    } catch (e) {
      if (generation === searchGeneration.current) setError(errorOf(e).message);
    } finally {
      if (generation === searchGeneration.current) setLoading(false);
    }
  };
  useDirtyReport(
    editor !== null || sync || mapping || billing || calculator,
    onDirtyChange,
  );
  const save = async (
    config: PricingConfig,
    expectedRevision: string | undefined = view?.revision,
  ) => {
    if (!expectedRevision) return;
    setBusy(true);
    setError("");
    try {
      setView(await command("configure_pricing", { config, expectedRevision }));
    } catch (e) {
      const message = errorOf(e).message;
      setError(message);
      let now: PricingView;
      try {
        now = await command("get_pricing");
      } catch (reloadError) {
        setError(tr`${message}（重新读取价格失败：${errorOf(reloadError).message}）`);
        throw e;
      }
      setView(now);
      throw now.revision === expectedRevision ? e : changedElsewhere;
    } finally {
      setBusy(false);
    }
  };
  const action = async (
    name: "update_pricing" | "reload_pricing" | "open_pricing_directory",
  ) => {
    setBusy(true);
    setError("");
    try {
      const result = await command(name);
      if (result?.models) setView(result);
    } catch (e) {
      setError(errorOf(e).message);
    } finally {
      setBusy(false);
    }
  };
  const importFile = async (file: File | undefined) => {
    if (!file || !view) return;
    if (file.size > 8 * 1024 * 1024) {
      setError(tr`价格文件超过 8 MB`);
      return;
    }
    try {
      const data: unknown = JSON.parse(await file.text());
      if (!data || typeof data !== "object" || Array.isArray(data))
        throw new Error(tr`请选择模型价格 JSON 对象`);
      await save({
        ...view.config,
        fixed: { ...view.config.fixed, ...(data as PricingConfig["fixed"]) },
      });
    } catch (e) {
      setError(errorOf(e).message);
    }
  };
  return (
    <section className="usage-pricing">
      <div className="usage-pricing-toolbar">
        <UsageSearch
          label={tr`搜索价格模型`}
          placeholder={tr`搜索模型`}
          onSearch={setSearch}
        />
        <button
          className="secondary compact"
          disabled={busy}
          onClick={(e) => {
            e.currentTarget.focus();
            setEditor("");
          }}
        >
          <Plus size={15} />
          {tr`添加`}
        </button>
        <button
          className="secondary compact"
          onClick={(e) => {
            e.currentTarget.focus();
            setSync(true);
          }}
        >
          {tr`自动同步`}
        </button>
        <button
          className="secondary compact"
          onClick={(e) => {
            e.currentTarget.focus();
            setBilling(true);
          }}
        >
          {tr`计费设置`}
        </button>
        <button
          className="secondary compact"
          onClick={() => void action("update_pricing")}
          disabled={busy}
        >
          <Download size={14} />
          {tr`立即更新`}
        </button>
        <button
          className="secondary compact"
          onClick={(e) => {
            e.currentTarget.focus();
            setCalculator(true);
          }}
        >
          {tr`倍率换算`}
        </button>
        <input
          ref={priceFile}
          hidden
          aria-label={tr`导入价格 JSON`}
          type="file"
          accept="application/json,.json"
          onChange={(e) => {
            void importFile(e.target.files?.[0]);
            e.target.value = "";
          }}
        />
        <DetailsMenu
          label={tr`定价高级操作`}
          summary={<MoreHorizontal size={16} aria-hidden="true" />}
        >
          <MenuItem icon={Upload} onPick={() => priceFile.current?.click()}>
            {tr`导入`}
          </MenuItem>
          {/* The directory of a server cannot be opened on this machine. */}
          {!remote && (
            <MenuItem
              icon={FolderOpen}
              onPick={() => void action("open_pricing_directory")}
            >
              {tr`打开定价目录`}
            </MenuItem>
          )}
          <MenuItem
            icon={RefreshCw}
            onPick={() => void action("reload_pricing")}
          >
            {tr`重新载入`}
          </MenuItem>
        </DetailsMenu>
      </div>
      <div className="usage-pricing-toolbar">
        <button
          className="secondary compact"
          disabled={busy}
          onClick={async () => {
            setBusy(true);
            setError("");
            try {
              setCatalog(await command("update_models_dev"));
            } catch (e) {
              setError(errorOf(e).message);
            } finally {
              setBusy(false);
            }
          }}
        >
          <RefreshCw size={14} />
          {tr`刷新 models.dev`}
        </button>
        <span className="muted">
          {catalog?.updatedAt
            ? tr`models.dev · ${new Date(catalog.updatedAt).toLocaleString("zh-CN")} · ${catalog.models.toLocaleString()} 个模型`
            : tr`models.dev · 尚无缓存`}
        </span>
      </div>
      {catalog?.error && (
        <p role="alert" className="form-error">
          {catalog.error}
        </p>
      )}
      {(error || (view ? "" : readError) || view?.error) && (
        <p role="alert" className="form-error">
          {error || (view ? "" : readError) || view?.error}
        </p>
      )}
      <table className="usage-table usage-price-table">
        <thead>
          <tr>
            <th>{tr`模型`}</th>
            {fields.map(([k, n]) => (
              <th key={k} className="is-end">{tr`${n} / 百万`}</th>
            ))}
            <th>{tr`来源`}</th>
            <th />
          </tr>
        </thead>
        <tbody>
          {page.rows.map((row) => {
            const id = row.model,
              p = row.data;
            return (
              <tr key={id}>
                <td>
                  <button
                    className="usage-model-button"
                    disabled={busy || !view}
                    title={row.name ? `${id} · ${row.name}` : id}
                    onClick={(e) => {
                      e.currentTarget.focus();
                      setEditor(id);
                    }}
                  >
                    {id}
                  </button>
                </td>
                {fields.map(([k]) => (
                  <td key={k} className="is-end">{millions(p[k])}</td>
                ))}
                <td
                  title={
                    row.matchedBy === "exact"
                      ? row.matchedModel
                      : `${row.matchedModel} · ${{ known_alias: tr`已知别名`, user_alias: tr`自定义映射`, normalized: tr`名称匹配`, pinned: tr`指定来源` }[row.matchedBy] ?? tr`来源匹配`}`
                  }
                >
                  {{
                    fixed: tr`固定`,
                    sub2api: "Sub2API",
                    sub2api_builtin: tr`Sub2API 内置`,
                    "models.dev": "models.dev",
                  }[row.source] ?? row.source}
                </td>
                <td>
                  <button
                    className="text-button"
                    disabled={busy}
                    aria-label={tr`核对价格 ${id}`}
                    onClick={() => setComparison(id)}
                  >
                    {tr`核对`}
                  </button>
                  <button
                    className="icon-button"
                    disabled={busy || !view}
                    aria-label={tr`删除价格 ${id}`}
                    onClick={() =>
                      void confirmAction(tr`删除 ${id} 的价格？`, tr`删除`).then(
                        (ok) => {
                        if (ok && view) {
                          const config = structuredClone(view.config);
                          delete config.fixed[id];
                          config.excluded = [
                            ...new Set([...config.excluded, id]),
                          ];
                          void save(config).catch(() => {});
                        }
                      })
                    }
                  >
                    <Trash2 size={14} />
                  </button>
                </td>
              </tr>
            );
          })}
        </tbody>
      </table>
      {page.total > page.rows.length && (
        <button
          className="usage-load-more"
          disabled={loading}
          onClick={() => void loadMore()}
        >
          {tr`显示更多（${page.total - page.rows.length}）`}
        </button>
      )}
      <details className="usage-price-source">
        <summary>{view?.source ?? tr`价格来源`}</summary>
        <dl className="detail-grid">
          <dt>{tr`最后检查`}</dt>
          <dd>
            {view?.checkedAt
              ? new Date(view.checkedAt).toLocaleString()
              : tr`尚未检查`}
          </dd>
          <dt>{tr`价格更新`}</dt>
          <dd>
            {view?.updatedAt ? new Date(view.updatedAt).toLocaleString() : "—"}
          </dd>
          <dt>SHA-256</dt>
          <dd>{view?.version}</dd>
        </dl>
      </details>
      {editor !== null && view && (
        <PriceEditor
          key={editor}
          model={editor}
          view={view}
          data={
            page.rows.find((row) => row.model === editor)?.data ??
            view.models[editor] ??
            {}
          }
          busy={busy}
          save={save}
          onClose={() => setEditor(null)}
        />
      )}
      {calculator && (
        <UsageCostCalculator
          filter={filter}
          close={() => setCalculator(false)}
        />
      )}
      {comparison && (
        <PriceReference
          model={comparison}
          onClose={() => setComparison(null)}
        />
      )}
      {billing && (
        <BillingSettings
          onClose={() => setBilling(false)}
          onMappings={() => setMapping(true)}
        />
      )}
      {mapping && view && (
        <ProviderPriceMappings
          view={view}
          busy={busy}
          save={save}
          close={() => setMapping(false)}
        />
      )}
      {sync && view && (
        <SyncPrices
          view={view}
          busy={busy}
          save={save}
          update={() => action("update_pricing")}
          onClose={() => setSync(false)}
        />
      )}
    </section>
  );
}
function PriceReference({
  model,
  onClose,
}: {
  model: string;
  onClose: () => void;
}) {
  const [context, setContext] = useState("0"),
    [view, setView] = useState<PriceComparison | null>(null),
    [error, setError] = useTransientError();
  useEffect(() => {
    let active = true;
    const count = Number(context);
    if (!Number.isSafeInteger(count) || count < 0) {
      setError(tr`请输入有效上下文 token 数`);
      return;
    }
    void command("compare_model_prices", { model, context: count })
      .then((v) => {
        if (active) {
          setView(v);
          setError("");
        }
      })
      .catch((e) => active && setError(errorOf(e).message));
    return () => {
      active = false;
    };
  }, [model, context]);
  const labels: Record<string, string> = {
      input: tr`输入`,
      output: tr`输出`,
      cache_read: tr`缓存读`,
      cache_write: tr`缓存写`,
    },
    levels: Record<string, string> = {
      equal: tr`一致`,
      close: tr`低于 25%`,
      deviation: tr`偏差`,
      severe: tr`严重`,
      zero_conflict: tr`零价冲突`,
    };
  return (
    <Drawer title={tr`价格核对 · 当前参考`} onClose={onClose}>
      <p>{model}</p>
      <label className="usage-field">
        {tr`完整输入 token`}
        <input
          type="number"
          min="0"
          value={context}
          onChange={(e) => setContext(e.target.value)}
        />
      </label>
      {error && (
        <p role="alert" className="form-error">
          {error}
        </p>
      )}
      {view?.reason && <p>{view.reason}</p>}
      {view?.referenceAt && (
        <p className="muted">
          {tr`目录更新：${new Date(view.referenceAt).toLocaleString("zh-CN")}`}
        </p>
      )}
      <table className="usage-table">
        <thead>
          <tr>
            <th>{tr`项目`}</th>
            <th className="is-end">{tr`当前价格 / 百万`}</th>
            <th className="is-end">{tr`models.dev / 百万`}</th>
            <th>{tr`偏差`}</th>
          </tr>
        </thead>
        <tbody>
          {view?.fields.map((f) => (
            <tr key={f.field}>
              <td>{labels[f.field]}</td>
              <td className="is-end">{millions(f.weiShaw)}</td>
              <td className="is-end">{millions(f.modelsDev)}</td>
              <td>
                {levels[f.level]}
                {f.deviationPercent != null && f.level !== "equal"
                  ? ` · ${Number(f.deviationPercent).toLocaleString("zh-CN", { maximumFractionDigits: 2 })}%`
                  : ""}
              </td>
            </tr>
          ))}
        </tbody>
      </table>
    </Drawer>
  );
}
function PriceEditor({
  model,
  view,
  data,
  busy,
  save,
  onClose,
}: {
  model: string;
  view: PricingView;
  data: Record<string, unknown>;
  busy: boolean;
  save: (config: PricingConfig, revision: string) => Promise<void>;
  onClose: () => void;
}) {
  const [initialValues] = useState(() =>
    Object.fromEntries(
      fields.map(([k]) => [k, shiftDecimal(data[k], 6) ?? ""]),
    ),
  );
  const [initialAdvanced] = useState(() => JSON.stringify(data, null, 2));
  const [name, setName] = useState(model),
    [values, setValues] = useState(initialValues),
    [advanced, setAdvanced] = useState(initialAdvanced),
    [error, setError] = useTransientError();
  const { baseline, tell } = useBaseline(view, setError);
  const dirty =
    name !== model ||
    advanced !== initialAdvanced ||
    fields.some(([k]) => values[k] !== initialValues[k]);
  const close = async () => {
    if (busy) return;
    if (dirty && !(await confirmAction(tr`放弃未保存的价格修改？`))) return;
    onClose();
  };
  const submit = async (e: React.FormEvent) => {
    e.preventDefault();
    try {
      const id = name.trim();
      if (!id) throw new Error(tr`请输入模型 ID`);
      const p = JSON.parse(advanced) as Record<string, unknown>;
      if (!p || typeof p !== "object" || Array.isArray(p))
        throw new Error(tr`高级价格必须为 JSON 对象`);
      for (const [k] of fields) {
        if (values[k] === "") {
          delete p[k];
          continue;
        }
        if (!/^\d+(\.\d+)?$/.test(values[k]))
          throw new Error(tr`单价必须为非负数`);
        const [whole, fraction = ""] = values[k].split(".");
        const digits = whole.padStart(7, "0");
        p[k] = digits.slice(0, -6) + "." + digits.slice(-6) + fraction;
      }
      const { config, revision } = baseline;
      await save(
        {
          ...config,
          fixed: { ...config.fixed, [id]: p },
          excluded: config.excluded.filter((v) => v !== id),
        },
        revision,
      );
      onClose();
    } catch (e) {
      tell(e);
    }
  };
  return (
    <Drawer title={model ? tr`编辑价格` : tr`添加价格`} onClose={() => void close()}>
      <form onSubmit={(e) => void submit(e)}>
        <label className="usage-field">
          {tr`模型 ID`}
          <input
            required
            value={name}
            disabled={!!model}
            onChange={(e) => setName(e.target.value)}
          />
        </label>
        <div className="usage-price-fields">
          {fields.map(([k, n]) => (
            <label className="usage-field" key={k}>
              {tr`${n} · USD / 百万 Token`}
              <input
                inputMode="decimal"
                value={values[k]}
                onChange={(e) => setValues({ ...values, [k]: e.target.value })}
                placeholder={tr`未定价`}
              />
            </label>
          ))}
        </div>
        <details>
          <summary>{tr`分层、缓存时长与媒体价格`}</summary>
          <textarea
            aria-label={tr`高级价格 JSON`}
            className="usage-json"
            value={advanced}
            onChange={(e) => setAdvanced(e.target.value)}
            spellCheck={false}
          />
        </details>
        {error && (
          <p className="form-error" role="alert">
            {error}
          </p>
        )}
        <div className="form-actions">
          {model && (
            <button
              type="button"
              className="secondary"
              disabled={busy}
              onClick={async () => {
                try {
                  const c = structuredClone(baseline.config);
                  delete c.fixed[model];
                  c.excluded = c.excluded.filter((m) => m !== model);
                  await save(c, baseline.revision);
                  onClose();
                } catch (e) {
                  tell(e);
                }
              }}
            >
              {tr`恢复自动价格`}
            </button>
          )}
          <button
            type="button"
            className="secondary"
            disabled={busy}
            onClick={() => void close()}
          >
            {tr`取消`}
          </button>
          <button className="primary" disabled={busy}>
            {tr`保存`}
          </button>
        </div>
      </form>
    </Drawer>
  );
}
function SyncPrices({
  view,
  busy,
  save,
  update,
  onClose,
}: {
  view: PricingView;
  busy: boolean;
  save: (config: PricingConfig, revision: string) => Promise<void>;
  update: () => Promise<void>;
  onClose: () => void;
}) {
  const [draft, setDraft] = useState(() => structuredClone(view.config)),
    [original] = useState(() => JSON.stringify(view.config)),
    [search, setSearch] = useState(""),
    [shown, setShown] = useState(100),
    [error, setError] = useTransientError();
  const { baseline, tell } = useBaseline(view, setError);
  const close = async () => {
    if (busy) return;
    if (
      JSON.stringify(draft) !== original &&
      !(await confirmAction(tr`放弃未保存的同步设置？`))
    )
      return;
    onClose();
  };
  const allModelIds = useMemo(() => Object.keys(view.models).sort(), [view.models]);
  const ids = useMemo(() => {
    const q = search.toLowerCase();
    return q ? allModelIds.filter((id) => id.toLowerCase().includes(q)) : allModelIds;
  }, [allModelIds, search]);
  const idSet = useMemo(() => new Set(ids), [ids]);
  const excludedSet = useMemo(() => new Set(draft.excluded), [draft.excluded]);
  const selected = useMemo(
    () => new Set(draft.selected ?? allModelIds),
    [draft.selected, allModelIds],
  );
  const toggle = (id: string, yes: boolean) => {
    const next = new Set(selected);
    if (yes) next.add(id);
    else next.delete(id);
    setDraft({
      ...draft,
      selected: [...next],
      excluded: draft.excluded.filter((m) => m !== id),
    });
  };
  return (
    <Drawer title={tr`价格自动同步`} onClose={() => void close()}>
      <div className="group">
        <label className="group-row">
          <span className="row-copy">{tr`自动更新`}</span>
          <input
            type="checkbox"
            checked={draft.autoUpdate}
            onChange={(e) =>
              setDraft({ ...draft, autoUpdate: e.target.checked })
            }
          />
        </label>
      </div>
      <UsageSearch
        label={tr`搜索同步模型`}
        placeholder={tr`搜索模型`}
        onSearch={(text) => {
          setSearch(text);
          setShown(100);
        }}
      />
      <div className="usage-actions">
        <button
          className="secondary compact"
          onClick={() =>
            setDraft({
              ...draft,
              selected: [...new Set([...selected, ...ids])],
              excluded: draft.excluded.filter((id) => !idSet.has(id)),
            })
          }
        >
          {tr`全选结果`}
        </button>
        <button
          className="secondary compact"
          onClick={() =>
            setDraft({
              ...draft,
              selected: [...selected].filter((id) => !idSet.has(id)),
            })
          }
        >
          {tr`清空结果`}
        </button>
        <button
          className="secondary compact"
          onClick={() => setDraft({ ...draft, selected: null, excluded: [] })}
        >
          {tr`全部模型`}
        </button>
      </div>
      <div className="usage-price-picker">
        {ids.slice(0, shown).map((id) => (
          <label key={id}>
            <input
              type="checkbox"
              checked={selected.has(id) && !excludedSet.has(id)}
              onChange={(e) => toggle(id, e.target.checked)}
            />
            <span>{id}</span>
            <button
              className="icon-button"
              title={tr`排除自动同步`}
              aria-label={tr`排除 ${id}`}
              onClick={() =>
                setDraft({
                  ...draft,
                  excluded: [...new Set([...draft.excluded, id])],
                })
              }
            >
              <X size={13} />
            </button>
          </label>
        ))}
        {ids.length > shown && (
          <button
            className="usage-load-more"
            onClick={() => setShown((count) => count + 100)}
          >
            {tr`显示更多（${ids.length - shown}）`}
          </button>
        )}
      </div>
      {error && (
        <p className="form-error" role="alert">
          {error}
        </p>
      )}
      <div className="form-actions">
        <button
          className="secondary"
          disabled={busy}
          onClick={() => void update()}
        >
          {tr`立即更新`}
        </button>
        <button
          disabled={busy}
          className="primary"
          onClick={async () => {
            try {
              const { autoUpdate, selected, excluded } = draft;
              await save(
                { ...baseline.config, autoUpdate, selected, excluded },
                baseline.revision,
              );
              onClose();
            } catch (e) {
              tell(e);
            }
          }}
        >
          {tr`保存`}
        </button>
      </div>
    </Drawer>
  );
}

function BillingSettings({
  onClose,
  onMappings,
}: {
  onClose: () => void;
  onMappings: () => void;
}) {
  const [draft, setDraft] = useState<{
      pricingModel: "request" | "response";
      multiplier: string;
    } | null>(null),
    [error, setError] = useTransientError(),
    // The form has nothing to edit without the settings, so this one stays.
    [readError, setReadError] = useState(""),
    [busy, setBusy] = useState(false);
  const [original, setOriginal] = useState("");
  useEffect(() => {
    let disposed = false;
    void command("get_usage_state")
      .then((s) => {
        if (!disposed) {
          const d = {
            pricingModel: s.settings.pricingModel,
            multiplier: s.settings.multiplier,
          };
          setDraft(d);
          setOriginal(JSON.stringify(d));
        }
      })
      .catch((e) => !disposed && setReadError(errorOf(e).message));
    return () => {
      disposed = true;
    };
  }, []);
  const close = async () => {
    if (
      !busy &&
      (!draft ||
        JSON.stringify(draft) === original ||
        (await confirmAction(tr`放弃未保存的计费设置？`)))
    )
      onClose();
  };
  return (
    <Drawer title={tr`计费设置`} onClose={() => void close()}>
      <form
        onSubmit={(e) => {
          e.preventDefault();
          if (!draft || busy) return;
          setBusy(true);
          setError("");
          void changeUsageSettings(() => draft)
            .then(() => onClose())
            .catch((e) => setError(errorOf(e).message))
            .finally(() => setBusy(false));
        }}
      >
        {draft && (
          <div className="group">
            <label className="group-row">
              <span className="row-copy">{tr`计价模型`}</span>
              <select
                value={draft.pricingModel}
                onChange={(e) =>
                  setDraft({
                    ...draft,
                    pricingModel: e.target.value as "request" | "response",
                  })
                }
              >
                <option value="response">{tr`优先响应模型`}</option>
                <option value="request">{tr`优先请求模型`}</option>
              </select>
            </label>
            <label className="group-row">
              <span className="row-copy">{tr`成本倍率`}</span>
              <input
                type="number"
                min="0"
                max="10000"
                step="any"
                required
                value={draft.multiplier}
                onChange={(e) =>
                  setDraft({ ...draft, multiplier: e.target.value })
                }
              />
            </label>
          </div>
        )}
        <div className="usage-billing-mapping">
          <button
            type="button"
            className="secondary compact"
            onClick={(e) => {
              e.currentTarget.focus();
              onMappings();
            }}
          >
            {tr`供应商映射`}
          </button>
        </div>
        {(error || readError) && (
          <p role="alert" className="form-error">
            {error || readError}
          </p>
        )}
        <div className="form-actions">
          <button
            type="button"
            className="secondary"
            disabled={busy}
            onClick={() => void close()}
          >
            {tr`取消`}
          </button>
          <button className="primary" disabled={busy || !draft}>
            {busy ? tr`保存中…` : tr`保存`}
          </button>
        </div>
      </form>
    </Drawer>
  );
}
