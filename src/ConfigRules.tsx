import { useState } from "react";
import type { Path } from "./claude-settings";
import { StringList, append, type Editing } from "./config-controls";

type ToolOption = string | [string, string];
const toolName = (tool: ToolOption) => (Array.isArray(tool) ? tool[0] : tool);
const toolLabel = (tool: ToolOption) => (Array.isArray(tool) ? tool[1] : tool);

/** A rule builder over the allow, ask and deny lists below `path`. */
export default function Rules({
  editing,
  path,
  tools,
  bare,
  lists = [],
}: {
  editing: Editing;
  path: Path;
  tools: ToolOption[];
  /** Whether a tool name alone is a rule; otherwise every rule is `tool(target)`. */
  bare?: boolean;
  /** Further lists of the same table: [key, label, hint?]. */
  lists?: [string, string, string?][];
}) {
  const [tool, setTool] = useState(() => (tools[0] ? toolName(tools[0]) : "")),
    [target, setTarget] = useState(""),
    [action, setAction] = useState("allow");
  const activeTool = tools.some((t) => toolName(t) === tool)
    ? tool
    : tools[0]
      ? toolName(tools[0])
      : "";
  const whitespaceOnly = target.length > 0 && target.trim() === "";
  const canSubmit =
    Boolean(activeTool) && !whitespaceOnly && (Boolean(bare) || target !== "");
  return (
    <>
      <section className="settings-list-group">
        <h3
          title={
            bare
              ? "优先级：拒绝 > 询问 > 允许；匹配内容留空表示匹配整个工具"
              : "优先级：拒绝 > 询问 > 允许；须填写匹配内容（如 example.com，* 匹配全部目标）"
          }
        >
          权限规则
        </h3>
        <form
          className="rule-builder"
          onSubmit={(e) => {
            e.preventDefault();
            if (!canSubmit) return;
            const p = [...path, action];
            const old = editing.get(p);
            const rule =
              target === "" ? activeTool : `${activeTool}(${target})`;
            if (!Array.isArray(old) || !old.includes(rule))
              append(editing, p, rule);
            setTarget("");
          }}
        >
          <select
            aria-label="规则工具"
            value={activeTool}
            onChange={(e) => setTool(e.target.value)}
          >
            {tools.map((t) => {
              const raw = toolName(t);
              return (
                <option key={raw} value={raw}>
                  {toolLabel(t)}
                </option>
              );
            })}
          </select>
          <input
            aria-label="匹配内容"
            placeholder="匹配内容"
            value={target}
            onChange={(e) => setTarget(e.target.value)}
          />
          <select
            aria-label="规则处理方式"
            value={action}
            onChange={(e) => setAction(e.target.value)}
          >
            <option value="allow">允许</option>
            <option value="ask">询问</option>
            <option value="deny">拒绝</option>
          </select>
          <button className="secondary" disabled={!canSubmit}>
            添加
          </button>
        </form>
      </section>
      {(
        [
          [
            "allow",
            "允许",
            bare
              ? "无需询问直接放行的权限规则"
              : "无需确认直接放行的工具规则",
          ],
          [
            "ask",
            "询问",
            bare
              ? "每次执行前须经确认的权限规则"
              : "执行前须经人工确认的工具规则",
          ],
          [
            "deny",
            "拒绝",
            bare
              ? "最高优先级，始终拦截禁止的权限规则"
              : "最高优先级，始终禁止执行的工具规则",
          ],
          ...lists,
        ] as [string, string, string?][]
      ).map(([key, label, hint]) => (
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
