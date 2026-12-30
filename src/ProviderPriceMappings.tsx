import { sense, tr } from "./i18n";
import { useEffect, useState } from "react";
import { Trash2 } from "lucide-react";
import { readGatewayDirectory } from "./gateway-directory";
import { currentInstance, useInstance } from "./instance";
import { errorOf } from "./types";
import {
  clientName,
  usageClient,
  type ProviderPriceMapping,
} from "./usage-types";

type Client = ProviderPriceMapping["client"];
const clients: Client[] = [
  "codex",
  "claude",
  "antigravity",
  "grok",
  "dsh",
  "pi",
];
/** A rule, by an id of its own while it is edited. */
export type Mapping = { id: number; rule: ProviderPriceMapping };

/** What a provider calls a model, and the model that is priced as. */
export default function ProviderPriceMappings({
  mappings,
  models,
  disabled,
  fail,
  onChange,
}: {
  mappings: Mapping[];
  /** The models there are prices of. */
  models: string[];
  disabled: boolean;
  fail: (message: string) => void;
  onChange: (change: (now: Mapping[]) => Mapping[]) => void;
}) {
  const { key: instanceKey } = useInstance();
  const [providers, setProviders] = useState<
    Partial<Record<Client, { id: string; name: string }[]>>
  >({});
  useEffect(() => {
    let disposed = false;
    const instance = currentInstance();
    void readGatewayDirectory().then(
      (items) => {
        if (disposed || currentInstance() !== instance) return;
        setProviders(
          Object.fromEntries(
            items.map((item) => [
              usageClient(item.clientId),
              item.providers.map(({ id, name }) => ({ id, name })),
            ]),
          ),
        );
      },
      (e) => {
        if (!disposed && currentInstance() === instance)
          fail(errorOf(e).message);
      },
    );
    return () => {
      disposed = true;
    };
  }, [instanceKey, fail]);
  const change = (id: number, patch: Partial<ProviderPriceMapping>) =>
    onChange((now) =>
      now.map((one) =>
        one.id === id ? { ...one, rule: { ...one.rule, ...patch } } : one,
      ),
    );
  return mappings.map(({ id, rule }, index) => {
    const known = providers[rule.client] ?? [];
    return (
      <fieldset key={id} disabled={disabled} className="price-mapping-rule">
        <div className="price-mapping-heading">
          <label>
            <input
              type="checkbox"
              aria-label={tr`启用映射 ${index + 1}`}
              checked={rule.enabled}
              onChange={(e) => change(id, { enabled: e.target.checked })}
            />
            {tr`启用`}
          </label>
          <button
            type="button"
            className="icon-button"
            aria-label={tr`删除映射 ${index + 1}`}
            onClick={() =>
              onChange((now) => now.filter((one) => one.id !== id))
            }
          >
            <Trash2 size={14} />
          </button>
        </div>
        <div className="usage-price-fields">
          <label className="usage-field">
            {tr`平台${sense}`}
            <select
              value={rule.client}
              onChange={(e) =>
                change(id, {
                  client: e.target.value as Client,
                  provider: "",
                })
              }
            >
              {clients.map((client) => (
                <option key={client} value={client}>
                  {clientName(client)}
                </option>
              ))}
            </select>
          </label>
          <label className="usage-field">
            {tr`供应商`}
            <select
              value={rule.provider}
              onChange={(e) => change(id, { provider: e.target.value })}
            >
              <option value="">{tr`选择供应商`}</option>
              {rule.provider &&
                !known.some(({ id }) => id === rule.provider) && (
                  <option value={rule.provider}>{tr`已删除供应商`}</option>
                )}
              {known.map(({ id, name }) => (
                <option key={id} value={id}>
                  {name}
                </option>
              ))}
            </select>
          </label>
          <label className="usage-field">
            {tr`匹配字段`}
            <select
              value={rule.matchOn}
              onChange={(e) =>
                change(id, { matchOn: e.target.value as typeof rule.matchOn })
              }
            >
              <option value="request">{tr`请求模型`}</option>
              <option value="response">{tr`响应模型`}</option>
            </select>
          </label>
          <label className="usage-field">
            {tr`模型 ID`}
            <input
              required
              maxLength={256}
              value={rule.fromModel}
              onChange={(e) => change(id, { fromModel: e.target.value })}
            />
          </label>
        </div>
        <label className="usage-field">
          {tr`按这个模型的价格计`}
          <input
            required
            maxLength={256}
            list={`usage-mapping-targets-${id}`}
            value={rule.toModel}
            onChange={(e) => change(id, { toModel: e.target.value })}
          />
          <datalist id={`usage-mapping-targets-${id}`}>
            {models
              .filter((model) =>
                model.toLowerCase().includes(rule.toModel.toLowerCase()),
              )
              .slice(0, 100)
              .map((model) => (
                <option key={model} value={model} />
              ))}
          </datalist>
        </label>
      </fieldset>
    );
  });
}
