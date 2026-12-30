import { said, tr } from "./i18n";
import { useEffect, useMemo, useState, type FormEvent } from "react";
import { confirmAction } from "./confirmation";
import { Drawer } from "./Drawer";
import { useInstance } from "./instance";
import { useCommand } from "./pinned";
import { useTransientError } from "./transient-error";
import { errorOf } from "./types";
import { dollars } from "./usage-format";
import {
  cardWith,
  formFault,
  formOf,
  perMillion,
  RATES,
  type Card,
  type PriceForm,
  type Rate,
} from "./usage-price-card";
import { useBaseline, type SavePrices } from "./usage-price-save";
import { useTrial } from "./usage-reprice";
import {
  numeric,
  type PriceComparison,
  type PricingConfig,
  type PricingView,
} from "./usage-types";
import "./styles/usage-forms.css";

/** What the drawer is opened on. */
export type PriceEdit = {
  /** Empty for a model that is yet to be named. */
  model: string;
  card: Card;
  /** Priced as another model, or to be. */
  as?: string;
  /** Used with nothing to price it by. */
  unpriced?: boolean;
};

/**
 * The price of one model: its own, or another's. What the change would make
 * of the requests there were is told before it is saved.
 */
export default function UsagePriceEditor({
  edit,
  view,
  busy,
  save,
  reprice,
  onClose,
}: {
  edit: PriceEdit;
  view: PricingView;
  busy: boolean;
  save: SavePrices;
  /** Prices the history of a model anew, once its price is saved. */
  reprice: (model: string) => void;
  onClose: () => void;
}) {
  const { model, unpriced = false } = edit;
  const [name, setName] = useState(model);
  const [target, setTarget] = useState(edit.as ?? "");
  const [byOther, setByOther] = useState(edit.as !== undefined);
  // The card as it was last written out by hand, and the form over it. What is
  // typed as JSON is kept as typed until the form is changed.
  const [card, setCard] = useState(edit.card);
  const [form, setForm] = useState(() => formOf(edit.card));
  const [typed, setTyped] = useState<string | null>(null);
  const [again, setAgain] = useState(false);
  const [error, setError] = useTransientError();
  const { baseline, tell } = useBaseline(view, setError);
  const [opened] = useState(() => JSON.stringify([name, target, byOther, card]));

  const next = useMemo(() => cardWith(card, form), [card, form]);
  const broken = typed !== null && parsed(typed) === null;
  const fault = broken
    ? tr`价格 JSON 必须为对象`
    : byOther
      ? null
      : formFault(form);
  const dirty =
    broken || JSON.stringify([name, target, byOther, next]) !== opened;
  const id = name.trim();
  const change = (form: PriceForm) => {
    setTyped(null);
    setForm(form);
  };

  const config = (now: PricingConfig): PricingConfig => {
    const { [id]: _card, ...fixed } = now.fixed;
    const { [id]: _alias, ...aliases } = now.aliases;
    const other = target.trim();
    return {
      ...now,
      fixed: byOther ? fixed : { ...fixed, [id]: next },
      aliases: byOther ? { ...aliases, [id]: other } : aliases,
      excluded: now.excluded.filter((model) => model !== id),
    };
  };
  const whole =
    Boolean(id) &&
    !fault &&
    (byOther ? Boolean(target.trim()) : Object.keys(next).length > 0);
  const trial = useTrial(
    dirty && whole
      ? { config: config(baseline.config), models: [id] }
      : null,
  );
  const would = trial?.value;
  // History is priced anew only by what was shown when that was asked for.
  const recount = again && !unpriced && Boolean(would?.requests);

  const close = async () => {
    if (busy) return;
    if (dirty && !(await confirmAction(tr`放弃未保存的价格修改？`))) return;
    onClose();
  };
  const submit = async (e: FormEvent) => {
    e.preventDefault();
    const missing = !id
      ? tr`请输入模型 ID`
      : byOther && !target.trim()
        ? tr`请选择按哪个模型计价`
        : fault;
    if (missing) {
      setError(missing);
      return;
    }
    try {
      await save(config(baseline.config), baseline.revision);
      onClose();
      if (recount) reprice(id);
    } catch (e) {
      tell(e);
    }
  };
  return (
    <Drawer
      title={model || tr`添加价格`}
      busy={busy}
      onClose={() => void close()}
    >
      <form className="usage-price-form" onSubmit={(e) => void submit(e)}>
        {!model && (
          <label className="usage-field">
            {tr`模型 ID`}
            <input
              required
              value={name}
              onChange={(e) => {
                setName(e.target.value);
                setAgain(false);
              }}
            />
          </label>
        )}
        {/* A model with a price of its own goes by that, not by another's. */}
        {(!model || unpriced || edit.as !== undefined) && (
          <div
            className="segmented wide"
            role="group"
            aria-label={tr`计价方式`}
          >
            <button
              type="button"
              aria-pressed={!byOther}
              onClick={() => setByOther(false)}
            >
              {tr`填写价格`}
            </button>
            <button
              type="button"
              aria-pressed={byOther}
              onClick={() => setByOther(true)}
            >
              {tr`按另一个模型计价`}
            </button>
          </div>
        )}
        {byOther ? (
          <Target view={view} value={target} onChange={setTarget} />
        ) : (
          <>
            <fieldset disabled={broken || busy}>
              <CardFields form={form} change={change} card={next} />
            </fieldset>
            {model && !unpriced && <Reference model={model} />}
            <details>
              <summary>{tr`原始 JSON`}</summary>
              <textarea
                aria-label={tr`价格 JSON`}
                className="usage-json"
                value={typed ?? JSON.stringify(next, null, 2)}
                onChange={(e) => {
                  setTyped(e.target.value);
                  const card = parsed(e.target.value);
                  if (!card) return;
                  setCard(card);
                  setForm(formOf(card));
                }}
                spellCheck={false}
              />
            </details>
          </>
        )}
        <div className="usage-form-foot">
          {(would || trial?.error) && (
            <div
              className="usage-trial"
              role="status"
              data-stale={trial.stale || undefined}
            >
              {trial.error ? (
                <span className="form-error">{trial.error}</span>
              ) : !would || would.requests === 0 ? (
                <span className="muted">{tr`没有历史请求受影响`}</span>
              ) : unpriced ? (
                <span>
                  {tr`保存后为 ${numeric(would.requests)} 个请求补算费用`}
                  <b>{dollars(would.after)}</b>
                </span>
              ) : (
                <label>
                  <input
                    type="checkbox"
                    checked={again}
                    onChange={(e) => setAgain(e.target.checked)}
                  />
                  <span>
                    {tr`重算 ${numeric(would.requests)} 个历史请求`}
                    <b>
                      {dollars(would.before)} → {dollars(would.after)}
                    </b>
                  </span>
                </label>
              )}
            </div>
          )}
          {error && (
            <p className="form-error" role="alert">
              {error}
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
            <button
              className="primary"
              disabled={busy || (recount && trial?.stale)}
            >
              {tr`保存`}
            </button>
          </div>
        </div>
      </form>
    </Drawer>
  );
}

function parsed(text: string): Card | null {
  try {
    const card: unknown = JSON.parse(text);
    return card && typeof card === "object" && !Array.isArray(card)
      ? (card as Card)
      : null;
  } catch {
    return null;
  }
}

/** The model another is priced as, and what that one costs. */
function Target({
  view,
  value,
  onChange,
}: {
  view: PricingView;
  value: string;
  onChange: (value: string) => void;
}) {
  const all = useMemo(
    () => [
      ...new Set([
        ...Object.keys(view.config.fixed),
        ...Object.keys(view.models).sort(),
      ]),
    ],
    [view],
  );
  const wanted = value.trim().toLowerCase();
  const card = view.config.fixed[value.trim()] ?? view.models[value.trim()];
  return (
    <>
      <label className="usage-field">
        {tr`按这个模型的价格计`}
        <input
          required
          value={value}
          list="usage-price-targets"
          placeholder={tr`模型 ID`}
          onChange={(e) => onChange(e.target.value)}
        />
        <datalist id="usage-price-targets">
          {all
            .filter((id) => id.toLowerCase().includes(wanted))
            .slice(0, 100)
            .map((id) => (
              <option key={id} value={id} />
            ))}
        </datalist>
      </label>
      {card && (
        <dl className="detail-grid">
          {RATES.filter(([rate]) => card[rate] != null).map(([rate, label]) => (
            <div key={rate} className="detail-pair">
              <dt>{label}</dt>
              <dd>{tr`$${perMillion(card[rate])} / 百万`}</dd>
            </div>
          ))}
        </dl>
      )}
    </>
  );
}

function CardFields({
  form,
  change,
  card,
}: {
  form: PriceForm;
  change: (form: PriceForm) => void;
  card: Card;
}) {
  const field = (
    label: string,
    value: string,
    onChange: (value: string) => void,
    placeholder?: string,
    className = "usage-field",
  ) => (
    <label className={className} key={label}>
      {label}
      <input
        inputMode="decimal"
        value={value}
        placeholder={placeholder}
        onChange={(e) => onChange(e.target.value.trim())}
      />
    </label>
  );
  const rates = (of: "rates" | "long", placeholder: (rate: Rate) => string) =>
    RATES.map(([rate, label]) =>
      field(
        label,
        form[of][rate],
        (value) => change({ ...form, [of]: { ...form[of], [rate]: value } }),
        placeholder(rate),
      ),
    );
  const own = Object.keys(card).some((key) => /_(priority|fast)$/.test(key));
  return (
    <>
      <h3>{tr`美元 / 百万 Token`}</h3>
      <div className="usage-price-fields">
        {rates("rates", () => "")}
        {field(
          tr`fast／priority 倍数`,
          form.fast,
          (fast) => change({ ...form, fast }),
          own ? tr`单独定价` : "2",
        )}
      </div>
      <h3>{tr`长上下文`}</h3>
      <div className="usage-price-fields">
        {field(
          tr`超过多少千 Token`,
          form.threshold,
          (threshold) => change({ ...form, threshold }),
          tr`不分档`,
          "usage-field is-alone",
        )}
        {form.threshold && rates("long", (rate) => form.rates[rate])}
      </div>
    </>
  );
}

/** The same model at models.dev, to hold the price against. */
function Reference({ model }: { model: string }) {
  const { supports } = useInstance();
  const command = useCommand();
  const [open, setOpen] = useState(false);
  const [context, setContext] = useState("0");
  const [found, setFound] = useState<PriceComparison | null>(null);
  const [error, setError] = useState("");
  const length = Number(context) * 1000;
  useEffect(() => {
    if (!open || !Number.isSafeInteger(length) || length < 0) return;
    let dropped = false;
    void command("compare_model_prices", { model, context: length }).then(
      (found) => {
        if (dropped) return;
        setFound(found);
        setError("");
      },
      (e) => {
        if (!dropped) setError(errorOf(e).message);
      },
    );
    return () => {
      dropped = true;
    };
  }, [open, model, length, command]);
  if (!supports("compare_model_prices")) return null;
  return (
    <details onToggle={(e) => setOpen(e.currentTarget.open)}>
      <summary>{tr`与 models.dev 对照`}</summary>
      <label className="usage-field">
        {tr`上下文（千 Token）`}
        <input
          type="number"
          min="0"
          value={context}
          onChange={(e) => setContext(e.target.value)}
        />
      </label>
      {(error || found?.reason) && (
        <p className={error ? "form-error" : "muted"}>
          {error || said(found!.reason!)}
        </p>
      )}
      {found && found.fields.length > 0 && (
        <table className="usage-charges" aria-label={tr`价格对照`}>
          <thead>
            <tr>
              <th>{tr`项目`}</th>
              <th>{tr`当前`}</th>
              <th>models.dev</th>
              <th>{tr`相差`}</th>
            </tr>
          </thead>
          <tbody>
            {found.fields.map((f) => (
              <tr key={f.field}>
                <th scope="row">{compared[f.field] ?? f.field}</th>
                <td>${perMillion(f.weiShaw)}</td>
                <td>${perMillion(f.modelsDev)}</td>
                <td>
                  {f.level === "equal"
                    ? tr`一致`
                    : f.deviationPercent === null
                      ? "—"
                      : `${numeric(Math.round(Number(f.deviationPercent)))}%`}
                </td>
              </tr>
            ))}
          </tbody>
        </table>
      )}
    </details>
  );
}
const compared: Record<string, string> = {
  input: tr`输入`,
  output: tr`输出`,
  cache_read: tr`缓存读取`,
  cache_write: tr`缓存写入`,
};
