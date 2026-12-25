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

it("answers as an instance of v0.65.0: DeepSeek's key, Claude's own login and DSH's routes", async () => {
  // Codex's list holds a provider kept for what it takes over from the start.
  const codex = await gateway("codex");
  expect(codex.providers.filter((p) => p.specialOnly)).toMatchObject([
    { name: "DeepSeek", queued: true, quotaOff: false },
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
