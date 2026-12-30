import { act, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { calls, mock } from "./test-bridge";

vi.mock("./bridge", async () => (await import("./test-bridge")).bridge);

import { SettingsForm } from "./AppDialogs";
import { viewState } from "./test-fixtures";

const NAMES = [
  "故障",
  "额度与登录",
  "恢复",
  "实例连接",
  "版本更新",
  "调度动态",
];
const { preferences } = viewState();
const dirty = vi.fn();
beforeEach(async () => {
  dirty.mockReset();
  mock.listeners.clear();
  mock.command.mockReset();
  mock.command.mockImplementation(async (name: string) =>
    name === "notification_permission"
      ? { permission: "granted", error: null }
      : name === "set_preferences"
        ? viewState()
        : undefined,
  );
  render(
    <SettingsForm
      preferences={preferences}
      onThemePreview={() => {}}
      onCloseDirtyChange={dirty}
      onDone={() => {}}
    />,
  );
  await act(async () => {});
});
const box = (name: string) => screen.getByRole("checkbox", { name });
const field = (name: RegExp) => screen.getByRole("spinbutton", { name });

describe("what there is to be told of", () => {
  it("is turned on and off one by one and saved with the settings", async () => {
    const user = userEvent.setup();
    expect(
      NAMES.map((name) => (box(name) as HTMLInputElement).checked),
    ).toEqual([true, true, true, true, true, false]);
    expect(dirty).not.toHaveBeenLastCalledWith(true);
    await user.click(box("调度动态"));
    expect(dirty).toHaveBeenLastCalledWith(true);
    await user.click(box("恢复"));
    await user.clear(field(/剩余额度低于/));
    await user.type(field(/剩余额度低于/), "15");
    await user.clear(field(/剩余余额低于/));
    await user.type(field(/剩余余额低于/), "2");
    await user.click(screen.getByRole("button", { name: "保存设置" }));
    await waitFor(() => expect(calls("set_preferences")).toHaveLength(1));
    expect(calls("set_preferences")[0][1].preferences).toEqual({
      ...preferences,
      notices: {
        ...preferences.notices,
        recovery: false,
        routing: true,
        quotaPercent: 15,
        balanceUsd: 2,
      },
    });
  });

  it("is not to be changed while all of it is off, but can be tried out", async () => {
    const user = userEvent.setup();
    await user.click(box("额度与登录"));
    expect(field(/剩余额度低于/)).toBeDisabled();
    expect(box("故障")).toBeEnabled();
    await user.click(box("系统提醒"));
    for (const name of NAMES) expect(box(name)).toBeDisabled();
    expect(screen.getByRole("button", { name: "发送测试通知" })).toBeEnabled();
  });

  it("asks for no limit where none is gone by, and keeps the ones there were", async () => {
    const user = userEvent.setup();
    await user.clear(field(/剩余额度低于/));
    await user.click(box("额度与登录"));
    await user.click(screen.getByRole("button", { name: "保存设置" }));
    await waitFor(() => expect(calls("set_preferences")).toHaveLength(1));
    expect(calls("set_preferences")[0][1].preferences.notices).toEqual({
      ...preferences.notices,
      quota: false,
    });
  });

  it("takes no limit that is none", async () => {
    const user = userEvent.setup();
    for (const typed of ["100", "0", "1.5", ""]) {
      await user.clear(field(/剩余额度低于/));
      if (typed) await user.type(field(/剩余额度低于/), typed);
      await user.click(screen.getByRole("button", { name: "保存设置" }));
      expect(await screen.findByRole("alert")).toHaveTextContent(
        "“剩余额度低于”应填 1–99 的整数。",
      );
    }
    expect(calls("set_preferences")).toHaveLength(0);
  });
});
