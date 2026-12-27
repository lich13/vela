import { afterEach, beforeEach, expect, it, vi } from "vitest";
import {
  desktopCommands,
  internalCommands,
  sharedCommands,
  sharedEvents,
  type InstanceState,
} from "./bridge-contracts";
import { clientProtocols } from "./client-protocols";
import { clientName, clients, quickClientName } from "./ClientSelection";
import { configClients } from "./config-fields";
import { readGatewayDirectory } from "./gateway-directory";
import { setInstanceState } from "./instance";
import { mock } from "./test-bridge";
import { DEFAULT_RISK_CODES, GATEWAY_CLIENTS } from "./types";
import { speedColors } from "./usage-speed";

vi.mock("./bridge", async () => (await import("./test-bridge")).bridge);

const local: InstanceState = {
  revision: "",
  active: "local",
  machines: [],
  connection: { status: "local", version: null, error: null, unsupported: [] },
};
/** A server that answers every command but those named. */
const server = (unsupported: string[]): InstanceState => ({
  ...local,
  active: "m1",
  connection: { status: "connected", version: null, error: null, unsupported },
});
const asked = () =>
  mock.command.mock.calls
    .filter(([name]) => name === "get_gateway")
    .map(([, args]) => args.clientId);

beforeEach(() => {
  mock.command.mockReset();
});
afterEach(() => setInstanceState(local));

it("lists pi last among the clients, under its own name, colour and protocols", () => {
  const all = ["codex", "claude", "agy", "grok", "dsh", "pi"];
  expect(GATEWAY_CLIENTS).toEqual(all);
  expect(clients).toEqual(all);
  expect(configClients).toEqual([
    "codex",
    "claude",
    "antigravity",
    "grok",
    "dsh",
    "pi",
  ]);
  expect(quickClientName("pi")).toBe("pi");
  expect(clientName("pi")).toBe("pi");
  expect(clientProtocols.pi).toEqual([
    "responses",
    "chat_completions",
    "messages",
    "gemini_native",
  ]);
  expect(DEFAULT_RISK_CODES.pi).toEqual([]);
  // A colour of its own, on the dials as everywhere.
  expect(speedColors.pi).toBe("var(--accent-fuchsia)");
  expect(new Set(Object.values(speedColors)).size).toBe(
    Object.keys(speedColors).length,
  );
});

it("names every command and event of pi's where the app and a server look for them", () => {
  for (const name of [
    "get_pi_auth_state",
    "switch_pi_account",
    "rename_pi_account",
    "delete_pi_account",
    "split_pi_account",
    "read_pi_file",
    "read_previous_pi_file",
    "save_pi_file",
    "preview_pi_import",
    "commit_pi_import",
    "cancel_pi_import",
    "get_pi_usage_stats",
    "get_pi_usage_quota",
  ])
    expect(sharedCommands).toContain(name);
  for (const name of ["export_pi_accounts", "import_pi_accounts"])
    expect(desktopCommands).toContain(name);
  for (const name of [
    "export_pi_account_document",
    "import_pi_account_document",
  ])
    expect(internalCommands).toContain(name);
  for (const name of ["pi-auth-state", "pi-quota"])
    expect(sharedEvents).toContain(name);
});

it("reads every gateway client by client from an instance that cannot tell of all at once", async () => {
  setInstanceState(server(["get_gateway_directory"]));
  mock.command.mockImplementation(async (name: string, args) => {
    if (name === "get_gateway")
      return { clientId: args.clientId, providers: [], entryKeys: [] };
    throw new Error(`Unexpected fixture command: ${name}`);
  });
  expect((await readGatewayDirectory()).map((item) => item.clientId)).toEqual(
    GATEWAY_CLIENTS,
  );
  expect(asked()).toEqual(GATEWAY_CLIENTS);
});
