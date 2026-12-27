import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { expect } from "vitest";
import Usage from "./Usage";

/** The usage page once it has read everything and lists `rows` requests. */
export async function renderUsage(rows = 1) {
  const view = render(<Usage />);
  await waitFor(() => {
    expect(within(screen.getByRole("table")).getAllByRole("row")).toHaveLength(
      rows + 1,
    );
    expect(screen.getByRole("button", { name: "刷新用量" })).toBeEnabled();
  });
  return view;
}

/** Opens the details of the request in one of the rows, the first being 1. */
export async function openDetail(row = 1) {
  await userEvent.click(
    within(screen.getByRole("table")).getAllByRole("row")[row],
  );
  return screen.findByRole("dialog", { name: "请求详情" });
}
