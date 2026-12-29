import {
  act,
  fireEvent,
  render,
  screen,
  waitFor,
  within,
} from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, expect, it, vi } from "vitest";
import type { DshFileView } from "./bridge-contracts";
import { answer, calls, mock } from "./test-bridge";
vi.mock("./bridge", async () => (await import("./test-bridge")).bridge);
vi.mock("./confirmation", () => ({
  confirmAction: mock.confirm,
  confirmSave: async (question: string) =>
    (await mock.confirm(question)) ? "discard" : "cancel",
}));
vi.mock("./CodeMirrorSurface", () => ({
  default: ({
    value,
    onChange,
    editable,
    ariaLabel,
  }: {
    value: string;
    onChange: (value: string) => void;
    editable: boolean;
    ariaLabel: string;
  }) => (
    <textarea
      value={value}
      onChange={(e) => onChange(e.target.value)}
      readOnly={!editable}
      aria-label={ariaLabel}
    />
  ),
}));
import * as codeMirrorLoader from "./codeMirrorLoader";
import type { Platforms } from "./ConfigFrame";
import DshConfigEditor from "./DshConfigEditor";
let doc: DshFileView;
beforeEach(() => {
  localStorage.clear();
  doc = {
    profiles: ["desktop", "default"],
    profile: "desktop",
    key: "profilePatch",
    files: ["homePatch", "profilePatch", "environment", "credentials"],
    text: "[]\n",
    revision: "r1",
    readOnly: false,
    canRestore: true,
  };
  mock.confirm.mockReset().mockResolvedValue(false);
  mock.local.mockReset();
  mock.command.mockReset().mockImplementation(async (name, args) => {
    if (name === "read_dsh_file")
      return {
        ...doc,
        profile: args.profile ?? "desktop",
        key: args.key,
        readOnly: args.key === "credentials",
        text: args.key === "credentials" ? "refs.FIXTURE: ••••" : doc.text,
      };
    if (name === "save_dsh_file") throw { message: "文件已被其他程序修改" };
    if (name === "read_previous_dsh_file") return "# prior\n[]\n";
    if (name === "restore_dsh_file") {
      doc = { ...doc, text: "# prior\n[]\n", revision: "r2" };
      return doc;
    }
    // Without a structure tree the editor stays on the source, as in the preview.
    if (name === "read_config_tree")
      throw { code: "CONFIG", message: "此处不解析 YAML" };
    throw Error("unexpected fixture command");
  });
});
const lastRead = () => calls("read_dsh_file").at(-1)?.[1];
const platforms: Platforms = {
  client: "dsh",
  visibleClients: ["codex", "dsh"],
  select: () => {},
};
function mount() {
  render(
    <DshConfigEditor
      theme="dark"
      platforms={platforms}
      onDirty={() => {}}
      onMessage={() => {}}
    />,
  );
}
it("keeps the draft after conflict and confirms before profile/file switches", async () => {
  mount();
  const user = userEvent.setup();
  await waitFor(() =>
    expect(screen.getByRole("textbox", { name: "DSH 配置内容" })).toHaveValue(
      "[]\n",
    ),
  );
  fireEvent.change(screen.getByRole("textbox", { name: "DSH 配置内容" }), {
    target: { value: "# draft\n[]\n" },
  });
  await user.click(screen.getByRole("button", { name: "保存" }));
  expect(await screen.findByRole("alert")).toHaveTextContent("草稿已保留");
  await user.selectOptions(
    screen.getByLabelText("DSH 配置 profile"),
    "default",
  );
  expect(mock.confirm).toHaveBeenCalledOnce();
  expect(screen.getByRole("textbox", { name: "DSH 配置内容" })).toHaveValue(
    "# draft\n[]\n",
  );
  expect(screen.getByLabelText("DSH 配置 profile")).toHaveValue("desktop");
});
it("keeps a YAML error of a failed save until the draft changes", async () => {
  vi.useFakeTimers({ shouldAdvanceTime: true });
  try {
    answer("save_dsh_file", () => {
      throw { code: "CONFIG", message: "DSH YAML 格式不支持，请手动处理后重试" };
    });
    const u =userEvent.setup({ advanceTimers: vi.advanceTimersByTime });
    mount();
    const source = await screen.findByRole("textbox", {
      name: "DSH 配置内容",
    });
    await waitFor(() => expect(source).toHaveValue("[]\n"));
    fireEvent.change(source, { target: { value: "a: [\n" } });
    await u.click(screen.getByRole("button", { name: "保存" }));
    expect(await screen.findByRole("alert")).toHaveTextContent(
      "DSH YAML 格式不支持",
    );
    act(() => vi.advanceTimersByTime(20_000));
    expect(screen.getByRole("alert")).toHaveTextContent("DSH YAML 格式不支持");
    fireEvent.change(source, { target: { value: "a: []\n" } });
    expect(screen.queryByRole("alert")).not.toBeInTheDocument();
  } finally {
    vi.useRealTimers();
  }
});
it("原文编辑保留文件原有的 CRLF 换行", async () => {
  doc.text = "a: 1\r\nb: 2\r\n";
  answer("save_dsh_file", (args) => {
    doc = { ...doc, text: args.text, revision: "r2" };
    return doc;
  });
  mount();
  const user = userEvent.setup();
  const source = await screen.findByRole("textbox", { name: "DSH 配置内容" });
  // The editor hands its text back with LF line ends.
  fireEvent.change(source, { target: { value: "a: 1\nb: 3\n" } });
  await user.click(screen.getByRole("button", { name: "保存" }));
  await waitFor(() =>
    expect(mock.command).toHaveBeenCalledWith("save_dsh_file", {
      profile: "desktop",
      key: "profilePatch",
      expectedRevision: "r1",
      text: "a: 1\r\nb: 3\r\n",
    }),
  );
});
it("restores through the revision-checked command and makes credentials readonly", async () => {
  mount();
  const user = userEvent.setup();
  await waitFor(() =>
    expect(screen.getByRole("button", { name: "上一版" })).toBeEnabled(),
  );
  await user.click(screen.getByRole("button", { name: "上一版" }));
  const last = await screen.findByRole("dialog", { name: "DSH 上一版配置" });
  expect(last).toHaveTextContent("# prior");
  mock.confirm.mockResolvedValue(true);
  await user.click(within(last).getByRole("button", { name: "恢复上一版" }));
  expect(mock.command).toHaveBeenCalledWith("restore_dsh_file", {
    profile: "desktop",
    key: "profilePatch",
    expectedRevision: "r1",
  });
  await user.selectOptions(
    screen.getByLabelText("DSH 配置文件"),
    "credentials",
  );
  await waitFor(() =>
    expect(
      screen.getByRole("textbox", { name: "DSH 配置内容" }),
    ).toHaveAttribute("readonly"),
  );
  // A file that is only shown is not one to save.
  expect(screen.getByText("只读")).toBeInTheDocument();
  expect(screen.queryByRole("button", { name: "保存" })).toBeNull();
  expect(screen.queryByRole("dialog")).toBeNull();
});

it("keeps file and profile choices available after a read error", async () => {
  mount();
  const user = userEvent.setup();
  await waitFor(() =>
    expect(screen.getByLabelText("DSH 配置文件")).toBeEnabled(),
  );
  mock.command.mockRejectedValueOnce({ message: "文件不可读取" });
  await user.selectOptions(
    screen.getByLabelText("DSH 配置文件"),
    "credentials",
  );
  expect(await screen.findByRole("alert")).toHaveTextContent("文件不可读取");
  await user.selectOptions(
    screen.getByLabelText("DSH 配置 profile"),
    "desktop",
  );
  await waitFor(() =>
    expect(screen.getByLabelText("DSH 配置文件")).toBeEnabled(),
  );
  await user.selectOptions(
    screen.getByLabelText("DSH 配置文件"),
    "profilePatch",
  );
  await waitFor(() =>
    expect(screen.getByRole("textbox", { name: "DSH 配置内容" })).toHaveValue(
      "[]\n",
    ),
  );
  await user.selectOptions(screen.getByLabelText("DSH 配置 profile"), "");
  await waitFor(() =>
    expect(screen.getByLabelText("DSH 配置文件")).toHaveValue("homePatch"),
  );
});

it("opens the desktop patch and switches the file when choosing a different profile", async () => {
  mount();
  const user = userEvent.setup();
  await waitFor(() =>
    expect(screen.getByLabelText("DSH 配置 profile")).toHaveValue("desktop"),
  );
  expect(screen.getByLabelText("DSH 配置文件")).toHaveValue("profilePatch");
  await user.selectOptions(screen.getByLabelText("DSH 配置文件"), "homePatch");
  await user.selectOptions(
    screen.getByLabelText("DSH 配置 profile"),
    "default",
  );
  await waitFor(() =>
    expect(lastRead()).toEqual({
      profile: "default",
      key: "profilePatch",
    }),
  );
});

it("remembers only an actively selected profile across editor mounts", async () => {
  const user = userEvent.setup();
  const props = {
    theme: "dark" as const,
    platforms,
    onDirty: () => {},
    onMessage: () => {},
  };
  const first = render(<DshConfigEditor {...props} />);
  await waitFor(() =>
    expect(screen.getByLabelText("DSH 配置 profile")).toHaveValue("desktop"),
  );
  await user.selectOptions(
    screen.getByLabelText("DSH 配置 profile"),
    "default",
  );
  await waitFor(() =>
    expect(screen.getByLabelText("DSH 配置 profile")).toHaveValue("default"),
  );
  first.unmount();
  render(<DshConfigEditor {...props} />);
  await waitFor(() =>
    expect(screen.getByLabelText("DSH 配置 profile")).toHaveValue("default"),
  );
  expect(lastRead()).toEqual({
    profile: "default",
    key: "profilePatch",
  });
});

function withTree() {
  answer("read_config_tree", (args) => ({
    kind: "table",
    entries: [
      ["enabled", { kind: "boolean", value: args.text.includes("true") }],
    ],
  }));
  answer("patch_config_tree", (args) => `${args.path[0]}: ${args.value}\n`);
}

it("YAML 文件有可视化模式，并与原文共用草稿", async () => {
  doc.text = "enabled: false\n";
  withTree();
  mount();
  const user = userEvent.setup();
  await user.click(await screen.findByRole("switch", { name: "enabled" }));
  expect(mock.command).toHaveBeenCalledWith("patch_config_tree", {
    format: "yaml",
    text: "enabled: false\n",
    path: ["enabled"],
    value: true,
  });
  await user.click(screen.getByRole("button", { name: "原文" }));
  const source = await screen.findByRole("textbox", { name: "DSH 配置内容" });
  expect(source).toHaveValue("enabled: true\n");
  expect(screen.getByText(/未保存/)).toBeInTheDocument();
  fireEvent.change(source, { target: { value: "enabled: false\n# note\n" } });
  await user.click(screen.getByRole("button", { name: "可视化" }));
  expect(
    await screen.findByRole("switch", { name: "enabled" }),
  ).not.toBeChecked();
  expect(calls("save_dsh_file")).toHaveLength(0);
});

it("YAML 结构树在本机读取和修改，所选实例只读写文件", async () => {
  doc.text = "enabled: false\n";
  // The instance shown answers the file commands only.
  mock.local.mockImplementation(async (name, args) => {
    if (name === "read_config_tree")
      return {
        kind: "table",
        entries: [
          ["enabled", { kind: "boolean", value: args.text.includes("true") }],
        ],
      };
    if (name === "patch_config_tree") return `${args.path[0]}: ${args.value}\n`;
    throw Error("unexpected local command");
  });
  mount();
  const user = userEvent.setup();
  await user.click(await screen.findByRole("switch", { name: "enabled" }));
  await user.click(screen.getByRole("button", { name: "原文" }));
  expect(
    await screen.findByRole("textbox", { name: "DSH 配置内容" }),
  ).toHaveValue("enabled: true\n");
  await user.click(screen.getByRole("button", { name: "可视化" }));
  expect(await screen.findByRole("switch", { name: "enabled" })).toBeChecked();
  expect(new Set(mock.command.mock.calls.map(([name]) => name))).toEqual(
    new Set(["read_dsh_file"]),
  );
  expect(new Set(mock.local.mock.calls.map(([name]) => name))).toEqual(
    new Set(["read_config_tree", "patch_config_tree"]),
  );
});

it("表单的修改还在写入草稿时连按两次保存，只保存一次", async () => {
  doc.text = "enabled: false\n";
  withTree();
  const fixture = mock.command.getMockImplementation()!;
  const gate: { open?: () => void } = {};
  mock.command.mockImplementation(async (name, args) => {
    if (name === "patch_config_tree")
      await new Promise<void>((resolve) => (gate.open = resolve));
    if (name === "save_dsh_file") {
      if (args.expectedRevision !== doc.revision)
        throw { message: "文件已被其他程序修改" };
      doc = { ...doc, text: args.text, revision: "r2" };
      return doc;
    }
    return fixture(name, args);
  });
  mount();
  const user = userEvent.setup();
  await user.click(await screen.findByRole("switch", { name: "enabled" }));
  await waitFor(() => expect(gate.open).toBeDefined());
  const save = screen.getByRole("button", { name: "保存" });
  await user.click(save);
  await user.click(save);
  await act(async () => gate.open!());
  await waitFor(() => expect(screen.queryByText(/未保存/)).toBeNull());
  expect(calls("save_dsh_file")).toHaveLength(1);
  expect(doc.text).toBe("enabled: true\n");
  expect(screen.queryByRole("alert")).toBeNull();
});

it.each(["可视化", "原文"])("locks the %s view while a save is out, and Mod+S saves once wherever the focus is", async (view) => {
  doc.text = "enabled: false\n";
  withTree();
  let answerSave!: () => void;
  answer("save_dsh_file", async (args) => {
    await new Promise<void>((resolve) => (answerSave = resolve));
    doc = { ...doc, text: args.text, revision: `${doc.revision}+` };
    return doc;
  });
  mount();
  const user = userEvent.setup();
  await user.click(await screen.findByRole("switch", { name: "enabled" }));
  await user.click(screen.getByRole("button", { name: view }));
  const editor = () =>
    view === "原文"
      ? screen.getByRole("textbox", { name: "DSH 配置内容" })
      : screen.getByRole("switch", { name: "enabled" });
  await waitFor(() => expect(editor()).toBeInTheDocument());
  await screen.findByText(/未保存/);
  act(() => editor().focus());
  // With CapsLock on the key is the capital.
  await user.keyboard("{Meta>}S{/Meta}");
  await user.keyboard("{Meta>}s{/Meta}");
  await waitFor(() => expect(calls("save_dsh_file")).toHaveLength(1));
  const lock = document.querySelector(".config-body")!;
  expect(lock).toHaveAttribute("inert");
  await act(async () => answerSave());
  await waitFor(() => expect(lock).not.toHaveAttribute("inert"));
  expect(screen.queryByText(/未保存/)).toBeNull();
  expect(editor()).toHaveFocus();

  // Outside the editor, and outside the page's section.
  await user.click(screen.getByRole("button", { name: "可视化" }));
  await user.click(await screen.findByRole("switch", { name: "enabled" }));
  await screen.findByText(/未保存/);
  act(() => (document.activeElement as HTMLElement).blur());
  await user.keyboard("{Meta>}s{/Meta}");
  await waitFor(() => expect(calls("save_dsh_file")).toHaveLength(2));
  await act(async () => answerSave());
});

it("does not enable CodeMirror and reads config tree once when opening valid visual YAML", async () => {
  doc.text = "enabled: false\n";
  withTree();
  const spy = vi.spyOn(codeMirrorLoader, "useCodeMirrorSurface");
  try {
    mount();
    expect(await screen.findByRole("switch", { name: "enabled" })).toBeInTheDocument();
    expect(spy).not.toHaveBeenCalled();
    expect(calls("read_config_tree")).toHaveLength(1);
  } finally {
    spy.mockRestore();
  }
});

it(".env 和凭据文件没有可视化", async () => {
  withTree();
  mount();
  const user = userEvent.setup();
  await screen.findByRole("switch", { name: "enabled" });
  for (const key of ["environment", "credentials"]) {
    await user.selectOptions(screen.getByLabelText("DSH 配置文件"), key);
    expect(
      await screen.findByRole("textbox", { name: "DSH 配置内容" }),
    ).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "可视化" })).toBeNull();
    expect(screen.queryByRole("switch")).toBeNull();
  }
});
