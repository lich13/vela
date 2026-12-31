import { tr } from "./i18n";
import {
  applyEdits,
  findNodeAtLocation,
  format,
  getNodeValue,
  parseTree,
  type Node,
  type ParseError,
} from "jsonc-parser";
export type Json =
  | null
  | boolean
  | number
  | string
  | Json[]
  | { [key: string]: Json };
export type Path = (string | number)[];
export type Field = {
  label: string;
  path: Path;
  /**
   * `integer` keeps digits as text (environment values), `number` writes a
   * whole number, `list` is a list of strings and `map` a table of strings.
   */
  kind:
    | "text"
    | "model"
    | "boolean"
    | "select"
    | "integer"
    | "number"
    | "list"
    | "map";
  options?: [string, string][];
  /** What a text can be picked from; anything else can still be typed. */
  suggest?: string[];
  override?: string[];
  /** What the client uses while the key is absent; shown beside "默认". */
  initial?: boolean | number | string;
  /** An empty text is a value of its own; any other left empty takes its key away. */
  empty?: true;
  /** What a switch writes when it turns an absent key on; `true` unless given. */
  on?: "1";
  /**
   * For Claude env flags evaluated by non-empty presence: any non-empty string
   * reads as on, and turning off removes the key instead of writing "0".
   */
  presence?: true;
  /** Flag values outside `options` as unrecognized in the current version. */
  warnUnknown?: true;
  hint?: string;
  min?: number;
  max?: number;
  /** Heading above the first field of a run; it also prefixes the accessible name. */
  section?: string;
};
const spellings: [Json, Json][] = [
  [true, false],
  [1, 0],
  ["1", "0"],
  ["true", "false"],
];
/** An on/off value in the spelling its file uses; a switch writes the same spelling back. */
export function flag(value: Json | undefined) {
  for (const [on, off] of spellings)
    if (value === on || value === off)
      return {
        on: value === on,
        write: (next: boolean): Json => (next ? on : off),
      };
  return undefined;
}
const amounts = new Set(
  "max min count size limit timeout depth padding port index version level ms sec secs seconds minutes hours days bytes tokens percent lines speed width height retries attempts interval ttl threshold delay length num number window".split(
    " ",
  ),
);
/** Keys that hold an amount, where 0 and 1 are numbers rather than off and on. */
export const countable = (key: string) =>
  key
    .replace(/([a-z\d])([A-Z])/g, "$1 $2")
    .toLowerCase()
    .split(/[^a-z\d]+/)
    .some((word) => amounts.has(word));
/** An environment switch: absent until turned on, then the string "1". */
const envFlag =
  (section: string) =>
  ([label, key, hint, presence]: [string, string, string, true?]): Field => ({
    label,
    path: ["env", key],
    kind: "boolean",
    on: "1",
    ...(presence ? { presence } : {}),
    hint: tr`${hint}（${key}）`,
    section,
  });
const promptCacheOptions: [string, string][] = [
  ["5m", tr`5 分钟（5m）`],
  ["1h", tr`1 小时（1h）`],
];
export const fields: Record<string, Field[]> = {
  model: [
    {
      label: tr`默认模型`,
      path: ["model"],
      override: ["env", "ANTHROPIC_MODEL"],
      kind: "model",
      hint: tr`支持别名（opus/sonnet/haiku/opusplan）或完整模型 ID；已设 env.ANTHROPIC_MODEL 时优先编辑环境变量覆盖`,
    },
    ...(
      [
        ["OPUS", "Opus"],
        ["SONNET", "Sonnet"],
        ["HAIKU", "Haiku"],
        ["FABLE", "Fable"],
      ] as const
    ).map(
      ([id, title]): Field => ({
        label: tr`${title} 映射`,
        path: ["env", `ANTHROPIC_DEFAULT_${id}_MODEL`],
        kind: "model",
        hint: tr`指定 ${title.toLowerCase()} 别名对应的上游模型 ID（ANTHROPIC_DEFAULT_${id}_MODEL）`,
      }),
    ),
    {
      label: tr`推理强度`,
      path: ["env", "CLAUDE_CODE_EFFORT_LEVEL"],
      kind: "select",
      hint: tr`控制模型思考深度与推理预算（CLAUDE_CODE_EFFORT_LEVEL）`,
      options: [
        ["auto", tr`模型默认`],
        ["low", tr`低（low）`],
        ["medium", tr`中（medium）`],
        ["high", tr`高（high）`],
        ["xhigh", tr`极高（xhigh）`],
        ["max", tr`最大（max）`],
      ],
    },
    {
      label: tr`最大输出 Token`,
      path: ["env", "CLAUDE_CODE_MAX_OUTPUT_TOKENS"],
      kind: "integer",
      hint: tr`单次回复允许输出的最大 Token 数（CLAUDE_CODE_MAX_OUTPUT_TOKENS）`,
    },
    {
      label: tr`主对话缓存有效期`,
      path: ["promptCacheTtl"],
      kind: "select",
      warnUnknown: true,
      section: tr`提示缓存`,
      options: promptCacheOptions,
      hint: tr`默认自动（订阅额度内通常 1h，超额/API/云平台通常 5m）；不写 env 以便命令行变量临时覆盖`,
    },
    {
      label: tr`子代理缓存有效期`,
      path: ["subagentPromptCacheTtl"],
      kind: "select",
      warnUnknown: true,
      section: tr`提示缓存`,
      options: promptCacheOptions,
      hint: tr`子代理、工作流与后台请求的缓存有效期；默认自动（通常 5m，受 ENABLE_PROMPT_CACHING_1H 与服务端策略影响）`,
    },
    ...(
      [
        [
          tr`使用 Amazon Bedrock`,
          "CLAUDE_CODE_USE_BEDROCK",
          tr`通过 AWS Bedrock 接入 Claude 模型`,
        ],
        [
          tr`使用 Google Vertex AI`,
          "CLAUDE_CODE_USE_VERTEX",
          tr`通过 Google Cloud Vertex AI 接入 Claude 模型`,
        ],
      ] as [string, string, string][]
    ).map(envFlag(tr`云平台`)),
  ],
  permissions: [
    {
      label: tr`默认权限模式`,
      path: ["permissions", "defaultMode"],
      kind: "select",
      hint: tr`启动会话时默认采用的工具调用审批策略`,
      options: [
        ["default", tr`逐次确认`],
        ["acceptEdits", tr`允许编辑`],
        ["plan", tr`仅规划`],
        ["auto", tr`自动审核`],
        ["dontAsk", tr`不询问，未允许则拒绝`],
        ["bypassPermissions", tr`跳过权限确认`],
      ],
    },
    {
      label: tr`沙箱`,
      path: ["sandbox", "enabled"],
      kind: "boolean",
      hint: tr`启用命令执行沙箱，隔离文件系统与网络访问`,
    },
  ],
  preferences: [
    {
      label: tr`回复语言`,
      path: ["language"],
      kind: "text",
      hint: tr`指定 Claude 回复时使用的默认语言，如中文或 English`,
    },
    ...(
      [
        [tr`思考`, "alwaysThinkingEnabled", tr`默认始终开启扩展思考（Extended Thinking）`],
        [tr`自动记忆`, "autoMemoryEnabled", tr`允许跨会话自动提取并保存工作偏好与项目记忆`],
        [tr`操作提示`, "spinnerTipsEnabled", tr`等待模型响应时在终端加载动画旁显示使用技巧`],
        [tr`耗时显示`, "showTurnDuration", tr`每轮对话结束后显示本次响应耗时`],
        [tr`减少动效`, "prefersReducedMotion", tr`简化终端加载动画与界面过渡效果`],
      ] as const
    ).map(
      ([label, key, hint]): Field => ({
        label,
        path: [key],
        kind: "boolean",
        hint,
      }),
    ),
    {
      label: tr`提交署名`,
      path: ["attribution", "commit"],
      kind: "text",
      empty: true,
      hint: tr`Git 提交说明末尾附加的署名文本；设为空字符串 "" 可关闭署名`,
    },
    {
      label: tr`PR 署名`,
      path: ["attribution", "pr"],
      kind: "text",
      empty: true,
      hint: tr`拉取请求描述末尾附加的署名文本；设为空字符串 "" 可关闭署名`,
    },
    ...(
      [
        [
          tr`停用遥测`,
          "DISABLE_TELEMETRY",
          tr`关闭匿名使用统计上报；任意非空值生效，关闭时移除该键`,
          true,
        ],
        [
          tr`停用错误上报`,
          "DISABLE_ERROR_REPORTING",
          tr`关闭异常与崩溃日志上报；任意非空值生效，关闭时移除该键`,
          true,
        ],
        [
          tr`停用自动更新`,
          "DISABLE_AUTOUPDATER",
          tr`禁止启动时自动检查与下载客户端更新`,
        ],
        [
          tr`停用非必要网络请求`,
          "CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC",
          tr`一键禁用遥测、错误上报与更新检查等非核心流量；任意非空值生效，关闭时移除该键`,
          true,
        ],
        [
          tr`停用非必要模型调用`,
          "DISABLE_NON_ESSENTIAL_MODEL_CALLS",
          tr`跳过摘要与标题等辅助模型调用；旧版/可选变量，视客户端版本生效`,
        ],
        [
          tr`停用费用提醒`,
          "DISABLE_COST_WARNINGS",
          tr`隐藏会话期间的费用消耗提示横幅`,
        ],
        [
          tr`停用终端标题更新`,
          "CLAUDE_CODE_DISABLE_TERMINAL_TITLE",
          tr`保持终端窗口原标题不变，不随会话状态改写`,
        ],
      ] as [string, string, string, true?][]
    ).map(envFlag(tr`环境开关`)),
  ],
};
let lastTreeText: string | null = null;
let lastTreeJsonc = false;
let lastTreeNode: Node | null = null;

/**
 * The document's tree. `jsonc` takes `//` and block comments and trailing
 * commas as well, for files such as pi's models.json; they stay in the text
 * through every patch.
 */
function tree(text: string, jsonc = false): Node {
  if (lastTreeText === text && lastTreeJsonc === jsonc && lastTreeNode !== null)
    return lastTreeNode;
  const errors: ParseError[] = [];
  const node = parseTree(text, errors, {
    allowTrailingComma: jsonc,
    disallowComments: !jsonc,
    allowEmptyContent: false,
  });
  if (!node || errors.length || node.type !== "object")
    throw new Error(tr`请先修正 JSON 格式`);
  const visit = (n: Node) => {
    if (n.type === "object") {
      const keys = new Set<string>();
      for (const p of n.children ?? []) {
        const key = p.children![0].value as string;
        if (keys.has(key)) throw new Error(tr`配置包含重复字段`);
        keys.add(key);
      }
    }
    n.children?.forEach(visit);
  };
  visit(node);
  lastTreeText = text;
  lastTreeJsonc = jsonc;
  lastTreeNode = node;
  return node;
}
export function get(
  text: string,
  path: Path,
  jsonc = false,
): Json | undefined {
  const n = findNodeAtLocation(tree(text, jsonc), path);
  return n ? (getNodeValue(n) as Json) : undefined;
}
export function patch(
  text: string,
  path: Path,
  value: Json | undefined,
  jsonc = false,
): string {
  const root = tree(text, jsonc);
  if (!path.length) throw new Error(tr`不能替换配置根节点`);
  const replace = (start: number, end: number, content: string) =>
    text.slice(0, start) + content + text.slice(end);
  const unit = text.match(/\n([\t ]+)"/u)?.[1] ?? "  ";
  const eol = text.includes("\r\n") ? "\r\n" : "\n";
  const indentation = (offset: number) =>
    text
      .slice(text.lastIndexOf("\n", offset - 1) + 1, offset)
      .match(/^[\t ]*/u)![0];
  const serialize = (v: Json, indent: string, multiline: boolean) =>
    multiline
      ? JSON.stringify(v, null, unit).replace(/\n/g, eol + indent)
      : JSON.stringify(v);
  const current = findNodeAtLocation(root, path);
  if (current) {
    if (value !== undefined)
      return replace(
        current.offset,
        current.offset + current.length,
        serialize(
          value,
          indentation(current.offset),
          text
            .slice(current.offset, current.offset + current.length)
            .includes("\n"),
        ),
      );
    const entry =
      current.parent?.type === "property" ? current.parent : current;
    const entries = entry.parent!.children!;
    const index = entries.indexOf(entry);
    if (entries[index + 1])
      return replace(entry.offset, entries[index + 1].offset, "");
    if (index > 0)
      return replace(
        entries[index - 1].offset + entries[index - 1].length,
        entry.offset + entry.length,
        "",
      );
    return replace(entry.offset, entry.offset + entry.length, "");
  }
  if (value === undefined) return text;
  let parent = root,
    depth = 0;
  while (depth < path.length - 1) {
    const next = findNodeAtLocation(root, path.slice(0, depth + 1));
    if (!next) break;
    parent = next;
    depth++;
  }
  if (parent.type !== "object" && parent.type !== "array")
    throw new Error(tr`请先修正父字段类型`);
  let nested: Json = value;
  for (let i = path.length - 1; i > depth; i--) {
    if (typeof path[i] === "number") {
      if (path[i] !== 0) throw new Error(tr`列表索引无效`);
      nested = [nested];
    } else nested = { [path[i]]: nested };
  }
  const entries = parent.children ?? [];
  if (parent.type === "array" && path[depth] !== entries.length)
    throw new Error(tr`列表索引无效`);
  const multiline = text
    .slice(parent.offset, parent.offset + parent.length)
    .includes("\n");
  const indent = entries.length
    ? indentation(entries[0].offset)
    : indentation(parent.offset) + unit;
  const content =
    (parent.type === "object" ? JSON.stringify(path[depth]) + ": " : "") +
    serialize(nested, indent, multiline);
  const last = entries.at(-1);
  const offset = last ? last.offset + last.length : parent.offset + 1;
  return replace(
    offset,
    offset,
    (last ? "," : "") + (multiline ? eol + indent : last ? " " : "") + content,
  );
}
/**
 * The draft laid out again without reading its values: numbers and escapes
 * stay as they were written, and so do comments and the order of the keys.
 */
export function formatJson(text: string): string {
  const eol = text.includes("\r\n") ? "\r\n" : "\n";
  const laid = applyEdits(
    text,
    format(text, undefined, { tabSize: 2, insertSpaces: true, eol }),
  );
  return laid.endsWith(eol) ? laid : laid + eol;
}
export const sensitive = (path: Path) =>
  path.some((p) =>
    /password|secret|api[_-]?key|authorization|credential|custom[_-]?headers|(?:^|[_-])(?:auth[_-]?)?token(?:$|[_-])|accessToken|refreshToken|idToken/i.test(
      String(p),
    ),
  );
export const managed = (path: Path) =>
  path[0] === "env" &&
  (path[1] === "ANTHROPIC_BASE_URL" || path[1] === "ANTHROPIC_AUTH_TOKEN");
/** Whether taking `path` away takes one of those along. */
export const holdsManaged = (path: Path) =>
  managed(path) || (path.length === 1 && path[0] === "env");
function redact(
  value: Json,
  path: Path = [],
  secret: (path: Path) => boolean = sensitive,
): Json {
  if (secret(path)) return "••••••••";
  if (Array.isArray(value))
    return value.map((v, i) => redact(v, [...path, i], secret));
  if (value && typeof value === "object")
    return Object.fromEntries(
      Object.entries(value).map(([k, v]) => [
        k,
        redact(v, [...path, k], secret),
      ]),
    );
  return value;
}
/** What differs between two drafts, with every value `secret` names masked. */
export function changes(
  before: string,
  after: string,
  secret: (path: Path) => boolean = sensitive,
  jsonc = false,
): { path: string; before: string; after: string }[] {
  const result: { path: string; before: string; after: string }[] = [];
  const walk = (a: Json | undefined, b: Json | undefined, path: Path) => {
    if (JSON.stringify(a) === JSON.stringify(b)) return;
    if (
      a &&
      b &&
      typeof a === "object" &&
      typeof b === "object" &&
      !Array.isArray(a) &&
      !Array.isArray(b)
    ) {
      for (const k of new Set([...Object.keys(a), ...Object.keys(b)]))
        walk(a[k], b[k], [...path, k]);
    } else {
      const display = (v: Json | undefined) =>
        v === undefined ? tr`未设置` : JSON.stringify(redact(v, path, secret));
      result.push({
        path: path.join("."),
        before: display(a),
        after: display(b),
      });
    }
  };
  walk(get(before, [], jsonc), get(after, [], jsonc), []);
  return result;
}
