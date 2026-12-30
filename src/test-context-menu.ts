import { act, fireEvent } from "@testing-library/react";

const shown = () => [
  ...document.querySelectorAll<HTMLButtonElement>(".context-menu button"),
];

/** Asks for the menu of what is under the pointer; what it offers, in order. */
export function askMenu(on: Element) {
  act(() => void fireEvent.contextMenu(on));
  return shown().map((item) => item.textContent);
}

/** Picks an item of the menu that is open. */
export function pickItem(name: string) {
  const item = shown().find((item) => item.textContent === name);
  if (!item) throw new Error(`No ${name} among ${shown().map((i) => i.textContent)}`);
  act(() => void fireEvent.click(item));
}

/** Shuts the menu that is open, if one is, as a press elsewhere does. */
export const shutMenu = () =>
  act(() => void fireEvent.pointerDown(document.body));
