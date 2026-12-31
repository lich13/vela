import {
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
  within,
} from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { useState } from "react";
import { afterEach, expect, it, vi } from "vitest";
import { SourcePlace } from "./config-place";
import { calls, mock } from "./test-bridge";
import { askMenu, pickItem, shutMenu } from "./test-context-menu";
vi.mock("./bridge", async () => (await import("./test-bridge")).bridge);
import ClaudeSettings from "./ClaudeSettings";
import { describeClaudePath } from "./config-descriptions";

let draft = "";
const locate = vi.fn();
function Host({
  initial,
  guarded = false,
}: {
  initial: string;
  guarded?: boolean;
}) {
  const [text, setText] = useState(initial);
  draft = text;
  return (
    <SourcePlace value={{ locate }}>
      <ClaudeSettings text={text} onChange={setText} guarded={guarded} />
    </SourcePlace>
  );
}
async function open(initial: object, group: string) {
  const user = userEvent.setup();
  render(<Host initial={JSON.stringify(initial, null, 2)} />);
  await user.click(screen.getByRole("button", { name: group }));
  return user;
}
const env = () => JSON.parse(draft).env;
afterEach(() => void mock.command.mockReset());

it("新增环境变量填 1 后变成开关，并沿用字符串写法", async () => {
  const user = await open({ env: {} }, "环境变量");
  await user.type(screen.getByLabelText("新环境变量名称"), "MY_FLAG");
  await user.click(screen.getByRole("button", { name: "添加" }));
  const input = screen.getByRole("textbox", { name: "MY_FLAG" });
  await user.type(input, "1");
  // The field stays while it is being typed into.
  expect(screen.queryByRole("switch", { name: "MY_FLAG" })).toBeNull();
  await user.tab();
  const toggle = screen.getByRole("switch", { name: "MY_FLAG" });
  expect(toggle).toBeChecked();
  await user.click(toggle);
  expect(env()).toEqual({ MY_FLAG: "0" });
});

it("手动改为输入框后不再跟随取值，数量键保持输入框", async () => {
  const user = await open(
    { env: { MY_FLAG: "true", RETRY_COUNT: "1" } },
    "环境变量",
  );
  expect(screen.getByRole("textbox", { name: "RETRY_COUNT" })).toHaveValue("1");
  await user.click(screen.getByRole("button", { name: "MY_FLAG 改为输入框" }));
  const input = screen.getByRole("textbox", { name: "MY_FLAG" });
  await user.clear(input);
  await user.type(input, "0");
  await user.tab();
  expect(screen.getByRole("textbox", { name: "MY_FLAG" })).toHaveValue("0");
  await user.click(screen.getByRole("button", { name: "MY_FLAG 改为开关" }));
  expect(screen.getByRole("switch", { name: "MY_FLAG" })).not.toBeChecked();
});

it("常用环境开关写入字符串 1，关闭写 0，恢复默认删除", async () => {
  const user = await open({ env: { DISABLE_AUTOUPDATER: "1" } }, "偏好");
  const telemetry = screen.getByRole("switch", { name: "环境开关 停用遥测" });
  expect(telemetry).not.toBeChecked();
  await user.click(telemetry);
  expect(env().DISABLE_TELEMETRY).toBe("1");
  const updater = screen.getByRole("switch", {
    name: "环境开关 停用自动更新",
  });
  expect(updater).toBeChecked();
  await user.click(updater);
  expect(env().DISABLE_AUTOUPDATER).toBe("0");
  await user.click(
    screen.getByRole("button", { name: "环境开关 停用遥测恢复默认" }),
  );
  expect(env()).toEqual({ DISABLE_AUTOUPDATER: "0" });
  await user.click(screen.getByRole("button", { name: "模型" }));
  await user.click(
    screen.getByRole("switch", { name: "云平台 使用 Amazon Bedrock" }),
  );
  expect(env().CLAUDE_CODE_USE_BEDROCK).toBe("1");
  // The same key is a switch in the variable list as well.
  await user.click(screen.getByRole("button", { name: "环境变量" }));
  expect(
    screen.getByRole("switch", { name: "CLAUDE_CODE_USE_BEDROCK" }),
  ).toBeChecked();
});

it("提示缓存 TTL 读写顶层字段不写 env，并保留标示未识别自定义值", async () => {
  const user = await open({ promptCacheTtl: "30m" }, "模型");
  const main = screen.getByRole("combobox", {
    name: "提示缓存 主对话缓存有效期",
  });
  const sub = screen.getByRole("combobox", {
    name: "提示缓存 子代理缓存有效期",
  });
  expect(main).toHaveValue("30m");
  expect(
    screen.getByRole("option", { name: "未列出的值（30m），保存时原样保留" }),
  ).toBeInTheDocument();
  expect(sub).toHaveValue("__default__");

  await user.selectOptions(main, "5m");
  await user.selectOptions(sub, "1h");
  expect(JSON.parse(draft)).toEqual({
    promptCacheTtl: "5m",
    subagentPromptCacheTtl: "1h",
  });

  await user.selectOptions(main, "__default__");
  await user.click(
    screen.getByRole("button", { name: "提示缓存 子代理缓存有效期恢复默认" }),
  );
  expect(JSON.parse(draft)).toEqual({});
});

it("非空生效的环境开关将 0 和 false 回显为开启，关闭时删除键，空串回显为关闭", async () => {
  const user = await open(
    {
      env: {
        DISABLE_TELEMETRY: "0",
        DISABLE_ERROR_REPORTING: "false",
        CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC: "0",
        DISABLE_AUTOUPDATER: "1",
      },
    },
    "偏好",
  );
  const telemetry = screen.getByRole("switch", { name: "环境开关 停用遥测" });
  const errReport = screen.getByRole("switch", {
    name: "环境开关 停用错误上报",
  });
  const traffic = screen.getByRole("switch", {
    name: "环境开关 停用非必要网络请求",
  });
  expect(telemetry).toBeChecked();
  expect(errReport).toBeChecked();
  expect(traffic).toBeChecked();

  await user.click(telemetry);
  expect(env().DISABLE_TELEMETRY).toBeUndefined();
  expect(env().DISABLE_AUTOUPDATER).toBe("1");

  // Same presence rule applies in the Environment tab.
  await user.click(screen.getByRole("button", { name: "环境变量" }));
  const trafficEnv = screen.getByRole("switch", {
    name: "CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC",
  });
  expect(trafficEnv).toBeChecked();
  await user.click(trafficEnv);
  expect(env().CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC).toBeUndefined();
  const errEnv = screen.getByRole("switch", {
    name: "DISABLE_ERROR_REPORTING",
  });
  expect(errEnv).toBeChecked();
  await user.click(errEnv);
  expect(env()).toEqual({ DISABLE_AUTOUPDATER: "1" });
});

it("非空生效开关在值为空字符串时回显为关闭，开启后写入字符串 1", async () => {
  const user = await open({ env: { DISABLE_TELEMETRY: "" } }, "偏好");
  const telemetry = screen.getByRole("switch", { name: "环境开关 停用遥测" });
  expect(telemetry).not.toBeChecked();
  expect(telemetry.parentElement).toHaveTextContent("关闭");
  await user.click(telemetry);
  expect(env().DISABLE_TELEMETRY).toBe("1");
});

it("权限规则未切换工具直接提交默认首项 Bash 生成正确规则", async () => {
  const user = await open({}, "权限");
  expect(
    screen.getAllByTitle(/优先级：拒绝 > 询问 > 允许；匹配内容留空表示匹配整个工具/)[0],
  ).toBeInTheDocument();
  expect(
    screen.getByRole("option", { name: "Bash · 终端命令" }),
  ).toHaveValue("Bash");
  await user.click(screen.getByRole("button", { name: "添加" }));
  await user.type(screen.getByLabelText("匹配内容"), "npm test");
  await user.click(screen.getByRole("button", { name: "添加" }));
  expect(JSON.parse(draft).permissions.allow).toEqual([
    "Bash",
    "Bash(npm test)",
  ]);
});

it("环境变量展示中文释义、支持中文搜索但不索引值、只读遮蔽自定义头并提供候选词典", async () => {
  const user = await open(
    {
      env: {
        CLAUDE_CODE_RETRY_WATCHDOG: "1",
        ANTHROPIC_CUSTOM_HEADERS: "Authorization: Bearer secret-header-token",
      },
    },
    "环境变量",
  );
  expect(
    screen.getAllByTitle(/请求重试看门狗开关/)[0],
  ).toBeInTheDocument();
  expect(screen.queryByLabelText("ANTHROPIC_CUSTOM_HEADERS")).toBeNull();
  expect(screen.getByText("••••••••")).toBeInTheDocument();
  expect(screen.getByText("已设置")).toBeInTheDocument();
  expect(screen.getByText("在原文中编辑")).toBeInTheDocument();
  expect(document.body.textContent).not.toContain("secret-header-token");

  const search = screen.getByLabelText("搜索设置");
  await user.type(search, "看门狗");
  const found = screen.getByRole("navigation", { name: "搜索结果" });
  expect(
    within(found)
      .getAllByRole("button")
      .map((entry) => entry.firstChild!.textContent),
  ).toEqual(["CLAUDE_CODE_RETRY_WATCHDOG"]);

  // Searching a substring of a secret value must never match.
  await user.clear(search);
  await user.type(search, "secret-header-token");
  expect(screen.getByText("没有匹配的设置")).toBeInTheDocument();

  // Autocomplete datalist excludes already-present keys and includes Chinese descriptions.
  const datalist = document.getElementById("claude-env-suggestions")!;
  const options = Array.from(datalist.querySelectorAll("option"));
  expect(
    options.some(
      (o) =>
        o.getAttribute("value") === "CLAUDE_CODE_PROMPT_CACHE_TTL" &&
        o.textContent?.includes("主对话提示缓存有效期"),
    ),
  ).toBe(true);
  expect(
    options.some(
      (o) => o.getAttribute("value") === "CLAUDE_CODE_RETRY_WATCHDOG",
    ),
  ).toBe(false);
});

it("高级 JSON 树渲染 attribution.sessionUrl 与多层 hooks 中文释义并保持交互", async () => {
  const user = await open(
    {
      promptCacheTtl: "5m",
      attribution: { commit: "", sessionUrl: false },
      hooks: {
        PostToolBatch: [
          {
            matcher: "Bash",
            hooks: [
              {
                type: "command",
                command: "echo ok",
                async: true,
                timeout: 15,
                statusMessage: "running",
              },
            ],
          },
        ],
        Elicitation: [],
      },
    },
    "高级",
  );
  expect(screen.getAllByTitle(/主对话缓存有效期/)[0]).toBeInTheDocument();
  await user.click(screen.getByRole("button", { name: "添加字段" }));
  expect(
    screen.getByRole("option", { name: "空值（null）" }),
  ).toHaveValue("null");
  await user.click(screen.getByRole("button", { name: "取消" }));

  await user.click(screen.getByRole("button", { name: "attribution" }));
  expect(screen.getAllByTitle(/是否在署名中附加当前会话链接/)[0]).toBeInTheDocument();

  const hooksTab = screen.getByRole("button", { name: "hooks" });
  expect(hooksTab).toHaveAttribute("title", expect.stringContaining("钩子"));
  await user.click(hooksTab);
  expect(
    screen.getAllByTitle(/一批并行工具调用全部完成后触发/)[0],
  ).toBeInTheDocument();
  expect(
    screen.getAllByTitle(/MCP 工具向用户发起交互式补充信息请求/)[0],
  ).toBeInTheDocument();
  expect(screen.getAllByTitle(/工具名或事件匹配条件/)[0]).toBeInTheDocument();
  expect(screen.getAllByTitle(/钩子动作类型/)[0]).toBeInTheDocument();
  expect(screen.getAllByTitle(/异步后台执行/)[0]).toBeInTheDocument();
  expect(screen.getAllByTitle(/单次钩子执行超时时间/)[0]).toBeInTheDocument();
  expect(screen.getAllByTitle(/状态提示文案/)[0]).toBeInTheDocument();
  expect(
    document.querySelectorAll(".json-node-title > span[title]").length,
  ).toBeGreaterThan(0);
  // Existing control interaction still works on nested hook fields.
  await user.click(
    screen.getByRole("switch", {
      name: "hooks.PostToolBatch.0.hooks.0.async",
    }),
  );
  expect(
    JSON.parse(draft).hooks.PostToolBatch[0].hooks[0].async,
  ).toBe(false);
});

it("高级 JSON 树 env 中的非空生效开关与表单、环境变量页保持一致，关闭即删键", async () => {
  const user = await open(
    {
      env: {
        DISABLE_TELEMETRY: "0",
        DISABLE_ERROR_REPORTING: "false",
        CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC: "1",
        DISABLE_AUTOUPDATER: "1",
      },
    },
    "高级",
  );
  await user.click(screen.getByRole("button", { name: "env" }));
  const telemetry = screen.getByRole("switch", {
    name: "env.DISABLE_TELEMETRY",
  });
  const errReport = screen.getByRole("switch", {
    name: "env.DISABLE_ERROR_REPORTING",
  });
  const traffic = screen.getByRole("switch", {
    name: "env.CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC",
  });
  const updater = screen.getByRole("switch", {
    name: "env.DISABLE_AUTOUPDATER",
  });
  expect(telemetry).toBeChecked();
  expect(errReport).toBeChecked();
  expect(traffic).toBeChecked();
  expect(updater).toBeChecked();

  await user.click(telemetry);
  await user.click(errReport);
  await user.click(traffic);
  await user.click(updater);
  expect(env()).toEqual({ DISABLE_AUTOUPDATER: "0" });
});

it("环境变量页遇到对象值时显示在原文中编辑，catalog 根连接键具备中文释义", async () => {
  await open(
    {
      env: {
        DISABLE_TELEMETRY: { unexpected: true },
        CUSTOM_OBJ: { a: 1 },
      },
    },
    "环境变量",
  );
  expect(screen.getAllByText("在原文中编辑")).toHaveLength(2);
  expect(screen.queryByDisplayValue("[object Object]")).toBeNull();
  expect(describeClaudePath(["apiKey"])).toContain("API 密钥");
  expect(describeClaudePath(["apiBaseUrl"])).toContain("基地址");
  expect(describeClaudePath(["baseUrl"])).toContain("基地址");
});

it("多行 ANTHROPIC_CUSTOM_HEADERS 与多行凭据在环境变量页和高级树中均只读遮蔽且不破坏换行", async () => {
  const multilineHeaders = "X-A: alpha-secret\nX-B: beta-secret";
  const multilineToken = "token-line-1\r\ntoken-line-2";
  const user = await open(
    {
      env: {
        ANTHROPIC_CUSTOM_HEADERS: multilineHeaders,
        ANTHROPIC_AUTH_TOKEN: multilineToken,
        NORMAL_VAR: "keep",
      },
    },
    "环境变量",
  );
  expect(screen.queryByLabelText("ANTHROPIC_CUSTOM_HEADERS")).toBeNull();
  expect(screen.queryByLabelText("ANTHROPIC_AUTH_TOKEN")).toBeNull();
  expect(screen.getAllByText("••••••••")).toHaveLength(2);
  expect(screen.getAllByText("已设置")).toHaveLength(2);
  expect(screen.getAllByText("在原文中编辑")).toHaveLength(2);
  expect(document.body.textContent).not.toContain("alpha-secret");
  expect(document.body.textContent).not.toContain("beta-secret");
  expect(document.body.textContent).not.toContain("token-line-1");

  // Editing a sibling variable leaves both multiline secrets verbatim.
  const sibling = screen.getByRole("textbox", { name: "NORMAL_VAR" });
  await user.type(sibling, "-2");
  expect(env().ANTHROPIC_CUSTOM_HEADERS).toBe(multilineHeaders);
  expect(env().ANTHROPIC_AUTH_TOKEN).toBe(multilineToken);

  // Switch to Advanced -> env: both multiline secrets remain read-only masked rows.
  await user.click(screen.getByRole("button", { name: "高级" }));
  await user.click(screen.getByRole("button", { name: "env" }));
  expect(screen.queryByLabelText("env.ANTHROPIC_CUSTOM_HEADERS")).toBeNull();
  expect(screen.queryByLabelText("env.ANTHROPIC_AUTH_TOKEN")).toBeNull();
  expect(screen.getAllByText("••••••••")).toHaveLength(2);
  expect(screen.getAllByText("已设置")).toHaveLength(2);
  expect(screen.getAllByText("在原文中编辑")).toHaveLength(2);
  expect(document.body.textContent).not.toContain("alpha-secret");
  expect(document.body.textContent).not.toContain("token-line-2");

  const advSibling = screen.getByRole("textbox", { name: "env.NORMAL_VAR" });
  await user.type(advSibling, "-3");
  expect(env().ANTHROPIC_CUSTOM_HEADERS).toBe(multilineHeaders);
  expect(env().ANTHROPIC_AUTH_TOKEN).toBe(multilineToken);
});

it("模型页遇到对象或数组类型的 promptCacheTtl / subagentPromptCacheTtl 不崩溃并回退为在原文中编辑", async () => {
  await open({ promptCacheTtl: {}, subagentPromptCacheTtl: {} }, "模型");
  expect(screen.getAllByText("在原文中编辑")).toHaveLength(2);
  expect(
    screen.getByRole("button", { name: "提示缓存 主对话缓存有效期恢复默认" }),
  ).toBeDisabled();
  expect(
    screen.getByRole("button", { name: "提示缓存 子代理缓存有效期恢复默认" }),
  ).toBeDisabled();

  cleanup();
  await open(
    {
      promptCacheTtl: [],
      subagentPromptCacheTtl: { nested: "1h" },
    },
    "模型",
  );
  expect(screen.getAllByText("在原文中编辑")).toHaveLength(2);
});

it("Rules 拒绝纯空白匹配内容、仅精确空串生成整工具规则、并原样保留尾随空格", async () => {
  const user = await open({}, "权限");
  const input = screen.getByLabelText("匹配内容");
  const addButton = screen.getByRole("button", { name: "添加" });

  // Whitespace-only input must be rejected even in bare mode (never creates whole-tool allow).
  await user.type(input, "   ");
  expect(addButton).toBeDisabled();
  fireEvent.submit(input.closest("form")!);
  expect(JSON.parse(draft).permissions).toBeUndefined();

  // Exact empty string generates a bare tool rule.
  await user.clear(input);
  expect(addButton).toBeEnabled();
  await user.click(addButton);
  expect(JSON.parse(draft).permissions.allow).toEqual(["Bash"]);

  // Trailing space is preserved verbatim instead of being trimmed away.
  await user.type(input, "git log ");
  expect(addButton).toBeEnabled();
  await user.click(addButton);
  expect(JSON.parse(draft).permissions.allow).toEqual([
    "Bash",
    "Bash(git log )",
  ]);
});

it("CLAUDE_CODE_TMUX_TRUECOLOR 与 IS_DEMO 在环境变量页和高级树中按非空生效规则回显，关闭即删键", async () => {
  const user = await open(
    {
      env: {
        CLAUDE_CODE_TMUX_TRUECOLOR: "0",
        IS_DEMO: "false",
      },
    },
    "环境变量",
  );
  expect(screen.getAllByTitle(/真彩色/)[0]).toBeInTheDocument();
  expect(screen.getAllByTitle(/演示模式/)[0]).toBeInTheDocument();
  const tmux = screen.getByRole("switch", {
    name: "CLAUDE_CODE_TMUX_TRUECOLOR",
  });
  const demo = screen.getByRole("switch", { name: "IS_DEMO" });
  expect(tmux).toBeChecked();
  expect(demo).toBeChecked();

  await user.click(tmux);
  await user.click(demo);
  expect(env()).toEqual({});

  // Same presence behavior in Advanced -> env, including empty string -> off -> on writes "1".
  cleanup();
  const user2 = await open(
    {
      env: {
        CLAUDE_CODE_TMUX_TRUECOLOR: "0",
        IS_DEMO: "",
      },
    },
    "高级",
  );
  await user2.click(screen.getByRole("button", { name: "env" }));
  const advTmux = screen.getByRole("switch", {
    name: "env.CLAUDE_CODE_TMUX_TRUECOLOR",
  });
  const advDemo = screen.getByRole("switch", { name: "env.IS_DEMO" });
  expect(advTmux).toBeChecked();
  expect(advDemo).not.toBeChecked();

  await user2.click(advTmux);
  expect(env().CLAUDE_CODE_TMUX_TRUECOLOR).toBeUndefined();
  await user2.click(advDemo);
  expect(env().IS_DEMO).toBe("1");
  await user2.click(
    screen.getByRole("switch", { name: "env.IS_DEMO" }),
  );
  expect(env().IS_DEMO).toBeUndefined();
});

it("高级 JSON 树渲染含 __proto__ 和 constructor 键的 hooks 不崩溃", async () => {
  const user = userEvent.setup();
  const raw =
    '{"hooks":{"__proto__":[],"constructor":[{"hooks":[{"toString":"x","constructor":"y"}]}]}}';
  render(<Host initial={raw} />);
  await user.click(screen.getByRole("button", { name: "高级" }));
  await user.click(screen.getByRole("button", { name: "hooks" }));
  expect(screen.getByText("__proto__")).toBeInTheDocument();
  expect(screen.getAllByText("constructor").length).toBeGreaterThanOrEqual(2);
  expect(screen.getByText("toString")).toBeInTheDocument();
});

it("搜索结果点开所在分组和分栏，常用设置只列一次", async () => {
  const user = await open(
    { model: "opus", hooks: { PreToolUse: [{ matcher: "Bash" }] } },
    "权限",
  );
  const search = screen.getByLabelText("搜索设置");
  await user.type(search, "PreToolUse");
  const found = () =>
    within(screen.getByRole("navigation", { name: "搜索结果" }));
  await user.click(found().getAllByRole("button")[0]);
  expect(
    within(screen.getByRole("navigation", { name: "高级分栏" })).getByRole(
      "button",
      { name: "hooks" },
    ),
  ).toHaveAttribute("aria-pressed", "true");
  expect(
    screen.getByRole("group", { name: "hooks.PreToolUse" }),
  ).toBeInTheDocument();

  // `model` is in the form and in the tree: the form's row is the one offered.
  await user.clear(search);
  await user.type(search, "默认模型");
  await user.click(found().getAllByRole("button")[0]);
  expect(screen.getByLabelText("默认模型")).toHaveFocus();
});

it("搜索设置可用方向键选择结果、回车定位，输入法选词时不触发", async () => {
  const user = await open({ model: "opus" }, "权限");
  const search = screen.getByLabelText("搜索设置");
  await user.type(search, "缓存有效期");
  const results = () =>
    within(screen.getByRole("navigation", { name: "搜索结果" }))
      .getAllByRole("button")
      .map((one) => one.getAttribute("aria-current") === "true");
  expect(results()).toEqual([true, false]);
  await user.keyboard("{ArrowUp}");
  expect(results()).toEqual([false, true]);
  await user.keyboard("{ArrowDown}{ArrowDown}");
  expect(results()).toEqual([false, true]);
  fireEvent.keyDown(search, { key: "Enter", keyCode: 229 });
  expect(search).toHaveFocus();
  await user.keyboard("{Enter}");
  const found = screen.getByRole("combobox", {
    name: "提示缓存 子代理缓存有效期",
  });
  expect(found).toHaveFocus();
  expect(found.closest("[data-setting]")).toHaveAttribute("data-found");
  // Another search begins at the first again.
  await user.clear(search);
  await user.type(search, "模型");
  expect(results().indexOf(true)).toBe(0);
});

it("设置的右键菜单按该项给出操作，敏感值不给复制", async () => {
  const user = await open(
    {
      env: { FIXTURE: "plain", FIXTURE_TOKEN: "fixture-secret" },
      language: "中文",
      permissions: { allow: ["Read", "Bash"] },
    },
    "环境变量",
  );
  const row = (name: string) =>
    screen.getByText(name).closest(".group-row")!;
  expect(askMenu(row("FIXTURE"))).toEqual([
    "删除",
    "复制键名",
    "复制值",
    "在原文中定位",
  ]);
  pickItem("复制值");
  expect(await navigator.clipboard.readText()).toBe("plain");
  askMenu(row("FIXTURE"));
  pickItem("复制键名");
  expect(await navigator.clipboard.readText()).toBe("FIXTURE");
  expect(askMenu(row("FIXTURE_TOKEN"))).toEqual([
    "删除",
    "复制键名",
    "在原文中定位",
  ]);
  pickItem("在原文中定位");
  expect(locate).toHaveBeenLastCalledWith(["env", "FIXTURE_TOKEN"]);
  askMenu(row("FIXTURE_TOKEN"));
  pickItem("删除");
  expect(env()).toEqual({ FIXTURE: "plain" });

  // One item of a list, and not the list it is in.
  await user.click(screen.getByRole("button", { name: "权限" }));
  const rule = screen.getByDisplayValue("Read").closest(".group-row")!;
  expect(askMenu(rule)).toEqual(["删除", "复制值", "在原文中定位"]);
  pickItem("删除");
  expect(JSON.parse(draft).permissions.allow).toEqual(["Bash"]);

  // A setting of the form goes back to the default, where it is set at all.
  await user.click(screen.getByRole("button", { name: "偏好" }));
  expect(askMenu(row("回复语言"))).toEqual([
    "恢复默认",
    "复制键名",
    "复制值",
    "在原文中定位",
  ]);
  pickItem("恢复默认");
  expect(JSON.parse(draft)).not.toHaveProperty("language");
  expect(askMenu(row("回复语言"))).toEqual(["复制键名"]);
  shutMenu();
});

it("网关接管期间，右键菜单不能删除由网关管理的字段", async () => {
  const user = userEvent.setup();
  render(
    <Host
      guarded
      initial={JSON.stringify({
        env: { ANTHROPIC_BASE_URL: "http://127.0.0.1:43721", FIXTURE: "1" },
      })}
    />,
  );
  await user.click(screen.getByRole("button", { name: "环境变量" }));
  const removal = (name: string) => {
    askMenu(screen.getByText(name).closest(".group-row")!);
    return screen.getByRole("button", { name: "删除" });
  };
  expect(removal("ANTHROPIC_BASE_URL")).toBeDisabled();
  shutMenu();
  expect(removal("FIXTURE")).toBeEnabled();
  shutMenu();
});

it("“在原文中编辑”带到该字段", async () => {
  const user = await open({ env: { FIXTURE: { odd: 1 } } }, "环境变量");
  await user.click(screen.getByRole("button", { name: "在原文中编辑" }));
  expect(locate).toHaveBeenLastCalledWith(["env", "FIXTURE"]);
});

it("清空后离开的文字字段去掉该键，环境变量和结构树一样；署名和没有动过的空值不变", async () => {
  const user = await open(
    {
      language: "中文",
      env: {
        ANTHROPIC_DEFAULT_OPUS_MODEL: "opus-model",
        ANTHROPIC_DEFAULT_SONNET_MODEL: "",
        CLAUDE_CODE_MAX_OUTPUT_TOKENS: "4096",
        FIXTURE: "text",
      },
      attribution: { commit: "Signed", pr: "Signed" },
      nested: { key: "text", list: ["text"] },
    },
    "模型",
  );
  const opus = screen.getByLabelText("Opus 映射");
  await user.clear(opus);
  await user.keyboard("next");
  // Filled in again, it is where it was.
  expect(Object.keys(env())[0]).toBe("ANTHROPIC_DEFAULT_OPUS_MODEL");
  expect(env().ANTHROPIC_DEFAULT_OPUS_MODEL).toBe("next");
  await user.clear(opus);
  await user.clear(screen.getByLabelText("最大输出 Token"));
  await user.click(screen.getByLabelText("Sonnet 映射"));
  await user.click(screen.getByRole("button", { name: "偏好" }));
  await user.clear(screen.getByLabelText("回复语言"));
  await user.clear(screen.getByLabelText("提交署名"));
  await user.click(screen.getByRole("button", { name: "环境变量" }));
  const variable = screen.getByLabelText("FIXTURE");
  await user.clear(variable);
  // The row stays for as long as it is typed into, the window left or not.
  fireEvent.blur(variable);
  expect(variable).toBeInTheDocument();
  await user.click(screen.getByRole("button", { name: "高级" }));
  await user.click(screen.getByRole("button", { name: "attribution" }));
  await user.clear(screen.getByLabelText("attribution.pr"));
  await user.click(screen.getByRole("button", { name: "nested" }));
  await user.clear(screen.getByLabelText("nested.key"));
  await user.clear(screen.getByLabelText("nested.list.0"));
  await user.tab();
  expect(JSON.parse(draft)).toEqual({
    env: { ANTHROPIC_DEFAULT_SONNET_MODEL: "" },
    attribution: { commit: "", pr: "" },
    nested: { list: [""] },
  });
});

it("默认模型清空环境变量覆盖后，离开字段才换成顶层的模型", async () => {
  const user = await open(
    { model: "opus", env: { ANTHROPIC_MODEL: "override" } },
    "模型",
  );
  const model = screen.getByLabelText("默认模型");
  await user.clear(model);
  expect(model).toHaveValue("");
  await user.keyboard("other");
  expect(JSON.parse(draft)).toEqual({
    model: "opus",
    env: { ANTHROPIC_MODEL: "other" },
  });
  await user.clear(model);
  await user.tab();
  expect(JSON.parse(draft)).toEqual({ model: "opus", env: {} });
  expect(model).toHaveValue("opus");
});

/** What is suggested for a field, by its label. */
const suggested = (label: string) =>
  [...(screen.getByLabelText(label) as HTMLInputElement).list!.options].map(
    ({ value }) => value,
  );
const aliases = ["opus", "sonnet", "haiku", "opusplan"];

it("模型字段自动带上网关列出的模型，环境变量里的同一项也有", async () => {
  mock.command.mockImplementation(async (name: string) =>
    name === "get_gateway_models"
      ? { models: [{ id: "fixture-model" }, { id: "opus" }] }
      : undefined,
  );
  const user = await open(
    { env: { ANTHROPIC_DEFAULT_OPUS_MODEL: "x", ANTHROPIC_MODEL: "x" } },
    "模型",
  );
  await waitFor(() =>
    expect(suggested("默认模型")).toEqual([...aliases, "fixture-model"]),
  );
  expect(suggested("Opus 映射")).toEqual([...aliases, "fixture-model"]);
  // The same variables are suggested for in the list, without asking again.
  await user.click(screen.getByRole("button", { name: "环境变量" }));
  for (const name of ["ANTHROPIC_DEFAULT_OPUS_MODEL", "ANTHROPIC_MODEL"])
    expect(suggested(name)).toContain("fixture-model");
  expect(calls("get_gateway_models")).toHaveLength(1);
});

it("“读取模型”加上当前供应商的模型；读不到时说明原因，过期的列表不用", async () => {
  let answer: object = {
    models: ["old-model"],
    stale: true,
    error: "模型列表查询超时",
  };
  mock.command.mockImplementation(async (name: string) => {
    if (name === "get_gateway_models")
      return { models: [{ id: "queued-model" }] };
    if (name === "get_gateway") return { selected: "chosen", providers: [] };
    if (name === "list_provider_models") return answer;
  });
  const user = await open({}, "模型");
  const listed = [...aliases, "queued-model"];
  await waitFor(() => expect(suggested("默认模型")).toEqual(listed));
  const read = screen.getByRole("button", { name: "读取模型" });
  await user.click(read);
  expect(await screen.findByRole("alert")).toHaveTextContent(
    "模型列表查询超时",
  );
  expect(suggested("默认模型")).toEqual(listed);
  answer = { models: ["read-model"], stale: false, error: null };
  await user.click(read);
  await waitFor(() =>
    expect(suggested("默认模型")).toEqual([...listed, "read-model"]),
  );
  expect(screen.queryByRole("alert")).not.toBeInTheDocument();
  expect(calls("list_provider_models")[0]).toEqual([
    "list_provider_models",
    { clientId: "claude", providerId: "chosen", force: true },
  ]);
});

it("没有供应商时，“读取模型”说明要先添加", async () => {
  mock.command.mockImplementation(async (name: string) =>
    name === "get_gateway" ? { providers: [] } : { models: [] },
  );
  const user = await open({}, "模型");
  await user.click(screen.getByRole("button", { name: "读取模型" }));
  expect(await screen.findByRole("alert")).toHaveTextContent(
    "请先添加 Claude Code 供应商",
  );
});
