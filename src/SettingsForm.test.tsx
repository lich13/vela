import { useState } from "react";
import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { answer, calls, mock } from "./test-bridge";

vi.mock("./bridge", async () => (await import("./test-bridge")).bridge);
// Only a Mac offers to be controlled by another machine.
vi.hoisted(() =>
  Object.defineProperty(navigator, "userAgent", { value: "Macintosh" }),
);

import { SettingsForm } from "./AppDialogs";
import { hasDrafts, settleDrafts } from "./drafts";
import { usePreferenceChanges } from "./own-preferences";
import { viewState } from "./test-fixtures";
import { errorOf, type Preferences } from "./types";

const NAMES = [
  "故障",
  "额度与登录",
  "恢复",
  "实例连接",
  "版本更新",
  "供应商切换",
];
const { preferences } = viewState();
/** What this machine holds. */
let held: Preferences;

function Settings() {
  const [state, setState] = useState(viewState());
  const [error, setError] = useState("");
  const failed = (e: unknown) => setError(errorOf(e).message);
  const [shown, change] = usePreferenceChanges(state.preferences, setState);
  return (
    <SettingsForm
      preferences={shown!}
      change={(next) =>
        change(next).then(
          () => true,
          (e) => {
            failed(e);
            return false;
          },
        )
      }
      error={error}
      failed={failed}
    />
  );
}

beforeEach(async () => {
  held = preferences;
  mock.listeners.clear();
  mock.command.mockReset();
  answer("notification_permission", () => ({
    permission: "granted",
    error: null,
  }));
  answer("get_state", () => viewState({ preferences: held }));
  answer("set_preferences", (args) => {
    held = args.preferences;
    return viewState({ preferences: held });
  });
  render(<Settings />);
  await act(async () => {});
});
const box = (name: string) => screen.getByRole("switch", { name });
const field = (name: RegExp) => screen.getByRole("spinbutton", { name });

describe("what there is to be told of", () => {
  it("is turned on and off one by one, each saved with the others kept", async () => {
    const user = userEvent.setup();
    expect(
      NAMES.map((name) => (box(name) as HTMLInputElement).checked),
    ).toEqual([true, true, true, true, true, false]);
    await user.click(box("供应商切换"));
    await user.click(box("恢复"));
    await waitFor(() => expect(calls("set_preferences")).toHaveLength(2));
    expect(held).toEqual({
      ...preferences,
      notices: { ...preferences.notices, recovery: false, routing: true },
    });
  });

  it("has a limit saved as its field is left, and on Enter", async () => {
    const user = userEvent.setup();
    await user.clear(field(/剩余额度低于/));
    await user.type(field(/剩余额度低于/), "15");
    expect(calls("set_preferences")).toHaveLength(0);
    await user.click(field(/剩余余额低于/));
    await waitFor(() => expect(held.notices.quotaPercent).toBe(15));
    await user.clear(field(/剩余余额低于/));
    await user.type(field(/剩余余额低于/), "2{Enter}");
    await waitFor(() => expect(held.notices.balanceUsd).toBe(2));
    // Left as it is, it is not saved again.
    await user.tab();
    expect(calls("set_preferences")).toHaveLength(2);
  });

  it("has a limit that is still being typed count as an edit of the window", async () => {
    const user = userEvent.setup();
    expect(hasDrafts()).toBe(false);
    fireEvent.change(field(/剩余额度低于/), { target: { value: "15" } });
    expect(hasDrafts()).toBe(true);
    const settled = settleDrafts("关闭窗口？");
    await user.click(await screen.findByRole("button", { name: "保存" }));
    await act(async () => expect(await settled).toBe(true));
    expect(held.notices.quotaPercent).toBe(15);
    expect(hasDrafts()).toBe(false);
  });

  it("takes no limit that is none, and goes back to the one there is", async () => {
    const user = userEvent.setup();
    for (const typed of ["100", "0", "1.5", ""]) {
      fireEvent.change(field(/剩余额度低于/), { target: { value: typed } });
      fireEvent.blur(field(/剩余额度低于/));
      expect(await screen.findByRole("alert")).toHaveTextContent(
        "“剩余额度低于”应填 1–99 的整数。",
      );
      expect(field(/剩余额度低于/)).toHaveValue(20);
    }
    await user.type(field(/剩余额度低于/), "5");
    expect(screen.queryByRole("alert")).not.toBeInTheDocument();
    expect(calls("set_preferences")).toHaveLength(0);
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
});

it("shows remote control as it stands where it was kept but could not listen", async () => {
  const user = userEvent.setup();
  answer("set_preferences", (args) => {
    held = args.preferences;
    throw { code: "IO", message: "无法监听 rpc.sock" };
  });
  const remote = box("允许其他设备经 SSH 控制这台 Mac");
  await user.click(remote);
  expect(await screen.findByRole("alert")).toHaveTextContent(
    "无法监听 rpc.sock",
  );
  expect(remote).toBeChecked();

  // Refused before it was kept, it goes back.
  answer("set_preferences", () => {
    throw { code: "IO", message: "设置无法写入" };
  });
  await user.click(remote);
  await waitFor(() =>
    expect(screen.getByRole("alert")).toHaveTextContent("设置无法写入"),
  );
  expect(remote).toBeChecked();
});
