import { tr } from "./i18n";
import type { DshWebTools, DshWebToolState } from "./types";

const tools = [
  ["search", tr`网络搜索`],
  ["fetch", tr`网页抓取`],
] as const;

/**
 * What the gateway page says of DSH's search and fetch tools in the attached
 * profiles: only where a provider takes a tool and the profile still sends it
 * elsewhere. A tool sent to the gateway, or one nobody takes, says nothing.
 */
export function dshWebNotes(web: DshWebTools | null | undefined): string[] {
  if (!web) return [];
  const notes: string[] = [];
  for (const [key, label] of tools) {
    const state: DshWebToolState = web[key];
    if (state !== "conflict" && state !== "unsupported") continue;
    const names =
      web.profiles.length > 1
        ? web.profiles
            .filter((p) => p[key] === state)
            .map((p) => p.profile)
            .join(tr`、`)
        : "";
    notes.push(
      state === "conflict"
        ? tr`${names ? `${names} ` : ""}已自行设置${label}地址，${label}请求不经网关`
        : tr`${names || "DSH"} 的 web 插件配置无法读取，${label}请求不经网关`,
    );
  }
  return notes;
}
