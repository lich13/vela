import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { expect, it, vi } from "vitest";
import { setInstanceState } from "./instance";
import LoadFailure from "./LoadFailure";
import { instanceState } from "./test-fixtures";

it("says why the page could not be read and reads it again on request", async () => {
  const retry = vi.fn();
  render(<LoadFailure message="实例连接已断开" retry={retry} />);
  expect(screen.getByRole("alert")).toHaveTextContent("实例连接已断开");
  await userEvent.click(screen.getByRole("button", { name: "重试" }));
  expect(retry).toHaveBeenCalledOnce();
});

it("leaves it to the window to say why while the server shown does not answer", () => {
  const { connection, ...server } = instanceState("m1");
  setInstanceState({
    ...server,
    connection: { ...connection, status: "offline", error: "连接已断开" },
  });
  try {
    render(<LoadFailure message="连接已断开" retry={() => {}} />);
    expect(screen.getByText("重新连上后会自动读取")).toBeInTheDocument();
    expect(screen.queryByText("连接已断开")).not.toBeInTheDocument();
    expect(screen.queryByRole("button")).not.toBeInTheDocument();
  } finally {
    setInstanceState(instanceState());
  }
});
