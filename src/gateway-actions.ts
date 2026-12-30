import { tr } from "./i18n";
import { useCallback, useState } from "react";
import { command } from "./bridge";
import type { GatewayEdit } from "./bridge-contracts";
import { clientName } from "./ClientSelection";
import { preferredDshProfile } from "./dsh-profile";
import { saveGatewayEdit, type EditRevision } from "./gateway-edit";
import { agyUnwired, agyUnwiredText } from "./GatewayNotes";
import type { useInstance } from "./instance";
import { live } from "./live";
import { piToggleNotice } from "./pi-gateway";
import { pinned, useCommand } from "./pinned";
import { useTransientError } from "./transient-error";
import { errorOf, type ClientId, type GatewayState, type Provider } from "./types";

/** The gateway of each platform, as every page shows it. */
export const gateways = live<ClientId, GatewayState>({
  read: (clientId) => command("get_gateway", { clientId }),
  watch: (held, clientId) => ({
    "gateway-state": (next) => {
      if (next.clientId === clientId) held.set(next);
    },
    "app-visibility": (visible) => {
      if (visible) void held.refresh();
    },
    // What stands of pi's node comes from pi's own files, which change
    // without the gateway: a `vela` login in auth.json, the node edited.
    ...(clientId === "pi" && {
      "config-state": (changed) => {
        if (changed.clientId === "pi") void held.refresh();
      },
    }),
  }),
});

/** A platform's gateway, with what it takes to change it from where it is shown. */
export function useGateway(clientId: ClientId) {
  const { value: state, error: readError, refresh } = gateways.use(clientId);
  const held = gateways.entry(clientId);
  const command = useCommand();
  const [busy, setBusy] = useState(false);
  const [error, setError] = useTransientError();
  /** Tells of a failure and hands it on, for a caller with a form to keep. */
  const action = useCallback(
    async (fn: () => Promise<unknown>, surfaceError = true) => {
      setBusy(true);
      setError("");
      try {
        await fn();
      } catch (e) {
        if (surfaceError) setError(errorOf(e).message);
        throw e;
      } finally {
        setBusy(false);
      }
    },
    [setError],
  );
  const run = useCallback(
    (fn: () => Promise<unknown>) => void action(fn).catch(() => {}),
    [action],
  );
  const edit = useCallback(
    async (payload: GatewayEdit, expected?: EditRevision) => {
      const current = held.get();
      if (current)
        return saveGatewayEdit(
          clientId,
          current,
          payload,
          expected,
          held.set,
          command,
        );
    },
    [clientId, held, command],
  );
  return {
    state,
    readError,
    refresh,
    update: held.set,
    busy,
    error,
    setError,
    action,
    run,
    edit,
  };
}

/** What the gateway page alone has: a form to fill in, or what to import. */
export type GatewayDialog =
  | { kind: "provider" }
  | { kind: "deepseek" }
  | { kind: "grokImport" }
  | { kind: "piImport" }
  | { kind: "dsh" };

/** Whom the gateway serves: nobody, its client, or pi's link to it alone. */
export type Run = "off" | "on" | "pi";

/** Turns a platform's gateway on and off and picks what it sends to. */
export function gatewayActions({
  clientId,
  state,
  instance: { takeover, supports },
  visibleClients,
  run,
  edit,
  update,
  open,
  notify,
}: {
  clientId: ClientId;
  state: GatewayState;
  instance: Pick<ReturnType<typeof useInstance>, "takeover" | "supports">;
  visibleClients: readonly ClientId[];
  run: (fn: () => Promise<unknown>) => void;
  edit: (payload: GatewayEdit) => Promise<unknown>;
  /** Takes what a command answered; `from` is the revision it was sent against. */
  update: (state: GatewayState, from?: string) => void;
  open: (dialog: GatewayDialog) => void;
  notify: (text: string) => void;
}) {
  const name = clientName(clientId);
  const current: Run = state.running ? "on" : state.piOnly ? "pi" : "off";
  // A platform's gateway can run for pi's links alone, taking nothing of
  // its client over; pi has no such run of its own.
  const piOnlyOffered =
    clientId !== "pi" && visibleClients.includes("pi") && takeover(clientId);

  const importDsh = () =>
    run(async () => {
      const command = pinned();
      const preview = await command("preview_dsh_profile", {
        profile: preferredDshProfile(),
      });
      const importable = (preview.providers ?? []).filter((p) => !p.error);
      if (
        !preview.profile ||
        preview.providers?.some((p) => p.error) ||
        // Nothing to answer a conversation once DSH is taken over: DSH's own
        // key can be added with it, which the panel asks about.
        (!state.running &&
          supports("get_dsh_deepseek_key") &&
          !importable.length &&
          !state.providers.some((p) => p.queued && !p.specialOnly))
      ) {
        open({ kind: "dsh" });
        return;
      }
      const { connectDsh } = await import("./DshProfile");
      // A profile the user sent elsewhere in DSH stays there: only the
      // panel's own confirmation takes it back.
      update(await connectDsh(state, preview, { keepChosen: true }, command));
      notify(state.running ? tr`DSH 已同步` : tr`DSH 已接入，自动切换已启用`);
    });
  const importGrok = () =>
    run(async () => {
      if (state.running) return;
      const command = pinned();
      if (state.grokManaged) {
        update(
          await command("start_gateway", {
            clientId: "grok",
            expectedRevision: state.revision,
            expectedConfigRevision: state.configRevision,
          }),
        );
      } else {
        const preview = await command("preview_grok_import", {});
        if (!preview.token || preview.error) {
          open({ kind: "grokImport" });
          return;
        }
        update(
          await command("commit_grok_import", {
            token: preview.token,
            expectedRevision: preview.revision,
          }),
        );
      }
      notify(tr`Grok 已接入`);
    });

  const told = (next: GatewayState) =>
    notify(
      clientId === "pi"
        ? piToggleNotice(next.running)
        : clientId !== "agy"
          ? tr`配置已切换，请重新打开 ${name}`
          : !next.running
            ? tr`已停用，新运行的 agy 恢复直连`
            : agyUnwired(next.agyShell)
              ? agyUnwiredText
              : tr`已接入，请打开新的终端运行 agy`,
    );
  /** Gives the client back; also what settles a change left half done. */
  const stop = () =>
    run(async () => {
      const next = await command("stop_gateway", {
        clientId,
        expectedConfigRevision: state.configRevision,
      });
      update(next);
      told(next);
    });
  /** Takes the client over, whether the gateway ran for pi alone or not at all. */
  const start = () => {
    // Taken over for the first time, what these two are set up with is
    // read into the gateway on the way.
    if (clientId === "grok" && !state.grokManaged) return importGrok();
    if (clientId === "dsh" && !state.dshProfile) return importDsh();
    run(async () => {
      const next = await command("start_gateway", {
        clientId,
        expectedRevision: state.revision,
        expectedConfigRevision: state.configRevision,
      });
      update(next, state.revision);
      told(next);
    });
  };
  /** Runs for pi alone, or stops doing so; a client held is given back first. */
  const forPi = (enabled: boolean) =>
    run(async () => {
      const next = await command("set_gateway_pi_only", {
        clientId,
        enabled,
        expectedRevision: state.revision,
      });
      update(next, state.revision);
      notify(
        !enabled
          ? tr`已停用，pi 接入保留`
          : state.running
            ? tr`${name} 配置已还原，网关仅为 pi 运行`
            : state.listener.runningClients.includes("pi")
              ? tr`已仅为 pi 开启，在 pi 的 /model 选择 vela-${clientId} 模型`
              : tr`已仅为 pi 开启，pi 网关启用后写入接入节点`,
      );
    });
  const turn = (to: Run) => {
    if (to === current) return;
    if (to === "on") start();
    else if (to === "pi") forPi(true);
    else if (current === "pi") forPi(false);
    else stop();
  };

  const mode = (next: GatewayState["mode"]) =>
    run(() => edit({ op: "mode", mode: next }));
  const choose = (provider: Provider) =>
    run(async () => {
      await edit({ op: "select", id: provider.id });
      notify(
        state.running || state.piOnly
          ? tr`已切换供应商，新请求立即生效`
          : clientId === "dsh"
            ? tr`已选择供应商，可在接入面板启用路由`
            : // None writes a file of its client's until its gateway is on:
              // Claude Code's is left alone while it keeps its own login.
              clientId === "agy" || clientId === "pi" || state.officialLogin
              ? tr`已选择供应商，启用网关后生效`
              : tr`文件已切换，请重新打开 ${name}`,
      );
    });
  const runs: [Run, string, string?][] = [
    ["off", tr`停用`],
    ["on", tr`启用`],
    // Running for pi alone, it can be told so and stopped wherever that is.
    ...(piOnlyOffered || current === "pi"
      ? [
          ["pi", tr`仅 pi`, tr`只为 pi 的接入运行网关，不改动客户端配置`] as [
            Run,
            string,
            string,
          ],
        ]
      : []),
  ];
  return { current, runs, turn, stop, mode, choose, importDsh, importGrok };
}
