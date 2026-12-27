import { render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
import GatewayProviderDialog from "./GatewayProviderDialog";
import { claudeGatewayDemo } from "./test-fixtures";
import type {
  ClientId,
  GrokProtocol,
  Provider,
  ProviderAbility,
  ProviderAbilityState,
} from "./types";

vi.mock("./bridge", async () => (await import("./test-bridge")).bridge);

const ALL: ProviderAbility[] = [
  "alpha_search",
  "hosted_search",
  "x_search",
  "images",
  "tool_search",
  "tool_fetch",
  "tool_ocr",
  "tool_asr",
  "tool_tts",
  "files",
  "embeddings",
  "cached_contents",
];
/** Every ability as an instance that tells of them shows it: `auto`, unless
 *  `states` says otherwise. */
const abilities = (
  states: Partial<Record<ProviderAbility, Partial<ProviderAbilityState>>> = {},
) =>
  Object.fromEntries(
    ALL.map((ability) => [
      ability,
      { mode: "auto", learnedUnsupportedUntil: null, ...states[ability] },
    ]),
  ) as Provider["abilities"];

const open = (
  clientId: ClientId,
  item: Partial<Provider> | null,
  protocol?: GrokProtocol,
) => {
  const save = vi.fn().mockResolvedValue(undefined);
  const dirty = vi.fn();
  render(
    <GatewayProviderDialog
      update={() => {}}
      notify={() => {}}
      clientId={clientId}
      connectionMode="bearer"
      dialog={{
        kind: "provider",
        tab: "uses",
        item: item
          ? { ...claudeGatewayDemo.providers[0], protocol, ...item }
          : undefined,
      }}
      revision="fixture-revision"
      close={() => {}}
      save={save}
      onDirtyChange={dirty}
    />,
  );
  return { save, dirty };
};
const section = () =>
  screen.queryByText("特殊接口")?.closest("details") ?? null;
const rows = () =>
  [...section()!.querySelectorAll(".provider-ability > span")].map(
    (row) => row.textContent,
  );

afterEach(() => vi.useRealTimers());

describe("special endpoints of a provider", () => {
  it.each([
    ["codex", undefined, ["alpha search", "内置搜索", "图片"]],
    ["claude", undefined, ["内置搜索"]],
    ["grok", "responses", ["内置搜索", "X 搜索"]],
    ["agy", undefined, ["内置搜索", "向量", "文件", "上下文缓存"]],
    ["dsh", undefined, ["搜索", "抓取", "OCR", "语音识别", "语音合成", "文件"]],
    ["pi", "messages", ["内置搜索"]],
  ] as const)(
    "lists what %s asks of a provider",
    (clientId, protocol, listed) => {
      open(clientId, { abilities: abilities() }, protocol);
      const block = section()!;
      expect(block).not.toHaveAttribute("open");
      expect(rows()).toEqual(listed);
      for (const name of listed) {
        const modes = within(block).getByRole("group", { name });
        expect(
          within(modes)
            .getAllByRole("button")
            .map((button) => [
              button.textContent,
              button.getAttribute("aria-pressed"),
            ]),
        ).toEqual([
          ["自动", "true"],
          ["支持", "false"],
          ["不支持", "false"],
        ]);
      }
    },
  );

  it("is not shown where the instance tells nothing of abilities", () => {
    open("codex", {});
    expect(section()).toBeNull();
  });

  it("is not shown for a new provider", () => {
    open("codex", null);
    expect(section()).toBeNull();
  });

  it("is not shown for a pi node on Chat Completions", () => {
    open("pi", { abilities: abilities() }, "chat_completions");
    expect(section()).toBeNull();
  });

  it("saves each mode with those not listed as they were", async () => {
    const user = userEvent.setup();
    const { save, dirty } = open("codex", {
      abilities: abilities({ files: { mode: "off" }, images: { mode: "on" } }),
    });
    expect(dirty).toHaveBeenLastCalledWith(false);
    const block = section()!;
    await user.click(within(block).getByText("特殊接口"));
    await user.click(
      within(
        within(block).getByRole("group", { name: "alpha search" }),
      ).getByRole("button", { name: "支持" }),
    );
    await user.click(
      within(within(block).getByRole("group", { name: "图片" })).getByRole(
        "button",
        {
          name: "自动",
        },
      ),
    );
    await user.click(
      within(within(block).getByRole("group", { name: "内置搜索" })).getByRole(
        "button",
        { name: "不支持" },
      ),
    );
    expect(dirty).toHaveBeenLastCalledWith(true);
    await user.click(screen.getByRole("button", { name: "保存" }));
    expect(save).toHaveBeenCalledWith(
      expect.objectContaining({
        op: "saveProvider",
        abilities: { alpha_search: "on", hosted_search: "off", files: "off" },
      }),
      "fixture-revision",
    );
  });

  it("sends nothing of abilities to an instance that tells nothing of them", async () => {
    const user = userEvent.setup();
    const { save } = open("dsh", {});
    await user.click(screen.getByRole("button", { name: "保存" }));
    expect(save.mock.calls[0][0]).not.toHaveProperty("abilities");
  });

  it("tells until when an automatic provider is taken not to serve an ability", async () => {
    const user = userEvent.setup();
    const until = new Date(2099, 0, 2, 9, 5).getTime();
    open(
      "grok",
      {
        abilities: abilities({
          x_search: { learnedUnsupportedUntil: until },
          // Past: it is tried again already.
          hosted_search: { learnedUnsupportedUntil: 1 },
        }),
      },
      "responses",
    );
    const block = section()!;
    expect(within(block).getAllByText(/自动检测/)).toHaveLength(1);
    expect(
      within(block).getByText("自动检测：不支持，09:05 后重试"),
    ).toBeInTheDocument();
    await user.click(within(block).getByText("特殊接口"));
    await user.click(
      within(within(block).getByRole("group", { name: "X 搜索" })).getByRole(
        "button",
        {
          name: "支持",
        },
      ),
    );
    expect(within(block).queryByText(/自动检测/)).toBeNull();
  });
});
