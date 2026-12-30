import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { useState } from "react";
import { beforeEach, expect, it, vi } from "vitest";
import { hasDrafts } from "./drafts";
import NameInput, { renamedBy } from "./NameInput";

const save = vi.fn<(name: string) => Promise<unknown>>();
beforeEach(() => {
  save.mockReset();
  save.mockResolvedValue(undefined);
});

function Row() {
  const [editing, setEditing] = useState(false);
  return (
    <>
      {editing ? (
        <NameInput
          value="old"
          label="名称"
          maxLength={120}
          save={save}
          done={() => setEditing(false)}
        />
      ) : (
        <button {...renamedBy(() => setEditing(true))}>old</button>
      )}
      <button>elsewhere</button>
    </>
  );
}
const open = async () => {
  const user = userEvent.setup();
  render(<Row />);
  await user.dblClick(screen.getByText("old"));
  return { user, input: screen.getByLabelText<HTMLInputElement>("名称") };
};
const closed = () =>
  waitFor(() => expect(screen.queryByLabelText("名称")).toBeNull());

it("opens on a double click with all of the name selected, and saves on Enter", async () => {
  const { user, input } = await open();
  expect(input).toHaveFocus();
  expect([input.selectionStart, input.selectionEnd]).toEqual([0, 3]);
  await user.keyboard("  new  {Enter}");
  expect(save).toHaveBeenCalledExactlyOnceWith("new");
  await closed();
});

it("opens on F2, and saves as it is left", async () => {
  const user = userEvent.setup();
  render(<Row />);
  screen.getByText("old").focus();
  await user.keyboard("{F2}");
  await user.keyboard("new");
  await user.click(screen.getByText("elsewhere"));
  expect(save).toHaveBeenCalledExactlyOnceWith("new");
  await closed();
});

it.each([
  ["Escape", "new{Escape}"],
  ["an empty name", "{Backspace}{Enter}"],
  ["the same name", "old{Enter}"],
])("writes nothing on %s", async (_, keys) => {
  const { user } = await open();
  await user.keyboard(keys);
  await closed();
  expect(save).not.toHaveBeenCalled();
});

it("leaves Enter to a word being composed", async () => {
  const { input } = await open();
  fireEvent.change(input, { target: { value: "新" } });
  fireEvent.keyDown(input, { key: "Enter", keyCode: 229 });
  expect(save).not.toHaveBeenCalled();
});

it("stays with why it was refused, and is dropped where that is left as it is", async () => {
  save.mockRejectedValue({ code: "NAME", message: "名称已被使用" });
  const { user, input } = await open();
  await user.keyboard("taken{Enter}");
  expect(await screen.findByRole("alert")).toHaveTextContent("名称已被使用");
  expect(input).toHaveValue("taken");
  expect(input).toHaveFocus();
  await user.click(screen.getByText("elsewhere"));
  await closed();
  expect(save).toHaveBeenCalledOnce();
});

it("writes nothing over a name given elsewhere while it was open and left as it was", async () => {
  const done = vi.fn();
  const field = (value: string) => (
    <NameInput value={value} label="名称" maxLength={120} save={save} done={done} />
  );
  const { rerender } = render(field("old"));
  rerender(field("theirs"));
  fireEvent.blur(screen.getByLabelText("名称"));
  await waitFor(() => expect(done).toHaveBeenCalledOnce());
  expect(save).not.toHaveBeenCalled();
});

it("is an edit of the page from the first key until it is saved", async () => {
  let saved!: () => void;
  save.mockReturnValue(
    new Promise<void>((done) => {
      saved = done;
    }),
  );
  const { user } = await open();
  expect(hasDrafts()).toBe(false);
  await user.keyboard("new");
  expect(hasDrafts()).toBe(true);
  // On its way there is nothing left to ask about.
  await user.keyboard("{Enter}");
  expect(hasDrafts()).toBe(false);
  saved();
  await closed();
});
