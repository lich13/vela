import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { useState } from "react";
import { expect, it, vi } from "vitest";
vi.mock("./bridge", async () => (await import("./test-bridge")).bridge);
import AntigravitySettings from "./AntigravitySettings";

let draft = "";
function Host({ initial }: { initial: object }) {
  const [text, setText] = useState(JSON.stringify(initial, null, 2));
  draft = text;
  return <AntigravitySettings text={text} onChange={setText} />;
}

it("每个布尔字段都是开关，键不存在时也是", async () => {
  const user = userEvent.setup();
  render(<Host initial={{ userSettings: { enableTerminalSandbox: false } }} />);
  for (const [group, switches] of [
    ["外观与交互", ["特殊事件提示音"]],
    ["执行与安全", ["终端沙盒"]],
    ["远程与插件", ["远程控制"]],
  ] as const) {
    await user.click(screen.getByRole("button", { name: group }));
    for (const label of switches)
      expect(screen.getByRole("switch", { name: label })).toBeVisible();
  }
  await user.click(screen.getByRole("button", { name: "执行与安全" }));
  await user.click(screen.getByRole("switch", { name: "终端沙盒" }));
  await user.click(screen.getByRole("button", { name: "远程与插件" }));
  await user.click(screen.getByRole("switch", { name: "远程控制" }));
  expect(JSON.parse(draft).userSettings).toEqual({
    enableTerminalSandbox: true,
    remoteControlEnabled: true,
  });
});

it("高级里的 0/1 取值是开关并沿用原来的写法，数量键仍是数字框", async () => {
  const user = userEvent.setup();
  render(
    <Host
      initial={{ userSettings: { legacyFlag: 1, quoted: "0", maxCount: 1 } }}
    />,
  );
  await user.click(screen.getByRole("button", { name: "高级" }));
  await user.click(screen.getByText("userSettings"));
  expect(
    screen.getByRole("spinbutton", { name: "userSettings.maxCount" }),
  ).toHaveValue(1);
  await user.click(
    screen.getByRole("switch", { name: "userSettings.legacyFlag" }),
  );
  await user.click(screen.getByRole("switch", { name: "userSettings.quoted" }));
  expect(JSON.parse(draft).userSettings).toEqual({
    legacyFlag: 0,
    quoted: "1",
    maxCount: 1,
  });
});

it("高级按顶层键分栏，嵌套对象直接展开，新建的对象自动选中", async () => {
  const user = userEvent.setup();
  const { container } = render(
    <Host
      initial={{ flat: "x", userSettings: { nested: { deep: { leaf: "v" } } } }}
    />,
  );
  await user.click(screen.getByRole("button", { name: "高级" }));
  const tabs = screen.getByRole("navigation", { name: "高级分栏" });
  expect(screen.getByLabelText("flat")).toHaveValue("x");
  expect(screen.queryByLabelText("userSettings.nested.deep.leaf")).toBeNull();
  await user.click(screen.getByRole("button", { name: "userSettings" }));
  expect(screen.getByLabelText("userSettings.nested.deep.leaf")).toHaveValue(
    "v",
  );
  expect(screen.queryByLabelText("flat")).toBeNull();
  expect(container.querySelector("details")).toBeNull();
  await user.click(screen.getByRole("button", { name: "顶层字段" }));
  await user.click(screen.getByRole("button", { name: "添加字段" }));
  await user.type(screen.getByLabelText("字段名称"), "extra");
  await user.selectOptions(screen.getByLabelText("字段类型"), "object");
  await user.click(screen.getByRole("button", { name: "添加" }));
  expect(JSON.parse(draft).extra).toEqual({});
  expect(tabs).toContainElement(
    screen.getByRole("button", { name: "extra", pressed: true }),
  );
});

it("插件概览显示中文类型名，高级树渲染已知路径中文释义", async () => {
  const user = userEvent.setup();
  render(
    <Host
      initial={{
        userSettings: { themeMode: "THEME_MODE_DARK", enableAdc: true },
        plugins: {
          "a.example.invalid": { enabled: true },
          "b.example.invalid": ["x"],
          "c.example.invalid": "text",
          "d.example.invalid": 3,
          "e.example.invalid": true,
          "f.example.invalid": null,
        },
      }}
    />,
  );
  expect(
    screen.getAllByTitle(/控制应用界面的明暗外观/)[0],
  ).toBeInTheDocument();
  await user.click(screen.getByRole("button", { name: "远程与插件" }));
  expect(screen.getByText("1 个字段")).toBeInTheDocument();
  expect(screen.getByText("1 项")).toBeInTheDocument();
  expect(screen.getByText("文本")).toBeInTheDocument();
  expect(screen.getByText("数字")).toBeInTheDocument();
  expect(screen.getByText("开关")).toBeInTheDocument();
  expect(screen.getByText("空值")).toBeInTheDocument();

  await user.click(screen.getByRole("button", { name: "高级" }));
  await user.click(screen.getByRole("button", { name: "userSettings" }));
  expect(
    screen.getAllByTitle(/Antigravity App 用户偏好与安全策略集合/)[0],
  ).toBeInTheDocument();
  expect(screen.getAllByTitle(/Google Cloud ADC/)[0]).toBeInTheDocument();
  await user.click(screen.getByRole("button", { name: "plugins" }));
  expect(screen.getAllByTitle(/是否启用该插件/)[0]).toBeInTheDocument();
});

it("所有精选表单分组的每个字段均渲染非空中文释义", async () => {
  const user = userEvent.setup();
  const { container } = render(<Host initial={{ userSettings: {} }} />);
  let totalRows = 0;
  for (const group of ["外观与交互", "执行与安全", "远程与插件"]) {
    await user.click(screen.getByRole("button", { name: group }));
    const rows = Array.from(container.querySelectorAll(".setting-row"));
    expect(rows.length).toBeGreaterThan(0);
    for (const row of rows) {
      const hint = row.querySelector("label")?.getAttribute("title") ?? "";
      expect(hint).toMatch(/[\u4e00-\u9fff]/);
    }
    totalRows += rows.length;
  }
  expect(totalRows).toBe(10);
});
