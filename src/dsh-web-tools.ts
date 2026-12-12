import type { DshWebTools, DshWebToolState } from "./types";

const tools = [
  ["search", "网络搜索"],
  ["fetch", "网页抓取"],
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
            .join("、")
        : "";
    notes.push(
      state === "conflict"
        ? `${names ? `${names} ` : ""}已自行设置${label}地址，${label}请求不经网关`
        : `${names || "DSH"} 的 web 插件配置无法读取，${label}请求不经网关`,
    );
  }
  return notes;
}
