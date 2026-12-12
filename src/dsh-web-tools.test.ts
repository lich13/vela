import { describe, expect, it } from "vitest";
import { dshWebNotes } from "./dsh-web-tools";

describe("dshWebNotes", () => {
  it("says nothing while no profile is attached or every tool is as it should be", () => {
    expect(dshWebNotes(null)).toEqual([]);
    expect(dshWebNotes(undefined)).toEqual([]);
    expect(
      dshWebNotes({
        search: "managed",
        fetch: "idle",
        profiles: [{ profile: "default", search: "managed", fetch: "idle" }],
      }),
    ).toEqual([]);
  });

  it("tells a tool the user set up themselves, and one whose plugin cannot be read", () => {
    expect(
      dshWebNotes({
        search: "conflict",
        fetch: "unsupported",
        profiles: [
          { profile: "default", search: "conflict", fetch: "unsupported" },
        ],
      }),
    ).toEqual([
      "已自行设置网络搜索地址，网络搜索请求不经网关",
      "DSH 的 web 插件配置无法读取，网页抓取请求不经网关",
    ]);
  });

  it("names the profiles when several are attached", () => {
    expect(
      dshWebNotes({
        search: "conflict",
        fetch: "unsupported",
        profiles: [
          { profile: "work", search: "conflict", fetch: "managed" },
          { profile: "home", search: "managed", fetch: "unsupported" },
        ],
      }),
    ).toEqual([
      "work 已自行设置网络搜索地址，网络搜索请求不经网关",
      "home 的 web 插件配置无法读取，网页抓取请求不经网关",
    ]);
  });
});
