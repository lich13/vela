import { said, tr } from "./i18n";
import { useCallback, useEffect, useRef, useState } from "react";
import {
  Ban,
  Calculator,
  FolderOpen,
  History,
  MoreHorizontal,
  RefreshCw,
  RotateCw,
  SlidersHorizontal,
  Upload,
} from "lucide-react";
import { confirmAction } from "./confirmation";
import DetailsMenu, { MenuItem } from "./DetailsMenu";
import { useDirtyReport } from "./draft-report";
import { useInstance } from "./instance";
import { useCommand } from "./pinned";
import { subscriptions } from "./subscriptions";
import Switch from "./Switch";
import { useTransientError } from "./transient-error";
import { errorOf } from "./types";
import UsageCostCalculator from "./UsageCostCalculator";
import UsagePriceEditor, { type PriceEdit } from "./UsagePriceEditor";
import UsagePriceSettings from "./UsagePriceSettings";
import UsagePriceTable from "./UsagePriceTable";
import UsageReprice, { RepriceStatus } from "./UsageReprice";
import { momentText } from "./usage-format";
import { changedElsewhere } from "./usage-price-save";
import {
  clientName,
  compact,
  numeric,
  tokenTotal,
  type PricingConfig,
  type PricingView,
  type RepricePreview,
  type RepriceScope,
  type UnpricedUsage,
  type UsageFilter,
} from "./usage-types";

export default function Pricing({
  onDirtyChange,
  filter = {},
}: {
  onDirtyChange?: (dirty: boolean) => void;
  /** What the calculator opens on. */
  filter?: UsageFilter;
}) {
  const { remote, supports } = useInstance();
  const command = useCommand();
  const [view, setView] = useState<PricingView | null>(null);
  const [unpriced, setUnpriced] = useState<UnpricedUsage | null>(null);
  const [edit, setEdit] = useState<PriceEdit | null>(null);
  const [sheet, setSheet] = useState<"settings" | "calculator" | null>(null);
  const [repricing, setRepricing] = useState<{
    scope: RepriceScope;
    found?: RepricePreview;
  } | null>(null);
  // Without the prices the page has nothing to show, so a failed read stays
  // until one succeeds.
  const [readError, setReadError] = useState("");
  const [error, setError] = useTransientError();
  const [busy, setBusy] = useState(false);
  const priceFile = useRef<HTMLInputElement>(null);
  const counted = supports("get_unpriced_usage");
  const repriced = supports("reprice_usage");

  const read = useCallback(async () => {
    try {
      setView(await command("get_pricing"));
      setReadError("");
    } catch (e) {
      setReadError(errorOf(e).message);
      return;
    }
    if (!counted) return;
    await command("get_unpriced_usage", { filter: {} }).then(
      setUnpriced,
      (e) => setError(errorOf(e).message),
    );
  }, [command, counted, setError]);
  useEffect(() => {
    const events = subscriptions((e) => setError(errorOf(e).message));
    void read();
    events.watch("pricing-state", () => void read());
    return () => events.dispose();
  }, [read, setError]);
  // How a history priced anew ended is told to whoever saw it under way.
  const running = view?.reprice?.finishedAt === null;
  const [seen, setSeen] = useState(false);
  if (running && !seen) setSeen(true);

  useDirtyReport(edit !== null || sheet !== null, onDirtyChange);

  const save = async (config: PricingConfig, expectedRevision: string) => {
    setBusy(true);
    setError("");
    try {
      setView(await command("configure_pricing", { config, expectedRevision }));
    } catch (e) {
      const { message } = errorOf(e);
      setError(message);
      let now: PricingView;
      try {
        now = await command("get_pricing");
      } catch (e) {
        setError(tr`${message}（重新读取价格失败：${errorOf(e).message}）`);
        throw e;
      }
      setView(now);
      throw now.revision === expectedRevision ? e : changedElsewhere;
    } finally {
      setBusy(false);
    }
  };
  /** Offers to price history anew where that would now come to something else. */
  const offer = async (scope: RepriceScope) => {
    if (!repriced) return;
    const found = await command("preview_reprice", { scope });
    if (found.requests > 0) setRepricing({ scope, found });
  };
  /** Saves a change made without a drawer, and offers the same for history. */
  const apply = async (
    models: string[],
    change: (config: PricingConfig) => PricingConfig,
  ) => {
    if (!view) return;
    try {
      await save(change(structuredClone(view.config)), view.revision);
      await offer({ models });
    } catch (e) {
      setError(errorOf(e).message);
    }
  };
  const restore = (model: string) =>
    apply([model], (config) => {
      delete config.fixed[model];
      delete config.aliases[model];
      return config;
    });
  const exclude = async (model: string) => {
    if (!(await confirmAction(tr`不再为 ${model} 计价？`, tr`不计价`))) return;
    await apply([model], (config) => {
      delete config.fixed[model];
      return {
        ...config,
        excluded: [...new Set([...config.excluded, model])],
      };
    });
  };
  const run = async (task: () => Promise<PricingView | void>) => {
    setBusy(true);
    setError("");
    try {
      const next = await task();
      if (next) setView(next);
    } catch (e) {
      setError(errorOf(e).message);
    } finally {
      setBusy(false);
    }
  };
  const update = () =>
    run(async () => {
      // An older instance reads its two sources one at a time.
      if (!repriced) await command("update_models_dev");
      return command("update_pricing");
    });
  const importFile = async (file: File | undefined) => {
    if (!file) return;
    if (file.size > 8 * 1024 * 1024) {
      setError(tr`价格文件超过 8 MB`);
      return;
    }
    let cards: unknown;
    try {
      cards = JSON.parse(await file.text());
    } catch {
      cards = null;
    }
    if (!cards || typeof cards !== "object" || Array.isArray(cards)) {
      setError(tr`请选择模型价格 JSON 对象`);
      return;
    }
    await apply(Object.keys(cards), (config) => ({
      ...config,
      fixed: { ...config.fixed, ...(cards as PricingConfig["fixed"]) },
    }));
  };
  const at = view?.checkedAt ?? view?.updatedAt;
  const problems = [
    error,
    view ? "" : readError,
    view?.error && said(view.error),
    view?.modelsDev?.error && said(view.modelsDev.error),
  ].filter(Boolean);
  return (
    <div className="usage-pricing">
      <div className="usage-price-bar">
        <span
          title={
            view?.updatedAt
              ? tr`${view.source}：${momentText(view.updatedAt)}`
              : view?.source
          }
        >
          {busy || view?.syncing
            ? tr`正在处理…`
            : view && (at ? tr`更新于 ${momentText(at)}` : tr`尚未更新`)}
        </span>
        <button
          type="button"
          className="secondary compact"
          disabled={busy || view?.syncing || !view}
          onClick={() => void update()}
        >
          <RefreshCw size={13} />
          {tr`更新`}
        </button>
        <Switch
          checked={view?.config.autoUpdate ?? true}
          disabled={busy || !view}
          onChange={(autoUpdate) =>
            void save({ ...view!.config, autoUpdate }, view!.revision).catch(
              () => {},
            )
          }
        >
          {tr`自动更新`}
        </Switch>
        <DetailsMenu
          label={tr`更多定价操作`}
          summary={<MoreHorizontal size={18} />}
        >
          <MenuItem
            icon={SlidersHorizontal}
            disabled={!view}
            onPick={() => setSheet("settings")}
          >
            {tr`计价设置…`}
          </MenuItem>
          <MenuItem icon={Calculator} onPick={() => setSheet("calculator")}>
            {tr`倍率换算…`}
          </MenuItem>
          {repriced && (
            <MenuItem
              icon={History}
              disabled={running}
              onPick={() => setRepricing({ scope: {} })}
            >
              {tr`重算历史…`}
            </MenuItem>
          )}
          <MenuItem icon={Upload} onPick={() => priceFile.current?.click()}>
            {tr`导入价格…`}
          </MenuItem>
          {/* The directory of a server cannot be opened on this machine. */}
          {!remote && (
            <MenuItem
              icon={FolderOpen}
              onPick={() =>
                void run(() => command("open_pricing_directory"))
              }
            >
              {tr`打开定价目录`}
            </MenuItem>
          )}
          <MenuItem
            icon={RotateCw}
            onPick={() => void run(() => command("reload_pricing"))}
          >
            {tr`重新载入`}
          </MenuItem>
        </DetailsMenu>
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
      </div>
      {problems.map((problem) => (
        <p key={problem} role="alert" className="form-error">
          {problem}
        </p>
      ))}
      {view?.reprice && (seen || view.reprice.error) && (
        <RepriceStatus progress={view.reprice} />
      )}
      {unpriced && unpriced.models.length > 0 && (
        <section aria-label={tr`未定价的模型`}>
          <div className="group-heading">
            <h2>{tr`未定价的模型`}</h2>
            <span className="muted">
              {tr`${numeric(unpriced.requests)} 个请求没有计入费用`}
            </span>
          </div>
          <div className="group usage-unpriced">
            {unpriced.models.map((one) => (
              <div className="group-row" key={one.model}>
                <span className="row-copy">
                  <strong title={one.model}>{one.model}</strong>
                  <small>{one.clients.map(clientName).join(tr`、`)}</small>
                </span>
                <span className="usage-unpriced-count">
                  {tr`${numeric(one.requests)} 个请求`}
                  <small>{tr`${compact(tokenTotal(one.tokens))} Token`}</small>
                </span>
                <button
                  type="button"
                  className="secondary compact"
                  disabled={busy || !view}
                  aria-label={tr`按另一个模型给 ${one.model} 计价`}
                  onClick={() =>
                    setEdit({
                      model: one.model,
                      card: {},
                      as: "",
                      unpriced: true,
                    })
                  }
                >
                  {tr`按另一个模型计价`}
                </button>
                <button
                  type="button"
                  className="secondary compact"
                  disabled={busy || !view}
                  aria-label={tr`填写 ${one.model} 的价格`}
                  onClick={() =>
                    setEdit({ model: one.model, card: {}, unpriced: true })
                  }
                >
                  {tr`填写价格`}
                </button>
                <button
                  type="button"
                  className="icon-button"
                  title={tr`不计价`}
                  aria-label={tr`不为 ${one.model} 计价`}
                  disabled={busy || !view}
                  onClick={() => void exclude(one.model)}
                >
                  <Ban size={15} />
                </button>
              </div>
            ))}
          </div>
        </section>
      )}
      <UsagePriceTable
        view={view}
        busy={busy}
        onEdit={setEdit}
        onRestore={(model) => void restore(model)}
        onExclude={(model) => void exclude(model)}
        onError={setError}
      />
      {edit && view && (
        <UsagePriceEditor
          edit={edit}
          view={view}
          busy={busy}
          save={save}
          reprice={(model) =>
            void run(async () => {
              const { token, requests } = await command("preview_reprice", {
                scope: { models: [model] },
              });
              if (token && requests > 0)
                return command("reprice_usage", { token });
            })
          }
          onClose={() => setEdit(null)}
        />
      )}
      {sheet === "settings" && view && (
        <UsagePriceSettings
          view={view}
          busy={busy}
          save={save}
          onSaved={() =>
            void offer({}).catch((e) => setError(errorOf(e).message))
          }
          onClose={() => setSheet(null)}
        />
      )}
      {sheet === "calculator" && (
        <UsageCostCalculator filter={filter} close={() => setSheet(null)} />
      )}
      {repricing && (
        <UsageReprice
          {...repricing}
          onBegun={setView}
          onClose={() => setRepricing(null)}
        />
      )}
    </div>
  );
}
