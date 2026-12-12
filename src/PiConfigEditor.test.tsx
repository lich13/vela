import { act, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, expect, it, vi } from "vitest";
import type { PiFileKey, PiFileView } from "./bridge-contracts";
import { mock } from "./test-bridge";
vi.mock("./bridge", async () => (await import("./test-bridge")).bridge);
vi.mock("./confirmation", () => ({ confirmAction: mock.confirm }));
vi.mock("./CodeMirrorSurface", () => ({
  default: ({
    value,
    editable,
    ariaLabel,
  }: {
    value: string;
    editable?: boolean;
    ariaLabel: string;
  }) => (
    <textarea
      value={value}
      readOnly={editable === false}
      onChange={() => {}}
      aria-label={ariaLabel}
    />
  ),
}));
import ConfigEditor from "./ConfigEditor";

let files: Record<PiFileKey, PiFileView>;
const view = (key: PiFileKey, value: unknown, rest = {}): PiFileView => ({
  key,
  text: JSON.stringify(value, null, 2),
  revision: `fixture-${key}-r1`,
  readOnly: false,
  canRestore: false,
  managedNode: false,
  ...rest,
});
const reads = () =>
  mock.command.mock.calls
    .filter(([name]) => name === "read_pi_file")
    .map(([, args]) => args.key);

beforeEach(() => {
  localStorage.clear();
  localStorage.setItem("vela.config.client", "pi");
  files = {
    settings: view("settings", { defaultProvider: "vela", theme: "dark" }),
    models: view(
      "models",
      {
        providers: {
          vela: {
            baseUrl: "http://127.0.0.1:43721/v1",
            models: [{ id: "fixture-model" }, { id: "fixture-model-mini" }],
          },
          relay: { baseUrl: "https://relay.example.invalid/v1", models: [] },
        },
      },
      { managedNode: true },
    ),
    auth: view(
      "auth",
      { anthropic: { type: "oauth", access: "••••••••" } },
      { readOnly: true },
    ),
  };
  mock.listeners.clear();
  mock.confirm.mockReset().mockResolvedValue(true);
  mock.command.mockReset().mockImplementation(async (name, args) => {
    if (name === "read_pi_file")
      return structuredClone(files[args.key as PiFileKey]);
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
      onMessage={() => {}}
    />,
  );

it("reads pi's three files by their own command, never as another client's document", async () => {
  const user = userEvent.setup();
  mount();
  const source = await screen.findByLabelText("pi 配置内容");
  expect(source).toHaveValue(files.settings.text);
  expect(source).toHaveAttribute("readonly");
  expect(
    within(screen.getByRole("navigation", { name: "客户端" })).getByRole(
      "button",
      { name: "pi" },
    ),
  ).toHaveAttribute("aria-pressed", "true");
  const file = screen.getByRole("combobox", { name: "pi 配置文件" });
  expect(
    within(file)
      .getAllByRole("option")
      .map((option) => option.textContent),
  ).toEqual(["settings.json", "models.json", "auth.json"]);

  // The summary of settings.json, and back to its JSON.
  await user.click(screen.getByRole("button", { name: "可视化" }));
  const settings = within(screen.getByLabelText("pi 设置"));
  expect(settings.getByText("defaultProvider")).toBeInTheDocument();
  expect(settings.getByText("vela")).toBeInTheDocument();

  await user.selectOptions(file, "models");
  const models = within(await screen.findByLabelText("pi 模型"));
  expect(models.getByText("网关管理", { exact: false })).toBeInTheDocument();
  expect(models.getByText("2 个模型")).toBeInTheDocument();
  expect(models.getByText("https://relay.example.invalid/v1")).toBeInTheDocument();

  // auth.json is a masked summary: read only, with no form.
  await user.selectOptions(file, "auth");
  await waitFor(() =>
    expect(screen.getByLabelText("pi 配置内容")).toHaveValue(files.auth.text),
  );
  expect(screen.queryByRole("button", { name: "可视化" })).toBeNull();
  expect(screen.getByText("auth.json · 只读")).toBeInTheDocument();

  expect(reads()).toEqual(["settings", "models", "auth"]);
  expect(
    mock.command.mock.calls.filter(([name]) => name !== "read_pi_file"),
  ).toEqual([]);
});

it("reads the file shown again when pi's files change outside, and not for another client's", async () => {
  mount();
  await screen.findByLabelText("pi 配置内容");
  files.settings = view("settings", { theme: "light" });
  act(() =>
    mock.listeners.get("config-state")?.({
      clientId: "grok",
      revision: "fixture-other",
      guarded: false,
    }),
  );
  expect(reads()).toEqual(["settings"]);
  act(() =>
    mock.listeners.get("config-state")?.({
      clientId: "pi",
      revision: "fixture-settings-r2",
      guarded: false,
    }),
  );
  await waitFor(() =>
    expect(screen.getByLabelText("pi 配置内容")).toHaveValue(
      files.settings.text,
    ),
  );
  expect(reads()).toEqual(["settings", "settings"]);
});
