import { screen, waitFor, within } from "@testing-library/react";
import type userEvent from "@testing-library/user-event";
import { expect } from "vitest";

/** The `<details>` whose button reads or is labelled `name`. */
export const menuOf = (name: string) =>
  [...document.querySelectorAll("summary")].find(
    (button) =>
      (button.getAttribute("aria-label") ?? button.textContent) === name,
  )?.parentElement;

/** What the menu offers, in order; null where there is no such menu. */
export const menuItems = (name: string) => {
  const items = menuOf(name)?.querySelectorAll(".menu-popover button");
  return items ? [...items].map((item) => item.textContent) : null;
};

/** Opens the menu once it is there, and picks `item` of it. */
export async function pick(
  user: ReturnType<typeof userEvent.setup>,
  name: string,
  item: string,
) {
  await waitFor(() => expect(menuOf(name)).toBeTruthy());
  const menu = menuOf(name)!;
  await user.click(menu.querySelector("summary")!);
  await user.click(within(menu).getByRole("button", { name: item }));
}

/** Opens the dialog a provider is added to the gateway in by hand. */
export const addProvider = async (user: ReturnType<typeof userEvent.setup>) =>
  user.click(await screen.findByRole("button", { name: "添加" }));
