import { listOf, tr } from "./i18n";
import { useEffect, useId, useMemo, useState } from "react";
import {
  ArrowRight,
  ChevronDown,
  ChevronRight,
  Plus,
  RefreshCw,
  Trash2,
} from "lucide-react";
import { command } from "./bridge";
import EditBar from "./EditBar";
import type { SaveProvider } from "./gateway-edit";
import { useProviderModels } from "./provider-models";
import { isInvalidModelId, type Provider } from "./types";
import { useEdit } from "./use-edit";

const MANUAL = "__manual_model__";
const FAMILY_PREFIX = "family:";
const FAMILIES = [
  ["fable", "Fable"],
  ["opus", "Opus"],
  ["sonnet", "Sonnet"],
  ["haiku", "Haiku"],
] as const;
type Family = (typeof FAMILIES)[number][0];
type Target = { to: string; manual: boolean };
type Row = Target & { key: number; from: string };

/** The first mapping that cannot be saved, as a message naming its row. */
function problem(families: [string, string][], pairs: [string, string][]) {
  for (const [label, to] of families)
    if (isInvalidModelId(to)) return tr`${label} 请输入完整模型 ID，不支持通配符`;
  for (const [index, [from, to]] of pairs.entries()) {
    const row = tr`映射 ${index + 1}`;
    if (!from || !to) return tr`${row} 未填写完整，请补全或删除`;
    if (
      isInvalidModelId(from) ||
      isInvalidModelId(to) ||
      from.startsWith(FAMILY_PREFIX)
    )
      return tr`${row} 请输入完整模型 ID，不支持通配符`;
    if (from === to) return tr`${row} 的请求模型与上游模型相同，无需映射`;
    const first = pairs.findIndex(([other]) => other === from);
    if (first !== index) return tr`${row} 与映射 ${first + 1} 的请求模型重复`;
  }
  return "";
}

const familyKey = (family: Family) => `${FAMILY_PREFIX}${family}`;

type Mapping = { families: Record<Family, Target>; rows: Row[] };
const mappingOf = (map: Provider["modelMap"]): Mapping => ({
  families: Object.fromEntries(
    FAMILIES.map(([family]) => [
      family,
      { to: map[familyKey(family)] ?? "", manual: false },
    ]),
  ) as Record<Family, Target>,
  rows: Object.entries(map)
    .filter(([from]) => !FAMILIES.some(([family]) => from === familyKey(family)))
    .map(([from, to], key) => ({ key, from, to, manual: false })),
});
/** What is mapped, whichever way it was filled in. */
const mapped = ({ families, rows }: Mapping) =>
  JSON.stringify([
    FAMILIES.map(([family]) => families[family].to),
    rows.map(({ from, to }) => [from, to]),
  ]);
const same = (a: Mapping, b: Mapping) => mapped(a) === mapped(b);
/** The mapping as it is written: what is filled in, by its trimmed names. */
const filled = ({ families, rows }: Mapping) => ({
  chosen: FAMILIES.map(
    ([family, label]) => [family, label, families[family].to.trim()] as const,
  ).filter(([, , to]) => to),
  pairs: rows.map((row) => [row.from.trim(), row.to.trim()] as [string, string]),
});

/** Which upstream model each model Claude Code asks for is sent as. */
export default function ClaudeModelMapping({
  provider,
  revision,
  disabled,
  save,
}: {
  provider: Provider;
  revision: string;
  disabled?: boolean;
  save: SaveProvider;
}) {
  const saved = useMemo(
    () => mappingOf(provider.modelMap),
    [provider.modelMap],
  );
  const edit = useEdit({
    saved,
    revision,
    same,
    problem: (value) => {
      const { chosen, pairs } = filled(value);
      return problem(
        chosen.map(([, label, to]) => [label, to]),
        pairs,
      );
    },
    save: ({ value, revision }) => {
      const { chosen, pairs } = filled(value);
      return save(
        {
          op: "modelMapProvider",
          id: provider.id,
          mapping: Object.fromEntries([
            ...chosen.map(([family, , to]) => [familyKey(family), to]),
            ...pairs,
          ]),
        },
        revision,
        tr`模型映射已保存`,
      );
    },
  });
  const { families, rows } = edit.value;
  const { busy } = edit;
  const setRows = (patch: (rows: Row[]) => Row[]) =>
    edit.change((old) => ({ ...old, rows: patch(old.rows) }));
  const [exactOpen, setExactOpen] = useState(rows.length > 0);
  // The provider's own catalog: what an upstream model is picked from.
  const {
    models,
    loading,
    error: catalogError,
    load,
  } = useProviderModels("claude", provider.id);
  // Every model the Claude gateway lists: what a client may ask for.
  const [known, setKnown] = useState<string[]>([]);
  // What Claude clients did ask for lately; null until that is known.
  const [requested, setRequested] = useState<
    { model: string; count: number; family?: string | null }[] | null
  >(null);
  const suggestions = useId();
  const exactPanel = useId();
  useEffect(() => {
    let gone = false;
    void command("get_gateway_models", { clientId: "claude" })
      .then((view) => {
        if (!gone) setKnown(view.models.map((model) => model.id));
      })
      // Suggestions only: the request model stays typeable without them.
      .catch(() => {});
    void command("get_claude_requested_models")
      .then((list) => {
        if (!gone && Array.isArray(list)) setRequested(list);
      })
      // A hint only: the families map the same without it.
      .catch(() => {});
    return () => {
      gone = true;
    };
  }, []);
  const change = (key: number, patch: Partial<Row>) =>
    setRows((old) =>
      old.map((row) => (row.key === key ? { ...row, ...patch } : row)),
    );
  const changeFamily = (family: Family, patch: Partial<Target>) =>
    edit.change(({ families, rows }) => ({
      families: { ...families, [family]: { ...families[family], ...patch } },
      rows,
    }));
  const options = (current: string) =>
    [...new Set([current, ...models])].filter(Boolean).map((model) => (
      <option key={model} value={model}>
        {model}
      </option>
    ));
  return (
    <form
      className="gateway-form model-mapping"
      onSubmit={(e) => {
        e.preventDefault();
        void edit.submit();
      }}
    >
      <div className="model-mapping-families">
        {FAMILIES.map(([family, label]) => {
          const target = families[family];
          const asked = requested?.filter((entry) => entry.family === family);
          return (
            <div className="model-mapping-family" key={family}>
              <span className="model-mapping-family-name">{label}</span>
              <ArrowRight size={14} aria-hidden="true" />
              <select
                aria-label={tr`${label} 上游模型`}
                disabled={busy}
                value={target.manual ? MANUAL : target.to}
                onChange={(e) =>
                  changeFamily(
                    family,
                    e.target.value === MANUAL
                      ? { manual: true }
                      : { manual: false, to: e.target.value },
                  )
                }
              >
                <option value="">{tr`不映射`}</option>
                {options(target.to)}
                <option value={MANUAL}>{tr`手动填写…`}</option>
              </select>
              {target.manual && (
                <input
                  className="model-mapping-custom"
                  aria-label={tr`${label} 自定义模型 ID`}
                  value={target.to}
                  maxLength={256}
                  spellCheck={false}
                  disabled={busy}
                  placeholder={tr`完整模型 ID，留空则不映射`}
                  onChange={(e) => changeFamily(family, { to: e.target.value })}
                />
              )}
              {asked && (
                <p
                  className="muted model-mapping-asked"
                  data-testid={`asked-${family}`}
                >
                  {asked.length
                    ? tr`Claude Code 近期实际请求：${listOf(
                        asked.map((entry) => `${entry.model} ×${entry.count}`),
                      )}`
                    : tr`近 7 天未请求`}
                </p>
              )}
            </div>
          );
        })}
      </div>
      <button
        type="button"
        className="text-button model-mapping-toggle"
        aria-expanded={exactOpen}
        aria-controls={exactPanel}
        onClick={() => setExactOpen((open) => !open)}
      >
        {exactOpen ? <ChevronDown size={14} /> : <ChevronRight size={14} />}
        {rows.length > 0
          ? tr`按模型 ID 单独指定（${rows.length}）`
          : tr`按模型 ID 单独指定`}
      </button>
      {exactOpen && (
        <div className="model-mapping-exact" id={exactPanel}>
          {rows.length > 0 && (
            <div className="model-mapping-list">
              <div className="model-mapping-row model-mapping-head">
                <span>{tr`请求模型`}</span>
                <span />
                <span>{tr`上游模型`}</span>
              </div>
              {rows.map((row, index) => (
                <div className="model-mapping-row" key={row.key}>
                  <input
                    aria-label={tr`映射 ${index + 1} 请求模型`}
                    list={suggestions}
                    value={row.from}
                    maxLength={256}
                    spellCheck={false}
                    disabled={busy}
                    placeholder={tr`完整模型 ID`}
                    onChange={(e) => change(row.key, { from: e.target.value })}
                  />
                  <ArrowRight size={14} aria-hidden="true" />
                  <select
                    aria-label={tr`映射 ${index + 1} 上游模型`}
                    disabled={busy}
                    value={row.manual ? MANUAL : row.to}
                    onChange={(e) =>
                      change(
                        row.key,
                        e.target.value === MANUAL
                          ? { manual: true }
                          : { manual: false, to: e.target.value },
                      )
                    }
                  >
                    <option value="">{tr`选择上游模型`}</option>
                    {options(row.to)}
                    <option value={MANUAL}>{tr`手动填写…`}</option>
                  </select>
                  <button
                    type="button"
                    className="icon-button"
                    aria-label={tr`删除映射 ${index + 1}`}
                    title={tr`删除`}
                    disabled={busy}
                    onClick={() =>
                      setRows((old) => old.filter((r) => r.key !== row.key))
                    }
                  >
                    <Trash2 size={14} />
                  </button>
                  {row.manual && (
                    <input
                      className="model-mapping-custom"
                      aria-label={tr`映射 ${index + 1} 自定义模型 ID`}
                      value={row.to}
                      maxLength={256}
                      spellCheck={false}
                      disabled={busy}
                      placeholder={tr`完整模型 ID`}
                      onChange={(e) => change(row.key, { to: e.target.value })}
                    />
                  )}
                </div>
              ))}
            </div>
          )}
          <datalist id={suggestions}>
            {[
              ...new Set([
                ...(requested ?? []).map((entry) => entry.model),
                ...known,
                ...models,
              ]),
            ].map((model) => (
              <option key={model} value={model} />
            ))}
          </datalist>
        </div>
      )}
      <p className="muted model-mapping-note">{tr`未映射的模型按原名转发`}</p>
      <div className="model-mapping-actions">
        <button
          type="button"
          className="text-button"
          disabled={busy}
          onClick={() => {
            setExactOpen(true);
            setRows((old) => [
              ...old,
              {
                key: Math.max(-1, ...old.map(({ key }) => key)) + 1,
                from: "",
                to: "",
                manual: false,
              },
            ]);
          }}
        >
          <Plus size={14} />
          {tr`添加映射`}
        </button>
        <button
          type="button"
          className="text-button"
          disabled={loading || busy}
          onClick={() => void load(true)}
        >
          <RefreshCw size={14} className={loading ? "spin" : ""} />
          {tr`刷新模型列表`}
        </button>
      </div>
      {catalogError && (
        <p className="form-error" role="status">
          {catalogError}
        </p>
      )}
      <EditBar edit={edit} disabled={disabled} />
    </form>
  );
}
