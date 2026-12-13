import { subscriptions } from "./subscriptions";
import { Suspense, lazy, useCallback, useEffect, useRef, useState } from "react";
import {
  Save,
  RotateCcw,
  Eye,
  EyeOff,
  Braces,
  History,
  ListChecks,
} from "lucide-react";
import { command, local } from "./bridge";
import {
  errorOf,
  type ConfigDocument,
  type AppError,
  type ClientId,
  type ConfigClientId,
} from "./types";
import { useTransientError } from "./transient-error";
import ClientSelection, {
  clientName,
  useClientSelection,
} from "./ClientSelection";
import type { ConfigTreeControl } from "./ConfigTreeSettings";
import type { ConfigTreeNode } from "./config-tree";
import { changes, formatJson, get, type Json } from "./claude-settings";
import {
  codexFields,
  codexTables,
  configClients,
  grokFields,
} from "./config-fields";
import { describeCodexPath, describeGrokPath } from "./config-descriptions";
import Modal from "./Modal";
import { confirmAction } from "./confirmation";
import { useCodeMirrorSurface } from "./codeMirrorLoader";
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
      key={`${clientId}:${home}:${file}`}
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
  file,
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
  const jsonDualMode = clientId === "claude" || clientId === "antigravity";
  const cli = clientId === "antigravity" && file === "cli";
  const [doc, setDoc] = useState<
      (ConfigDocument & { missing?: boolean }) | null
    >(null),
    [text, setText] = useState(""),
    [initialTree, setInitialTree] = useState<{
      text: string;
      tree: ConfigTreeNode;
    } | null>(null),
    // What is wrong with the file or the draft (unreadable, syntax, type)
    // stays until the text changes or reads cleanly; a failed action goes
    // after a while.
    [problem, setProblem] = useState<AppError | null>(null),
    [failure, setFailure] = useTransientError<AppError | null>(null),
    [busy, setBusy] = useState(false),
    [conflict, setConflict] = useState(false),
    [visual, setVisual] = useState(true),
    [revealed, setRevealed] = useState(false),
    [diff, setDiff] = useState(false);
  const error = failure ?? problem;
  const fail = useCallback(
    (e: unknown) => {
      const found = errorOf(e);
      if (found.line != null || draftCodes.includes(found.code))
        setProblem(found);
      else setFailure(found);
    },
    [setFailure],
  );
  const clearErrors = useCallback(() => {
    setProblem(null);
    setFailure(null);
  }, [setFailure]);
  const handleEditorLoadError = useCallback(
    (e: unknown) => setProblem(errorOf(e)),
    [],
  );
  const Surface = useCodeMirrorSurface(!visual, handleEditorLoadError);
  const docRef = useRef(doc),
    textRef = useRef(text),
    treeControlRef = useRef<ConfigTreeControl | null>(null),
    [treePending, setTreePending] = useState(false),
    treePendingRef = useRef(false),
    saveRef = useRef(() => {}),
    loadSeq = useRef(0),
    checkSeq = useRef(0),
    // The newest revision heard while a save was running, judged once it ends.
    heard = useRef<string | null>(null),
    saving = useRef(false);
  docRef.current = doc;
  textRef.current = text;
  treePendingRef.current = treePending;
  const dirty = !!doc && (treePending || text !== doc.text);
  useEffect(() => {
    onDirty(dirty);
    return () => onDirty(false);
  }, [dirty, onDirty]);
  const read = useCallback(
    () =>
      cli
        ? command("read_antigravity_cli_config")
        : clientId === "antigravity"
          ? command("read_antigravity_config")
          : command("read_config", { clientId }),
    [clientId, cli],
  );
  const load = useCallback(async () => {
    const seq = ++loadSeq.current;
    checkSeq.current++;
    treeControlRef.current?.discard();
    try {
      const d = await read();
      // A draft the form cannot read opens in the source editor, with the reason.
      let unreadable: AppError | null = null;
      let loadedTree: { text: string; tree: ConfigTreeNode } | null = null;
      try {
        if (jsonDualMode) get(d.text, []);
        else {
          const tree = await local.command("read_config_tree", {
            format: "toml",
            text: d.text,
          });
          loadedTree = { text: d.text, tree };
        }
      } catch (e) {
        unreadable = jsonDualMode ? { code: "JSON", message: "" } : errorOf(e);
      }
      if (seq !== loadSeq.current) return;
      treeControlRef.current?.discard();
      setDoc(d);
      setText(d.text);
      setInitialTree(loadedTree);
      setFailure(null);
      setProblem(unreadable?.message ? unreadable : null);
      setConflict(false);
      if (unreadable) setVisual(false);
    } catch (e) {
      // Without a document there is nothing else to show, so this stays.
      if (seq === loadSeq.current) setProblem(errorOf(e));
    }
  }, [read, jsonDualMode, setFailure]);
  useEffect(() => {
    void load();
    return () => {
      loadSeq.current++;
    };
  }, [load, home]);
  // Notices can be stale (our own save, a poll of another file), so a draft is
  // only flagged when the file on disk really differs from the one it started from.
  const verify = useCallback(async () => {
    const seq = ++checkSeq.current;
    let disk: string | null = null;
    try {
      disk = (await read()).revision;
    } catch {
      /* An unreadable file is a change too. */
    }
    const current = docRef.current;
    if (seq !== checkSeq.current || !current || disk === current.revision)
      return;
    if (treePendingRef.current || textRef.current !== current.text)
      setConflict(true);
    else void load();
  }, [read, load]);
  const observe = useCallback(
    (next: string) => {
      if (saving.current) {
        heard.current = next;
        return;
      }
      const current = docRef.current;
      if (!current || next === current.revision) return;
      if (treePendingRef.current || textRef.current !== current.text)
        void verify();
      else void load();
    },
    [load, verify],
  );
  const observeRef = useRef(observe);
  observeRef.current = observe;
  useEffect(() => {
    // The CLI file has no notices; Antigravity's are about the app's config.json.
    if (cli) return;
    const events = subscriptions((e) => setFailure(errorOf(e)));
    events.watch("config-state", (s) => {
      if (s.clientId !== clientId) return;
      setDoc((d) => (d ? { ...d, guarded: s.guarded } : d));
      observeRef.current(s.revision);
    });
    return () => {
      events.dispose();
    };
  }, [clientId, cli, setFailure]);
  useEffect(() => {
    if (clientId === "codex") observeRef.current(revision);
  }, [revision, clientId]);
  const save = useCallback(async () => {
    const current = docRef.current;
    if (!current || saving.current) return;
    // Taken before the first wait: a second save started meanwhile would send
    // the revision this one is about to replace.
    saving.current = true;
    heard.current = null;
    try {
      if (treeControlRef.current) {
        try {
          const flushed = await treeControlRef.current.flush();
          textRef.current = current.text.includes("\r\n")
            ? flushed.replace(/\r?\n/g, "\r\n")
            : flushed;
        } catch {
          return;
        }
      }
      if (textRef.current === current.text) return;
      checkSeq.current++;
      const submitted = textRef.current;
      setBusy(true);
      clearErrors();
      const d = await (cli
        ? command("save_antigravity_cli_config", {
            text: submitted,
            expectedRevision: current.revision,
          })
        : clientId === "antigravity"
          ? command("save_antigravity_config", {
              text: submitted,
              expectedRevision: current.revision,
            })
          : command("save_config", {
              clientId,
              text: submitted,
              expectedRevision: current.revision,
            }));
      let restart = clientId === "codex";
      if (clientId === "claude")
        try {
          const before = get(current.text, []) as { [key: string]: Json },
            after = get(d.text, []) as { [key: string]: Json };
          restart = restartKeys.some(
            (key) =>
              JSON.stringify(before[key]) !== JSON.stringify(after[key]),
          );
        } catch {
          restart = true;
        }
      docRef.current = d;
      if (textRef.current === submitted) textRef.current = d.text;
      setDoc(d);
      setText((draft) => (draft === submitted ? d.text : draft));
      setConflict(false);
      onMessage(
        restart
          ? `配置已保存，请重新打开 ${clientName(clientId)}`
          : "配置已保存",
      );
    } catch (e) {
      fail(e);
    } finally {
      saving.current = false;
      setBusy(false);
      const next = heard.current;
      heard.current = null;
      if (next !== null) observe(next);
    }
  }, [clientId, cli, onMessage, observe, clearErrors, fail]);
  saveRef.current = () => {
    void save();
  };
  useEffect(() => {
    const handler = (e: KeyboardEvent) => {
      if (
        !e.defaultPrevented &&
        (e.metaKey || e.ctrlKey) &&
        e.key.toLowerCase() === "s"
      ) {
        e.preventDefault();
        if (dirty && !busy) saveRef.current();
      }
    };
    window.addEventListener("keydown", handler);
    return () => window.removeEventListener("keydown", handler);
  }, [dirty, busy]);
  const validateText = useCallback(
    async (candidate: string) => {
      if (cli)
        await command("validate_antigravity_cli_config", { text: candidate });
      else if (clientId === "antigravity")
        await command("validate_antigravity_config", { text: candidate });
      else await command("validate_config", { clientId, text: candidate });
    },
    [clientId, cli],
  );
  const switchMode = async (next: boolean) => {
    if (!next && treeControlRef.current) {
      try {
        await treeControlRef.current.flush();
      } catch {
        return;
      }
    }
    if (next) {
      try {
        if (jsonDualMode) {
          get(text, []);
          await validateText(text);
        } else {
          const tree = await local.command("read_config_tree", {
            format: "toml",
            text,
          });
          setInitialTree({ text, tree });
        }
        clearErrors();
      } catch (e) {
        // The form cannot take a draft that does not parse.
        setProblem(errorOf(e));
        return;
      }
    }
    setVisual(next);
  };
  const update = (value: string) => {
    setText(
      doc?.text.includes("\r\n") ? value.replace(/\r?\n/g, "\r\n") : value,
    );
    clearErrors();
  };
  let delta: ReturnType<typeof changes> = [];
  if (diff && doc)
    try {
      delta = changes(doc.text, text);
    } catch {
      /* Invalid drafts remain in the source editor. */
    }
  const source = (
    <div className="editor-body">
      {Surface ? (
        <Surface
          mode={jsonDualMode ? "json" : "toml"}
          value={text}
          onChange={update}
          theme={theme}
          maskSecrets={jsonDualMode && !revealed}
          onSave={() => saveRef.current()}
          validateText={validateText}
          ariaLabel={jsonDualMode ? "JSON 编辑器" : "TOML 编辑器"}
        />
      ) : (
        <div className="empty">正在加载编辑器…</div>
      )}
    </div>
  );
  return (
    <section className="config-page">
      <div className="config-heading">
        <ClientSelection
          visibleClients={visibleClients}
          client={clientId}
          select={select}
          disabled={busy}
        />
        <div className="inline">
          {!doc?.missing && (
            <div className="segmented" aria-label="编辑方式">
              <button
                aria-pressed={visual}
                onClick={() => void switchMode(true)}
                disabled={busy}
              >
                可视化
              </button>
              <button
                aria-pressed={!visual}
                onClick={() => void switchMode(false)}
                disabled={busy}
              >
                {jsonDualMode ? "JSON" : "原文"}
              </button>
            </div>
          )}
          <button
            className="primary"
            disabled={!dirty || busy}
            onClick={() => void save()}
          >
            <Save size={15} />
            {busy ? "保存中…" : "保存"}
          </button>
        </div>
      </div>
      <div className="editor-toolbar">
        {clientId === "antigravity" ? (
          <label className="config-file" title={doc?.path}>
            文件
            <select
              aria-label="Antigravity 配置文件"
              value={file}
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
          {jsonDualMode && dirty && (
            <button
              className="icon-button"
              aria-label="查看改动"
              title="查看改动"
              onClick={() => {
                try {
                  changes(doc!.text, text);
                  setDiff(true);
                } catch (e) {
                  // Only a draft that does not parse fails here.
                  setProblem(errorOf(e));
                }
              }}
            >
              <ListChecks size={16} />
            </button>
          )}
          {jsonDualMode && !visual && (
            <>
              <button
                className="icon-button"
                aria-label="格式化 JSON"
                title="格式化 JSON"
                onClick={() => {
                  try {
                    // A draft that does not parse is left as it is.
                    get(text, []);
                    update(formatJson(text));
                  } catch (e) {
                    setProblem(errorOf(e));
                  }
                }}
              >
                <Braces size={16} />
              </button>
              <button
                className="icon-button"
                aria-label={revealed ? "隐藏敏感值" : "显示敏感值"}
                title={revealed ? "隐藏敏感值" : "显示敏感值"}
                onClick={() => setRevealed(!revealed)}
              >
                {revealed ? <EyeOff size={16} /> : <Eye size={16} />}
              </button>
            </>
          )}
          <button
            className="icon-button"
            aria-label="恢复上次配置"
            title="恢复上次配置"
            disabled={!doc?.canRestore || doc.missing || busy}
            onClick={async () => {
              if (
                dirty &&
                !(await confirmAction("恢复上次配置会替换当前草稿。", "恢复"))
              )
                return;
              treeControlRef.current?.discard();
              void (
                cli
                  ? command("read_previous_antigravity_cli_config")
                  : clientId === "antigravity"
                    ? command("read_previous_antigravity_config")
                    : command("read_previous_config", { clientId })
              )
                .then(update)
                .catch((e) => setFailure(errorOf(e)));
            }}
          >
            <History size={16} />
          </button>
          <button
            className="icon-button"
            aria-label={dirty ? "撤销草稿并重新读取" : "重新读取配置"}
            title={dirty ? "撤销草稿并重新读取" : "重新读取配置"}
            disabled={busy}
            onClick={async () => {
              if (
                !dirty ||
                (await confirmAction("重新读取会丢弃未保存的草稿。"))
              )
                void load();
            }}
          >
            <RotateCcw size={16} />
          </button>
        </div>
      </div>
      {conflict && error?.code !== "CONFLICT" && (
        <div className="banner warning" role="alert">
          配置文件已被其他操作修改（如网关接管），草稿已保留。请重新读取后合并。
        </div>
      )}
      {error && (
        <div className="banner error" role="alert">
          {error.message}
          {error.line ? `（第 ${error.line} 行）` : ""}
        </div>
      )}
      {!doc ? (
        <div className="empty">正在读取配置…</div>
      ) : doc.missing ? (
        <div className="empty">
          尚未找到 Antigravity CLI 配置文件，首次运行 agy 后生成
        </div>
      ) : !visual ? (
        source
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
              initialTree={initialTree}
              onChange={update}
              fields={clientId === "codex" ? codexFields : grokFields}
              tables={clientId === "codex" ? codexTables : undefined}
              describe={
                clientId === "codex" ? describeCodexPath : describeGrokPath
              }
              guarded={doc.guarded}
              controlRef={treeControlRef}
              onPendingChange={setTreePending}
            />
          )}
        </Suspense>
      )}
      {diff && (
        <Modal title="配置改动" close={() => setDiff(false)}>
          <div className="config-diff">
            {delta.map((d) => (
              <div key={d.path}>
                <strong>{d.path}</strong>
                <del>{d.before}</del>
                <ins>{d.after}</ins>
              </div>
            ))}
          </div>
        </Modal>
      )}
    </section>
  );
}
