import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import type { ComponentProps } from "react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { GatewaySettings, GatewayState, ViewState } from "./types";

import { calls, mock } from "./test-bridge";
vi.mock("./bridge", async () => (await import("./test-bridge")).unfrozenBridge);

import { hasDrafts } from "./drafts";
import Gateway from "./Gateway";
import GatewayAdvanced from "./GatewayAdvanced";
import { useOwnWrites } from "./own-writes";
import QuotaRefreshSettings from "./QuotaRefreshSettings";
import { claudeGatewayDemo, gatewayDemo } from "./test-fixtures";
import { openSettings } from "./test-provider";

/** As the page shows it: saved over what it wrote itself since. */
function Advanced(
  props: Omit<ComponentProps<typeof GatewayAdvanced>, "wrote">,
) {
  const own = useOwnWrites();
  return (
    <GatewayAdvanced
      {...props}
      wrote={own.wrote}
      save={(settings, revision) => props.save(settings, own.follow(revision))}
    />
  );
}

let codexState: GatewayState;
let claudeState: GatewayState;

beforeEach(() => {
  localStorage.clear();
  codexState = structuredClone(gatewayDemo);
  claudeState = structuredClone(claudeGatewayDemo);
  mock.command.mockReset();
  mock.listeners.clear();
  mock.command.mockImplementation(
    async (name: string, args: Record<string, unknown> = {}) => {
      if (name === "get_gateway") {
        return structuredClone(
          args.clientId === "claude" ? claudeState : codexState,
        );
      }
      if (name === "update_gateway") {
        const edit = args.edit as { op?: string; settings?: GatewaySettings };
        if (edit.op === "settings" && edit.settings) {
          if (args.clientId === "claude") {
            claudeState = {
              ...claudeState,
              settings: edit.settings,
              revision: "saved-claude",
            };
            return structuredClone(claudeState);
          }
          codexState = {
            ...codexState,
            settings: edit.settings,
            revision: "saved-codex",
          };
          return structuredClone(codexState);
        }
      }
      return undefined;
    },
  );
});

describe("gateway advanced settings", () => {
  it("keeps both sections in one draft and retries a conflict without losing edits", async () => {
    const user = userEvent.setup();
    const save = vi
      .fn()
      .mockRejectedValueOnce(new Error("版本冲突"))
      .mockResolvedValueOnce(undefined);
    const props = {
      clientId: "codex" as const,
      settings: codexState.settings,
      listener: codexState.listener,
      revision: "original",
      busy: false,
      save,
    };
    const { rerender } = render(<Advanced {...props} />);
    const cooldown = screen.getByRole("spinbutton", {
      name: "额度／认证冷却 / 秒",
    });
    expect(cooldown).toHaveValue(300);
    await user.clear(cooldown);
    await user.type(cooldown, "420");
    const queue = screen.getByRole("spinbutton", { name: "排队等待 / 秒" });
    await user.clear(queue);
    await user.type(queue, "70");
    rerender(
      <Advanced
        {...props}
        settings={{ ...props.settings, queueSeconds: 999 }}
        revision="external"
      />,
    );
    await user.click(screen.getByRole("button", { name: "保存" }));
    expect(await screen.findByRole("alert")).toHaveTextContent("版本冲突");
    expect(save).toHaveBeenLastCalledWith(
      expect.objectContaining({
        hardFailureCooldownSeconds: 420,
        queueSeconds: 70,
      }),
      "original",
    );
    expect(screen.getByLabelText("额度／认证冷却 / 秒")).toHaveValue(420);
    expect(screen.getByLabelText("排队等待 / 秒")).toHaveValue(70);
    await user.click(screen.getByRole("button", { name: "重试" }));
    await waitFor(() =>
      expect(save).toHaveBeenLastCalledWith(
        expect.objectContaining({
          hardFailureCooldownSeconds: 420,
          queueSeconds: 70,
        }),
        null,
      ),
    );
  });

  it("offers to save only while something is changed, and still to retry once a save failed", async () => {
    const user = userEvent.setup();
    const save = vi
      .fn()
      .mockRejectedValueOnce(new Error("版本冲突"))
      .mockResolvedValueOnce(undefined);
    render(
      <Advanced
        clientId="codex"
        settings={codexState.settings}
        listener={codexState.listener}
        revision="clean-rev"
        busy={false}
        save={save}
      />,
    );
    const offered = (name = "保存") =>
      screen.queryByRole("button", { name });
    const cooldown = screen.getByRole("spinbutton", {
      name: "额度／认证冷却 / 秒",
    });
    expect(offered()).toBeNull();
    await user.clear(cooldown);
    await user.type(cooldown, "420");
    expect(hasDrafts()).toBe(true);
    expect(offered()).toBeInTheDocument();
    await user.clear(cooldown);
    await user.type(cooldown, "300");
    expect(hasDrafts()).toBe(false);
    expect(offered()).toBeNull();

    await user.clear(cooldown);
    await user.type(cooldown, "420");
    await user.click(offered()!);
    expect(await screen.findByRole("alert")).toHaveTextContent("版本冲突");
    expect(save).toHaveBeenLastCalledWith(
      { ...codexState.settings, hardFailureCooldownSeconds: 420 },
      "clean-rev",
    );
    // Put back as it was, the failed save is not forgotten.
    await user.clear(cooldown);
    await user.type(cooldown, "300");
    expect(hasDrafts()).toBe(true);
    await user.click(offered("重试")!);
    await waitFor(() =>
      expect(save).toHaveBeenLastCalledWith(codexState.settings, null),
    );
    expect(hasDrafts()).toBe(false);
    expect(offered("重试")).toBeNull();
  });

  it("offers the save in the section it was edited in, for the one draft of both", async () => {
    const user = userEvent.setup();
    const save = vi.fn().mockResolvedValue(undefined);
    render(
      <Advanced
        clientId="codex"
        settings={codexState.settings}
        listener={{ ...codexState.listener, runningClients: [] }}
        revision="clean-rev"
        busy={false}
        save={save}
      />,
    );
    const policy = within(screen.getByRole("region", { name: "故障策略" })),
      basic = within(screen.getByRole("region", { name: "高级设置" }));
    const type = async (name: string, value: string) => {
      const field = screen.getByRole("spinbutton", { name });
      await user.clear(field);
      await user.type(field, value);
    };
    await type("共享本地端口", "15723");
    expect(basic.getByRole("button", { name: "保存" })).toBeInTheDocument();
    expect(policy.queryByRole("button", { name: "保存" })).toBeNull();
    await type("首字节 / 秒", "45");
    await user.click(policy.getByRole("button", { name: "保存" }));
    await waitFor(() =>
      expect(save).toHaveBeenCalledWith(
        { ...codexState.settings, port: 15723, firstByteSeconds: 45 },
        "clean-rev",
      ),
    );
  });

  it("shows how long a client is kept waiting at once, and the rest folded", () => {
    render(
      <Advanced
        clientId="codex"
        settings={codexState.settings}
        listener={codexState.listener}
        revision="clean-rev"
        busy={false}
        save={async () => {}}
      />,
    );
    const all = screen.getByText("全部参数").closest("details")!;
    const open = screen
      .getByRole("region", { name: "故障策略" })
      .querySelectorAll<HTMLInputElement>("input");
    expect(
      [...open]
        .filter((input) => !all.contains(input))
        .map((input) => input.getAttribute("aria-label")),
    ).toEqual([
      "首字节 / 秒",
      "排队与重试等待 / 秒",
      "最大重试次数",
      "熔断等待 / 秒",
      "断网探测与暂存",
      "探测次数",
      "断网时静默 / 秒",
    ]);
    expect(within(all).getByText("自定义规则")).toBeInTheDocument();
    expect(
      within(all).getByRole("spinbutton", { name: "流静默 / 秒" }),
    ).toBeInTheDocument();
  });

  it("saves parameters edited before its own rule changes without a conflict", async () => {
    const user = userEvent.setup();
    const save = vi.fn().mockResolvedValue(undefined);
    const rule = {
      id: "fixture-rule",
      matchKind: "code" as const,
      value: "fixture_code",
      category: "capacity",
    };
    const props = {
      clientId: "codex" as const,
      settings: { ...codexState.settings, customFailureRules: [rule] },
      listener: codexState.listener,
      revision: "original",
      busy: false,
      save,
    };
    // Each rule write moves the gateway on by one revision.
    const next: Record<string, string> = {
      original: "after-delete",
      "after-delete": "after-add",
    };
    let revision = "original";
    mock.command.mockImplementation(
      async (name: string, args: Record<string, unknown> = {}) => {
        if (name === "update_gateway") {
          if (args.expectedRevision !== revision) throw new Error("版本冲突");
          revision = next[revision];
        }
        return { ...codexState, revision };
      },
    );
    const { rerender } = render(<Advanced {...props} />);
    const cooldown = screen.getByRole("spinbutton", {
      name: "额度／认证冷却 / 秒",
    });
    await user.clear(cooldown);
    await user.type(cooldown, "420");

    await user.click(screen.getByRole("button", { name: "删除 fixture_code" }));
    await waitFor(() => expect(revision).toBe("after-delete"));
    rerender(
      <Advanced
        {...props}
        settings={codexState.settings}
        revision="after-delete"
      />,
    );
    await user.click(screen.getByRole("button", { name: "添加匹配条件" }));
    await user.type(screen.getByLabelText("错误码"), "fixture_added");
    await user.selectOptions(screen.getByLabelText("错误类别"), "capacity");
    await user.click(await screen.findByRole("button", { name: "保存规则" }));
    await waitFor(() => expect(revision).toBe("after-add"));
    rerender(
      <Advanced {...props} settings={codexState.settings} revision="after-add" />,
    );

    await user.click(screen.getByRole("button", { name: "保存" }));
    await waitFor(() =>
      expect(save).toHaveBeenLastCalledWith(
        expect.objectContaining({ hardFailureCooldownSeconds: 420 }),
        "after-add",
      ),
    );
  });

  it("still reports a conflict when someone else changed the gateway before its own rule change", async () => {
    const user = userEvent.setup();
    const save = vi.fn().mockResolvedValue(undefined);
    const rule = {
      id: "fixture-rule",
      matchKind: "code" as const,
      value: "fixture_code",
      category: "capacity",
    };
    const props = {
      clientId: "codex" as const,
      settings: { ...codexState.settings, customFailureRules: [rule] },
      listener: codexState.listener,
      revision: "original",
      busy: false,
      save,
    };
    mock.command.mockResolvedValue({ ...codexState, revision: "after-delete" });
    const { rerender } = render(<Advanced {...props} />);
    const cooldown = screen.getByRole("spinbutton", {
      name: "额度／认证冷却 / 秒",
    });
    await user.clear(cooldown);
    await user.type(cooldown, "420");
    rerender(<Advanced {...props} revision="external" />);

    await user.click(screen.getByRole("button", { name: "删除 fixture_code" }));
    await waitFor(() =>
      expect(mock.command).toHaveBeenCalledWith("update_gateway", {
        clientId: "codex",
        expectedRevision: "external",
        edit: { op: "deleteFailureRule", id: "fixture-rule" },
      }),
    );
    rerender(
      <Advanced
        {...props}
        settings={codexState.settings}
        revision="after-delete"
      />,
    );

    await user.click(screen.getByRole("button", { name: "保存" }));
    await waitFor(() =>
      expect(save).toHaveBeenLastCalledWith(
        expect.objectContaining({ hardFailureCooldownSeconds: 420 }),
        "original",
      ),
    );
  });
  it("shows the Codex WebSocket retry default and persists edits", async () => {
    localStorage.setItem("vela.main.client", "codex");
    const user = userEvent.setup();
    render(<Gateway notify={() => {}} />);
    await openSettings();

    expect(
      screen.queryByRole("checkbox", { name: "压缩后接管" }),
    ).not.toBeInTheDocument();
    expect(
      screen.queryByRole("checkbox", {
        name: "收到 message_stop 后立即结束响应",
      }),
    ).not.toBeInTheDocument();
    const retry = screen.getByRole("spinbutton", {
      name: "WebSocket 断开等待 / 秒",
    });
    expect(retry).toHaveValue(300);
    const transient = screen.getByRole("spinbutton", {
      name: "5xx 连续失败阈值",
    });
    expect(transient).toHaveValue(6);
    expect(transient).toHaveAttribute("min", "1");
    expect(transient).toHaveAttribute("max", "1000");
    await user.clear(retry);
    await user.type(retry, "75");
    await user.clear(transient);
    await user.type(transient, "9");
    await user.click(screen.getByRole("button", { name: "保存" }));

    await waitFor(() => {
      expect(mock.command).toHaveBeenCalledWith(
        "update_gateway",
        expect.objectContaining({
          clientId: "codex",
          edit: {
            op: "settings",
            settings: expect.objectContaining({
              websocketRetrySeconds: 75,
              transientFailureThreshold: 9,
            }),
          },
        }),
      );
    });
    const update = calls("update_gateway")[0];
    expect(update?.[1].edit.settings).not.toHaveProperty(
      "handoffAfterCompaction",
    );
  });

  it("does not expose WebSocket retry settings to Claude", async () => {
    localStorage.setItem("vela.main.client", "claude");
    const user = userEvent.setup();
    render(<Gateway notify={() => {}} />);
    await openSettings();

    expect(
      screen.queryByLabelText("WebSocket 断开等待 / 秒"),
    ).not.toBeInTheDocument();
    expect(
      screen.queryByRole("checkbox", { name: "压缩后接管" }),
    ).not.toBeInTheDocument();
    const transient = screen.getByRole("spinbutton", {
      name: "5xx 连续失败阈值",
    });
    expect(transient).toHaveValue(6);
    await user.clear(transient);
    await user.type(transient, "8");
    expect(
      screen.queryByRole("checkbox", {
        name: "收到 message_stop 后立即结束响应",
      }),
    ).not.toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "保存" }));
    await waitFor(() =>
      expect(mock.command).toHaveBeenCalledWith(
        "update_gateway",
        expect.objectContaining({
          clientId: "claude",
          edit: expect.objectContaining({
            op: "settings",
            settings: expect.objectContaining({
              transientFailureThreshold: 8,
            }),
          }),
        }),
      ),
    );
  });

  it("saves by ⌘S the one of two forms that is being filled in", async () => {
    const user = userEvent.setup();
    const others = mock.command.getMockImplementation()!;
    mock.command.mockImplementation(async (name: string, args) =>
      name === "set_quota_refresh"
        ? { preferences: { quotaRefreshSeconds: args.seconds } }
        : others(name, args),
    );
    render(<Gateway notify={() => {}} quotaRefreshSeconds={60} />);
    await openSettings();
    const type = async (name: string, value: string) => {
      const field = screen.getByRole("spinbutton", { name });
      await user.clear(field);
      await user.type(field, value);
    };
    await type("断网时静默 / 秒", "45");
    await type("额度刷新间隔", "90");
    await user.keyboard("{Meta>}s{/Meta}");
    await waitFor(() => expect(calls("set_quota_refresh")).toHaveLength(1));
    expect(calls("update_gateway")).toHaveLength(0);
    await user.click(screen.getByRole("spinbutton", { name: "断网时静默 / 秒" }));
    await user.keyboard("{Meta>}s{/Meta}");
    await waitFor(() => expect(calls("update_gateway")).toHaveLength(1));
    expect(calls("set_quota_refresh")).toHaveLength(1);
  });

  it("shows the probe count only while network probing is on and saves both", async () => {
    localStorage.setItem("vela.main.client", "claude");
    const user = userEvent.setup();
    render(<Gateway notify={() => {}} />);
    await openSettings();

    const probe = screen.getByRole("checkbox", { name: "断网探测与暂存" });
    expect(probe).toBeChecked();
    const attempts = screen.getByRole("spinbutton", { name: "探测次数" });
    expect(attempts).toHaveValue(3);
    await user.clear(attempts);
    await user.type(attempts, "5");
    const held = screen.getByRole("spinbutton", { name: "断网时静默 / 秒" });
    expect(held).toHaveValue(60);
    expect(held).toHaveAttribute("min", "1");
    expect(held).toHaveAttribute("max", "86400");
    await user.clear(held);
    await user.type(held, "45");
    await user.click(probe);
    expect(
      screen.queryByRole("spinbutton", { name: "探测次数" }),
    ).not.toBeInTheDocument();
    expect(
      screen.queryByRole("spinbutton", { name: "断网时静默 / 秒" }),
    ).not.toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "保存" }));
    await waitFor(() =>
      expect(mock.command).toHaveBeenCalledWith(
        "update_gateway",
        expect.objectContaining({
          clientId: "claude",
          edit: expect.objectContaining({
            op: "settings",
            settings: expect.objectContaining({
              networkProbe: false,
              networkProbeAttempts: 5,
              holdIdleSeconds: 45,
            }),
          }),
        }),
      ),
    );
  });

  it.each(["codex", "claude"] as const)(
    "offers the mid-transfer silence limit to Claude only (%s)",
    async (clientId) => {
      localStorage.setItem("vela.main.client", clientId);
      const user = userEvent.setup();
      render(<Gateway notify={() => {}} />);
      await openSettings();
        expect(
        screen.getByRole("spinbutton", { name: "流静默 / 秒" }),
      ).toBeInTheDocument();
      const stall = screen.queryByRole("spinbutton", {
        name: "传输中静默 / 秒",
      });
      if (clientId === "codex") {
        expect(stall).not.toBeInTheDocument();
        return;
      }
      expect(stall).toHaveValue(300);
      expect(stall).toHaveAttribute("min", "1");
      expect(stall).toHaveAttribute("max", "86400");
      await user.clear(stall!);
      await user.type(stall!, "90");
      await user.click(screen.getByRole("button", { name: "保存" }));
      await waitFor(() =>
        expect(mock.command).toHaveBeenCalledWith(
          "update_gateway",
          expect.objectContaining({
            clientId: "claude",
            edit: expect.objectContaining({
              op: "settings",
              settings: expect.objectContaining({ stallSeconds: 90 }),
            }),
          }),
        ),
      );
    },
  );
});

describe("quota refresh settings", () => {
  it("saves only the quota refresh interval with its expected value", async () => {
    const user = userEvent.setup();
    const state = { preferences: { quotaRefreshSeconds: 120 } } as ViewState;
    mock.command.mockResolvedValue(state);
    render(<QuotaRefreshSettings seconds={60} />);

    const interval = screen.getByRole("spinbutton", { name: "额度刷新间隔" });
    expect(interval).toHaveValue(60);
    await user.clear(interval);
    await user.type(interval, "120");
    await user.click(screen.getByRole("button", { name: "保存" }));

    await waitFor(() => {
      expect(mock.command).toHaveBeenCalledWith("set_quota_refresh", {
        seconds: 120,
        expectedSeconds: 60,
      });
    });
    expect(mock.command).toHaveBeenCalledTimes(1);
    expect(interval).toHaveValue(120);

    await user.clear(interval);
    await user.type(interval, "180");
    await user.click(screen.getByRole("button", { name: "保存" }));
    await waitFor(() => {
      expect(mock.command).toHaveBeenLastCalledWith("set_quota_refresh", {
        seconds: 180,
        expectedSeconds: 120,
      });
    });
  });

  it("disables automatic refresh using zero seconds", async () => {
    const user = userEvent.setup();
    mock.command.mockResolvedValue({ preferences: { quotaRefreshSeconds: 0 } });
    render(<QuotaRefreshSettings seconds={120} />);

    await user.click(screen.getByRole("checkbox", { name: "额度自动刷新" }));
    await user.click(screen.getByRole("button", { name: "保存" }));

    await waitFor(() => {
      expect(mock.command).toHaveBeenCalledWith("set_quota_refresh", {
        seconds: 0,
        expectedSeconds: 120,
      });
    });
    expect(mock.command).toHaveBeenCalledTimes(1);
  });

  it.each(["9", "86401", "10.5"])(
    "rejects invalid enabled interval %s before submitting",
    async (value) => {
      const user = userEvent.setup();
      render(<QuotaRefreshSettings seconds={60} />);
      const interval = screen.getByRole("spinbutton", { name: "额度刷新间隔" });
      await user.clear(interval);
      await user.type(interval, value);
      await user.click(screen.getByRole("button", { name: "保存" }));

      expect(interval).toBeInvalid();
      expect(mock.command).not.toHaveBeenCalled();
    },
  );

  it("keeps the interval typed over what is told meanwhile, until its retry succeeds", async () => {
    const user = userEvent.setup();
    mock.command
      .mockRejectedValueOnce(new Error("额度刷新设置已变化，请重试"))
      .mockResolvedValueOnce({
        preferences: { quotaRefreshSeconds: 90 },
      } as ViewState);

    const { rerender } = render(<QuotaRefreshSettings seconds={60} />);
    const interval = screen.getByRole("spinbutton", { name: "额度刷新间隔" });
    await user.clear(interval);
    await user.type(interval, "90");
    await user.click(screen.getByRole("button", { name: "保存" }));

    expect(await screen.findByRole("alert")).toHaveTextContent(
      "额度刷新设置已变化，请重试",
    );
    expect(hasDrafts()).toBe(true);

    rerender(<QuotaRefreshSettings seconds={180} />);
    expect(interval).toHaveValue(90);

    await user.click(screen.getByRole("button", { name: "重试" }));
    await waitFor(() => {
      expect(mock.command).toHaveBeenLastCalledWith("set_quota_refresh", {
        seconds: 90,
        expectedSeconds: 180,
      });
    });
    expect(hasDrafts()).toBe(false);
    expect(interval).toHaveValue(90);

    rerender(<QuotaRefreshSettings seconds={240} />);
    expect(
      screen.getByRole("spinbutton", { name: "额度刷新间隔" }),
    ).toHaveValue(240);
  });

  it("clears draft and dirty state when edits revert to the saved seconds, unless retry is pending", async () => {
    const user = userEvent.setup();
    const { rerender } = render(
      <QuotaRefreshSettings seconds={60} />,
    );

    const interval = screen.getByRole("spinbutton", { name: "额度刷新间隔" });
    await user.clear(interval);
    await user.type(interval, "120");
    expect(hasDrafts()).toBe(true);

    await user.clear(interval);
    await user.type(interval, "60");
    expect(hasDrafts()).toBe(false);

    rerender(<QuotaRefreshSettings seconds={90} />);
    expect(interval).toHaveValue(90);

    const toggle = screen.getByRole("checkbox", { name: "额度自动刷新" });
    await user.click(toggle);
    expect(hasDrafts()).toBe(true);
    await user.click(toggle);
    expect(hasDrafts()).toBe(false);

    rerender(<QuotaRefreshSettings seconds={0} />);
    await user.click(toggle);
    expect(hasDrafts()).toBe(true);
    const reopened = screen.getByRole("spinbutton", { name: "额度刷新间隔" });
    await user.clear(reopened);
    await user.type(reopened, "120");
    await user.click(toggle);
    expect(hasDrafts()).toBe(false);

    rerender(<QuotaRefreshSettings seconds={90} />);
    const restored = screen.getByRole("spinbutton", { name: "额度刷新间隔" });
    expect(restored).toHaveValue(90);

    await user.clear(restored);
    await user.click(screen.getByRole("button", { name: "保存" }));
    expect(await screen.findByRole("alert")).toHaveTextContent(
      "额度刷新间隔需为 10–86400 秒",
    );
    await user.type(restored, "90");
    expect(screen.queryByRole("alert")).not.toBeInTheDocument();
    expect(hasDrafts()).toBe(false);

    mock.command.mockRejectedValueOnce(new Error("版本冲突"));
    await user.clear(restored);
    await user.type(restored, "150");
    await user.click(screen.getByRole("button", { name: "保存" }));
    expect(await screen.findByRole("alert")).toHaveTextContent("版本冲突");

    await user.clear(restored);
    await user.type(restored, "90");
    expect(hasDrafts()).toBe(true);
    expect(screen.getByRole("button", { name: "重试" })).toBeInTheDocument();
  });
});
