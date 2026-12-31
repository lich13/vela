import { tr } from "./i18n";
import { Suspense, lazy, useEffect, useState } from "react";
import {
  errorOf,
  type ConfigDocument,
  type ClientId,
  type ConfigClientId,
} from "./types";
import { readTree, useConfigFile } from "./config-file";
import ConfigSource from "./ConfigSource";
import { clientName } from "./ClientSelection";
import ConfigFrame, { ConfigWaiting, type Platforms } from "./ConfigFrame";
import { get, type Json } from "./claude-settings";
import {
  codexFields,
  codexTables,
  configClients,
  grokFields,
} from "./config-fields";
import { describeCodexPath, describeGrokPath } from "./config-descriptions";
import { settleDrafts } from "./drafts";
import PageBar from "./PageBar";
import { useCommand } from "./pinned";
import { usePreferredClient } from "./preferred-client";
import Skeleton from "./Skeleton";
import "./styles/config.css";

const DshConfigEditor = lazy(() => import("./DshConfigEditor"));
const PiConfigEditor = lazy(() => import("./PiConfigEditor"));
const ClaudeSettings = lazy(() => import("./ClaudeSettings"));
const AntigravitySettings = lazy(() => import("./AntigravitySettings"));
const AntigravityCliSettings = lazy(() => import("./AntigravityCliSettings"));
const ConfigTreeSettings = lazy(() => import("./ConfigTreeSettings"));

type Props = {
  revision: string;
  home: string;
  claudeHome: string;
  grokHome: string;
  theme: "light" | "dark";
  onDirty: (value: boolean) => void;
  onMessage: (s: string) => void;
  /** The platforms the instance shown has on; every one where it is not said. */
  enabledClients?: readonly ClientId[];
  /** Opens pi's logins on the accounts page. */
  onOpenPiAccounts?: () => void;
};
/** Antigravity keeps two files: the app's and the `agy` CLI's. */
type AntigravityFile = "app" | "cli";
/** Codes of errors that describe the draft itself rather than an action. */
const draftCodes = ["TOML", "JSON", "YAML", "CONFIG_TYPE"];
/** Claude settings whose change asks for Claude Code to be opened again. */
const restartKeys = [
  "model",
  "env",
  "effortLevel",
  "modelSettings",
  "promptCacheTtl",
  "subagentPromptCacheTtl",
];

/** Whether what a save changed in Claude's settings takes effect only then. */
function restarts(before: ConfigDocument, after: ConfigDocument) {
  try {
    const was = get(before.text, []) as { [key: string]: Json },
      is = get(after.text, []) as { [key: string]: Json };
    return restartKeys.some(
      (key) => JSON.stringify(was[key]) !== JSON.stringify(is[key]),
    );
  } catch {
    return true;
  }
}

export default function ConfigEditor({
  enabledClients,
  onOpenPiAccounts,
  ...props
}: Props) {
  // Antigravity's files go with `agy`, the gateway's name for it.
  const visibleClients = enabledClients
    ? configClients.filter((id) =>
        enabledClients.includes(id === "antigravity" ? "agy" : id),
      )
    : configClients;
  const [clientId, prefer] = usePreferredClient(visibleClients);
  const [file, setFile] = useState<AntigravityFile>("app");
  const choose = async (id: ConfigClientId) => {
    if (
      id !== clientId &&
      (await settleDrafts(tr`切换客户端会丢弃未保存的修改。`))
    )
      prefer(id);
  };
  const home =
    clientId === "claude"
      ? props.claudeHome
      : clientId === "grok"
        ? props.grokHome
        : props.home;
  if (!clientId)
    return (
      <section className="page">
        <PageBar title={tr`配置`} />
        <div className="empty">
          {tr`当前实例未启用任何平台，请在设置的“启用平台”中勾选`}
        </div>
      </section>
    );
  const shared = {
    platforms: { client: clientId, visibleClients, select: choose },
    theme: props.theme,
    onDirty: props.onDirty,
    onMessage: props.onMessage,
  };
  // DSH's and pi's files are their own, read by their own commands: none of
  // them is the one document the editor below is made for.
  return (
    <Suspense fallback={<ConfigWaiting platforms={shared.platforms} />}>
      {clientId === "dsh" ? (
        <DshConfigEditor {...shared} />
      ) : clientId === "pi" ? (
        <PiConfigEditor {...shared} onOpenAccounts={onOpenPiAccounts} />
      ) : (
        <Editor
          key={clientId}
          {...shared}
          revision={props.revision}
          home={home}
          clientId={clientId}
          antigravityFile={file}
          setFile={setFile}
        />
      )}
    </Suspense>
  );
}

function Editor({
  revision,
  home,
  clientId,
  antigravityFile,
  setFile,
  platforms,
  theme,
  onDirty,
  onMessage,
}: Pick<Props, "revision" | "home" | "theme" | "onDirty" | "onMessage"> & {
  platforms: Platforms;
  /** DSH and pi have editors of their own. */
  clientId: Exclude<ConfigClientId, "dsh" | "pi">;
  antigravityFile: AntigravityFile;
  setFile: (file: AntigravityFile) => void;
}) {
  const command = useCommand();
  // Claude and Antigravity keep JSON; Codex and Grok keep TOML, read by Rust.
  const json = clientId === "claude" || clientId === "antigravity";
  const cli = clientId === "antigravity" && antigravityFile === "cli";
  const validate = async (text: string) => {
    if (cli) await command("validate_antigravity_cli_config", { text });
    else if (clientId === "antigravity")
      await command("validate_antigravity_config", { text });
    else await command("validate_config", { clientId, text });
  };
  const file = useConfigFile<ConfigDocument & { missing?: boolean }>({
    id: cli ? "cli" : home,
    // The CLI file has no notices; Antigravity's are about the app's config.json.
    watched: cli ? undefined : clientId,
    read: () =>
      cli
        ? command("read_antigravity_cli_config")
        : clientId === "antigravity"
          ? command("read_antigravity_config")
          : command("read_config", { clientId }),
    save: (doc, text) => {
      const args = { text, expectedRevision: doc.revision };
      return cli
        ? command("save_antigravity_cli_config", args)
        : clientId === "antigravity"
          ? command("save_antigravity_config", args)
          : command("save_config", { clientId, ...args });
    },
    previous: () =>
      cli
        ? command("read_previous_antigravity_cli_config")
        : clientId === "antigravity"
          ? command("read_previous_antigravity_config")
          : command("read_previous_config", { clientId }),
    parse: (text, doc) => {
      if (!json) return readTree("toml", text);
      // Refuses what is not a JSON object.
      if (!doc.missing) get(text, []);
      return null;
    },
    validate: json ? validate : undefined,
    draftCodes,
    saved: (doc, before) =>
      clientId === "codex" || (clientId === "claude" && restarts(before, doc))
        ? tr`配置已保存，请重新打开 ${clientName(clientId)}`
        : tr`配置已保存`,
    onDirty,
    onMessage,
  });
  const { doc, text, update, observe } = file;
  useEffect(() => {
    if (clientId === "codex") void observe(revision);
  }, [revision, clientId, observe]);
  const name =
    clientId === "claude" || cli
      ? "settings.json"
      : clientId === "antigravity"
        ? "config.json"
        : "config.toml";
  return (
    <ConfigFrame
      platforms={platforms}
      file={file}
      source={doc?.missing ? undefined : json ? "JSON" : tr`原文`}
      json={json ? {} : undefined}
      restore={!!doc?.canRestore && !doc.missing}
      files={
        <>
          {clientId === "antigravity" && (
            <select
              aria-label={tr`Antigravity 配置文件`}
              value={antigravityFile}
              disabled={file.busy}
              onChange={async (e) => {
                const next = e.target.value as AntigravityFile;
                if (await settleDrafts(tr`切换文件会丢弃未保存的修改。`))
                  setFile(next);
              }}
            >
              <option value="app">{tr`App 配置`}</option>
              <option value="cli">{tr`CLI 配置`}</option>
            </select>
          )}
          <span className="config-name" title={doc?.path}>
            {name}
          </span>
        </>
      }
    >
      {doc?.missing ? (
        <div className="empty">
          {tr`尚未找到 Antigravity CLI 配置文件，首次运行 agy 后生成`}
        </div>
      ) : !file.visual ? (
        <ConfigSource
          mode={json ? "json" : "toml"}
          value={text}
          onChange={update}
          theme={theme}
          maskSecrets={json && !file.revealed}
          onSave={() => void file.save()}
          validateText={validate}
          ariaLabel={json ? tr`JSON 编辑器` : tr`TOML 编辑器`}
          onLoadError={(e) => file.setProblem(errorOf(e))}
        />
      ) : (
        <Suspense fallback={<Skeleton rows={6} label={tr`正在读取配置…`} />}>
          {clientId === "claude" ? (
            <ClaudeSettings
              text={text}
              onChange={update}
              guarded={!!doc?.guarded}
            />
          ) : cli ? (
            <AntigravityCliSettings text={text} onChange={update} />
          ) : clientId === "antigravity" ? (
            <AntigravitySettings text={text} onChange={update} />
          ) : (
            <ConfigTreeSettings
              format="toml"
              text={text}
              initialTree={file.seed}
              onChange={update}
              fields={clientId === "codex" ? codexFields : grokFields}
              tables={clientId === "codex" ? codexTables : undefined}
              describe={
                clientId === "codex" ? describeCodexPath : describeGrokPath
              }
              models={clientId === "codex" ? "codex" : undefined}
              guarded={doc?.guarded}
              controlRef={file.treeControl}
              onPendingChange={file.setTreePending}
            />
          )}
        </Suspense>
      )}
    </ConfigFrame>
  );
}
