import { Fragment, useLayoutEffect, useRef, useState, type ComponentProps } from "react";
import {
  Plus,
  RotateCcw,
  TextCursorInput,
  ToggleLeft,
  Trash2,
} from "lucide-react";
import {
  countable,
  flag,
  managed,
  type Field,
  type Json,
  type Path,
} from "./claude-settings";
import "./styles/config-visual.css";

// The controls the forms of every configuration file are made of.

/** What a visual control reads and writes; the draft behind it is JSON, TOML or YAML. */
export type Editing = {
  guarded: boolean;
  get: (path: Path) => Json | undefined;
  change: (path: Path, value: Json | undefined, debounced?: boolean) => void;
  flush?: () => void;
  /** Values typed as passwords. Structure trees arrive with credentials already hidden. */
  secret: (path: Path) => boolean;
};
/** Shown in place of a control for values a form cannot hold. */
export const sourceOnly = <span className="config-readonly">在原文中编辑</span>;
/** Shared read-only masked secret indicator used across visual config editors. */
export const secretRow = (
  <>
    <span className="config-readonly">
      <code>••••••••</code>已设置
    </span>
    {sourceOnly}
  </>
);
/**
 * Secrets that cannot be edited safely in a single-line `<input type="password">`
 * (multi-line custom headers or any secret containing line breaks).
 */
export function sourceOnlySecret(
  path: Path,
  value: Json | undefined,
  editing: Editing,
): boolean {
  if (!editing.secret(path)) return false;
  if (String(path.at(-1)) === "ANTHROPIC_CUSTOM_HEADERS") return true;
  return typeof value === "string" && /[\r\n]/.test(value);
}
/**
 * A field that holds a credential. React writes the value of a controlled
 * input into the markup as well, so this one is only given it as a property.
 */
export function SecretInput({
  value,
  ...rest
}: ComponentProps<"input"> & { value: string }) {
  const ref = useRef<HTMLInputElement>(null);
  useLayoutEffect(() => {
    if (ref.current!.value !== value) ref.current!.value = value;
  });
  return <input ref={ref} type="password" defaultValue="" {...rest} />;
}
/** `on` is undefined while the key is absent and the client's default is not known. */
function Switch({
  id,
  label,
  on,
  unset,
  disabled,
  onChange,
}: {
  id?: string;
  label: string;
  on: boolean | undefined;
  unset?: boolean;
  disabled?: boolean;
  onChange: (on: boolean) => void;
}) {
  return (
    <span
      className="switch config-switch"
      data-state={!unset ? undefined : on === undefined ? "unknown" : "default"}
    >
      <input
        id={id}
        type="checkbox"
        role="switch"
        aria-label={label}
        checked={on === true}
        disabled={disabled}
        onChange={(e) => onChange(e.target.checked)}
      />
      <span>{unset ? "默认" : on ? "开启" : "关闭"}</span>
    </span>
  );
}
export function Scalar({
  id,
  value,
  path,
  editing,
  label,
  field,
}: {
  id?: string;
  value: Json | undefined;
  path: Path;
  editing: Editing;
  label: string;
  /** The curated field behind the row; without one the control follows the value. */
  field?: Field;
}) {
  const kind = field?.kind;
  const locked = editing.guarded && managed(path);
  const secret = editing.secret(path);
  const last = path.at(-1);
  // The text being typed; the file value shows again once the field loses focus.
  const [draft, setDraft] = useState<string | null>(null);
  // A 0 or 1 may be an amount after all, so the row says which and can be turned
  // over; the choice made there stays. Without one the row follows the value,
  // once the field it was typed into loses focus.
  const [turned, setTurned] = useState<boolean | null>(null);
  const state:
    | { on: boolean | undefined; write: (on: boolean) => Json | undefined }
    | undefined =
    secret || (field && kind !== "boolean")
      ? undefined
      : field?.presence
        ? {
            on:
              value === undefined
                ? undefined
                : typeof value === "string"
                  ? value.length > 0
                  : Boolean(value),
            write: (on) => (on ? (field.on ?? "1") : undefined),
          }
        : value !== undefined
          ? flag(value)
          : field && {
              on: typeof field.initial === "boolean" ? field.initial : undefined,
              write: (on) => flag(field.on ?? true)!.write(on),
            };
  const either = !!state && !field && typeof value !== "boolean";
  const asSwitch =
    !!state &&
    (!either ||
      (turned ??
        (draft === null && typeof last === "string" && !countable(last))));
  const numeric = kind === "number" || typeof value === "number";
  const Input = secret ? SecretInput : "input";
  const control =
    state && asSwitch ? (
      <Switch
        id={id}
        label={label}
        on={state.on}
        unset={value === undefined}
        disabled={locked}
        onChange={(on) => editing.change(path, state.write(on))}
      />
    ) : (
      <Input
        id={id}
        aria-label={label}
        type={
          secret
            ? "password"
            : kind === "integer" || numeric
              ? "number"
              : "text"
        }
        autoComplete="off"
        spellCheck={false}
        disabled={locked}
        placeholder={
          value !== undefined
            ? undefined
            : field?.initial === undefined || field.initial === ""
              ? "默认"
              : `默认（${field.initial}）`
        }
        value={
          draft ?? (value === undefined || value === null ? "" : String(value))
        }
        step={typeof value === "number" && !Number.isInteger(value) ? "any" : 1}
        min={kind === "integer" ? 0 : field?.min}
        max={field?.max}
        list={kind === "model" ? "claude-models" : undefined}
        onBlur={() => {
          setDraft(null);
          editing.flush?.();
        }}
        onChange={(e) => {
          const v = e.target.value;
          if (
            kind === "integer" &&
            v &&
            (!Number.isInteger(Number(v)) || Number(v) < 0)
          )
            return;
          // Only a focused field keeps its own text; anything else shows the file.
          setDraft(document.activeElement === e.target ? v : null);
          if (!numeric) return editing.change(path, v, true);
          // An empty or half-typed number is not written.
          const n = Number(v);
          if (
            v.trim() === "" ||
            !Number.isFinite(n) ||
            (kind === "number" &&
              (!Number.isInteger(n) ||
                n < (field?.min ?? -Infinity) ||
                n > (field?.max ?? Infinity)))
          )
            return;
          editing.change(path, n, true);
        }}
      />
    );
  // The wrapper stays while the text comes and goes as a flag, so the field keeps focus.
  if (field || typeof value === "boolean") return control;
  return (
    <span className="config-flag">
      {control}
      {either && (
        <button
          type="button"
          className="icon-button"
          aria-label={`${label} 改为${asSwitch ? "输入框" : "开关"}`}
          title={asSwitch ? "改为输入框" : "改为开关"}
          onClick={() => setTurned(!asSwitch)}
        >
          {asSwitch ? <TextCursorInput size={14} /> : <ToggleLeft size={14} />}
        </button>
      )}
    </span>
  );
}
export function Setting({
  field,
  editing,
  flagUnknown,
  fixedText,
}: {
  field: Field;
  editing: Editing;
  flagUnknown?: boolean;
  /** Where a value the form cannot hold is edited; the source by default. */
  fixedText?: string;
}) {
  const path =
    field.override && editing.get(field.override) !== undefined
      ? field.override
      : field.path;
  const name = field.section ? `${field.section} ${field.label}` : field.label;
  if (field.kind === "list")
    return (
      <StringList path={path} label={name} hint={field.hint} editing={editing} />
    );
  if (field.kind === "map")
    return (
      <StringMap path={path} label={name} hint={field.hint} editing={editing} />
    );
  const value = editing.get(path);
  // A table, a list, or a value the structure tree does not spell out.
  const fixed = value !== null && typeof value === "object";
  const unknown =
    !fixed &&
    field.kind === "select" &&
    value !== undefined &&
    !field.options?.some(([v]) => v === value);
  const unknownText = !unknown
    ? ""
    : flagUnknown && typeof value === "string" && value.endsWith("_UNSPECIFIED")
      ? "未指定（默认）"
      : field.warnUnknown
        ? `未列出的值（${String(value)}），保存时原样保留`
        : flagUnknown
          ? `未知当前值（${String(value)}）`
          : String(value);
  const initial = field.options?.find(([v]) => v === field.initial)?.[1];
  return (
    <div className="setting-row">
      {/* Descriptions are hover text: the page keeps only what needs acting on. */}
      <label htmlFor={path.join(".")} title={field.hint}>
        {field.label}
      </label>
      <div className="setting-value">
        {fixed ? (
          fixedText ? (
            <span className="config-readonly">{fixedText}</span>
          ) : (
            sourceOnly
          )
        ) : field.kind === "select" ? (
          <select
            id={path.join(".")}
            aria-label={name}
            value={value === undefined ? "__default__" : String(value)}
            onChange={(e) =>
              editing.change(
                path,
                e.target.value === "__default__" ? undefined : e.target.value,
              )
            }
          >
            <option value="__default__">
              {initial ? `默认（${initial}）` : "默认"}
            </option>
            {unknown && <option value={String(value)}>{unknownText}</option>}
            {field.options?.map(([v, label]) => (
              <option key={v} value={v}>
                {label}
              </option>
            ))}
          </select>
        ) : (
          <Scalar
            id={path.join(".")}
            value={value}
            path={path}
            editing={editing}
            label={name}
            field={field}
          />
        )}
        <button
          className="icon-button"
          aria-label={`${name}恢复默认`}
          title="恢复默认"
          disabled={value === undefined || fixed}
          onClick={() => editing.change(path, undefined)}
        >
          <RotateCcw size={14} />
        </button>
      </div>
    </div>
  );
}
/** Curated rows of one tab, with a heading wherever the section changes. */
export function Settings({
  fields,
  editing,
  flagUnknown,
  fixedText,
}: {
  fields: Field[];
  editing: Editing;
  flagUnknown?: boolean;
  fixedText?: string;
}) {
  return fields.map((field, i) => (
    <Fragment key={field.path.join(".")}>
      {field.section && field.section !== fields[i - 1]?.section && (
        <h3 className="settings-section">{field.section}</h3>
      )}
      <Setting
        field={field}
        editing={editing}
        flagUnknown={flagUnknown}
        fixedText={fixedText}
      />
    </Fragment>
  ));
}
/** Add one item to a list, creating the list when the key is absent. */
export function append(editing: Editing, path: Path, item: string) {
  const list = editing.get(path);
  if (Array.isArray(list)) editing.change([...path, list.length], item);
  else editing.change(path, [item]);
}
export function StringList({
  path,
  label,
  hint,
  editing,
}: {
  path: Path;
  label: string;
  hint?: string;
  editing: Editing;
}) {
  const value = editing.get(path),
    entries = Array.isArray(value) ? value : [];
  const [draft, setDraft] = useState("");
  // Anything but a list of single-line strings stays in the source.
  const fixed =
    (value !== undefined && !Array.isArray(value)) ||
    entries.some((entry) => typeof entry !== "string");
  return (
    <section className="settings-list-group">
      <h3 title={hint}>{label}</h3>
      {fixed && sourceOnly}
      {!fixed &&
        entries.map((entry, i) => (
          <div className="settings-list-row" key={i}>
            <Scalar
              value={entry}
              path={[...path, i]}
              editing={editing}
              label={`${label} ${i + 1}`}
              field={{ label, path, kind: "text" }}
            />
            <button
              className="icon-button"
              aria-label={`删除${label} ${i + 1}`}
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
            if (!draft.trim()) return;
            append(editing, path, draft.trim());
            setDraft("");
          }}
        >
          <input
            aria-label={`添加${label}`}
            value={draft}
            onChange={(e) => setDraft(e.target.value)}
          />
          <button
            className="icon-button"
            aria-label={`确认添加${label}`}
            disabled={!draft.trim()}
          >
            <Plus size={15} />
          </button>
        </form>
      )}
    </section>
  );
}
/** A table of text values, one row per key; every change patches a single key. */
function StringMap({
  path,
  label,
  hint,
  editing,
}: {
  path: Path;
  label: string;
  hint?: string;
  editing: Editing;
}) {
  const value = editing.get(path);
  const [key, setKey] = useState(""),
    [draft, setDraft] = useState("");
  const fixed =
    value !== undefined &&
    (value === null || typeof value !== "object" || Array.isArray(value));
  const rows = value && !fixed ? Object.entries(value) : [];
  const valid = key.trim() !== "" && !rows.some(([k]) => k === key.trim());
  const Value = editing.secret([...path, key.trim()]) ? SecretInput : "input";
  return (
    <section className="settings-list-group">
      <h3 title={hint}>{label}</h3>
      {fixed && sourceOnly}
      {rows.map(([k, v]) => (
        <div className="environment-row" key={k}>
          <label title={k}>{k}</label>
          {v !== null && typeof v === "object" ? (
            sourceOnly
          ) : (
            <Scalar
              value={v}
              path={[...path, k]}
              editing={editing}
              label={`${label} ${k}`}
              field={{ label, path, kind: "text" }}
            />
          )}
          <button
            className="icon-button"
            aria-label={`删除${label} ${k}`}
            onClick={() => editing.change([...path, k], undefined)}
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
            editing.change([...path, key.trim()], draft);
            setKey("");
            setDraft("");
          }}
        >
          <input
            aria-label={`${label} 新键`}
            placeholder="键"
            autoComplete="off"
            spellCheck={false}
            value={key}
            onChange={(e) => setKey(e.target.value)}
          />
          <Value
            type="text"
            aria-label={`${label} 新值`}
            placeholder="值"
            autoComplete="off"
            spellCheck={false}
            value={draft}
            onChange={(e) => setDraft(e.target.value)}
          />
          <button
            className="icon-button"
            aria-label={`确认添加${label}`}
            disabled={!valid}
          >
            <Plus size={15} />
          </button>
        </form>
      )}
    </section>
  );
}
/** The second row of tabs, inside one settings group. */
export function SubTabs({
  label,
  tabs,
  titles,
  shown,
  onPick,
}: {
  label: string;
  tabs: string[];
  titles?: (string | undefined)[];
  shown: number;
  onPick: (index: number) => void;
}) {
  return (
    <nav className="tabs settings-subtabs" aria-label={label}>
      {tabs.map((tab, i) => (
        <button
          key={i}
          type="button"
          title={titles?.[i]}
          aria-pressed={shown === i}
          onClick={() => onPick(i)}
        >
          {tab}
        </button>
      ))}
    </nav>
  );
}
/** The first row of tabs: the groups a file's settings are shown in. */
export function GroupTabs<Group extends string>({
  label,
  groups,
  shown,
  onPick,
}: {
  label: string;
  groups: readonly Group[];
  shown: Group;
  onPick: (group: Group) => void;
}) {
  return (
    <nav className="tabs settings-tabs" aria-label={label}>
      {groups.map((g) => (
        <button key={g} aria-pressed={shown === g} onClick={() => onPick(g)}>
          {g}
        </button>
      ))}
    </nav>
  );
}
