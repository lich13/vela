import { tr } from "./i18n";
import { useCallback, useEffect, useRef, useState } from "react";

/** Puts a text on the clipboard; rejects with what is said where it cannot. */
export const copyText = (text: string): Promise<void> =>
  navigator.clipboard.writeText(text).catch(() => {
    throw { code: "CLIPBOARD", message: tr`无法写入剪贴板` };
  });

/** What was last copied, for the two seconds a button says so. */
export function useCopied() {
  const [copied, setCopied] = useState<string | null>(null);
  const timer = useRef<ReturnType<typeof setTimeout>>(undefined);
  const shown = useRef(true);
  useEffect(() => {
    shown.current = true;
    return () => {
      shown.current = false;
      clearTimeout(timer.current);
    };
  }, []);
  /** `as` tells it from another text that reads the same. */
  const copy = useCallback(async (text: string, as = text) => {
    await copyText(text);
    if (!shown.current) return;
    clearTimeout(timer.current);
    setCopied(as);
    timer.current = setTimeout(() => setCopied(null), 2000);
  }, []);
  return { copied, copy };
}
