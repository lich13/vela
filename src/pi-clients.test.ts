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
import { enabledClients } from "./enabled-clients";
import { readGatewayDirectory } from "./gateway-directory";
import {
  instanceClients,
  instanceKnowsPi,
  setInstanceState,
} from "./instance";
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
const beforePi = ["codex", "claude", "agy", "grok", "dsh"];
const asked = () =>
  mock.command.mock.calls
    .filter(([name]) => name === "get_gateway")
    .map(([, args]) => args.clientId);

beforeEach(() => {
  mock.command.mockReset();
});
afterEach(() => setInstanceState(local));

it("lists pi last among the clients, under its own name, colour and protocols", () => {
  const all = [...beforePi, "pi"];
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
    "restore_pi_file",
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

it("knows pi on this machine and on a server that answers for it, and not on one from before", () => {
  expect(instanceKnowsPi()).toBe(true);
  expect(instanceClients()).toBe(GATEWAY_CLIENTS);
  expect(enabledClients(null, "local")).toEqual([...beforePi, "pi"]);

  setInstanceState(server([]));
  expect(instanceKnowsPi()).toBe(true);
  expect(enabledClients(null, "m1")).toEqual([...beforePi, "pi"]);

  setInstanceState(server(["get_pi_auth_state"]));
  expect(instanceKnowsPi()).toBe(false);
  expect(instanceClients()).toEqual(beforePi);
  // Whatever the lists of hidden platforms say, pi is not among those shown.
  expect(enabledClients(null, "m1")).toEqual(beforePi);
  expect(
    enabledClients(
      {
        pinned: false,
        hiddenClients: [],
        hiddenClientsByInstance: { m1: ["codex"] },
      },
      "m1",
    ),
  ).toEqual(["claude", "agy", "grok", "dsh"]);
  // This machine still knows it while the server is shown.
  expect(instanceKnowsPi("local")).toBe(true);
  expect(enabledClients(null, "local")).toEqual([...beforePi, "pi"]);
});

it("reads no gateway of pi's from an instance from before pi, in one answer or client by client", async () => {
  setInstanceState(server(["get_pi_auth_state"]));
  // One answer for every client: the server names five, and pi is not added.
  mock.command.mockImplementation(async (name: string) => {
    if (name === "get_gateway_directory")
      return {
        codex: { providers: [{ id: "fixture", name: "Fixture" }], entryKeys: [] },
      };
    throw new Error(`Unexpected fixture command: ${name}`);
  });
  expect((await readGatewayDirectory()).map((item) => item.clientId)).toEqual(
    beforePi,
  );

  // An older one still, read client by client: pi's gateway is never asked for.
  setInstanceState(server(["get_pi_auth_state", "get_gateway_directory"]));
  mock.command.mockReset().mockImplementation(async (name: string, args) => {
    if (name === "get_gateway")
      return { clientId: args.clientId, providers: [], entryKeys: [] };
    throw new Error(`Unexpected fixture command: ${name}`);
  });
  expect((await readGatewayDirectory()).map((item) => item.clientId)).toEqual(
    beforePi,
  );
  expect(asked()).toEqual(beforePi);

  // One that knows pi is asked for all six.
  setInstanceState(server(["get_gateway_directory"]));
  mock.command.mockClear();
  expect((await readGatewayDirectory()).map((item) => item.clientId)).toEqual([
    ...beforePi,
    "pi",
  ]);
  expect(asked()).toEqual([...beforePi, "pi"]);
});
