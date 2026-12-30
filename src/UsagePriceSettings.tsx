import { said, tr } from "./i18n";
import { useEffect, useRef, useState, type FormEvent } from "react";
import { Plus } from "lucide-react";
import { confirmAction } from "./confirmation";
import { Drawer } from "./Drawer";
import ProviderPriceMappings, { type Mapping } from "./ProviderPriceMappings";
import { useCommand } from "./pinned";
import { useTransientError } from "./transient-error";
import { errorOf } from "./types";
import { momentText } from "./usage-format";
import { useBaseline, type SavePrices } from "./usage-price-save";
import { changeUsageSettings } from "./usage-settings";
import { numeric, type PricingView, type UsageSettings } from "./usage-types";
import "./styles/usage-forms.css";

type PricedAs = UsageSettings["pricingModel"];

/** By which of its models a request is priced, and which are not priced. */
export default function UsagePriceSettings({
  view,
  busy,
  save,
  onSaved,
  onClose,
}: {
  view: PricingView;
  busy: boolean;
  save: SavePrices;
  /** What history costs may no longer be what it would now. */
  onSaved: () => void;
  onClose: () => void;
}) {
  const command = useCommand();
  // Unknown until the instance has told; until then it is not changed either.
  const [saved, setSaved] = useState<PricedAs | null>(null);
  const [pricedAs, setPricedAs] = useState<PricedAs | null>(null);
  const nextId = useRef(0);
  const [mappings, setMappings] = useState<Mapping[]>(() =>
    (view.config.providerMappings ?? []).map((rule) => ({
      id: ++nextId.current,
      rule: { ...rule },
    })),
  );
  const [excluded, setExcluded] = useState(view.config.excluded);
  const [selected, setSelected] = useState(view.config.selected);
  const [saving, setSaving] = useState(false);
  const [error, setError] = useTransientError();
  const { baseline, tell } = useBaseline(view, setError);
  const drafted = {
    providerMappings: JSON.stringify(mappings.map(({ rule }) => rule)),
    excluded: JSON.stringify(excluded),
    selected: JSON.stringify(selected),
  };
  const [opened] = useState(drafted);
  const changed = (["providerMappings", "excluded", "selected"] as const).filter(
    (key) => drafted[key] !== opened[key],
  );
  const dirty = changed.length > 0 || pricedAs !== saved;
  const waiting = busy || saving;

  useEffect(() => {
    let dropped = false;
    void command("get_usage_state").then(
      ({ settings }) => {
        if (dropped) return;
        setSaved(settings.pricingModel);
        setPricedAs(settings.pricingModel);
      },
      (e) => {
        if (!dropped) setError(errorOf(e).message);
      },
    );
    return () => {
      dropped = true;
    };
  }, [command, setError]);

  const close = async () => {
    if (waiting) return;
    if (dirty && !(await confirmAction(tr`放弃未保存的计价设置？`))) return;
    onClose();
  };
  const submit = async (e: FormEvent) => {
    e.preventDefault();
    const rules = mappings.map(({ rule }) => ({
      ...rule,
      fromModel: rule.fromModel.trim(),
      toModel: rule.toModel.trim(),
    }));
    if (rules.some((r) => !r.provider || !r.fromModel || !r.toModel)) {
      setError(tr`请填写供应商和完整模型 ID`);
      return;
    }
    setSaving(true);
    setError("");
    try {
      if (pricedAs && pricedAs !== saved) {
        await changeUsageSettings(() => ({ pricingModel: pricedAs }));
        setSaved(pricedAs);
      }
      if (changed.length > 0) {
        // Only what was changed here: the rest may have been elsewhere.
        const now = { providerMappings: rules, excluded, selected };
        await save(
          {
            ...baseline.config,
            ...Object.fromEntries(changed.map((key) => [key, now[key]])),
          },
          baseline.revision,
        );
      }
      onClose();
      if (dirty) onSaved();
    } catch (e) {
      tell(e);
    } finally {
      setSaving(false);
    }
  };
  const sources = [
    ["Sub2API", view.updatedAt, Object.keys(view.models).length, view.error],
    view.modelsDev && [
      "models.dev",
      view.modelsDev.updatedAt,
      view.modelsDev.models,
      view.modelsDev.error,
    ],
  ].filter(Boolean) as [string, number | null, number, string | null][];
  return (
    <Drawer title={tr`计价设置`} busy={waiting} onClose={() => void close()}>
      <form onSubmit={(e) => void submit(e)}>
        <div className="group">
          <label className="group-row">
            <span className="row-copy">{tr`计价模型`}</span>
            <select
              value={pricedAs ?? "response"}
              disabled={!pricedAs || waiting}
              onChange={(e) => setPricedAs(e.target.value as PricedAs)}
            >
              <option value="response">{tr`优先响应模型`}</option>
              <option value="request">{tr`优先请求模型`}</option>
            </select>
          </label>
        </div>

        <h3>{tr`供应商映射`}</h3>
        <ProviderPriceMappings
          mappings={mappings}
          models={Object.keys(view.models)}
          disabled={waiting}
          fail={setError}
          onChange={setMappings}
        />
        <button
          type="button"
          className="secondary compact"
          disabled={waiting}
          onClick={() =>
            setMappings((now) => [
              ...now,
              {
                id: ++nextId.current,
                rule: {
                  client: "codex",
                  provider: "",
                  enabled: true,
                  matchOn: "request",
                  fromModel: "",
                  toModel: "",
                },
              },
            ])
          }
        >
          <Plus size={14} />
          {tr`添加映射`}
        </button>

        <h3>{tr`不计价的模型`}</h3>
        {selected && (
          <div className="group">
            <div className="group-row">
              <span className="row-copy">
                {tr`只为选定的 ${numeric(selected.length)} 个模型计价`}
              </span>
              <button
                type="button"
                className="text-button"
                disabled={waiting}
                onClick={() => setSelected(null)}
              >
                {tr`改为全部模型`}
              </button>
            </div>
          </div>
        )}
        {excluded.length > 0 ? (
          <div className="group">
            {excluded.map((model) => (
              <div className="group-row" key={model}>
                <span className="row-copy">{model}</span>
                <button
                  type="button"
                  className="text-button"
                  aria-label={tr`恢复计价 ${model}`}
                  disabled={waiting}
                  onClick={() =>
                    setExcluded((now) => now.filter((one) => one !== model))
                  }
                >
                  {tr`恢复`}
                </button>
              </div>
            ))}
          </div>
        ) : (
          !selected && <p className="muted">{tr`没有不计价的模型`}</p>
        )}

        <h3>{tr`价格来源`}</h3>
        <dl className="detail-grid">
          {sources.map(([name, updatedAt, models, fault]) => (
            <div key={name} className="detail-pair">
              <dt>{name}</dt>
              <dd>
                {tr`${numeric(models)} 个模型，更新于 ${updatedAt ? momentText(updatedAt) : "—"}`}
                {fault && <span className="form-error">{said(fault)}</span>}
              </dd>
            </div>
          ))}
        </dl>

        <div className="usage-form-foot">
          {error && (
            <p role="alert" className="form-error">
              {error}
            </p>
          )}
          <div className="form-actions">
            <button
              type="button"
              className="secondary"
              disabled={waiting}
              onClick={() => void close()}
            >
              {tr`取消`}
            </button>
            <button className="primary" disabled={waiting}>
              {saving ? tr`保存中…` : tr`保存`}
            </button>
          </div>
        </div>
      </form>
    </Drawer>
  );
}
