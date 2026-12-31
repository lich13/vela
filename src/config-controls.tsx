import { sense, slot, tr, woven } from "./i18n";
import {
  useContext,
  useLayoutEffect,
  useRef,
  useState,
  type ComponentProps,
  type ReactNode,
} from "react";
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
import { setting, WholeFile } from "./ConfigForm";
import { SourcePlace } from "./config-place";

// The controls the forms of every configuration file are made of.

/** The suggestions of a field that takes a model; `ConfigModels` draws them. */
export const modelList = "config-models";

/** What a visual control reads and writes; the draft behind it is JSON, TOML or YAML. */
export type Editing = {
  guarded: boolean;
  get: (path: Path) => Json | undefined;
  change: (path: Path, value: Json | undefined, debounced?: boolean) => void;
  flush?: () => void;
  /** Values typed as passwords. Structure trees arrive with credentials already hidden. */
  secret: (path: Path) => boolean;
  /** What is there and is taken away in the source alone; nothing where not said. */
  kept?: (path: Path) => boolean;
};
/** In place of a control for a value a form cannot hold: goes to where it is. */
export function SourceOnly({
  path,
  children = tr`在原文中编辑`,
}: {
  path: Path;
  children?: ReactNode;
}) {
  const { locate } = useContext(SourcePlace);
  return (
    <button type="button" className="text-button" onClick={() => locate(path)}>
      {children}
    </button>
  );
}
/** Shared read-only masked secret indicator used across visual config editors. */
export const SecretRow = ({ path }: { path: Path }) => (
  <>
    <span className="config-readonly">
      {woven(tr`${slot(0)} 已设置`, <code>••••••••</code>)}
    </span>
    <SourceOnly path={path} />
  </>
);
/** The same for a value the tree of the whole file has a place for. */
function TreeOnly({ path }: { path: Path }) {
  const show = useContext(WholeFile);
  return (
    <button type="button" className="text-button" onClick={() => show(path)}>
      {tr`在“全部设置”中编辑`}
    </button>
  );
}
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
      <span>{unset ? tr`默认` : on ? tr`开启` : tr`关闭${sense}`}</span>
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
  clears,
}: {
  id?: string;
  value: Json | undefined;
  path: Path;
  editing: Editing;
  label: string;
  /** The curated field behind the row; without one the control follows the value. */
  field?: Field;
  /**
   * Emptying a text takes its key away, for the client's own default. Only
   * for a row that stays without it: others would go while they are typed into.
   */
  clears?: boolean;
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
              ? tr`默认`
              : tr`默认（${field.initial}）`
        }
        value={
          draft ?? (value === undefined || value === null ? "" : String(value))
        }
        step={typeof value === "number" && !Number.isInteger(value) ? "any" : 1}
        min={kind === "integer" ? 0 : field?.min}
        max={field?.max}
        list={
          kind === "model"
            ? modelList
            : id && field?.suggest
              ? `${id}-suggestions`
              : undefined
        }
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
          if (!numeric)
            return editing.change(path, clears && !v ? undefined : v, true);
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
          aria-label={
            asSwitch ? tr`${label} 改为输入框` : tr`${label} 改为开关`
          }
          title={asSwitch ? tr`改为输入框` : tr`改为开关`}
          onClick={() => setTurned(!asSwitch)}
        >
          {asSwitch ? <TextCursorInput size={14} /> : <ToggleLeft size={14} />}
        </button>
      )}
    </span>
  );
}
/** Takes the value away, for the client's own default; not seen where there is none. */
export const Reset = ({
  name,
  path,
  editing,
  fixed = false,
}: {
  name: string;
  path: Path;
  editing: Editing;
  /** What is there is not changed here. */
  fixed?: boolean;
}) => (
  <button
    type="button"
    className="icon-button reset"
    aria-label={tr`${name}恢复默认`}
    title={tr`恢复默认`}
    disabled={fixed || editing.get(path) === undefined}
    onClick={() => editing.change(path, undefined)}
  >
    <RotateCcw size={14} />
  </button>
);
export function Setting({
  field,
  editing,
  flagUnknown,
  inTree,
}: {
  field: Field;
  editing: Editing;
  flagUnknown?: boolean;
  /** A value the form cannot hold is edited in the tree, not in the source. */
  inTree?: boolean;
}) {
  // A field writes the key it was entered on until it is left: emptied, that
  // key is gone, and the row would go over to the other one while it is typed in.
  const [entered, setEntered] = useState<Path | null>(null);
  const path =
    entered ??
    (field.override && editing.get(field.override) !== undefined
      ? field.override
      : field.path);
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
      ? tr`未指定（默认）`
      : field.warnUnknown
        ? tr`未列出的值（${String(value)}），保存时原样保留`
        : flagUnknown
          ? tr`未知当前值（${String(value)}）`
          : String(value);
  const initial = field.options?.find(([v]) => v === field.initial)?.[1];
  return (
    <div
      className="group-row setting-row"
      {...setting(field.path, { own: true, at: path })}
    >
      {/* Descriptions are hover text: the page keeps only what needs acting on. */}
      <label htmlFor={path.join(".")} title={field.hint}>
        {field.label}
      </label>
      <div
        className="setting-value"
        onFocus={(e) => e.target.matches("input") && setEntered(path)}
        onBlur={() => setEntered(null)}
      >
        {fixed ? (
          inTree ? (
            <TreeOnly path={path} />
          ) : (
            <SourceOnly path={path} />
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
              {initial ? tr`默认（${initial}）` : tr`默认`}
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
            clears={!field.empty}
          />
        )}
        {field.suggest && (
          <datalist id={`${path.join(".")}-suggestions`}>
            {field.suggest.map((value) => (
              <option key={value} value={value} />
            ))}
          </datalist>
        )}
        <Reset name={name} path={path} editing={editing} fixed={fixed} />
      </div>
    </div>
  );
}
/** The rows of `fields`, those of one section in one box under its name. */
export function Sections<F extends Field>({
  fields,
  children,
}: {
  fields: readonly F[];
  children: (field: F) => ReactNode;
}) {
  // A list or a table of its own is a box already.
  const alone = (field: F) => field.kind === "list" || field.kind === "map";
  const boxes: F[][] = [];
  for (const field of fields) {
    const box = boxes.at(-1);
    if (
      box &&
      !alone(field) &&
      !alone(box[0]) &&
      box[0].section === field.section
    )
      box.push(field);
    else boxes.push([field]);
  }
  return boxes.map((box) =>
    alone(box[0]) ? (
      children(box[0])
    ) : (
      <section key={box[0].path.join(".")}>
        {box[0].section && <h3>{box[0].section}</h3>}
        <div className="group">{box.map(children)}</div>
      </section>
    ),
  );
}
/** Curated rows of one group. */
export const Settings = ({
  fields,
  ...rest
}: Omit<Parameters<typeof Setting>[0], "field"> & { fields: Field[] }) => (
  <Sections fields={fields}>
    {(field) => <Setting key={field.path.join(".")} field={field} {...rest} />}
  </Sections>
);
/** Add one item to a list, creating the list when the key is absent. */
export function append(editing: Editing, path: Path, item: string) {
  const list = editing.get(path);
  if (Array.isArray(list)) editing.change([...path, list.length], item);
  else editing.change(path, [item]);
}
/** A box of a setting that is a list or a table: what it holds, and `add` below. */
export function Box({
  path,
  label,
  hint,
  fixed,
  add,
  children,
}: {
  path: Path;
  label: string;
  hint?: string;
  /** It holds what the form cannot, and is edited in the source. */
  fixed: boolean;
  add: ReactNode;
  children: ReactNode;
}) {
  return (
    <section {...setting(path)}>
      <h3 title={hint}>{label}</h3>
      <div className="group">
        {fixed ? (
          <div className="group-row">
            <SourceOnly path={path} />
          </div>
        ) : (
          <>
            {children}
            {add}
          </>
        )}
      </div>
    </section>
  );
}
/** Adds one item by its name to the box it closes. */
export function AddRow({
  label,
  placeholder = tr`添加一项`,
  valid = () => true,
  add,
}: {
  label: string;
  placeholder?: string;
  valid?: (item: string) => boolean;
  add: (item: string) => void;
}) {
  const [draft, setDraft] = useState("");
  const item = draft.trim();
  const ready = item !== "" && valid(item);
  return (
    <form
      className="group-row"
      onSubmit={(e) => {
        e.preventDefault();
        if (!ready) return;
        add(item);
        setDraft("");
      }}
    >
      <input
        aria-label={tr`添加${label}`}
        placeholder={placeholder}
        autoComplete="off"
        spellCheck={false}
        value={draft}
        onChange={(e) => setDraft(e.target.value)}
      />
      <button
        className="icon-button"
        aria-label={tr`确认添加${label}`}
        title={tr`添加`}
        disabled={!ready}
      >
        <Plus size={15} />
      </button>
    </form>
  );
}
export function Remove({
  label,
  title = tr`删除`,
  ...rest
}: {
  label: string;
  title?: string;
  disabled?: boolean;
  onClick: () => void;
}) {
  return (
    <button
      type="button"
      className="icon-button"
      aria-label={label}
      title={title}
      {...rest}
    >
      <Trash2 size={14} />
    </button>
  );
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
  return (
    <Box
      path={path}
      label={label}
      hint={hint}
      // Anything but a list of single-line strings stays in the source.
      fixed={
        (value !== undefined && !Array.isArray(value)) ||
        entries.some((entry) => typeof entry !== "string")
      }
      add={
        <AddRow label={label} add={(item) => append(editing, path, item)} />
      }
    >
      {entries.map((entry, i) => (
        <div className="group-row" key={i} {...setting([...path, i])}>
          <Scalar
            value={entry}
            path={[...path, i]}
            editing={editing}
            label={`${label} ${i + 1}`}
            field={{ label, path, kind: "text" }}
          />
          <Remove
            label={tr`删除${label} ${i + 1}`}
            onClick={() => editing.change([...path, i], undefined)}
          />
        </div>
      ))}
    </Box>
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
    <Box
      path={path}
      label={label}
      hint={hint}
      fixed={fixed}
      add={
        <form
          className="group-row"
          onSubmit={(e) => {
            e.preventDefault();
            if (!valid) return;
            editing.change([...path, key.trim()], draft);
            setKey("");
            setDraft("");
          }}
        >
          <input
            aria-label={tr`${label} 新键`}
            placeholder={tr`键`}
            autoComplete="off"
            spellCheck={false}
            value={key}
            onChange={(e) => setKey(e.target.value)}
          />
          <Value
            type="text"
            aria-label={tr`${label} 新值`}
            placeholder={tr`值`}
            autoComplete="off"
            spellCheck={false}
            value={draft}
            onChange={(e) => setDraft(e.target.value)}
          />
          <button
            className="icon-button"
            aria-label={tr`确认添加${label}`}
            title={tr`添加`}
            disabled={!valid}
          >
            <Plus size={15} />
          </button>
        </form>
      }
    >
      {rows.map(([k, v]) => (
        <div
          className="group-row setting-row"
          key={k}
          {...setting([...path, k])}
        >
          <label title={k}>{k}</label>
          <div className="setting-value">
            {v !== null && typeof v === "object" ? (
              <SourceOnly path={[...path, k]} />
            ) : (
              <Scalar
                value={v}
                path={[...path, k]}
                editing={editing}
                label={`${label} ${k}`}
                field={{ label, path, kind: "text" }}
              />
            )}
            <Remove
              label={tr`删除${label} ${k}`}
              onClick={() => editing.change([...path, k], undefined)}
            />
          </div>
        </div>
      ))}
    </Box>
  );
}
/** The tabs inside one group of settings. */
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
    <nav className="tabs config-tabs" aria-label={label}>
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
