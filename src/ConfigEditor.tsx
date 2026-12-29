import { Suspense, lazy, useCallback, useEffect, useRef, useState } from "react";
import { command } from "./bridge";
import {
  errorOf,
  type ConfigDocument,
  type ClientId,
  type ConfigClientId,
} from "./types";
import { useChangesPreview } from "./config-draft";
import { readTree, useConfigFile } from "./config-file";
import ConfigSource from "./ConfigSource";
import { clientName, useClientSelection } from "./ClientSelection";
import {
  ConfigHeading,
  ConfigProblems,
  DraftTools,
} from "./ConfigToolbar";
import { formatJson, get, type Json } from "./claude-settings";
import {
  codexFields,
  codexTables,
  configClients,
  grokFields,
} from "./config-fields";
import { describeCodexPath, describeGrokPath } from "./config-descriptions";
import { confirmAction } from "./confirmation";
import "./styles/modals-config.css";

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
  const [stored, select] = useClientSelection("config");
  // Antigravity's files go with `agy`, the gateway's name for it.
  const visibleClients = enabledClients
    ? configClients.filter((id) =>
        enabledClients.includes(id === "antigravity" ? "agy" : id),
      )
    : configClients;
  // A choice the instance has off gives way to the first it has on, and is kept.
  const clientId = visibleClients.includes(stored) ? stored : visibleClients[0];
  const [file, setFile] = useState<AntigravityFile>("app");
  const dirty = useRef(false);
  const changed = useCallback(
    (value: boolean) => {
      dirty.current = value;
      props.onDirty(value);
    },
    [props.onDirty],
  );
  // The one shown may not be the one stored: choosing it changes nothing.
  const choose = (id: ConfigClientId) => {
    if (id !== clientId) void select(id, dirty.current);
  };
  const home =
    clientId === "claude"
      ? props.claudeHome
      : clientId === "grok"
        ? props.grokHome
        : props.home;
  if (!clientId)
    return (
      <div className="empty">
        当前实例未启用任何平台，请在设置的“启用平台”中勾选
      </div>
    );
  if (clientId === "dsh")
    return (
      <Suspense fallback={null}>
        <DshConfigEditor
          theme={props.theme}
          visibleClients={visibleClients}
          select={choose}
          onDirty={changed}
          onMessage={props.onMessage}
        />
      </Suspense>
    );
  // pi's files are its own, read by their own commands: none of them is the
  // one document the editor below is made for.
  if (clientId === "pi")
    return (
      <Suspense fallback={null}>
        <PiConfigEditor
          theme={props.theme}
          visibleClients={visibleClients}
          select={choose}
          onDirty={changed}
          onMessage={props.onMessage}
          onOpenAccounts={onOpenPiAccounts}
        />
      </Suspense>
    );
  return (
    <EditorContent
      key={clientId}
      {...props}
      home={home}
      clientId={clientId}
      visibleClients={visibleClients}
      file={file}
      setFile={setFile}
      select={choose}
      onDirty={changed}
    />
  );
}
function EditorContent({
  revision,
  home,
  clientId,
  visibleClients,
  select,
  file: antigravityFile,
  setFile,
  theme,
  onDirty,
  onMessage,
}: Props & {
  /** DSH and pi have editors of their own. */
  clientId: Exclude<ConfigClientId, "dsh" | "pi">;
  visibleClients: readonly ConfigClientId[];
  select: (id: ConfigClientId) => void;
  file: AntigravityFile;
  setFile: (file: AntigravityFile) => void;
}) {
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
        ? `配置已保存，请重新打开 ${clientName(clientId)}`
        : "配置已保存",
    onDirty,
    onMessage,
  });
  const { doc, text, dirty, busy, update, observe } = file;
  useEffect(() => {
    if (clientId === "codex") void observe(revision);
  }, [revision, clientId, observe]);
  const preview = useChangesPreview(doc?.text, text, file.setProblem);
  return (
    <section className="config-page">
      <ConfigHeading
        client={clientId}
        visibleClients={visibleClients}
        select={select}
        busy={busy}
        save={dirty ? () => void file.save() : null}
        modes={
          doc?.missing
            ? null
            : {
                visual: file.visual,
                source: json ? "JSON" : "原文",
                pick: (next) => void file.show(next),
              }
        }
      />
      <div className="editor-toolbar">
        {clientId === "antigravity" ? (
          <label className="config-file" title={doc?.path}>
            文件
            <select
              aria-label="Antigravity 配置文件"
              value={antigravityFile}
              disabled={busy}
              onChange={async (e) => {
                const next = e.target.value as AntigravityFile;
                if (
                  !dirty ||
                  (await confirmAction("切换文件会丢弃未保存的修改。"))
                )
                  setFile(next);
              }}
            >
              <option value="app">App 配置</option>
              <option value="cli">CLI 配置</option>
            </select>
            <span>{cli ? "settings.json" : "config.json"}</span>
          </label>
        ) : (
          <span title={doc?.path}>
            {clientId === "claude" ? "settings.json" : "config.toml"}
          </span>
        )}
        <div className="inline">
          {dirty && <span className="status amber">未保存</span>}
          {json && dirty && preview.button}
          <DraftTools
            dirty={dirty}
            busy={busy}
            json={
              json &&
              !file.visual && {
                format: () => {
                  try {
                    // A draft that does not parse is left as it is.
                    get(text, []);
                    update(formatJson(text));
                  } catch (e) {
                    file.setProblem(errorOf(e));
                  }
                },
                revealed: file.revealed,
                reveal: file.reveal,
              }
            }
            restore={doc?.canRestore && !doc.missing ? file.restore : null}
            reread={() => void file.load()}
          />
        </div>
      </div>
      <ConfigProblems
        changed={file.changed && "配置文件已被其他操作修改（如网关接管）"}
        error={file.error}
      />
      {!doc ? (
        file.loading && <div className="empty">正在读取配置…</div>
      ) : doc.missing ? (
        <div className="empty">
          尚未找到 Antigravity CLI 配置文件，首次运行 agy 后生成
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
          ariaLabel={json ? "JSON 编辑器" : "TOML 编辑器"}
          onLoadError={(e) => file.setProblem(errorOf(e))}
        />
      ) : (
        <Suspense fallback={<div className="empty">正在读取配置…</div>}>
          {clientId === "claude" ? (
            <ClaudeSettings
              text={text}
              onChange={update}
              guarded={doc.guarded}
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
              guarded={doc.guarded}
              controlRef={file.treeControl}
              onPendingChange={file.setTreePending}
            />
          )}
        </Suspense>
      )}
      {preview.modal}
    </section>
  );
}
