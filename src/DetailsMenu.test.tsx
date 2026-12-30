import { fireEvent, render, screen } from "@testing-library/react";
import { expect, it, vi } from "vitest";
import DetailsMenu, { MenuItem } from "./DetailsMenu";
import Switch from "./Switch";

const show = (pick = vi.fn()) => {
  render(
    <>
      <button>别处</button>
      <DetailsMenu label="更多" summary="⋯">
        <MenuItem onPick={pick}>删除</MenuItem>
      </DetailsMenu>
    </>,
  );
  const menu = screen.getByText("删除").closest("details")!;
  const open = () => {
    menu.open = true;
    fireEvent(menu, new Event("toggle"));
  };
  return { menu, open, pick };
};

it("shuts on a pick, a press elsewhere and Escape", () => {
  const { menu, open, pick } = show();
  open();
  fireEvent.click(screen.getByText("删除"));
  expect(pick).toHaveBeenCalledOnce();
  expect(menu.open).toBe(false);

  open();
  fireEvent.pointerDown(screen.getByText("删除"));
  expect(menu.open).toBe(true);
  fireEvent.pointerDown(screen.getByText("别处"));
  expect(menu.open).toBe(false);

  open();
  const heard = vi.fn();
  document.addEventListener("keydown", heard);
  // Taken by the menu: nothing around it closes on the same key.
  expect(fireEvent.keyDown(document.body, { key: "Escape" })).toBe(false);
  document.removeEventListener("keydown", heard);
  expect(heard).not.toHaveBeenCalled();
  expect(menu.open).toBe(false);
  expect(screen.getByLabelText("更多")).toHaveFocus();
});

it("leaves Escape to a dialog above it, and to anyone once shut", () => {
  const { menu, open } = show();
  expect(fireEvent.keyDown(document.body, { key: "Escape" })).toBe(true);
  open();
  const dialog = document.createElement("dialog");
  dialog.setAttribute("open", "");
  document.body.append(dialog);
  expect(fireEvent.keyDown(document.body, { key: "Escape" })).toBe(true);
  expect(menu.open).toBe(true);
  dialog.remove();
});

it("opens upwards only where there is room above and none below", () => {
  const { menu, open } = show();
  const popover = menu.querySelector(".menu-popover")!;
  const at = (top: number) => {
    menu.getBoundingClientRect = () => new DOMRect(0, top, 30, 30);
    popover.getBoundingClientRect = () => new DOMRect(0, 0, 100, 200);
    menu.open = false;
    fireEvent(menu, new Event("toggle"));
    open();
    return popover.classList.contains("up");
  };
  expect(at(window.innerHeight - 40)).toBe(true);
  expect(at(100)).toBe(false);
});

it("scrolls on the side with more room where it is longer than either", () => {
  const { menu, open } = show();
  const popover = menu.querySelector<HTMLElement>(".menu-popover")!;
  popover.getBoundingClientRect = () => new DOMRect(0, 0, 100, 2000);
  const at = (top: number) => {
    menu.getBoundingClientRect = () => new DOMRect(0, top, 30, 30);
    menu.open = false;
    fireEvent(menu, new Event("toggle"));
    open();
    return [popover.classList.contains("up"), popover.style.maxHeight];
  };
  expect(at(100)).toEqual([false, `${window.innerHeight - 142}px`]);
  expect(at(window.innerHeight - 130)).toEqual([
    true,
    `${window.innerHeight - 142}px`,
  ]);
  popover.getBoundingClientRect = () => new DOMRect(0, 0, 100, 50);
  expect(at(100)).toEqual([false, ""]);
});

it("turns a switch and says which way", () => {
  const turned = vi.fn();
  render(
    <Switch checked={false} onChange={turned}>
      接管模型列表
    </Switch>,
  );
  fireEvent.click(screen.getByRole("switch", { name: "接管模型列表" }));
  expect(turned).toHaveBeenCalledWith(true);
});
