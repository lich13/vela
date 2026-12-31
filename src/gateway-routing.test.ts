import { describe, expect, it } from "vitest";
import { idleTakeover, providerUses, unrouted } from "./gateway-routing";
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
  const kept = (patch: Partial<Provider>) =>
    provider({ specialOnly: true, queued: false, ...patch });

  it("is told of a provider kept for it alone, and of no other", () => {
    const takes = { takeCompaction: true };
    expect(idleTakeover("codex", kept(takes))).toBe(unqueued);
    expect(idleTakeover("codex", kept({ ...takes, queued: true }))).toBe("");
    // One that takes conversations as well is simply not in use.
    expect(
      idleTakeover("codex", kept({ ...takes, specialOnly: false })),
    ).toBe("");
  });

  it("is told of only where the client hands over what is ticked", () => {
    expect(idleTakeover("codex", kept({}))).toBe("");
    // A compaction ticked at a client that hands none over is no takeover.
    expect(idleTakeover("grok", kept({ takeCompaction: true }))).toBe("");
    const search = { takeWebSearch: true };
    expect(
      idleTakeover("grok", kept({ ...search, protocol: "messages" })),
    ).toBe("");
    expect(
      idleTakeover("grok", kept({ ...search, protocol: "responses" })),
    ).toBe(unqueued);
    expect(idleTakeover("pi", kept(search))).toBe("");
    const fetch = { takeWebFetch: true };
    expect(idleTakeover("dsh", kept(fetch))).toBe(unqueued);
    expect(idleTakeover("codex", kept(fetch))).toBe("");
  });
});

describe("a gateway with nowhere to send a conversation", () => {
  const gateway = (patch: Partial<Parameters<typeof unrouted>[0]>) =>
    unrouted({
      running: true,
      piOnly: false,
      mode: "auto",
      selected: null,
      providers: [provider({})],
      ...patch,
    });
  it.each([
    ["one in the queue", {}, ""],
    ["none in the queue", { providers: [provider({ queued: false })] }, "队列为空"],
    [
      "one in the queue for what it takes over alone",
      { providers: [provider({ specialOnly: true })] },
      "队列为空",
    ],
    ["one chosen", manual("p"), ""],
    // The queue has no say in manual mode.
    ["none chosen", manual(null), "未选择供应商"],
    ["one chosen that is no more", manual("gone"), "未选择供应商"],
    ["no provider", { providers: [] }, "没有供应商"],
    [
      "run for pi alone",
      { running: false, piOnly: true, ...manual(null) },
      "未选择供应商",
    ],
    ["not running", { running: false, providers: [] }, ""],
  ])("says so: %s", (_, patch, text) => {
    expect(gateway(patch)).toBe(text);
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
