import { expect, it } from "vitest";
import type { DeepSeekKeyResult } from "./bridge-contracts";
import { run } from "./preview";
import type { GatewayState } from "./types";

const gateway = (clientId: string) =>
  run("get_gateway", { clientId }) as Promise<GatewayState>;
const edit = async (clientId: string, edit: Record<string, unknown>) =>
  run("update_gateway", {
    clientId,
    edit,
    expectedRevision: (await gateway(clientId)).revision,
  }) as Promise<GatewayState>;

it("answers as an instance of this version: DeepSeek's key, Claude's own login and DSH's routes", async () => {
  // Codex's list holds a provider kept for what it takes over from the start.
  const codex = await gateway("codex");
  expect(codex.providers.filter((p) => p.specialOnly)).toMatchObject([
    {
      name: "DeepSeek",
      queued: true,
      quotaOff: false,
      keyFrom: "dsh",
      account: { available: true, label: "a1b2" },
    },
  ]);
  expect(codex.providers.every((p) => p.quotaOff === false)).toBe(true);
  // The key is added once to a platform, and a platform it cannot serve says so.
  const results = (await run("add_deepseek_key", {
    clients: ["codex", "claude", "agy"],
    key: "sk-fixture-deepseek",
    name: "  ",
  })) as DeepSeekKeyResult[];
  expect(results).toMatchObject([
    { clientId: "codex", status: "exists" },
    { clientId: "claude", status: "added" },
    { clientId: "agy", status: "failed" },
  ]);
  const claude = await gateway("claude");
  expect(claude.providers.at(-1)).toMatchObject({
    name: "DeepSeek",
    baseUrl: "https://api.deepseek.com/anthropic",
    specialOnly: true,
  });
  expect(
    await run("query_provider_quota", {
      clientId: "claude",
      providerId: claude.providers.at(-1)!.id,
      force: true,
    }),
  ).toMatchObject({ source: "deepseek" });

  // Claude's file follows the switch while the gateway does not hold it.
  expect(claude.officialLogin).toBe(false);
  expect(codex.officialLogin).toBeUndefined();
  const official = await edit("claude", { op: "officialLogin", enabled: true });
  expect(official).toMatchObject({
    officialLogin: true,
    configProvider: null,
    current: { kind: "official" },
  });
  const direct = await edit("claude", { op: "officialLogin", enabled: false });
  expect(direct).toMatchObject({
    configProvider: direct.selected,
    current: { kind: "provider", id: direct.selected },
  });

  // DSH's profiles are told where they go, and all go to the gateway once attached.
  const dsh = await gateway("dsh");
  expect(dsh.dshRoutes?.map((r) => r.current.kind)).toEqual([
    "official",
    "unmatched",
  ]);
  const attached = (await run("attach_dsh_profiles", {
    all: true,
    options: {
      profile: "desktop",
      protocol: "chat_completions",
      model: null,
      makeDefault: true,
    },
    expectedRevision: dsh.revision,
    previewRevision: "preview-dsh-profile",
    keepChosen: true,
  })) as { state: GatewayState };
  expect(attached.state.dshRoutes?.map((r) => r.current.kind)).toEqual([
    "gateway",
    "gateway",
  ]);
});

it("takes DSH's key where there is nothing else to answer, saves a name with its form and refuses a stale write", async () => {
  expect(await run("get_dsh_deepseek_key", {})).toMatchObject({
    available: true,
    masked: "a1b2",
  });
  const before = (await gateway("grok")).revision;
  const [added] = (await run("add_deepseek_key", {
    clients: ["grok"],
    followDsh: true,
    ordinary: true,
    name: null,
  })) as DeepSeekKeyResult[];
  expect(added).toEqual({ clientId: "grok", status: "added" });
  const grok = await gateway("grok");
  const provider = grok.providers.at(-1)!;
  expect(provider).toMatchObject({ specialOnly: false, keyFrom: "dsh" });
  const save = {
    op: "saveGrokProvider",
    id: provider.id,
    baseUrl: provider.baseUrl,
    protocol: provider.protocol,
    name: "改过的名称",
  };
  await expect(
    Promise.resolve().then(() =>
      run("update_gateway", {
        clientId: "grok",
        edit: save,
        expectedRevision: before,
      }),
    ),
  ).rejects.toMatchObject({ code: "CONFLICT" });
  const saved = await edit("grok", save);
  expect(saved.revision).not.toBe(grok.revision);
  expect(saved.providers.at(-1)!.name).toBe("改过的名称");
});
