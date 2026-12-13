import { expect, it } from "vitest";
import type {
  PiAuthState,
  PiFileView,
  PiImportPreview,
  PiImportResult,
} from "./bridge-contracts";
import { piSyntax } from "./pi-config";
import { run } from "./preview";
import type { GatewayState } from "./types";
import type { PiUsageQuota, PiUsageStats, UsagePage } from "./usage-types";

const gateway = (clientId: string) =>
  run("get_gateway", { clientId }) as Promise<GatewayState>;

it("answers for pi's gateway with pi's own providers, never with Codex's", async () => {
  const [pi, codex] = await Promise.all([gateway("pi"), gateway("codex")]);
  expect(pi.clientId).toBe("pi");
  expect(pi.providers.length).toBeGreaterThanOrEqual(2);
  const ids = pi.providers.map((p) => p.id);
  for (const provider of codex.providers) expect(ids).not.toContain(provider.id);
  // A provider on each of several protocols.
  expect(
    new Set(pi.providers.map((p) => p.protocol)).size,
  ).toBeGreaterThanOrEqual(2);
  expect(pi.pi).toMatchObject({ node: "managed", authConflict: false });
  // Only pi's gateway tells of pi's files.
  expect(codex.pi).toBeNull();
  for (const other of ["claude", "agy", "grok", "dsh"])
    expect((await gateway(other)).pi).toBeNull();

  const directory = (await run("get_gateway_directory", {})) as Record<
    string,
    { providers: { id: string }[] }
  >;
  expect(Object.keys(directory)).toEqual([
    "codex",
    "claude",
    "agy",
    "grok",
    "dsh",
    "pi",
  ]);
  expect(directory.pi.providers.map((p) => p.id)).toEqual(ids);
});

it("saves a pi provider into pi's gateway and takes its node away with the gateway", async () => {
  const before = await gateway("pi");
  const codex = await gateway("codex");
  const saved = (await run("update_gateway", {
    clientId: "pi",
    expectedRevision: before.revision,
    edit: {
      op: "savePiProvider",
      id: null,
      baseUrl: "https://added.example.invalid/v1",
      token: "fixture-token",
      protocol: "chat_completions",
    },
  })) as GatewayState;
  expect(saved.clientId).toBe("pi");
  expect(saved.providers.at(-1)).toMatchObject({
    baseUrl: "https://added.example.invalid/v1",
    protocol: "chat_completions",
    messagesAuth: null,
  });
  expect((await gateway("codex")).providers).toHaveLength(
    codex.providers.length,
  );

  const stopped = (await run("stop_gateway", { clientId: "pi" })) as GatewayState;
  expect(stopped.pi?.node).toBe("absent");
  const started = (await run("start_gateway", {
    clientId: "pi",
    expectedRevision: stopped.revision,
  })) as GatewayState;
  expect(started.pi?.node).toBe("managed");
});

it("reads pi's three files by pi's own command, and refuses pi the other clients' config commands", async () => {
  for (const key of ["settings", "models", "auth"] as const) {
    const file = (await run("read_pi_file", { key })) as PiFileView;
    expect(file.key).toBe(key);
    // models.json comes with its comments; the other two are plain JSON.
    expect(piSyntax(file.text, key)).toBeNull();
    expect(file.readOnly).toBe(key === "auth");
    expect(file.managedNode).toBe(key === "models");
    expect(file.warning).toBeNull();
  }
  await expect(run("read_config", { clientId: "pi" })).rejects.toMatchObject({
    code: "UNSUPPORTED",
  });

  const settings = (await run("read_pi_file", { key: "settings" })) as PiFileView;
  const next = (await run("save_pi_file", {
    key: "settings",
    text: '{"theme":"light"}',
    expectedRevision: settings.revision,
  })) as PiFileView;
  expect(next).toMatchObject({ text: '{"theme":"light"}', canRestore: true });
  // Put back as the page does: the kept file goes into the draft and is saved.
  const kept = (await run("read_previous_pi_file", {
    key: "settings",
  })) as PiFileView;
  expect(kept.text).toBe(settings.text);
  const restored = (await run("save_pi_file", {
    key: "settings",
    text: kept.text,
    expectedRevision: next.revision,
  })) as PiFileView;
  expect(restored.text).toBe(settings.text);
  await expect(
    run("save_pi_file", { key: "auth", text: "{}", expectedRevision: "" }),
  ).rejects.toThrow();

  // The gateway's node is left to the gateway.
  const models = (await run("read_pi_file", { key: "models" })) as PiFileView;
  await expect(
    run("save_pi_file", {
      key: "models",
      text: models.text.replace("fixture-local-token", "fixture-other-token"),
      expectedRevision: models.revision,
    }),
  ).rejects.toMatchObject({ code: "MANAGED" });
});

it("answers for pi's logins, its usage and what can be imported", async () => {
  const auth = (await run("get_pi_auth_state", {})) as PiAuthState;
  expect(auth.groups.length).toBeGreaterThanOrEqual(2);
  const accounts = auth.groups.flatMap((group) => group.accounts);
  expect(accounts.length).toBeGreaterThanOrEqual(3);
  for (const account of accounts)
    if (account.email) expect(account.email).toMatch(/@example\.invalid$/);
  const other = auth.groups[0].accounts.find((a) => !a.current)!;
  const switched = (await run("switch_pi_account", {
    id: other.id,
    expectedRevision: auth.revision,
  })) as PiAuthState;
  expect(
    switched.groups[0].accounts.filter((a) => a.current).map((a) => a.id),
  ).toEqual([other.id]);
  await expect(
    run("switch_pi_account", { id: other.id, expectedRevision: auth.revision }),
  ).rejects.toMatchObject({ code: "CONFLICT" });

  const stats = (await run("get_pi_usage_stats", { filter: {} })) as PiUsageStats;
  expect(stats.requests).toBeGreaterThan(0);
  expect(stats.providers?.length).toBeGreaterThan(0);
  const quota = (await run("get_pi_usage_quota", {
    refresh: false,
  })) as PiUsageQuota;
  expect(quota.accounts.map((a) => a.provider)).toEqual([
    "anthropic",
    "openai-codex",
  ]);
  const logs = (await run("get_usage_logs", {
    filter: { client: "pi" },
  })) as UsagePage;
  expect(logs.rows.length).toBeGreaterThan(0);
  for (const row of logs.rows) expect(row.client).toBe("pi");

  const preview = (await run("preview_pi_import", {})) as PiImportPreview;
  expect(new Set(preview.items.map((item) => item.source))).toEqual(
    new Set(["pi", "ccswitch"]),
  );
  const ready = preview.items.find((item) => item.status === "ready")!;
  const keyed = preview.items.find((item) => item.status === "needsKey")!;
  const result = (await run("commit_pi_import", {
    token: preview.token,
    selected: [ready.id, keyed.id],
    expectedRevision: preview.revision,
  })) as PiImportResult;
  expect(result.results).toEqual([
    { id: ready.id, status: "success", error: null },
    { id: keyed.id, status: "skipped", error: "需填写 Key" },
  ]);
  expect(result.state.clientId).toBe("pi");
  expect(result.state.providers.at(-1)).toMatchObject({
    name: ready.name,
    protocol: ready.protocol,
  });
});

it("sends pi's web search through the preview's links, with a model for each provider", async () => {
  let pi = await gateway("pi");
  expect(pi.pi?.web).toMatchObject({ enabled: false, backends: [] });
  pi = (await run("set_pi_link", {
    clientId: "codex",
    enabled: true,
    expectedRevision: pi.revision,
  })) as GatewayState;
  const on = (await run("update_gateway", {
    clientId: "pi",
    edit: { op: "setPiWeb", enabled: true, models: { openai: "codex-example" } },
    expectedRevision: pi.revision,
  })) as GatewayState;
  expect(on.pi?.web).toMatchObject({
    enabled: true,
    path: "~/.pi/agent/web-search.json",
    backends: [
      {
        backend: "openai",
        clientId: "codex",
        models: ["codex-example"],
        model: "codex-example",
      },
    ],
  });
  const off = (await run("update_gateway", {
    clientId: "pi",
    edit: { op: "setPiWeb", enabled: false, models: {} },
    expectedRevision: on.revision,
  })) as GatewayState;
  expect(off.pi?.web).toMatchObject({ enabled: false, file: "absent" });
  await run("set_pi_link", {
    clientId: "codex",
    enabled: false,
    expectedRevision: off.revision,
  });
});
