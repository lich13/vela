import { Fragment, useState } from "react";
import { Plus, RotateCcw, Trash2 } from "lucide-react";
import type { Json, Path } from "./claude-settings";
import {
  Scalar,
  Setting,
  sourceOnly,
  type Editing,
} from "./config-controls";
import { JsonRoot, JsonSettings } from "./ConfigJson";
import { piSecret } from "./pi-config";
import {
  covered,
  describePiPath,
  piFields,
  piGroups,
  type PiField,
} from "./pi-fields";

const same = (a: Json | undefined, b: Json | undefined) =>
  JSON.stringify(a) === JSON.stringify(b);

function Reset({
  name,
  path,
  value,
  editing,
}: {
  name: string;
  path: Path;
  value: Json | undefined;
  editing: Editing;
}) {
  return (
    <button
      className="icon-button"
      aria-label={`${name}恢复默认`}
      title="恢复默认"
      disabled={value === undefined}
      onClick={() => editing.change(path, undefined)}
    >
      <RotateCcw size={14} />
    </button>
  );
}

/** A setting that takes values of more than one JSON type. */
function Choice({ field, editing }: { field: PiField; editing: Editing }) {
  const name = field.section ? `${field.section} ${field.label}` : field.label;
  const value = editing.get(field.path);
  const choices = field.choices ?? [];
  const index = choices.findIndex(([v]) => same(v, value));
  const initial = choices.find(([v]) => same(v, field.initial))?.[1];
  return (
    <div className="setting-row">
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
            {initial ? `默认（${initial}）` : "默认"}
          </option>
          {value !== undefined && index < 0 && (
            <option value="other">
              {`未列出的值（${JSON.stringify(value)}），保存时原样保留`}
            </option>
          )}
          {choices.map(([, label], i) => (
            <option key={i} value={i}>
              {label}
            </option>
          ))}
        </select>
        <Reset
          name={name}
          path={field.path}
          value={value}
          editing={editing}
        />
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
    <div className="setting-row">
      <label htmlFor={field.path.join(".")} title={field.hint}>
        {field.label}
      </label>
      <div className="setting-value">
        <select
          aria-label={`${name}方式`}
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
            {initial === undefined ? "默认" : `默认（${initial}）`}
          </option>
          <option value="word">{label}</option>
          <option value="number">数值</option>
          {mode === "other" && (
            <option value="other">
              {`未列出的值（${JSON.stringify(value)}），保存时原样保留`}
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
        <Reset
          name={name}
          path={field.path}
          value={value}
          editing={editing}
        />
      </div>
    </div>
  );
}

function Rows({ fields, editing }: { fields: PiField[]; editing: Editing }) {
  return fields.map((field, i) => (
    <Fragment key={field.path.join(".")}>
      {field.section && field.section !== fields[i - 1]?.section && (
        <h3 className="settings-section">{field.section}</h3>
      )}
      {field.choices ? (
        <Choice field={field} editing={editing} />
      ) : field.keyword ? (
        <Amount field={field} editing={editing} />
      ) : (
        <Setting field={field} editing={editing} />
      )}
    </Fragment>
  ));
}

/** Per-model compaction tokens, keyed by the exact `provider/modelId`. */
function CompactionOverrides({ editing }: { editing: Editing }) {
  const path = ["compaction", "modelOverrides"];
  const value = editing.get(path);
  const [model, setModel] = useState("");
  const fixed =
    value !== undefined &&
    (!value || typeof value !== "object" || Array.isArray(value));
  const rows = value && !fixed ? Object.entries(value) : [];
  const valid =
    /^[^/\s]+\/\S+$/.test(model.trim()) &&
    !rows.some(([key]) => key === model.trim());
  return (
    <section className="settings-list-group">
      <h3 title={describePiPath(path)}>按模型压缩</h3>
      {fixed && sourceOnly}
      {rows.map(([key, entry]) => (
        <div className="pi-override-row" key={key}>
          <code title={key}>{key}</code>
          {entry && typeof entry === "object" && !Array.isArray(entry) ? (
            (["reserveTokens", "keepRecentTokens"] as const).map((token) => (
              <Scalar
                key={token}
                value={entry[token]}
                path={[...path, key, token]}
                editing={editing}
                label={`${key} ${token === "reserveTokens" ? "预留 token" : "保留最近 token"}`}
                field={{
                  path: [...path, key, token],
                  label: token,
                  kind: "number",
                  min: 0,
                }}
              />
            ))
          ) : (
            <>{sourceOnly}</>
          )}
          <button
            className="icon-button"
            aria-label={`删除 ${key} 的压缩设置`}
            onClick={() => editing.change([...path, key], undefined)}
          >
            <Trash2 size={14} />
          </button>
        </div>
      ))}
      {!fixed && (
        <form
          className="settings-list-row"
          onSubmit={(e) => {
            e.preventDefault();
            if (!valid) return;
            editing.change([...path, model.trim()], {});
            setModel("");
          }}
        >
          <input
            aria-label="按模型压缩 新模型"
            placeholder="provider/modelId"
            autoComplete="off"
            spellCheck={false}
            value={model}
            onChange={(e) => setModel(e.target.value)}
          />
          <button
            className="icon-button"
            aria-label="确认添加按模型压缩"
            disabled={!valid}
          >
            <Plus size={15} />
          </button>
        </form>
      )}
    </section>
  );
}

/**
 * pi packages: a source as text, or an object with a source and filters of
 * the package's resources, which stays as it is written.
 */
function Packages({ editing }: { editing: Editing }) {
  const path = ["packages"];
  const value = editing.get(path);
  const [draft, setDraft] = useState("");
  const fixed = value !== undefined && !Array.isArray(value);
  const entries = Array.isArray(value) ? value : [];
  return (
    <section className="settings-list-group">
      <h3 title={describePiPath(path)}>包</h3>
      {fixed && sourceOnly}
      {entries.map((entry, i) => (
        <div className="settings-list-row" key={i}>
          {typeof entry === "string" ? (
            <Scalar
              value={entry}
              path={[...path, i]}
              editing={editing}
              label={`包 ${i + 1}`}
              field={{ path, label: "包", kind: "text" }}
            />
          ) : (
            <span className="config-readonly">
              <code>
                {entry &&
                typeof entry === "object" &&
                !Array.isArray(entry) &&
                typeof entry.source === "string"
                  ? entry.source
                  : JSON.stringify(entry)}
              </code>
              含资源筛选，在原文中编辑
            </span>
          )}
          <button
            className="icon-button"
            aria-label={`删除包 ${i + 1}`}
            onClick={() => editing.change([...path, i], undefined)}
          >
            <Trash2 size={14} />
          </button>
        </div>
      ))}
      {!fixed && (
        <form
          className="settings-list-row"
          onSubmit={(e) => {
            e.preventDefault();
            const source = draft.trim();
            if (!source) return;
            if (Array.isArray(value))
              editing.change([...path, value.length], source);
            else editing.change(path, [source]);
            setDraft("");
          }}
        >
          <input
            aria-label="添加包"
            placeholder="npm:名称、git:地址或本地路径"
            autoComplete="off"
            spellCheck={false}
            value={draft}
            onChange={(e) => setDraft(e.target.value)}
          />
          <button
            className="icon-button"
            aria-label="确认添加包"
            disabled={!draft.trim()}
          >
            <Plus size={15} />
          </button>
        </form>
      )}
    </section>
  );
}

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
      label="pi 设置分组"
      className="pi-settings"
      groups={piGroups}
      text={text}
      onChange={onChange}
      secret={piSecret}
    >
      {({ group, value, editing }) => (
        <>
          <Rows fields={piFields[group]} editing={editing} />
          {group === "会话与压缩" && <CompactionOverrides editing={editing} />}
          {group === "资源" && <Packages editing={editing} />}
          {group === "高级" && (
            <JsonRoot
              value={value}
              editing={editing}
              hidden={Object.entries(value)
                .filter(([key, v]) => covered([key], v))
                .map(([key]) => key)}
              describe={describePiPath}
            />
          )}
        </>
      )}
    </JsonSettings>
  );
}
