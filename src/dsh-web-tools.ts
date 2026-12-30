import { listOf, tr } from "./i18n";
import type { DshWebTools, DshWebToolState } from "./types";

/** What each tool says that does not go through the gateway: of the profiles named, where there are several. */
const notes = {
  search: {
    conflict: (names: string) =>
      names
        ? tr`${names} 已自行设置网络搜索地址，网络搜索请求不经网关`
        : tr`已自行设置网络搜索地址，网络搜索请求不经网关`,
    unsupported: (names: string) =>
      tr`${names || "DSH"} 的 web 插件配置无法读取，网络搜索请求不经网关`,
  },
  fetch: {
    conflict: (names: string) =>
      names
        ? tr`${names} 已自行设置网页抓取地址，网页抓取请求不经网关`
        : tr`已自行设置网页抓取地址，网页抓取请求不经网关`,
    unsupported: (names: string) =>
      tr`${names || "DSH"} 的 web 插件配置无法读取，网页抓取请求不经网关`,
  },
};

/**
 * What the gateway page says of DSH's search and fetch tools in the attached
 * profiles: only where a provider takes a tool and the profile still sends it
 * elsewhere. A tool sent to the gateway, or one nobody takes, says nothing.
 */
export function dshWebNotes(web: DshWebTools | null | undefined): string[] {
  if (!web) return [];
  return (["search", "fetch"] as const).flatMap((tool) => {
    const state: DshWebToolState = web[tool];
    if (state !== "conflict" && state !== "unsupported") return [];
    const names =
      web.profiles.length > 1
        ? web.profiles.filter((p) => p[tool] === state).map((p) => p.profile)
        : [];
    return [notes[tool][state](listOf(names))];
  });
}
