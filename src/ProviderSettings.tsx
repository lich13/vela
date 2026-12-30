import { localeTag, tr } from "./i18n";
import { useMemo, useState } from "react";
import { RefreshCw, Search } from "lucide-react";
import EditBar from "./EditBar";
import type { SaveProvider } from "./gateway-edit";
import { useProviderModels } from "./provider-models";
import {
  isInvalidModelId,
  sortEfforts,
  type ClientId,
  type Provider,
} from "./types";
import { useEdit } from "./use-edit";

/** A rule as it is edited, with the models still being typed. */
type Rule = { limited: boolean; selected: string[]; custom: string };

const typed = ({ custom }: Rule) =>
  custom
    .split(/[\n,，]/)
    .map((v) => v.trim())
    .filter(Boolean);
/** The models it comes to, those still being typed among them; null for every one. */
const allowed = (rule: Rule) =>
  rule.limited ? [...new Set([...rule.selected, ...typed(rule)])] : null;
const same = (a: Rule, b: Rule) =>
  JSON.stringify(allowed(a)) === JSON.stringify(allowed(b));
const malformed = (rule: Rule) =>
  typed(rule).some(isInvalidModelId)
    ? tr`请输入完整模型 ID，不支持通配符`
    : "";

/** Which models a provider is sent: every one, or those picked. */
export default function ProviderSettings({
  provider,
  clientId,
  revision,
  disabled = false,
  save,
}: {
  provider: Provider;
  clientId: ClientId;
  revision: string;
  disabled?: boolean;
  save: SaveProvider;
}) {
  const { allowedModels } = provider;
  const saved = useMemo(
    (): Rule => ({
      limited: allowedModels != null,
      selected: allowedModels ?? [],
      custom: "",
    }),
    [allowedModels],
  );
  const edit = useEdit({
    saved,
    revision,
    same,
    problem: (rule) => {
      const models = allowed(rule);
      if (!models) return "";
      return models.length
        ? malformed(rule)
        : tr`白名单至少选择一个模型`;
    },
    save: ({ value, revision }) =>
      save(
        {
          op: "policyProvider",
          id: provider.id,
          allowedModels: allowed(value),
        },
        revision,
        tr`白名单已保存`,
      ),
  });
  const { limited, selected, custom } = edit.value;
  const change = (patch: Partial<Rule>) =>
    edit.change((rule) => ({ ...rule, ...patch }));
  const saving = edit.busy;
  const [query, setQuery] = useState("");
  const {
    catalog,
    loading,
    error: catalogError,
    load,
  } = useProviderModels(clientId, provider.id, provider.quotaVersion);
  const selectedSet = useMemo(() => new Set(selected), [selected]);
  const add = () => {
    const problem = malformed(edit.value);
    if (!problem)
      change({
        limited: true,
        selected: [...new Set([...selected, ...typed(edit.value)])],
        custom: "",
      });
    edit.setError(problem);
  };
  const models = [...new Set([...selected, ...(catalog?.models ?? [])])].filter(
    (v) => v.toLowerCase().includes(query.toLowerCase()),
  );
  return (
    <form
      className="gateway-form provider-settings"
      onSubmit={(e) => {
        e.preventDefault();
        void edit.submit();
      }}
    >
      <div className="segmented" role="group" aria-label={tr`模型规则`}>
        <button
          type="button"
          aria-pressed={!limited}
          disabled={saving}
          onClick={() => change({ limited: false })}
        >
          {tr`不限模型`}
        </button>
        <button
          type="button"
          aria-pressed={limited}
          disabled={saving}
          onClick={() => change({ limited: true })}
        >
          {tr`白名单`}
        </button>
      </div>
      <div className="model-search">
        <div className="search">
          <Search size={15} />
          <input
            aria-label={tr`搜索模型`}
            placeholder={tr`搜索模型 ID`}
            value={query}
            onChange={(e) => setQuery(e.target.value)}
          />
        </div>
        <button
          type="button"
          className="icon-button"
          aria-label={tr`刷新模型列表`}
          disabled={
            loading ||
            !!(catalog?.retryAt && catalog.retryAt > Date.now() / 1000)
          }
          onClick={() => void load(true)}
        >
          <RefreshCw size={15} className={loading ? "spin" : ""} />
        </button>
      </div>
      {catalogError && (
        <div className="form-error" role="status">
          {catalogError}
        </div>
      )}
      {catalog?.stale && (
        <p className="muted">
          {tr`配置已变化，当前显示旧缓存；手动刷新后才用于本地模型并集。`}
        </p>
      )}
      <div className="model-options" aria-label={tr`可选模型`}>
        {!models.length && (
          <div className="model-empty">
            {loading ? tr`正在读取模型…` : tr`没有匹配模型`}
          </div>
        )}
        {models.map((model) => (
          <label
            key={model}
            title={(() => {
              const meta = catalog?.metadata?.[model];
              return meta
                ? [
                    meta.name,
                    meta.context
                      ? tr`上下文 ${meta.context.toLocaleString(localeTag())}`
                      : null,
                    meta.output
                      ? tr`输出上限 ${meta.output.toLocaleString(localeTag())}`
                      : null,
                    meta.reasoningEfforts
                      ? tr`推理档位 ${sortEfforts(Object.keys(meta.reasoningEfforts)).join(" / ")}`
                      : null,
                    `models.dev · ${meta.sources.join(" / ")}`,
                  ]
                    .filter(Boolean)
                    .join(" · ")
                : model;
            })()}
          >
            <input
              type="checkbox"
              disabled={saving}
              checked={selectedSet.has(model)}
              onChange={(e) => {
                change({
                  limited: true,
                  selected: e.target.checked
                    ? [...selected, model]
                    : selected.filter((v) => v !== model),
                });
              }}
            />
            <span title={model}>{model}</span>
          </label>
        ))}
      </div>
      <label className="model-manual">
        {tr`手动添加模型 ID`}
        <textarea
          rows={2}
          value={custom}
          disabled={saving}
          onChange={(e) =>
            change({
              custom: e.target.value,
              // Typing one asks for a whitelist, as ticking one does.
              ...(e.target.value.trim() && { limited: true }),
            })
          }
        />
      </label>
      <button
        type="button"
        className="text-button"
        disabled={saving || !custom.trim()}
        onClick={add}
      >
        {tr`添加到白名单`}
      </button>
      <EditBar edit={edit} disabled={disabled} />
    </form>
  );
}
