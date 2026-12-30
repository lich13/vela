import { fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { expect } from "vitest";
import Usage from "./Usage";

/** The usage page on its requests, once it has read them and lists `rows`. */
export async function renderUsage(rows = 1) {
  const view = render(<Usage />);
  fireEvent.click(screen.getByRole("tab", { name: "请求" }));
  await waitFor(() => {
    expect(within(screen.getByRole("table")).getAllByRole("row")).toHaveLength(
      rows + 1,
    );
    expect(screen.getByRole("button", { name: "刷新用量" })).toBeEnabled();
  });
  return view;
}

/**
 * One line of what a request is charged for, in the details of it that are
 * shown: how much was used, at what rate, and what that comes to.
 */
export const charge = (name: string) =>
  [
    ...within(screen.getAllByRole("table", { name: "费用明细" })[0])
      .getByText(name, { selector: "th" })
      .closest("tr")!
      .querySelectorAll("td"),
  ].map((cell) => cell.textContent);

/** Opens the details of the request in one of the rows, the first being 1. */
export async function openDetail(row = 1) {
  await userEvent.click(
    within(screen.getByRole("table")).getAllByRole("row")[row],
  );
  return screen.findByRole("dialog", { name: "请求详情" });
}
