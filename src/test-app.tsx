import { fireEvent, render, screen } from "@testing-library/react";
import App from "./App";

/** Opens the window and goes on to the accounts, which most of what it tests is on. */
export function renderAccounts() {
  const view = render(<App />);
  fireEvent.click(screen.getByRole("button", { name: "账号" }));
  return view;
}
