import { useState } from "react";
import type { EditRevision } from "./gateway-edit";

/** What the page itself wrote to the gateway, one step from a revision to the next at a time. */
function ownWrites() {
  const steps = new Map<string, string>();
  return {
    wrote(from: string, to: string) {
      if (from === to) return;
      // A revision come back to leads nowhere further.
      steps.delete(to);
      steps.set(from, to);
    },
    /** Where these steps left what stood at a revision. */
    follow(revision: EditRevision) {
      let at = revision;
      while (at !== null && steps.has(at)) at = steps.get(at)!;
      return at;
    },
  };
}

/**
 * Lets an edit under way be saved over what the page wrote since it was begun:
 * a provider queued beside an open form is no change made elsewhere. What
 * others change is still one.
 */
export const useOwnWrites = () => useState(ownWrites)[0];
