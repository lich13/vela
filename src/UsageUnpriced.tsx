import { tr } from "./i18n";
import { createContext, useContext } from "react";
import { dollars } from "./usage-format";
import { allUnpriced } from "./usage-types";

/**
 * Goes to the prices that are missing, or to the price of one model. The usage
 * page gives it to all that is on it.
 */
export const OpenPrices = createContext<((model?: string) => void) | null>(
  null,
);

/** Stands where a cost would, and leads to what there is to price it by. */
export function Unpriced({ model, why }: { model?: string; why?: string }) {
  const open = useContext(OpenPrices);
  if (!open)
    return (
      <span className="muted" title={why}>
        {tr`未定价`}
      </span>
    );
  return (
    <button
      type="button"
      className="text-button"
      title={why ?? tr`打开定价`}
      // The row it may be in is opened by the same press and the same key.
      onClick={(e) => {
        e.stopPropagation();
        open(model);
      }}
      onKeyDown={(e) => {
        if (e.key === "Enter") e.stopPropagation();
      }}
    >
      {tr`未定价`}
    </button>
  );
}

/** What requests cost, unless nothing is known to price any of them by. */
export const Cost = ({
  usd,
  unpriced = 0,
  requests,
}: {
  usd: string;
  unpriced?: number;
  requests: number;
}) =>
  allUnpriced(usd, unpriced, requests) ? <Unpriced /> : <>{dollars(usd)}</>;
