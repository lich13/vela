import { act, fireEvent, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { guardContextMenu, openMenu } from "./context-menu";
import DetailsMenu, { MenuItem, MenuLine } from "./DetailsMenu";
import { setInstanceState } from "./instance";
import { instanceState } from "./test-fixtures";

let unguard = () => {};
beforeEach(() => {
  unguard = guardContextMenu();
});
afterEach(() => {
  act(() => {
    fireEvent.pointerDown(document.body);
  });
  unguard();
  getSelection()?.removeAllRanges();
});

/** Asks for a menu there; whether the webview's own is left to come up. */
const ask = (on: Element) => {
  fireEvent.pointerDown(on, { button: 2 });
  let native = true;
  act(() => {
    native = fireEvent.contextMenu(on, { clientX: 20, clientY: 30 });
  });
  return native;
};
const select = (node: Node) => {
  const range = document.createRange();
  range.selectNodeContents(node);
  getSelection()?.removeAllRanges();
  getSelection()?.addRange(range);
};

const picked = vi.fn();
function Page() {
  return (
    <div onContextMenu={(e) => openMenu(e, <MenuItem onPick={() => picked("page")}>页</MenuItem>)}>
      <article
        onContextMenu={(e) =>
          openMenu(
            e,
            <>
              <MenuItem onPick={() => picked("first")}>甲</MenuItem>
              <MenuItem disabled onPick={() => picked("off")}>
                乙
              </MenuItem>
              <MenuLine />
              <MenuItem onPick={() => picked("last")}>丙</MenuItem>
            </>,
          )
        }
      >
        <p>row text</p>
        <input aria-label="field" />
      </article>
    </div>
  );
}

it("opens the nearest menu, and keeps the webview's to typed and selected text", () => {
  render(<Page />);
  const text = screen.getByText("row text");
  expect(ask(text)).toBe(false);
  expect(screen.getByRole("button", { name: "甲" })).toBeInTheDocument();
  expect(screen.queryByRole("button", { name: "页" })).toBeNull();

  expect(ask(screen.getByLabelText("field"))).toBe(true);
  expect(screen.queryByRole("button", { name: "甲" })).toBeNull();

  select(text);
  expect(ask(text)).toBe(true);
  expect(screen.queryByRole("button", { name: "甲" })).toBeNull();
});

it("takes back the word macOS selects under the pointer", () => {
  render(<Page />);
  const text = screen.getByText("row text");
  fireEvent.pointerDown(text, { button: 2 });
  select(text);
  act(() => {
    expect(fireEvent.contextMenu(text)).toBe(false);
  });
  expect(getSelection()?.isCollapsed).not.toBe(false);
  expect(screen.getByRole("button", { name: "甲" })).toBeInTheDocument();
});

it("offers nothing where there is nothing of its own", () => {
  render(<p>plain</p>);
  expect(ask(screen.getByText("plain"))).toBe(false);
  expect(document.querySelector(".context-menu")).toBeNull();
});

it("goes by the arrows, and shuts before the item is done", async () => {
  picked.mockReset();
  picked.mockImplementation(() =>
    expect(document.querySelector(".context-menu")).toBeNull(),
  );
  const user = userEvent.setup();
  render(<Page />);
  ask(screen.getByText("row text"));
  const [first, last] = ["甲", "丙"].map((name) =>
    screen.getByRole("button", { name }),
  );
  await user.keyboard("{ArrowDown}");
  expect(first).toHaveFocus();
  // What cannot be picked is passed over, and the end leads to the start.
  await user.keyboard("{ArrowDown}");
  expect(last).toHaveFocus();
  await user.keyboard("{ArrowDown}");
  expect(first).toHaveFocus();
  await user.keyboard("{End}{Enter}");
  expect(picked).toHaveBeenCalledExactlyOnceWith("last");

  ask(screen.getByText("row text"));
  await user.keyboard("{Escape}");
  expect(document.querySelector(".context-menu")).toBeNull();
});

it("lies in the dialog it is asked for in, which Escape leaves open", async () => {
  const cancelled = vi.fn();
  render(
    <dialog open onKeyDown={(e) => e.key === "Escape" && cancelled()}>
      <Page />
    </dialog>,
  );
  ask(screen.getByText("row text"));
  expect(
    screen.getByRole("dialog").querySelector(".context-menu"),
  ).not.toBeNull();
  await userEvent.keyboard("{Escape}");
  expect(document.querySelector(".context-menu")).toBeNull();
  expect(cancelled).not.toHaveBeenCalled();
});

it("leaves a menu's own field its arrows", async () => {
  const user = userEvent.setup();
  render(
    <DetailsMenu summary="more">
      <select aria-label="every">
        <option>1</option>
        <option>2</option>
      </select>
      <MenuItem onPick={() => {}}>甲</MenuItem>
    </DetailsMenu>,
  );
  await user.click(screen.getByText("more"));
  await user.keyboard("{ArrowDown}");
  expect(screen.getByRole("button", { name: "甲" })).toHaveFocus();
  const field = screen.getByLabelText("every");
  field.focus();
  await user.keyboard("{ArrowDown}");
  expect(field).toHaveFocus();
});

it("goes as another instance comes to be shown", () => {
  setInstanceState(instanceState("local"));
  render(<Page />);
  ask(screen.getByText("row text"));
  // Something else of it changed.
  act(() => setInstanceState({ ...instanceState("local"), revision: "next" }));
  expect(document.querySelector(".context-menu")).not.toBeNull();
  act(() => setInstanceState(instanceState("m1")));
  expect(document.querySelector(".context-menu")).toBeNull();
  setInstanceState(instanceState("local"));
});
