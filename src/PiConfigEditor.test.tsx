import { act, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, expect, it, vi } from "vitest";
import type { PiFileKey, PiFileView } from "./bridge-contracts";
import { calls, mock } from "./test-bridge";
vi.mock("./bridge", async () => (await import("./test-bridge")).bridge);
vi.mock("./confirmation", () => ({
  confirmAction: mock.confirm,
  confirmSave: async (question: string) =>
    (await mock.confirm(question)) ? "discard" : "cancel",
}));
vi.mock("./CodeMirrorSurface", () => ({
  default: ({
    value,
    editable,
    ariaLabel,
    maskSecrets,
    secretKey,
    onChange,
  }: {
    value: string;
    editable?: boolean;
    ariaLabel: string;
    maskSecrets: boolean;
    secretKey?: (key: string) => boolean;
    onChange: (value: string) => void;
  }) => (
    <textarea
      value={value}
      readOnly={editable === false}
      data-masked={maskSecrets ? "yes" : "no"}
      data-header-masked={secretKey?.("headers") ? "yes" : "no"}
      onChange={(e) => onChange(e.target.value)}
      aria-label={ariaLabel}
    />
  ),
}));
import ConfigEditor from "./ConfigEditor";
import { piHiddenKey } from "./pi-gateway";

/** models.json as people write it, comments and trailing commas included. */
const MODELS = `{
  // the relay
  "providers": {
    "vela": {
      "baseUrl": "http://127.0.0.1:43721/v1",
      "apiKey": ${JSON.stringify(piHiddenKey)},
      "models": [{ "id": "fixture-model" }, { "id": "fixture-model-mini" }]
    },
    "relay": {
      "baseUrl": "https://relay.example.invalid/v1", // where it is
      "apiKey": "fixture-relay-key",
      "headers": { "X-Fixture": "fixture-header-value" },
      "models": [{ "id": "relay-model", "cost": { "input": 1, "output": 2, "cacheRead": 0, "cacheWrite": 0 } },],
    },
  },
}
`;

let files: Record<PiFileKey, PiFileView>;
let previous: Partial<Record<PiFileKey, string>>;
const view = (key: PiFileKey, text: string, rest = {}): PiFileView => ({
  key,
  text,
  revision: `fixture-${key}-r1`,
  readOnly: false,
  canRestore: false,
  managedNode: false,
  warning: null,
  ...rest,
});
const savedText = () => String(calls("save_pi_file").at(-1)![1].text);
const notify = vi.fn();
const openAccounts = vi.fn();

beforeEach(() => {
  localStorage.clear();
  localStorage.setItem("vela.client", "pi");
  notify.mockReset();
  openAccounts.mockReset();
  previous = {};
  files = {
    settings: view(
      "settings",
      JSON.stringify(
        {
          defaultProvider: "vela",
          theme: "dark",
          futureKey: { kept: [1, 2] },
          packages: [
            "npm:@example/pi-tools",
            { source: "git:example.invalid/skills", skills: ["!old/*"] },
          ],
        },
        null,
        2,
      ) + "\n",
    ),
    models: view("models", MODELS, { managedNode: true }),
    auth: view(
      "auth",
      JSON.stringify({
        anthropic: { type: "oauth", expired: true },
        openrouter: { type: "api_key" },
      }),
      { readOnly: true },
    ),
  };
  mock.listeners.clear();
  mock.confirm.mockReset().mockResolvedValue(true);
  mock.command.mockReset().mockImplementation(async (name, args) => {
    const key = args.key as PiFileKey;
    if (name === "read_pi_file") return structuredClone(files[key]);
    if (name === "read_previous_pi_file") {
      if (previous[key] === undefined)
        throw { code: "RESTORE", message: "没有可恢复的配置" };
      return view(key, previous[key], { canRestore: true });
    }
    if (name === "save_pi_file") {
      previous[key] = files[key].text;
      files[key] = view(key, args.text, {
        revision: `fixture-${key}-saved`,
        canRestore: true,
        managedNode: files[key].managedNode,
      });
      return structuredClone(files[key]);
    }
    throw new Error(`Unexpected fixture command: ${name}`);
  });
});

const mount = () =>
  render(
    <ConfigEditor
      revision="fixture-revision"
      home="/fixture/codex"
      claudeHome="/fixture/claude"
      grokHome="/fixture/grok"
      theme="dark"
      onDirty={() => {}}
      onMessage={notify}
      onOpenPiAccounts={openAccounts}
    />,
  );
const fileSelect = () =>
  screen.getByRole("combobox", { name: "pi 配置文件" });
const pickFile = async (key: PiFileKey) => {
  await userEvent.setup().selectOptions(fileSelect(), key);
  await waitFor(() =>
    expect(calls("read_pi_file").at(-1)![1]).toEqual({ key }),
  );
};
const source = () => screen.getByLabelText("pi 配置内容");

it("switches among pi's three files, auth.json only as a summary with the way to its accounts", async () => {
  const user = userEvent.setup();
  mount();
  // settings.json opens as its form.
  expect(
    await screen.findByRole("navigation", { name: "pi 设置分组" }),
  ).toBeInTheDocument();
  expect(
    within(fileSelect())
      .getAllByRole("option")
      .map((option) => option.textContent),
  ).toEqual(["settings.json", "models.json", "auth.json"]);

  await pickFile("models");
  expect(
    await screen.findByRole("navigation", { name: "provider" }),
  ).toBeInTheDocument();

  await pickFile("auth");
  const summary = await screen.findByText("anthropic");
  expect(summary).toBeInTheDocument();
  expect(screen.getByText("已过期")).toBeInTheDocument();
  expect(screen.getByText("API Key")).toBeInTheDocument();
  expect(fileSelect()).toHaveValue("auth");
  expect(screen.getByText("只读")).toBeInTheDocument();
  expect(screen.queryByRole("button", { name: "可视化" })).toBeNull();
  expect(screen.queryByRole("button", { name: "保存" })).toBeNull();
  expect(screen.queryByLabelText("pi 配置内容")).toBeNull();
  await user.click(screen.getByRole("button", { name: "到账号页管理" }));
  expect(openAccounts).toHaveBeenCalledTimes(1);

  expect(calls("read_pi_file").map(([, args]) => args.key)).toEqual([
    "settings",
    "models",
    "auth",
  ]);
  expect(
    mock.command.mock.calls.filter(([name]) => name !== "read_pi_file"),
  ).toEqual([]);
});

it("edits settings.json in its form and saves it with every key it did not touch", async () => {
  const user = userEvent.setup();
  mount();
  await user.type(await screen.findByLabelText("默认模型"), "fixture-model");
  await user.click(screen.getByRole("button", { name: "显示" }));
  await user.selectOptions(screen.getByLabelText("安静启动"), "只保留标题");
  await user.click(screen.getByRole("button", { name: "网络与重试" }));
  await user.selectOptions(
    screen.getByLabelText("HTTP 空闲超时方式"),
    "不限",
  );
  // A package written as an object stays as it is; one as text is edited.
  await user.click(screen.getByRole("button", { name: "资源" }));
  expect(screen.getByText("git:example.invalid/skills")).toBeInTheDocument();
  await user.type(screen.getByLabelText("添加包"), "npm:fixture-extra{Enter}");
  // The key pi does not know is offered in 高级 and kept.
  await user.click(screen.getByRole("button", { name: "高级" }));
  expect(
    screen.getByRole("button", { name: "futureKey" }),
  ).toBeInTheDocument();
  expect(screen.queryByRole("button", { name: "packages" })).toBeNull();

  await user.click(screen.getByRole("button", { name: "保存" }));
  await waitFor(() => expect(calls("save_pi_file")).toHaveLength(1));
  expect(calls("save_pi_file")[0][1]).toMatchObject({
    key: "settings",
    expectedRevision: "fixture-settings-r1",
  });
  expect(JSON.parse(savedText())).toEqual({
    defaultProvider: "vela",
    defaultModel: "fixture-model",
    theme: "dark",
    quietStartup: "header",
    httpIdleTimeoutMs: "disabled",
    futureKey: { kept: [1, 2] },
    packages: [
      "npm:@example/pi-tools",
      { source: "git:example.invalid/skills", skills: ["!old/*"] },
      "npm:fixture-extra",
    ],
  });
  expect(notify).toHaveBeenCalledWith("settings.json 已保存，新会话生效");
});

it("leaves the gateway's node alone and edits the other providers of models.json, comments kept", async () => {
  const user = userEvent.setup();
  mount();
  await screen.findByRole("navigation", { name: "pi 设置分组" });
  await pickFile("models");
  // The gateway's node comes first, read only.
  const node = await screen.findByLabelText("Vela 网关节点");
  expect(within(node).getByText("由 Vela 网关管理")).toBeInTheDocument();
  expect(within(node).queryByRole("textbox")).toBeNull();
  expect(within(node).getByText("fixture-model-mini")).toBeInTheDocument();
  // Rust gives the page a placeholder for its key, which is not shown as one.
  expect(within(node).getByText("已设置，不在页面显示")).toBeInTheDocument();
  expect(node.textContent).not.toContain(piHiddenKey);
  expect(node.textContent).not.toContain("••••••••");
  expect(screen.queryByRole("button", { name: "删除 provider vela" })).toBeNull();
  // Nor can another node take its name.
  const fresh = screen.getByRole("textbox", { name: "添加 provider" });
  await user.type(fresh, "vela");
  expect(
    screen.getByRole("button", { name: "确认添加 provider" }),
  ).toBeDisabled();
  await user.clear(fresh);

  await user.click(screen.getByRole("button", { name: "relay" }));
  expect(screen.getByLabelText("relay Key")).toHaveAttribute(
    "type",
    "password",
  );
  expect(screen.getByLabelText("relay Key")).toHaveValue("fixture-relay-key");
  expect(document.body.innerHTML).not.toContain("fixture-relay-key");
  expect(document.body.innerHTML).not.toContain("fixture-header-value");
  const address = screen.getByLabelText("relay 地址");
  await user.clear(address);
  await user.type(address, "https://other.example.invalid/v1");
  await user.type(screen.getByRole("textbox", { name: "添加模型" }), "fixture-new{Enter}");
  expect(screen.getByLabelText("模型 fixture-new ID")).toHaveValue(
    "fixture-new",
  );
  await user.type(screen.getByLabelText("模型 relay-model 输出价"), "5");

  await user.click(screen.getByRole("button", { name: "保存" }));
  await waitFor(() => expect(calls("save_pi_file")).toHaveLength(1));
  const text = savedText();
  expect(text).toContain("// the relay");
  expect(text).toContain('"https://other.example.invalid/v1", // where it is');
  // The node goes back as it came, for Rust to put its key back.
  expect(text).toContain(`"apiKey": ${JSON.stringify(piHiddenKey)},`);
  expect(text).toContain('"output": 25');
  expect(text).toContain('{"id":"fixture-new"}');
  expect(notify).toHaveBeenCalledWith(
    "models.json 已保存，pi 下次打开 /model 时生效",
  );
});

it("says why a models.json save is refused, keeping the draft, and warns of block comments", async () => {
  const user = userEvent.setup();
  files.models = view("models", MODELS.replace("// the relay", "/* the relay */"), {
    managedNode: true,
    warning: "models.json 含区块注释（/* */），pi 可能读不出",
  });
  mount();
  await screen.findByRole("navigation", { name: "pi 设置分组" });
  await pickFile("models");
  expect(
    await screen.findByText("models.json 含区块注释（/* */），pi 可能读不出"),
  ).toBeInTheDocument();
  await user.click(screen.getByRole("button", { name: "JSON" }));
  const edited = files.models.text.replace(piHiddenKey, "fixture-other-token");
  await user.clear(await screen.findByLabelText("pi 配置内容"));
  await user.click(source());
  await user.paste(edited);
  mock.command.mockImplementationOnce(async () => {
    throw {
      code: "MANAGED",
      message: "vela 节点由 Vela 网关管理，请在网关页修改",
    };
  });
  await user.click(screen.getByRole("button", { name: "保存" }));
  expect(
    await screen.findByText("vela 节点由 Vela 网关管理，请在网关页修改"),
  ).toBeInTheDocument();
  expect(source()).toHaveValue(edited);
});

it("shows the changes masked, hides secrets in the source until asked, and puts the last file back into the draft", async () => {
  const user = userEvent.setup();
  previous.models = MODELS.replace("fixture-relay-key", "fixture-older-key");
  files.models = view("models", MODELS, { managedNode: true, canRestore: true });
  mount();
  await screen.findByRole("navigation", { name: "pi 设置分组" });
  await pickFile("models");
  await user.click(await screen.findByRole("button", { name: "JSON" }));
  expect(source()).toHaveAttribute("data-masked", "yes");
  expect(source()).toHaveAttribute("data-header-masked", "yes");
  await user.click(screen.getByRole("button", { name: "显示敏感值" }));
  expect(source()).toHaveAttribute("data-masked", "no");

  const edited = MODELS.replace(
    "fixture-relay-key",
    "fixture-newer-key",
  ).replace("fixture-header-value", "fixture-newer-header");
  await user.clear(source());
  await user.click(source());
  await user.paste(edited);
  await user.click(screen.getByRole("button", { name: "查看改动" }));
  const dialog = await screen.findByRole("dialog");
  expect(within(dialog).getByText("providers.relay.apiKey")).toBeInTheDocument();
  expect(
    within(dialog).getByText("providers.relay.headers.X-Fixture"),
  ).toBeInTheDocument();
  expect(dialog.textContent).toContain("••••••••");
  for (const secret of [
    "fixture-relay-key",
    "fixture-newer-key",
    "fixture-header-value",
    "fixture-newer-header",
  ])
    expect(dialog.textContent).not.toContain(secret);
  await user.keyboard("{Escape}");

  // The last file goes into the draft; nothing is written until saved.
  await user.click(screen.getByRole("button", { name: "恢复上次配置" }));
  await waitFor(() => expect(source()).toHaveValue(previous.models));
  expect(mock.confirm).toHaveBeenCalledTimes(1);
  expect(calls("save_pi_file")).toEqual([]);
});

it("reads the file again when pi's files change outside, and keeps a draft with a warning", async () => {
  const user = userEvent.setup();
  mount();
  await screen.findByRole("navigation", { name: "pi 设置分组" });
  await user.click(screen.getByRole("button", { name: "JSON" }));
  const changed = (clientId: string) =>
    act(() =>
      mock.listeners.get("config-state")?.({
        clientId,
        revision: `fixture-${clientId}-stamp`,
        guarded: false,
      }),
    );
  changed("grok");
  expect(calls("read_pi_file")).toHaveLength(1);

  // Nothing of pi's changed: the notice was about another of its files.
  changed("pi");
  await waitFor(() => expect(calls("read_pi_file")).toHaveLength(2));
  expect(source()).toHaveValue(files.settings.text);

  files.settings = view("settings", '{"theme": "light"}\n', {
    revision: "fixture-settings-r2",
  });
  changed("pi");
  await waitFor(() => expect(source()).toHaveValue(files.settings.text));

  await user.click(source());
  await user.paste(" ");
  const draft = (source() as HTMLTextAreaElement).value;
  files.settings = view("settings", '{"theme": "system"}\n', {
    revision: "fixture-settings-r3",
  });
  changed("pi");
  expect(
    await screen.findByText(
      "配置文件已被其他操作修改（如网关接管），草稿已保留。请重新读取后合并。",
    ),
  ).toBeInTheDocument();
  expect(source()).toHaveValue(draft);
});

it("does not put the last version of one file into the draft of another", async () => {
  const user = userEvent.setup();
  files.settings.canRestore = true;
  mount();
  await screen.findByRole("navigation", { name: "pi 设置分组" });
  let answerPrevious!: (view: PiFileView) => void;
  mock.command.mockImplementationOnce(
    () => new Promise((resolve) => (answerPrevious = resolve)),
  );
  await user.click(screen.getByRole("button", { name: "恢复上次配置" }));
  await pickFile("models");
  await screen.findByRole("navigation", { name: "provider" });
  await act(async () => answerPrevious(view("settings", '{"theme":"old"}')));
  expect(screen.queryByText(/未保存/)).toBeNull();
  await user.click(screen.getByRole("button", { name: "JSON" }));
  expect(await screen.findByLabelText("pi 配置内容")).toHaveValue(MODELS);
});
