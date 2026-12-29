import { expect, it, vi } from "vitest";
import { calls, mock } from "./test-bridge";
vi.mock("./bridge", async () => (await import("./test-bridge")).bridge);
const { command } = mock;
import { saveGatewayEdit } from "./gateway-edit";
import { setInstanceState } from "./instance";
import { gatewayDemo, instanceState } from "./test-fixtures";

it("never writes on explicit retry if authoritative state cannot be read", async () => {
  command.mockReset();
  command.mockRejectedValue(new Error("读取失败"));
  await expect(saveGatewayEdit("codex", gatewayDemo, { op: "reset", id: "primary" }, null, vi.fn())).rejects.toThrow("读取失败");
  expect(command.mock.calls).toEqual([["get_gateway", { clientId: "codex" }]]);
});

it("revalidates a fresh retry rather than removing optimistic concurrency", async () => {
  command.mockReset();
  command.mockImplementation(async (name) => {
    if (name === "get_gateway") return { ...gatewayDemo, revision: "fresh" };
    throw { code: "CONFLICT", message: "再次变化" };
  });
  await expect(saveGatewayEdit("codex", gatewayDemo, { op: "renameProvider", id: "primary", name: "Draft" }, null, vi.fn())).rejects.toMatchObject({ code: "CONFLICT" });
  expect(command).toHaveBeenCalledWith("update_gateway", expect.objectContaining({ expectedRevision: "fresh" }));
  expect(calls("update_gateway")).toHaveLength(1);
});

it("writes nothing to another instance that came to be shown while it read", async () => {
  command.mockReset();
  command.mockImplementation(async (name) => {
    if (name === "get_gateway") setInstanceState(instanceState("m1"));
    return gatewayDemo;
  });
  await expect(
    saveGatewayEdit(
      "codex",
      gatewayDemo,
      { op: "reset", id: "primary" },
      null,
      vi.fn(),
    ),
  ).rejects.toMatchObject({ code: "CONFLICT" });
  setInstanceState(instanceState());
  expect(command.mock.calls.map(([name]) => name)).toEqual(["get_gateway"]);
});

it("holds a switch of Claude Code's own login to the file's revision only while the gateway does not hold the client", async () => {
  command.mockReset();
  command.mockImplementation(async () => gatewayDemo);
  const edit = { op: "officialLogin", enabled: true } as const;
  await saveGatewayEdit("claude", gatewayDemo, edit, undefined, vi.fn());
  expect(calls("update_gateway")[0][1]).toEqual({
    clientId: "claude",
    edit,
    expectedRevision: gatewayDemo.revision,
    expectedConfigRevision: gatewayDemo.configRevision,
  });
  await saveGatewayEdit(
    "claude",
    { ...gatewayDemo, running: true },
    edit,
    undefined,
    vi.fn(),
  );
  expect(calls("update_gateway")[1][1]).toEqual({
    clientId: "claude",
    edit,
    expectedRevision: gatewayDemo.revision,
  });
});
