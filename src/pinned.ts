import { tr } from "./i18n";
import { useMemo } from "react";
import { command } from "./bridge";
import { currentShowing, useInstance } from "./instance";

/**
 * `command` for something that takes more than one step: it asks the instance
 * on screen now, and refuses once another one has come to be shown. That can
 * happen between two steps, from the quick panel too, and what was begun on
 * one instance, a token included, is not to be written to the other. The same
 * server back after it was lost is still the one it was begun on.
 */
export function pinned(): typeof command {
  const begun = currentShowing();
  return async (name, ...params) => {
    if (currentShowing() !== begun)
      throw { code: "CONFLICT", message: tr`已切换实例，操作没有完成` };
    return command(name, ...params);
  };
}

/** `pinned` to the instance the component is shown of. */
export function useCommand(): typeof command {
  const { switches } = useInstance();
  return useMemo(pinned, [switches]);
}
