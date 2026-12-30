import { tr } from "./i18n";
import { useEffect, useRef, useState, type ReactNode } from "react";
import { Search } from "lucide-react";
import type { Path } from "./claude-settings";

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
/** Marks a row as the one that sets `path`. */
export const setting = (path: Path) => ({ "data-setting": path.join(".") });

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
  groups,
  entries,
  children,
}: {
  /** Names the list of the groups. */
  label: string;
  groups: readonly string[];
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
  const content = useRef<HTMLDivElement>(null);
  const group =
    at.group !== undefined && groups.includes(at.group) ? at.group : groups[0];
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
              onChange={(e) => setQuery(e.target.value)}
              onKeyDown={(e) => {
                if (e.key === "Escape" && !e.nativeEvent.isComposing)
                  setQuery("");
              }}
            />
          </label>
          {!found ? (
            <nav className="config-groups" aria-label={label}>
              {groups.map((name) => (
                <button
                  key={name}
                  type="button"
                  title={name}
                  aria-pressed={name === group}
                  onClick={() => name !== group && pick(name)}
                >
                  {name}
                </button>
              ))}
            </nav>
          ) : found.length ? (
            <nav className="config-groups config-found" aria-label={tr`搜索结果`}>
              {found.map((entry) => {
                const path = entry.path.join(".");
                return (
                  <button
                    key={path}
                    type="button"
                    title={entry.hint ? `${path}\n${entry.hint}` : path}
                    aria-pressed={path === at.path}
                    onClick={() =>
                      setAt(({ turn }) => ({
                        group: entry.group,
                        tab: entry.tab,
                        path,
                        turn: turn + 1,
                      }))
                    }
                  >
                    <span>{entry.label}</span>
                    <span className="muted">
                      {[
                        entry.group,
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
        <div className="config-content" key={at.turn} ref={content}>
          {children({ group, tab: at.tab, pick })}
        </div>
      </div>
    </div>
  );
}
