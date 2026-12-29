import { fireEvent, render, screen } from "@testing-library/react";
import { expect, it, vi } from "vitest";
import UsageSearch from "./UsageSearch";

it("searches for a word once the input method has composed it", () => {
  const onSearch = vi.fn();
  render(<UsageSearch label="搜索" onSearch={onSearch} />);
  const input = screen.getByRole("searchbox", { name: "搜索" });

  fireEvent.compositionStart(input);
  fireEvent.change(input, { target: { value: "bei" } });
  expect(input).toHaveValue("bei");
  expect(onSearch).not.toHaveBeenCalled();

  fireEvent.change(input, { target: { value: "备用" } });
  fireEvent.compositionEnd(input);
  expect(onSearch.mock.calls).toEqual([["备用"]]);

  fireEvent.change(input, { target: { value: "" } });
  expect(onSearch).toHaveBeenLastCalledWith("");
});
