import { slot, tr, woven } from "./i18n";
import type { Json } from "./claude-settings";
import {
  AddRow,
  Box,
  Remove,
  Reset,
  Scalar,
  Sections,
  Setting,
  append,
  SourceOnly,
  type Editing,
} from "./config-controls";
import { setting } from "./ConfigForm";
import { JsonSettings } from "./ConfigJson";
import { piSecret } from "./pi-config";
import { covered, describePiPath, piFields, type PiField } from "./pi-fields";

const same = (a: Json | undefined, b: Json | undefined) =>
  JSON.stringify(a) === JSON.stringify(b);

/** A setting that takes values of more than one JSON type. */
function Choice({ field, editing }: { field: PiField; editing: Editing }) {
  const name = field.section ? `${field.section} ${field.label}` : field.label;
  const value = editing.get(field.path);
  const choices = field.choices ?? [];
  const index = choices.findIndex(([v]) => same(v, value));
  const initial = choices.find(([v]) => same(v, field.initial))?.[1];
  return (
    <div className="group-row setting-row" {...setting(field.path, { own: true })}>
      <label htmlFor={field.path.join(".")} title={field.hint}>
        {field.label}
      </label>
      <div className="setting-value">
        <select
          id={field.path.join(".")}
          aria-label={name}
          value={value === undefined ? "default" : index < 0 ? "other" : index}
          onChange={(e) => {
            const picked = e.target.value;
            if (picked === "default") editing.change(field.path, undefined);
            else if (picked !== "other")
              editing.change(field.path, choices[Number(picked)][0]);
          }}
        >
          <option value="default">
            {initial ? tr`默认（${initial}）` : tr`默认`}
          </option>
          {value !== undefined && index < 0 && (
            <option value="other">
              {tr`未列出的值（${JSON.stringify(value)}），保存时原样保留`}
            </option>
          )}
          {choices.map(([, label], i) => (
            <option key={i} value={i}>
              {label}
            </option>
          ))}
        </select>
        <Reset name={name} path={field.path} editing={editing} />
      </div>
    </div>
  );
}

/** A number that may be given as a word instead, such as `"disabled"`. */
function Amount({ field, editing }: { field: PiField; editing: Editing }) {
  const name = field.section ? `${field.section} ${field.label}` : field.label;
  const value = editing.get(field.path);
  const [word, label] = field.keyword!;
  const mode =
    value === undefined
      ? "default"
      : value === word
        ? "word"
        : typeof value === "number"
          ? "number"
          : "other";
  const initial =
    field.initial === word ? label : (field.initial as number | undefined);
  return (
    <div className="group-row setting-row" {...setting(field.path, { own: true })}>
      <label htmlFor={field.path.join(".")} title={field.hint}>
        {field.label}
      </label>
      <div className="setting-value">
        <select
          aria-label={tr`${name}方式`}
          value={mode}
          onChange={(e) => {
            const picked = e.target.value;
            if (picked === "default") editing.change(field.path, undefined);
            else if (picked === "word") editing.change(field.path, word);
            else if (picked === "number")
              editing.change(
                field.path,
                typeof field.initial === "number"
                  ? field.initial
                  : (field.min ?? 0),
              );
          }}
        >
          <option value="default">
            {initial === undefined ? tr`默认` : tr`默认（${initial}）`}
          </option>
          <option value="word">{label}</option>
          <option value="number">{tr`数值`}</option>
          {mode === "other" && (
            <option value="other">
              {tr`未列出的值（${JSON.stringify(value)}），保存时原样保留`}
            </option>
          )}
        </select>
        {mode === "number" && (
          <Scalar
            id={field.path.join(".")}
            value={value}
            path={field.path}
            editing={editing}
            label={name}
            field={field}
          />
        )}
        <Reset name={name} path={field.path} editing={editing} />
      </div>
    </div>
  );
}

/** Per-model compaction tokens, keyed by the exact `provider/modelId`. */
function CompactionOverrides({ editing }: { editing: Editing }) {
  const path = overrides.path;
  const value = editing.get(path);
  const fixed =
    value !== undefined &&
    (!value || typeof value !== "object" || Array.isArray(value));
  const rows = value && !fixed ? Object.entries(value) : [];
  return (
    <Box
      {...overrides}
      fixed={fixed}
      add={
        <AddRow
          label={overrides.label}
          placeholder="provider/modelId"
          valid={(model) =>
            /^[^/\s]+\/\S+$/.test(model) && !rows.some(([key]) => key === model)
          }
          add={(model) => editing.change([...path, model], {})}
        />
      }
    >
      {rows.map(([key, entry]) => (
        <div
          className="group-row setting-row"
          key={key}
          {...setting([...path, key])}
        >
          <span title={key}>{key}</span>
          <div className="setting-value">
            {entry && typeof entry === "object" && !Array.isArray(entry) ? (
              (
                [
                  ["reserveTokens", tr`预留 token`],
                  ["keepRecentTokens", tr`保留最近 token`],
                ] as const
              ).map(([token, label]) => (
                <Scalar
                  key={token}
                  value={entry[token]}
                  path={[...path, key, token]}
                  editing={editing}
                  label={`${key} ${label}`}
                  field={{
                    path: [...path, key, token],
                    label: token,
                    kind: "number",
                    min: 0,
                  }}
                />
              ))
            ) : (
              <SourceOnly path={[...path, key]} />
            )}
            <Remove
              label={tr`删除 ${key} 的压缩设置`}
              onClick={() => editing.change([...path, key], undefined)}
            />
          </div>
        </div>
      ))}
    </Box>
  );
}

/**
 * pi packages: a source as text, or an object with a source and filters of
 * the package's resources, which stays as it is written.
 */
function Packages({ editing }: { editing: Editing }) {
  const path = packages.path;
  const value = editing.get(path);
  return (
    <Box
      {...packages}
      fixed={value !== undefined && !Array.isArray(value)}
      add={
        <AddRow
          label={packages.label}
          placeholder={tr`npm:名称、git:地址或本地路径`}
          add={(source) => append(editing, path, source)}
        />
      }
    >
      {(Array.isArray(value) ? value : []).map((entry, i) => (
        <div className="group-row" key={i} {...setting([...path, i])}>
          {typeof entry === "string" ? (
            <Scalar
              value={entry}
              path={[...path, i]}
              editing={editing}
              label={tr`包 ${i + 1}`}
              field={{ path, label: tr`包`, kind: "text" }}
            />
          ) : (
            <>
              <span className="config-readonly">
                {woven(
                  tr`${slot(0)} 含资源筛选`,
                  <code>
                    {entry &&
                    typeof entry === "object" &&
                    !Array.isArray(entry) &&
                    typeof entry.source === "string"
                      ? entry.source
                      : JSON.stringify(entry)}
                  </code>,
                )}
              </span>
              <SourceOnly path={[...path, i]} />
            </>
          )}
          <Remove
            label={tr`删除包 ${i + 1}`}
            onClick={() => editing.change([...path, i], undefined)}
          />
        </div>
      ))}
    </Box>
  );
}
/** The boxes that are no curated field: what they set, and what they are called. */
const overrides = {
  path: ["compaction", "modelOverrides"],
  label: tr`按模型压缩`,
  hint: describePiPath(["compaction", "modelOverrides"]),
};
const packages = {
  path: ["packages"],
  label: tr`包`,
  hint: describePiPath(["packages"]),
};

/** pi's settings.json as a form, grouped by what the settings are for. */
export default function PiSettings({
  text,
  onChange,
}: {
  text: string;
  onChange: (text: string) => void;
}) {
  return (
    <JsonSettings
      label={tr`pi 设置分组`}
      fields={piFields}
      others={() => [
        { group: "compaction", ...overrides },
        { group: "resources", ...packages },
      ]}
      hidden={(key, value) => covered([key], value)}
      text={text}
      onChange={onChange}
      secret={piSecret}
      describe={describePiPath}
    >
      {({ group, editing }) => (
        <>
          <Sections fields={piFields[group]}>
            {(field) => {
              const key = field.path.join(".");
              return field.choices ? (
                <Choice key={key} field={field} editing={editing} />
              ) : field.keyword ? (
                <Amount key={key} field={field} editing={editing} />
              ) : (
                <Setting key={key} field={field} editing={editing} />
              );
            }}
          </Sections>
          {group === "compaction" && <CompactionOverrides editing={editing} />}
          {group === "resources" && <Packages editing={editing} />}
        </>
      )}
    </JsonSettings>
  );
}
