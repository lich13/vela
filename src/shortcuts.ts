import { useEffect, useEffectEvent } from "react";
import { refreshPage } from "./page-refresh";

const mac = navigator.userAgent.includes("Macintosh");

/** How a shortcut is written where it is told of. */
export const shortcut = (key: string) => (mac ? `⌘${key}` : `Ctrl+${key}`);

/** The search field of the page shown, where it has one. */
const search = () =>
  document.querySelector<HTMLInputElement>("main .search input:not(:disabled)");

/**
 * The window's shortcuts: ⌘1 to ⌘6 for its pages, ⌘, for the settings, ⌘F for
 * the page's search field, ⌘R to read the page again and ⌘K to go anywhere.
 * With Ctrl off macOS. They come last: an editor that takes the key keeps it,
 * and nothing happens behind an open dialog or while a word is being composed.
 */
export function useShortcuts({
  page,
  settings,
  jump,
}: {
  /** Shows the page of this number, counted from one; false where there is none. */
  page: (number: number) => boolean;
  settings: () => void;
  jump: () => void;
}) {
  const pressed = useEffectEvent((e: KeyboardEvent) => {
    const held =
      (mac ? e.metaKey && !e.ctrlKey : e.ctrlKey && !e.metaKey) && !e.altKey;
    const key = e.key.toLowerCase();
    const again = (held && key === "r") || (!mac && key === "f5");
    const taken = e.defaultPrevented;
    // The webview would load the window anew, and drop whatever it holds;
    // macOS hands on what nobody took, and its menu has the settings' key.
    if (again || (held && key === ",")) e.preventDefault();
    if (
      taken ||
      e.repeat ||
      e.isComposing ||
      e.keyCode === 229 ||
      document.querySelector("dialog[open]")
    )
      return;
    if (again) return refreshPage();
    if (!held || e.shiftKey) return;
    if (key === "k") jump();
    else if (key === ",") settings();
    else if (key === "f") {
      const field = search();
      if (!field) return;
      field.focus();
      field.select();
    } else if (!/^[1-9]$/.test(key) || !page(Number(key))) return;
    e.preventDefault();
  });
  useEffect(() => {
    const listener = (e: KeyboardEvent) => pressed(e);
    window.addEventListener("keydown", listener);
    return () => window.removeEventListener("keydown", listener);
  }, []);
}
