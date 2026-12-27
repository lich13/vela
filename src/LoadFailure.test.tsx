import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { expect, it, vi } from "vitest";
import LoadFailure from "./LoadFailure";

it("says why the page could not be read and reads it again on request", async () => {
  const retry = vi.fn();
  render(<LoadFailure message="实例连接已断开" retry={retry} />);
  expect(screen.getByRole("alert")).toHaveTextContent("实例连接已断开");
  await userEvent.click(screen.getByRole("button", { name: "重试" }));
  expect(retry).toHaveBeenCalledOnce();
});
