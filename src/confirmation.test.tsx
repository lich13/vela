import {
  act,
  fireEvent,
  render,
  screen,
  waitFor,
  within,
} from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { expect, it, vi } from "vitest";
import { confirmAction, confirmSave } from "./confirmation";
import Modal from "./Modal";

it("requires an explicit choice and rejects concurrent navigation without native confirm", async () => {
  const native = vi.spyOn(window, "confirm").mockReturnValue(true);
  let decision!: Promise<boolean>;
  act(() => {
    decision = confirmAction("丢弃当前草稿？");
  });
  const dialog = await screen.findByRole("dialog", { name: "确认操作" });
  expect(await confirmAction("竞争的导航")).toBe(false);
  expect(native).not.toHaveBeenCalled();
  await userEvent.click(within(dialog).getByRole("button", { name: "取消" }));
  expect(await decision).toBe(false);
  act(() => {
    decision = confirmAction("丢弃当前草稿？");
  });
  await userEvent.click(
    within(await screen.findByRole("dialog", { name: "确认操作" })).getByRole(
      "button",
      { name: "放弃修改" },
    ),
  );
  expect(await decision).toBe(true);
  expect(document.querySelector("[data-confirmation]")).toBeNull();
  native.mockRestore();
});

it("Escape cancels and returns keyboard focus to the invoking control", async () => {
  const button = document.createElement("button");
  document.body.appendChild(button);
  button.focus();
  let decision!: Promise<boolean>;
  act(() => {
    decision = confirmAction("重新读取配置？");
  });
  const dialog = await screen.findByRole("dialog", { name: "确认操作" });
  expect(within(dialog).getByRole("heading")).toHaveFocus();
  await act(async () => {
    fireEvent(dialog, new Event("cancel", { cancelable: true }));
  });
  expect(await decision).toBe(false);
  await waitFor(() => expect(button).toHaveFocus());
  button.remove();
});

it("offers saving as the primary choice beside discarding and cancelling", async () => {
  for (const [label, choice] of [
    ["取消", "cancel"],
    ["放弃修改", "discard"],
    ["保存", "save"],
  ]) {
    let decision!: Promise<string>;
    act(() => {
      decision = confirmSave("有未保存的修改");
    });
    const dialog = await screen.findByRole("dialog", { name: "确认操作" });
    expect(await confirmSave("竞争的导航")).toBe("cancel");
    expect(within(dialog).getByRole("button", { name: "保存" })).toHaveClass(
      "primary",
    );
    await userEvent.click(within(dialog).getByRole("button", { name: label }));
    expect(await decision).toBe(choice);
  }
});

it("suppresses Escape and cancel during WebKit IME compositionend 80ms grace and keyCode 229", () => {
  let now = 1000;
  const spy = vi.spyOn(performance, "now").mockImplementation(() => now);
  const close = vi.fn();
  try {
    render(
      <Modal title="输入法测试" close={close}>
        <input aria-label="输入" />
      </Modal>,
    );
    const dialog = screen.getByRole("dialog", { name: "输入法测试" });
    const input = screen.getByLabelText("输入");

    // 1. Escape with keyCode 229 is blocked even outside compositionstart
    const ime229 = new KeyboardEvent("keydown", {
      key: "Escape",
      keyCode: 229,
      bubbles: true,
      cancelable: true,
    });
    input.dispatchEvent(ime229);
    expect(ime229.defaultPrevented).toBe(true);

    // 2. compositionend followed within 80ms by Escape + dialog cancel does not close
    fireEvent.compositionStart(input);
    fireEvent.compositionEnd(input);
    now += 40;
    const graceEsc = new KeyboardEvent("keydown", {
      key: "Escape",
      bubbles: true,
      cancelable: true,
    });
    input.dispatchEvent(graceEsc);
    expect(graceEsc.defaultPrevented).toBe(true);
    fireEvent(dialog, new Event("cancel", { cancelable: true }));
    expect(close).not.toHaveBeenCalled();

    // 3. After the 80ms grace window elapses, cancel closes normally
    now += 60;
    fireEvent(dialog, new Event("cancel", { cancelable: true }));
    expect(close).toHaveBeenCalledTimes(1);
  } finally {
    spy.mockRestore();
  }
});
