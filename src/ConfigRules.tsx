import { tr } from "./i18n";
import { useState } from "react";
import type { Path } from "./claude-settings";
import { StringList, append, type Editing } from "./config-controls";
import type { Entry } from "./ConfigForm";

type Tool = [name: string, label: string];
/** [key, label, hint] */
type List = [string, string, string];
const listsOf = (bare: boolean, more: List[]): List[] => [
  [
    "allow",
    tr`允许`,
    bare ? tr`无需询问直接放行的权限规则` : tr`无需确认直接放行的工具规则`,
  ],
  [
    "ask",
    tr`询问`,
    bare ? tr`每次执行前须经确认的权限规则` : tr`执行前须经人工确认的工具规则`,
  ],
  [
    "deny",
    tr`拒绝`,
    bare
      ? tr`最高优先级，始终拦截禁止的权限规则`
      : tr`最高优先级，始终禁止执行的工具规则`,
  ],
  ...more,
];
type Shape = {
  path: Path;
  /** Whether a tool name alone is a rule; otherwise every rule is `tool(target)`. */
  bare?: boolean;
  /** Further lists of the same table. */
  lists?: List[];
};
/** What the search finds of the rules. */
export const ruleEntries = (
  group: string,
  { path, bare = false, lists = [] }: Shape,
): Entry[] =>
  listsOf(bare, lists).map(([key, label, hint]) => ({
    group,
    path: [...path, key],
    label,
    section: tr`权限规则`,
    hint,
  }));

/** A rule builder over the allow, ask and deny lists below `path`. */
export default function Rules({
  editing,
  path,
  tools,
  bare = false,
  lists = [],
}: Shape & { editing: Editing; tools: Tool[] }) {
  const [tool, setTool] = useState(tools[0][0]),
    [target, setTarget] = useState(""),
    [action, setAction] = useState("allow");
  const ready = bare && target === "" ? true : target.trim() !== "";
  return (
    <>
      <section>
        <h3
          title={
            bare
              ? tr`优先级：拒绝 > 询问 > 允许；匹配内容留空表示匹配整个工具`
              : tr`优先级：拒绝 > 询问 > 允许；须填写匹配内容（如 example.com，* 匹配全部目标）`
          }
        >
          {tr`权限规则`}
        </h3>
        <form
          className="group group-row"
          onSubmit={(e) => {
            e.preventDefault();
            if (!ready) return;
            const p = [...path, action];
            const old = editing.get(p);
            const rule = target === "" ? tool : `${tool}(${target})`;
            if (!Array.isArray(old) || !old.includes(rule))
              append(editing, p, rule);
            setTarget("");
          }}
        >
          <select
            aria-label={tr`规则工具`}
            value={tool}
            onChange={(e) => setTool(e.target.value)}
          >
            {tools.map(([name, label]) => (
              <option key={name} value={name}>
                {label}
              </option>
            ))}
          </select>
          <input
            aria-label={tr`匹配内容`}
            placeholder={tr`匹配内容`}
            value={target}
            onChange={(e) => setTarget(e.target.value)}
          />
          <select
            aria-label={tr`规则处理方式`}
            value={action}
            onChange={(e) => setAction(e.target.value)}
          >
            <option value="allow">{tr`允许`}</option>
            <option value="ask">{tr`询问`}</option>
            <option value="deny">{tr`拒绝`}</option>
          </select>
          <button className="secondary" disabled={!ready}>
            {tr`添加`}
          </button>
        </form>
      </section>
      {listsOf(bare, lists).map(([key, label, hint]) => (
        <StringList
          key={key}
          path={[...path, key]}
          label={label}
          hint={hint}
          editing={editing}
        />
      ))}
    </>
  );
}
