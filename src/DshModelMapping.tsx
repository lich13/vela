import { tr } from "./i18n";
import { useMemo } from "react";
import { useDshCatalog } from "./dsh-catalog";
import EditBar from "./EditBar";
import type { SaveProvider } from "./gateway-edit";
import { useProviderModels } from "./provider-models";
import type { Provider } from "./types";
import { useEdit } from "./use-edit";

const MANUAL = "__manual_model__";
type Mapping = {
  models: Record<string, string | null>;
  /** The slots whose model is typed rather than picked. */
  manual: string[];
};
const same = (a: Mapping, b: Mapping) =>
  JSON.stringify(a.models) === JSON.stringify(b.models);

/** Which upstream model each of DSH's own is sent as, or that it is not taken. */
export default function DshModelMapping({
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
  const catalog = useDshCatalog();
  const saved = useMemo(
    (): Mapping => ({ models: { ...provider.dshModels }, manual: [] }),
    [provider.dshModels],
  );
  const edit = useEdit({
    saved,
    revision,
    same,
    save: ({ value, revision }) =>
      save(
        {
          op: "dshModelsProvider",
          id: provider.id,
          mapping: Object.fromEntries(
            Object.entries(value.models).map(([id, model]) => [
              id,
              model?.trim() || null,
            ]),
          ),
        },
        revision,
        tr`模型映射已保存`,
      ),
  });
  const { models: mapping, manual } = edit.value;
  const { busy } = edit;
  const {
    models,
    loading,
    error: listError,
    load,
  } = useProviderModels("dsh", provider.id);
  const rows = [...catalog.models];
  for (const id of Object.keys(mapping))
    if (!rows.some((m) => m.id === id)) rows.push({ id, name: id });
  const update = (id: string, value: string) =>
    edit.change((old) => ({
      ...old,
      models: { ...old.models, [id]: value || null },
    }));
  const pick = (id: string, value: string) => {
    const typed = value === MANUAL;
    edit.change((old) => ({
      ...old,
      manual: typed
        ? [...old.manual, id]
        : old.manual.filter((other) => other !== id),
    }));
    if (!typed) update(id, value);
  };
  return (
    <form
      className="gateway-form"
      onSubmit={(e) => {
        e.preventDefault();
        void edit.submit();
      }}
    >
      {rows.map(({ id, name }) => {
        const value = mapping[id] ?? "";
        const options = [...new Set([value, ...models])].filter(Boolean);
        return (
          <div className="dsh-mapping-row" key={id}>
            <label title={id}>
              <span>{name || id}</span>
              {name !== id && <small className="muted">{id}</small>}
              <select
                aria-label={tr`${name || id} 上游模型`}
                disabled={busy}
                value={manual.includes(id) ? MANUAL : value}
                onChange={(e) => pick(id, e.target.value)}
              >
                <option value="">{tr`不承接`}</option>
                {options.map((model) => (
                  <option key={model} value={model}>
                    {model}
                  </option>
                ))}
                <option value={MANUAL}>{tr`手动填写…`}</option>
              </select>
            </label>
            {manual.includes(id) && (
              <input
                aria-label={tr`${name || id} 自定义模型 ID`}
                value={value}
                maxLength={256}
                disabled={busy}
                placeholder={tr`完整模型 ID`}
                onChange={(e) => update(id, e.target.value)}
              />
            )}
          </div>
        );
      })}
      {!rows.length && (
        <p className="muted">
          {catalog.loading ? tr`正在读取模型…` : tr`没有可用模型`}
        </p>
      )}
      <div className="model-mapping-actions">
        <button
          type="button"
          className="secondary"
          disabled={catalog.loading || busy}
          onClick={() => void catalog.refresh()}
        >
          {tr`刷新官方模型`}
        </button>
        <button
          type="button"
          className="secondary"
          disabled={loading || busy}
          onClick={() => void load(true)}
        >
          {tr`刷新供应商模型`}
        </button>
      </div>
      {(catalog.error || listError) && (
        <p className="form-error" role="alert">
          {[catalog.error, listError].filter(Boolean).join(tr`；`)}
        </p>
      )}
      <EditBar edit={edit} disabled={disabled} />
    </form>
  );
}
