import { useEffect, useState } from "react";
import { useInstance } from "./instance";
import { useCommand } from "./pinned";
import { errorOf } from "./types";
import type { RepricePreview, RepriceScope } from "./usage-types";

/**
 * What history would come to within `scope`, asked a moment after that was
 * last changed. The answer before it stays until the next one is there.
 */
export function useTrial(scope: RepriceScope | null) {
  const { supports } = useInstance();
  const command = useCommand();
  const asked =
    scope && supports("preview_reprice") ? JSON.stringify(scope) : "";
  const [answer, setAnswer] = useState<{
    asked: string;
    value?: RepricePreview;
    error?: string;
  } | null>(null);
  useEffect(() => {
    if (!asked) return;
    let dropped = false;
    const timer = setTimeout(() => {
      command("preview_reprice", { scope: JSON.parse(asked) }).then(
        (value) => {
          if (!dropped) setAnswer({ asked, value });
        },
        (e) => {
          if (!dropped) setAnswer({ asked, error: errorOf(e).message });
        },
      );
    }, 400);
    return () => {
      dropped = true;
      clearTimeout(timer);
    };
  }, [asked, command]);
  return asked && answer ? { ...answer, stale: answer.asked !== asked } : null;
}
