import { useEffect, useMemo, useRef, useState } from "react";
import { Plus, Trash2 } from "lucide-react";
import { Drawer } from "./Drawer";
import { readGatewayDirectory } from "./gateway-directory";
import { currentInstance, useInstance } from "./instance";
import { errorOf } from "./types";
import { useTransientError } from "./transient-error";
import type {
  PricingConfig,
  PricingView,
  ProviderPriceMapping,
} from "./usage-types";
import { confirmAction } from "./confirmation";
type MappingEntry = { id: number; rule: ProviderPriceMapping };
export default function ProviderPriceMappings({
  view,
  busy,
  save,
  close,
}: {
  view: PricingView;
  busy: boolean;
  save: (config: PricingConfig, revision?: string) => Promise<void>;
  close: () => void;
}) {
  const nextId = useRef(0);
  const [entries, setEntries] = useState<MappingEntry[]>(() =>
    structuredClone(view.config.providerMappings ?? []).map((rule) => ({
      id: ++nextId.current,
      rule,
    })),
  );
  const draft = useMemo(() => entries.map((e) => e.rule), [entries]);
  const modelIds = useMemo(() => Object.keys(view.models), [view.models]);
  const original = useRef(JSON.stringify(draft));
  const baseline = useRef(view.revision);
  const [retry, setRetry] = useState(false),
    [error, setError] = useTransientError();
  const { key: instanceKey, knowsPi } = useInstance();
  const [providers, setProviders] = useState<
    Record<ProviderPriceMapping["client"], { id: string; name: string }[]>
  >({ codex: [], claude: [], antigravity: [], grok: [], dsh: [], pi: [] });
  useEffect(() => {
    let disposed = false;
    const instance = currentInstance();
    void readGatewayDirectory()
      .then((items) => {
        if (disposed || currentInstance() !== instance) return;
        const mapped = Object.fromEntries(
          items.map((item) => [
            item.clientId === "agy" ? "antigravity" : item.clientId,
            item.providers.map(({ id, name }) => ({ id, name })),
          ]),
        );
        setProviders((prev) => ({ ...prev, ...mapped }));
      })
      .catch((e) => {
        if (!disposed && currentInstance() === instance)
          setError(errorOf(e).message);
      });
    return () => {
      disposed = true;
    };
  }, [instanceKey]);
  const change = (id: number, patch: Partial<ProviderPriceMapping>) =>
    setEntries((prev) =>
      prev.map((entry) =>
        entry.id === id ? { ...entry, rule: { ...entry.rule, ...patch } } : entry,
      ),
    );
  const leave = async () => {
    if (
      !busy &&
      (JSON.stringify(draft) === original.current ||
        (await confirmAction("放弃未保存的计价映射？")))
    )
      close();
  };
  return (
    <Drawer title="供应商计价映射" onClose={() => void leave()}>
      <form
        onSubmit={(e) => {
          e.preventDefault();
          setError("");
          const rules = draft.map((r) => ({
            ...r,
            fromModel: r.fromModel.trim(),
            toModel: r.toModel.trim(),
          }));
          if (rules.some((r) => !r.provider || !r.fromModel || !r.toModel)) {
            setError("请填写供应商和完整模型 ID");
            return;
          }
          void save(
            { ...view.config, providerMappings: rules },
            retry ? view.revision : baseline.current,
          )
            .then(close)
            .catch((e) => {
              setError(errorOf(e).message);
              setRetry(true);
            });
        }}
      >
        <div className="price-mapping-list">
          {entries.map(({ id, rule }, index) => (
            <fieldset
              key={id}
              disabled={busy}
              className="price-mapping-rule"
            >
              <div className="price-mapping-heading">
                <label>
                  <input
                    type="checkbox"
                    aria-label={`启用映射 ${index + 1}`}
                    checked={rule.enabled}
                    onChange={(e) =>
                      change(id, { enabled: e.target.checked })
                    }
                  />
                  启用
                </label>
                <button
                  type="button"
                  className="icon-button"
                  aria-label={`删除映射 ${index + 1}`}
                  onClick={() =>
                    setEntries((prev) => prev.filter((entry) => entry.id !== id))
                  }
                >
                  <Trash2 size={14} />
                </button>
              </div>
              <div className="usage-price-fields">
                <label className="usage-field">
                  客户端
                  <select
                    value={rule.client}
                    onChange={(e) =>
                      change(id, {
                        client: e.target
                          .value as ProviderPriceMapping["client"],
                        provider: "",
                      })
                    }
                  >
                    <option value="codex">Codex</option>
                    <option value="claude">Claude Code</option>
                    <option value="antigravity">Antigravity</option>
                    <option value="grok">Grok Build</option>
                    <option value="dsh">DeepSeek Harness</option>
                    {/* A rule kept for pi stays readable where pi is not known. */}
                    {(knowsPi || rule.client === "pi") && (
                      <option value="pi">pi</option>
                    )}
                  </select>
                </label>
                <label className="usage-field">
                  供应商
                  <select
                    value={rule.provider}
                    onChange={(e) =>
                      change(id, { provider: e.target.value })
                    }
                  >
                    <option value="">选择供应商</option>
                    {!(providers[rule.client] ?? []).some(
                      (p) => p.id === rule.provider,
                    ) &&
                      rule.provider && (
                        <option value={rule.provider}>已删除供应商</option>
                      )}
                    {(providers[rule.client] ?? []).map((p) => (
                      <option key={p.id} value={p.id}>
                        {p.name}
                      </option>
                    ))}
                  </select>
                </label>
              </div>
              <label className="usage-field">
                匹配字段
                <select
                  value={rule.matchOn}
                  onChange={(e) =>
                    change(id, {
                      matchOn: e.target.value as "request" | "response",
                    })
                  }
                >
                  <option value="request">请求模型</option>
                  <option value="response">收到的响应模型</option>
                </select>
              </label>
              <label className="usage-field">
                精确模型 ID
                <input
                  required
                  maxLength={256}
                  value={rule.fromModel}
                  onChange={(e) => change(id, { fromModel: e.target.value })}
                />
              </label>
              <label className="usage-field">
                计价模型
                <input
                  required
                  maxLength={256}
                  list={`billing-model-${id}`}
                  value={rule.toModel}
                  onChange={(e) => change(id, { toModel: e.target.value })}
                />
                <datalist id={`billing-model-${id}`}>
                  {modelIds
                    .filter((modelId) =>
                      modelId
                        .toLowerCase()
                        .includes(rule.toModel.toLowerCase()),
                    )
                    .slice(0, 100)
                    .map((modelId) => (
                      <option key={modelId} value={modelId} />
                    ))}
                </datalist>
              </label>
            </fieldset>
          ))}
        </div>
        <button
          type="button"
          className="secondary"
          disabled={busy}
          onClick={() =>
            setEntries((prev) => [
              ...prev,
              {
                id: ++nextId.current,
                rule: {
                  client: "codex",
                  provider: "",
                  enabled: false,
                  matchOn: "request",
                  fromModel: "",
                  toModel: "",
                },
              },
            ])
          }
        >
          <Plus size={14} />
          添加映射
        </button>
        {error && (
          <p role="alert" className="form-error">
            {error}
          </p>
        )}
        <div className="usage-form-actions">
          <button
            type="button"
            className="secondary"
            disabled={busy}
            onClick={() => void leave()}
          >
            取消
          </button>
          <button className="primary" disabled={busy}>
            {busy ? "保存中…" : retry ? "重试" : "保存"}
          </button>
        </div>
      </form>
    </Drawer>
  );
}
