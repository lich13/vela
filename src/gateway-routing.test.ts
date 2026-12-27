import { describe, expect, it } from "vitest";
import { idleTakeover, providerUses } from "./gateway-routing";
import { gatewayDemo } from "./test-fixtures";
import type { Provider } from "./types";

const provider = (patch: Partial<Provider>): Provider => ({
  ...gatewayDemo.providers[0],
  id: "p",
  queued: true,
  specialOnly: false,
  takeCompaction: false,
  takeAuxiliary: false,
  takeWebSearch: false,
  takeWebFetch: false,
  takeNewThreads: false,
  handoffAfterCompaction: false,
  ...patch,
});
const auto = { mode: "auto", selected: null } as const;
const manual = (selected: string | null) =>
  ({ mode: "manual", selected }) as const;

describe("a takeover that is sent nothing", () => {
  const unqueued = "未入队，接管未生效";
  const unchosen = "手动模式未选择，接管未生效";
  // As `Store::takers` and `Store::routes_to` have it.
  it.each([
    ["auto, in the queue", { queued: true }, auto, ""],
    ["auto, out of the queue", { queued: false }, auto, unqueued],
    // Manual goes by the choice alone: the queue has no say.
    ["manual, chosen", { queued: true }, manual("p"), ""],
    ["manual, chosen out of the queue", { queued: false }, manual("p"), ""],
    ["manual, another chosen", { queued: true }, manual("q"), unchosen],
    ["manual, none chosen", { queued: false }, manual(null), unchosen],
    // One kept for what it takes over goes by the queue in both.
    ["auto, kept, in", { specialOnly: true, queued: true }, auto, ""],
    ["auto, kept, out", { specialOnly: true, queued: false }, auto, unqueued],
    ["manual, kept, in", { specialOnly: true, queued: true }, manual("q"), ""],
    [
      "manual, kept, out",
      { specialOnly: true, queued: false },
      manual("q"),
      unqueued,
    ],
  ] as const)("is told of where it is: %s", (_, patch, routing, reason) => {
    expect(
      idleTakeover("codex", provider({ takeCompaction: true, ...patch }), routing),
    ).toBe(reason);
  });

  it("is told of only where the client hands over what is ticked", () => {
    const out = { queued: false };
    expect(idleTakeover("codex", provider(out), auto)).toBe("");
    // A compaction ticked at a client that hands none over is no takeover.
    expect(
      idleTakeover("grok", provider({ ...out, takeCompaction: true }), auto),
    ).toBe("");
    const search = { ...out, takeWebSearch: true };
    expect(
      idleTakeover("grok", provider({ ...search, protocol: "messages" }), auto),
    ).toBe("");
    expect(
      idleTakeover("grok", provider({ ...search, protocol: "responses" }), auto),
    ).toBe(unqueued);
    expect(idleTakeover("pi", provider(search), auto)).toBe("");
    const fetch = { ...out, takeWebFetch: true };
    expect(idleTakeover("dsh", provider(fetch), auto)).toBe(unqueued);
    expect(idleTakeover("codex", provider(fetch), auto)).toBe("");
  });
});

describe("what a provider is used for", () => {
  it("lists the conversations it takes, then what it takes over", () => {
    const all = {
      takeCompaction: true,
      takeAuxiliary: true,
      takeWebSearch: true,
      takeWebFetch: true,
    };
    expect(providerUses("codex", provider(all), auto)).toEqual([
      "对话",
      "压缩",
      "辅助",
      "搜索",
    ]);
    expect(
      providerUses("claude", provider({ ...all, specialOnly: true }), auto),
    ).toEqual(["压缩", "辅助", "搜索"]);
    expect(providerUses("dsh", provider(all), auto)).toEqual([
      "对话",
      "搜索",
      "抓取",
    ]);
    expect(providerUses("agy", provider(all), auto)).toEqual(["对话", "搜索"]);
    expect(providerUses("pi", provider(all), auto)).toEqual(["对话"]);
  });

  it("names the conversations a queued provider is kept to, which manual mode does not go by", () => {
    const both = { takeNewThreads: true, handoffAfterCompaction: true };
    const uses = (patch: Partial<Provider>, routing: typeof auto | ReturnType<typeof manual> = auto) =>
      providerUses("codex", provider(patch), routing);
    expect(uses({ takeNewThreads: true })).toEqual(["新对话"]);
    expect(uses({ handoffAfterCompaction: true })).toEqual(["压缩后的对话"]);
    expect(uses(both)).toEqual(["新对话与压缩后的对话"]);
    expect(uses(both, manual("p"))).toEqual(["对话"]);
  });
});
