import { useCallback, useEffect, useRef, useState } from "react";

/** How long a failed action's error stays on screen. */
export const ERROR_SHOWN_FOR_MS = 8000;

/**
 * Holds the error of a one-off action. Each non-empty value is shown for
 * `ERROR_SHOWN_FOR_MS` and then cleared; setting it again, even to the same
 * message, starts the time over. Errors that describe a lasting condition
 * should not use this: they stay until the condition is gone.
 */
export function useTransientError(): readonly [string, (value: string) => void];
export function useTransientError<T>(empty: T): readonly [T, (value: T) => void];
export function useTransientError<T>(empty: T = "" as T) {
  const [value, setValue] = useState<T>(empty);
  const timer = useRef<ReturnType<typeof setTimeout>>(undefined);
  const emptyRef = useRef(empty);
  useEffect(() => () => clearTimeout(timer.current), []);
  const set = useCallback((next: T) => {
    clearTimeout(timer.current);
    timer.current = undefined;
    setValue(next);
    if (next)
      timer.current = setTimeout(
        () => setValue(emptyRef.current),
        ERROR_SHOWN_FOR_MS,
      );
  }, []);
  return [value, set] as const;
}
