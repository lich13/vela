import { act, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, expect, it, vi } from "vitest";
import type { ModelCatalog } from "./types";

import { deferred, mock } from "./test-bridge";
vi.mock("./bridge", async () => (await import("./test-bridge")).bridge);
vi.mock("./confirmation", () => ({ confirmAction: mock.confirm }));

import ProviderSettings from "./ProviderSettings";
import { gatewayDemo } from "./test-fixtures";

function props() {
  const provider = structuredClone(gatewayDemo.providers[0]);
  return {
    provider,
    runtime: provider,
    clientId: "codex" as const,
    revision: "fixture-open-revision",
    save: vi.fn().mockResolvedValue(undefined),
    close: vi.fn(),
    onDirtyChange: vi.fn(),
  };
}

/** The edit that lets a provider be asked for these models alone. */
const policy = (allowedModels: string[] | null) => ({
  op: "policyProvider",
  id: gatewayDemo.providers[0].id,
  allowedModels,
});
const model = (name: string) => screen.getByRole("checkbox", { name });
const press = (name: string) =>
  userEvent.click(screen.getByRole("button", { name }));
const manual = () => screen.getByRole("textbox", { name: "手动添加模型 ID" });
/** Which requests a provider takes over is set elsewhere. */
const expectNoTakeover = () => {
  for (const name of ["压缩后接管", "新线程接管"])
    expect(screen.queryByRole("checkbox", { name })).not.toBeInTheDocument();
};

beforeEach(() => {
  mock.command.mockReset();
  mock.command.mockResolvedValue({
    providerId: gatewayDemo.providers[0].id,
    version: "fixture-catalog-version",
    models: ["fixture-listed", "fixture-other"],
    checkedAt: null,
    stale: false,
    error: null,
    retryAt: null,
  } satisfies ModelCatalog);
  mock.confirm.mockReset();
  mock.confirm.mockResolvedValue(false);
});

it("saves an exact model whitelist without transport or takeover controls", async () => {
  const p = props();
  render(<ProviderSettings {...p} />);
  const whitelist = screen.getByRole("button", { name: "白名单" });
  expect(whitelist).toHaveAttribute("aria-pressed", "false");
  expect(screen.queryByText("供应商设置")).not.toBeInTheDocument();
  expectNoTakeover();

  await userEvent.click(
    await screen.findByRole("checkbox", { name: "fixture-listed" }),
  );
  await userEvent.type(manual(), "fixture-custom, fixture-listed");
  await press("添加到白名单");
  expect(p.save).not.toHaveBeenCalled();
  expect(model("fixture-custom")).toBeChecked();
  expect(whitelist).toHaveAttribute("aria-pressed", "true");

  await press("保存");
  await waitFor(() => expect(p.close).toHaveBeenCalledOnce());
  expect(p.save).toHaveBeenCalledExactlyOnceWith(
    policy(["fixture-listed", "fixture-custom"]),
    "fixture-open-revision",
  );
});

it("keeps the draft and the focus through a failed catalog and a conflict, and retries with the latest revision", async () => {
  const p = props();
  p.save.mockRejectedValueOnce({ message: "网关设置已变化" });
  const { rerender } = render(<ProviderSettings {...p} />);
  const listed = await screen.findByRole("checkbox", { name: "fixture-listed" });
  await userEvent.click(listed);

  mock.command.mockRejectedValueOnce({ message: "模型列表暂不可用" });
  rerender(
    <ProviderSettings
      {...p}
      runtime={{
        ...p.provider,
        activeRequests: 3,
        quotaVersion: "fixture-new-catalog",
        allowedModels: ["fixture-other"],
      }}
      revision="fixture-external-revision"
    />,
  );
  expect(await screen.findByRole("status")).toHaveTextContent(
    "模型列表暂不可用",
  );
  expect(listed).toBeChecked();
  expect(listed).toHaveFocus();
  await userEvent.type(manual(), "fixture-manual");
  await press("添加到白名单");
  await press("保存");
  expect(await screen.findByRole("alert")).toHaveTextContent("网关设置已变化");
  expect(p.close).not.toHaveBeenCalled();
  const kept = policy(["fixture-listed", "fixture-manual"]);
  expect(p.save).toHaveBeenLastCalledWith(kept, "fixture-open-revision");

  rerender(<ProviderSettings {...p} revision="fixture-latest-revision" />);
  expect(model("fixture-manual")).toBeChecked();
  await press("重试");
  expect(p.save).toHaveBeenLastCalledWith(kept, null);
  await waitFor(() => expect(p.close).toHaveBeenCalledOnce());
  expect(screen.queryByRole("alert")).not.toBeInTheDocument();
  expect(p.onDirtyChange).toHaveBeenLastCalledWith(false);
});

it("keeps a draft when abandoning is cancelled and validates pending or wildcard models", async () => {
  const p = props();
  render(<ProviderSettings {...p} />);
  await userEvent.type(manual(), "fixture-*");
  await press("添加到白名单");
  expect(await screen.findByRole("alert")).toHaveTextContent("不支持通配符");
  expect(manual()).toHaveValue("fixture-*");
  await press("取消");
  expect(mock.confirm).toHaveBeenCalledOnce();
  expect(p.close).not.toHaveBeenCalled();
  expect(manual()).toHaveValue("fixture-*");

  await userEvent.clear(manual());
  await userEvent.type(manual(), "fixture-unadded");
  await press("保存");
  expect(await screen.findByRole("alert")).toHaveTextContent(
    "请先添加手填模型",
  );
  expect(p.save).not.toHaveBeenCalled();
  await userEvent.clear(manual());
  await press("白名单");
  await press("保存");
  expect(await screen.findByRole("alert")).toHaveTextContent(
    "白名单至少选择一个模型",
  );
  expect(p.save).not.toHaveBeenCalled();
});

it("saves Claude model restrictions once, and takes nothing in while it does", async () => {
  const p = props();
  p.provider.allowedModels = ["fixture-listed"];
  const { promise, resolve: finish } = deferred();
  p.save.mockReturnValue(promise);
  render(<ProviderSettings {...p} clientId="claude" />);
  const listed = await screen.findByRole("checkbox", { name: "fixture-listed" });
  expect(listed).toBeChecked();
  expect(listed).toBeEnabled();
  expectNoTakeover();
  await press("不限模型");
  await press("保存");
  expect(p.save).toHaveBeenCalledExactlyOnceWith(
    policy(null),
    "fixture-open-revision",
  );
  expect(screen.getByRole("button", { name: "保存中…" })).toBeDisabled();
  expect(listed).toBeDisabled();
  expect(manual()).toBeDisabled();
  await act(async () => finish());
  expect(p.close).toHaveBeenCalledOnce();
});

it("reverting a model selection back to saved state clears the draft and resumes syncing external updates", async () => {
  const p = props();
  p.provider.allowedModels = ["fixture-listed"];
  const { rerender } = render(<ProviderSettings {...p} />);
  const other = await screen.findByRole("checkbox", { name: "fixture-other" });
  await userEvent.click(other);
  expect(other).toBeChecked();
  await userEvent.click(other);
  expect(other).not.toBeChecked();

  rerender(
    <ProviderSettings
      {...p}
      runtime={{ ...p.provider, allowedModels: ["fixture-other"] }}
      revision="fixture-synced-revision"
    />,
  );
  expect(model("fixture-other")).toBeChecked();
  expect(model("fixture-listed")).not.toBeChecked();
  await press("保存");
  expect(p.save).toHaveBeenCalledWith(
    policy(["fixture-other"]),
    "fixture-synced-revision",
  );
});
