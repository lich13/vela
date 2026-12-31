import { sense, tr } from "./i18n";
import "./styles/usage-forms.css";
import { useEffect, useState } from "react";
import { command } from "./bridge";
import { Drawer } from "./Drawer";
import { useInstance } from "./instance";
import { billTime } from "./UsageBill";
import { localSecond } from "./usage-format";
import {
  errorOf,
  type ClientId,
  type EntryKey,
  type GatewayState,
} from "./types";
import { useTransientError } from "./transient-error";
import { RATES } from "./usage-price-card";
import {
  clientName,
  numeric,
  ownEntryKey,
  type CalculatorModel,
  type CostCalculation,
  type ProviderPriceMapping,
  type UsageFilter,
} from "./usage-types";

type FiveTuple = [string, string, string, string, string];
/** A client by the name its usage is counted under. */
type Client = ProviderPriceMapping["client"];

const clients: Client[] = [
  "claude",
  "codex",
  "grok",
  "dsh",
  "antigravity",
  "pi",
];
/** Usage names the Antigravity gateway `antigravity`; its gateway id is `agy`. */
const gatewayOf = (client: Client): ClientId =>
  client === "antigravity" ? "agy" : client;
const quantities = RATES.map(([, label]) => label);

const today = () => new Date().setHours(0, 0, 0, 0);

export default function UsageCostCalculator({
  filter,
  close,
}: {
  filter: UsageFilter;
  close: () => void;
}) {
  const { takeover } = useInstance();
  // A server does not run the agy gateway, so it has no usage of it to cost.
  const offered = clients.filter(
    (id) => id !== "antigravity" || takeover("agy"),
  );
  const [client, setClient] = useState<Client>(
    () => offered.find((id) => id === filter.client) ?? "claude",
  );
  const [provider, setProvider] = useState(filter.provider ?? "");
  const [providers, setProviders] = useState<{ id: string; name: string }[]>(
    [],
  );
  const [models, setModels] = useState<CalculatorModel[]>([]);
  const [model, setModel] = useState("");
  // What the client shown hands out; unknown until its gateway has been read.
  const [keys, setKeys] = useState<EntryKey[] | null>(null);
  const [entryKey, setEntryKey] = useState(filter.entryKey ?? "");
  const [from, setFrom] = useState(() => localSecond(filter.start ?? today()));
  const [to, setTo] = useState(() => localSecond(filter.end ?? Date.now()));
  const [unitPrices, setUnitPrices] = useState<FiveTuple>(["", "", "", "", ""]);
  const [result, setResult] = useState<
    (CostCalculation & { tokens: FiveTuple }) | null
  >(null);
  const [error, setError] = useTransientError();
  const [busy, setBusy] = useState(false);

  /** Shows what a gateway offers, and answers with the keys it hands out. */
  const offer = (view: GatewayState) => {
    const handedOut = view.entryKeys ?? [];
    setProviders(view.providers.map(({ id, name }) => ({ id, name })));
    setKeys(handedOut);
    return handedOut;
  };
  useEffect(() => {
    let active = true;
    setProviders([]);
    setModels([]);
    setKeys(null);
    void Promise.all([
      command("get_gateway", { clientId: gatewayOf(client) }).catch(() => null),
      command("get_usage_calculator_models", { client }).catch(() => []),
    ]).then(([view, usedModels]) => {
      if (!active) return;
      if (view) offer(view);
      setModels(usedModels);
    });
    return () => {
      active = false;
    };
  }, [client]);

  // Counted by key only where the client shown hands keys out, and then by
  // its own key or one of those: nothing the form does not show narrows it.
  const among = (handedOut: EntryKey[]) =>
    handedOut.length > 0 &&
    (entryKey === ownEntryKey || handedOut.some((key) => key.id === entryKey))
      ? entryKey
      : "";
  const chosenKey = keys ? among(keys) : "";

  const calculate = async () => {
    const start = billTime(from, "start"),
      end = billTime(to, "end");
    if (start === null || end === null) {
      setError(tr`请填写有效的开始和结束时间`);
      return;
    }
    if (start > end) {
      setError(tr`开始时间不能晚于结束时间`);
      return;
    }
    if (unitPrices.some((price) => price === "")) {
      setError(tr`请填写全部单价`);
      return;
    }
    setBusy(true);
    setError("");
    try {
      // Whether the key the page is narrowed to is this client's is not known
      // before its keys are: counting without it would cost every key's usage
      // as that one's.
      let handedOut = keys;
      if (entryKey && !handedOut)
        handedOut = await command("get_gateway", {
          clientId: gatewayOf(client),
        }).then(offer, () => null);
      if (entryKey && !handedOut) {
        setError(tr`无法读取访问 Key，请重试`);
        return;
      }
      const totals = await command("get_usage_calculator_totals", {
        filter: {
          start,
          // The second it ends with is counted to its end, as in a bill.
          end: end + 999,
          client,
          provider,
          model: model.trim() || undefined,
          source: "proxy",
          entryKey: (handedOut && among(handedOut)) || undefined,
        },
      });
      if (!totals.attempts) throw new Error(tr`所选周期没有符合条件的网关用量`);
      const t = totals.tokens;
      // Writes reported without a duration go to the 5 minute price.
      const aggregate = t.cacheWrite ?? 0;
      let cw5m = t.cacheWrite5m ?? 0;
      let cw1h = t.cacheWrite1h ?? 0;
      const sum = cw5m + cw1h;
      if (aggregate > 0 && sum > aggregate) {
        cw5m = Number(
          (BigInt(aggregate) * BigInt(cw5m) + BigInt(sum) / 2n) / BigInt(sum),
        );
        cw1h = aggregate - cw5m;
      } else if (aggregate > sum) {
        cw5m += aggregate - sum;
      }
      const tokens: FiveTuple = [
        String(t.input ?? 0),
        String(t.output ?? 0),
        String(t.cacheRead ?? 0),
        String(cw5m),
        String(cw1h),
      ];
      const cost = await command("calculate_usage_cost", {
        input: { rates: unitPrices, tokens },
      });
      setResult({ ...cost, tokens });
    } catch (e) {
      setError(errorOf(e).message);
    } finally {
      setBusy(false);
    }
  };

  const modelField = (
    <label className="usage-field">
      {tr`模型`}
      <input
        value={model}
        list="usage-calculator-models"
        placeholder={tr`全部模型`}
        onChange={(e) => {
          const chosen = e.target.value;
          setModel(chosen);
          // A used model brings its prices along.
          const rates = models.find((item) => item.model === chosen)?.rates;
          if (rates) setUnitPrices(rates);
        }}
      />
      <datalist id="usage-calculator-models">
        {models.map((item) => (
          <option key={item.model} value={item.model} />
        ))}
      </datalist>
    </label>
  );

  return (
    <Drawer title={tr`倍率换算`} onClose={close}>
      <form
        className="usage-calculator"
        noValidate
        onSubmit={(event) => {
          event.preventDefault();
          setResult(null);
          void calculate();
        }}
        onChange={() => setResult(null)}
      >
        <fieldset disabled={busy}>
          <div className="usage-price-fields">
            <label className="usage-field">
              {tr`平台${sense}`}
              <select
                value={client}
                onChange={(e) => {
                  setClient(e.target.value as Client);
                  setProvider("");
                  setEntryKey("");
                  setError("");
                }}
              >
                {offered.map((id) => (
                  <option key={id} value={id}>
                    {id === "dsh" ? "DeepSeek Harness" : clientName(id)}
                  </option>
                ))}
              </select>
            </label>
            <label className="usage-field">
              {tr`供应商`}
              <select
                value={provider}
                onChange={(e) => setProvider(e.target.value)}
              >
                <option value="">{tr`全部供应商`}</option>
                {providers.map((p) => (
                  <option key={p.id} value={p.id}>
                    {p.name}
                  </option>
                ))}
              </select>
            </label>
          </div>
          {/* The key goes beside the model; without one the model keeps the row. */}
          {keys && keys.length > 0 ? (
            <div className="usage-price-fields">
              {modelField}
              <label className="usage-field">
                Key
                <select
                  value={chosenKey}
                  onChange={(e) => setEntryKey(e.target.value)}
                >
                  <option value="">{tr`全部 Key`}</option>
                  <option value={ownEntryKey}>{tr`本机 Key`}</option>
                  {keys.map((key) => (
                    <option key={key.id} value={key.id}>
                      {key.name}
                    </option>
                  ))}
                </select>
              </label>
            </div>
          ) : (
            modelField
          )}
          <div className="usage-price-fields">
            <label className="usage-field">
              {tr`开始`}
              <input
                type="datetime-local"
                step="1"
                value={from}
                onChange={(e) =>
                  setFrom(
                    e.target.value.length === 16
                      ? `${e.target.value}:00`
                      : e.target.value,
                  )
                }
              />
            </label>
            <label className="usage-field">
              {tr`结束`}
              <input
                type="datetime-local"
                step="1"
                value={to}
                onChange={(e) =>
                  setTo(
                    e.target.value.length === 16
                      ? `${e.target.value}:59`
                      : e.target.value,
                  )
                }
              />
            </label>
          </div>
          <h3>{tr`单价（美元 / 百万 Token）`}</h3>
          <div className="usage-price-fields usage-calculator-triple">
            {quantities.map((label, index) => (
              <label key={label} className="usage-field">
                {label}
                <input
                  required
                  min="0"
                  step="any"
                  type="number"
                  value={unitPrices[index]}
                  onChange={(e) =>
                    setUnitPrices(
                      unitPrices.map((v, i) =>
                        i === index ? e.target.value : v,
                      ) as FiveTuple,
                    )
                  }
                />
              </label>
            ))}
          </div>
          {error && (
            <div className="form-error" role="alert">
              {error}
            </div>
          )}
          <div className="form-actions">
            <button className="primary" type="submit">
              {tr`计算`}
            </button>
          </div>
        </fieldset>
        {result && (
          <div className="usage-calculator-result" aria-live="polite">
            <div className="usage-calculator-total">
              <span>{tr`合计`}</span>
              <output>${result.total}</output>
            </div>
            <table className="usage-charges">
              <thead>
                <tr>
                  <th>{tr`项目`}</th>
                  <th>{tr`用量`}</th>
                  <th>{tr`单价`}</th>
                  <th>{tr`金额`}</th>
                </tr>
              </thead>
              <tbody>
                {quantities.map((label, i) => (
                  <tr key={label}>
                    <th>{label}</th>
                    <td>{numeric(Number(result.tokens[i]))}</td>
                    <td>{tr`$${result.rates[i]} / 百万`}</td>
                    <td>${result.costs[i]}</td>
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
        )}
      </form>
    </Drawer>
  );
}
