import { useState } from "react";
import { tr } from "./i18n";
import { errorOf } from "./types";
import type { PricingConfig, PricingView } from "./usage-types";

export type SavePrices = (
  config: PricingConfig,
  revision: string,
) => Promise<void>;

/** What a drawer is told of prices that are no longer the ones it opened on. */
export const changedElsewhere = {
  code: "CONFLICT",
  message: tr`价格已在别处修改，你的输入已保留；再次保存会写到最新的价格上`,
};

/**
 * The prices a drawer's changes are made to: the ones it opened on, so that
 * what was changed elsewhere since is refused instead of written over unseen.
 * Once `tell` has told of that, they are made to the prices as they are now.
 */
export function useBaseline(
  view: PricingView,
  fail: (message: string) => void,
) {
  const [opened] = useState(view);
  const [told, setTold] = useState(false);
  return {
    baseline: told ? view : opened,
    tell: (e: unknown) => {
      if (e === changedElsewhere) setTold(true);
      fail(errorOf(e).message);
    },
  };
}
