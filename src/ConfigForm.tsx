import { tr } from "./i18n";
import {
  createContext,
  useContext,
  useEffect,
  useRef,
  useState,
  type ReactNode,
} from "react";
import { Search } from "lucide-react";
import { holdsManaged, type Path } from "./claude-settings";
import type { Editing } from "./config-controls";
import { SourcePlace } from "./config-place";
import { openMenu } from "./context-menu";
import { copyText } from "./copy";
import { MenuItem } from "./menu";
import { useTransientError } from "./transient-error";
import { errorOf } from "./types";

/** A setting by what it is called and what is said of it, never what it is set to. */
export type Entry = {
  group: string;
  /** The tab of the group it is in, where the group has any. */
  tab?: string;
  path: Path;
  label: string;
  section?: string;
  hint?: string;
};
/** What the groups of curated settings are called. */
const groupNames: Record<string, string> = {
  model: tr`模型`,
  permissions: tr`权限`,
  preferences: tr`偏好`,
  environment: tr`环境变量`,
  approvals: tr`审批与沙箱`,
  features: tr`功能`,
  interface: tr`界面`,
  safety: tr`权限与安全`,
  session: tr`会话`,
  look: tr`外观与交互`,
  execution: tr`执行与安全`,
  remote: tr`远程与插件`,
  status: tr`状态栏与标题`,
  interaction: tr`交互`,
  tools: tr`工具`,
  compaction: tr`会话与压缩`,
  display: tr`显示`,
  network: tr`网络与重试`,
  resources: tr`资源`,
  advanced: tr`高级`,
};
/** A group of settings: what it is known by, and what it is called. */
export type Group = readonly [id: string, name: string];
export const curatedGroup = (id: string): Group => [id, groupNames[id] ?? id];
/**
 * Marks a row as the one that sets `path`, for the search to go to and for the
 * menu under the pointer. `own` is a setting the form has a row for whether it
 * is set or not; `at` is where it is set, if not at `path`.
 */
export const setting = (
  path: Path,
  { own = false, at = path }: { own?: boolean; at?: Path } = {},
) => ({
  "data-setting": path.join("."),
  "data-at": JSON.stringify(at),
  "data-own": own || undefined,
});
/** Goes to a setting in the group that has the file as a whole. */
export const WholeFile = createContext<(path: Path) => void>(() => {});

function find(entries: Entry[], query: string) {
  const terms = query.toLowerCase().split(/\s+/).filter(Boolean);
  const seen = new Set<string>();
  return entries.filter(({ path, label, section = "", hint = "" }) => {
    const key = path.join(".");
    // The group for the whole file has the settings of the others as well.
    if (seen.has(key)) return false;
    seen.add(key);
    const words = [key, label, section, hint].join("\n").toLowerCase();
    return terms.every((term) => words.includes(term));
  });
}

/**
 * The form of a configuration file: its groups down the side, with a search
 * over the settings of all of them, and the group shown beside them.
 */
export default function ConfigForm({
  label,
  editing,
  groups,
  entries,
  children,
}: {
  /** Names the list of the groups. */
  label: string;
  editing: Editing;
  groups: readonly Group[];
  /** Everything that can be looked for; asked for while something is. */
  entries: () => Entry[];
  children: (shown: {
    /** Undefined only where there are no groups. */
    group: string | undefined;
    /** The tab to start on. */
    tab?: string;
    pick: (group: string) => void;
  }) => ReactNode;
}) {
  const [at, setAt] = useState<{
    group?: string;
    tab?: string;
    path?: string;
    turn: number;
  }>({ turn: 0 });
  const [query, setQuery] = useState("");
  /** Which of what was found Enter goes to. */
  const [next, setNext] = useState(0);
  const [error, setError] = useTransientError();
  const { locate } = useContext(SourcePlace);
  const content = useRef<HTMLDivElement>(null);
  const names = new Map(groups);
  const group =
    at.group !== undefined && names.has(at.group) ? at.group : groups[0]?.[0];
  const pick = (next: string) =>
    setAt(({ turn }) => ({ group: next, turn: turn + 1 }));
  useEffect(() => {
    if (at.path === undefined) return;
    const row = [
      ...content.current!.querySelectorAll<HTMLElement>("[data-setting]"),
    ].find((el) => el.dataset.setting === at.path);
    if (!row) return;
    // The next one is looked for in a form drawn anew, without this mark.
    row.dataset.found = "";
    row.scrollIntoView?.({ block: "center" });
    row
      .querySelector<HTMLElement>("input:not(:disabled), select:not(:disabled)")
      ?.focus({ preventScroll: true });
  }, [at]);
  const found = query.trim() ? find(entries(), query) : null;
  const marked = useRef<HTMLButtonElement>(null);
  useEffect(() => {
    marked.current?.scrollIntoView?.({ block: "nearest" });
  }, [next]);
  const show = (entry: Entry | undefined) =>
    entry &&
    setAt(({ turn }) => ({
      group: entry.group,
      tab: entry.tab,
      path: entry.path.join("."),
      turn: turn + 1,
    }));
  const copy = (text: string) =>
    void copyText(text).catch((e) => setError(errorOf(e).message));
  /** What is offered of the setting a row is of. */
  const items = (path: Path, own: boolean) => {
    const value = editing.get(path);
    const key = path.at(-1);
    return (
      <>
        {value !== undefined && !editing.kept?.(path) && (
          <MenuItem
            disabled={editing.guarded && holdsManaged(path)}
            onPick={() => editing.change(path, undefined)}
          >
            {own ? tr`恢复默认` : tr`删除`}
          </MenuItem>
        )}
        {typeof key === "string" && (
          <MenuItem onPick={() => copy(key)}>{tr`复制键名`}</MenuItem>
        )}
        {/* A list or a table may have a credential further in. */}
        {value != null && typeof value !== "object" && !editing.secret(path) && (
          <MenuItem onPick={() => copy(String(value))}>{tr`复制值`}</MenuItem>
        )}
        {value !== undefined && (
          <MenuItem onPick={() => locate(path)}>{tr`在原文中定位`}</MenuItem>
        )}
      </>
    );
  };
  return (
    <div className="config-form">
      {groups.length > 0 && (
        <div className="config-side">
          <label className="search">
            <Search size={14} />
            <input
              type="text"
              aria-label={tr`搜索设置`}
              placeholder={tr`搜索设置`}
              autoComplete="off"
              spellCheck={false}
              value={query}
              onChange={(e) => {
                setQuery(e.target.value);
                setNext(0);
              }}
              onKeyDown={(e) => {
                if (e.nativeEvent.isComposing || e.keyCode === 229) return;
                const count = found?.length || 1;
                if (e.key === "Escape") setQuery("");
                else if (e.key === "Enter") show(found?.[next]);
                else if (e.key === "ArrowDown") setNext((next + 1) % count);
                else if (e.key === "ArrowUp")
                  setNext((next + count - 1) % count);
                else return;
                e.preventDefault();
              }}
            />
          </label>
          {!found ? (
            <nav className="config-groups" aria-label={label}>
              {groups.map(([id, name]) => (
                <button
                  key={id}
                  type="button"
                  title={name}
                  aria-pressed={id === group}
                  onClick={() => id !== group && pick(id)}
                >
                  {name}
                </button>
              ))}
            </nav>
          ) : found.length ? (
            <nav className="config-groups config-found" aria-label={tr`搜索结果`}>
              {found.map((entry, i) => {
                const path = entry.path.join(".");
                return (
                  <button
                    key={path}
                    type="button"
                    title={entry.hint ? `${path}\n${entry.hint}` : path}
                    ref={i === next ? marked : undefined}
                    aria-pressed={path === at.path}
                    aria-current={i === next || undefined}
                    onClick={() => {
                      setNext(i);
                      show(entry);
                    }}
                  >
                    <span>{entry.label}</span>
                    <span className="muted">
                      {[
                        names.get(entry.group),
                        entry.section ?? entry.path.slice(0, -1).join("."),
                      ]
                        .filter(Boolean)
                        .join(" · ")}
                    </span>
                  </button>
                );
              })}
            </nav>
          ) : (
            <p className="muted">{tr`没有匹配的设置`}</p>
          )}
        </div>
      )}
      <div className="config-scroll">
        <div
          className="config-content"
          key={at.turn}
          ref={content}
          onContextMenu={(e) => {
            const row = (e.target as Element).closest<HTMLElement>("[data-at]");
            if (row)
              openMenu(
                e,
                items(JSON.parse(row.dataset.at!), row.dataset.own === "true"),
              );
          }}
        >
          {error && (
            <p className="inline-error" role="alert">
              {error}
            </p>
          )}
          <WholeFile
            value={(path) => {
              const key = path.join(".");
              // The groups of curated settings come before it.
              show(entries().filter((e) => e.path.join(".") === key).at(-1));
            }}
          >
            {children({ group, tab: at.tab, pick })}
          </WholeFile>
        </div>
      </div>
    </div>
  );
}
