import { useCallback, useEffect, useRef, useState } from "react";
import {
  Braces,
  Eye,
  EyeOff,
  History,
  ListChecks,
  RotateCcw,
  Save,
  UserRound,
} from "lucide-react";
import { command } from "./bridge";
import type { PiFileKey, PiFileView } from "./bridge-contracts";
import ClientSelection from "./ClientSelection";
import { changes } from "./claude-settings";
import { configClients } from "./config-fields";
import { useCodeMirrorSurface } from "./codeMirrorLoader";
import { confirmAction } from "./confirmation";
import { useDirtyReport } from "./draft-report";
import Modal from "./Modal";
import PiModels from "./PiModels";
import PiSettings from "./PiSettings";
import {
  jsonc,
  piFormat,
  piSecret,
  piSecretKey,
  piSyntax,
} from "./pi-config";
import { subscriptions } from "./subscriptions";
import { useTransientError } from "./transient-error";
import { errorOf, type AppError, type ConfigClientId } from "./types";

const files: PiFileKey[] = ["settings", "models", "auth"];
const names: Record<PiFileKey, string> = {
  settings: "settings.json",
  models: "models.json",
  auth: "auth.json",
};
const saved: Record<PiFileKey, string> = {
  settings: "settings.json 已保存，新会话生效",
  models: "models.json 已保存，pi 下次打开 /model 时生效",
  auth: "",
};
/** Codes of errors that describe the draft itself rather than an action. */
const draftCodes = ["JSON", "CONFIG_TYPE", "MANAGED"];

type Login = { type?: string; expired?: boolean | null };
const kinds: Record<string, string> = {
  oauth: "登录",
  api_key: "API Key",
};

/** auth.json as the summary Vela gives of it: who is signed in, and how. */
function AuthSummary({
  text,
  openAccounts,
}: {
  text: string;
  openAccounts?: () => void;
}) {
  let logins: [string, Login][] | null = null;
  try {
    const value: unknown = JSON.parse(text);
    if (value && typeof value === "object" && !Array.isArray(value))
      logins = Object.entries(value as Record<string, Login>);
  } catch {
    /* The summary says why the file could not be read. */
  }
  return (
    <div className="claude-settings pi-auth-summary">
      <div className="settings-content">
        {!logins ? (
          <div className="empty">{text}</div>
        ) : logins.length === 0 ? (
          <div className="empty">auth.json 暂无登录</div>
        ) : (
          logins.map(([provider, login]) => (
            <div className="setting-row" key={provider}>
              <span>{provider}</span>
              <div className="setting-value">
                <span className="config-readonly">
                  {kinds[login.type ?? ""] ?? "未知"}
                </span>
                {login.type === "oauth" && login.expired != null && (
                  <span
                    className={login.expired ? "status amber" : "status"}
                  >
                    {login.expired ? "已过期" : "有效"}
                  </span>
                )}
              </div>
            </div>
          ))
        )}
        {openAccounts && (
          <div className="form-actions">
            <button className="secondary" onClick={openAccounts}>
              <UserRound size={14} />
              到账号页管理
            </button>
          </div>
        )}
      </div>
    </div>
  );
}

/**
 * pi's three files: settings.json and models.json as forms or as their
 * text, auth.json as a summary of its logins. A file changed outside while
 * a draft is open keeps the draft and says so.
 */
export default function PiConfigEditor({
  select,
  visibleClients = configClients,
  theme,
  onDirty,
  onMessage,
  onOpenAccounts,
}: {
  select: (id: ConfigClientId) => void;
  /** The switcher's platforms; every one where it is not said. */
  visibleClients?: readonly ConfigClientId[];
  theme: "light" | "dark";
  onDirty: (dirty: boolean) => void;
  onMessage: (message: string) => void;
  /** Opens pi's logins on the accounts page. */
  onOpenAccounts?: () => void;
}) {
  const [key, setKey] = useState<PiFileKey>("settings");
  const [doc, setDoc] = useState<PiFileView | null>(null);
  const [text, setText] = useState("");
  // What is wrong with the file or the draft stays until the text changes or
  // reads cleanly; a failed action goes after a while.
  const [problem, setProblem] = useState<AppError | null>(null);
  const [failure, setFailure] = useTransientError<AppError | null>(null);
  const error = failure ?? problem;
  const [busy, setBusy] = useState(false);
  const [conflict, setConflict] = useState(false);
  const [visual, setVisual] = useState(true);
  const [revealed, setRevealed] = useState(false);
  const [diff, setDiff] = useState(false);
  const docRef = useRef(doc),
    textRef = useRef(text),
    keyRef = useRef(key),
    loadSeq = useRef(0),
    checkSeq = useRef(0),
    saving = useRef(false),
    // A notice heard while a save was running, judged once it ends.
    heard = useRef(false);
  docRef.current = doc;
  textRef.current = text;
  keyRef.current = key;
  const editable = !!doc && !doc.readOnly;
  const dirty = editable && text !== doc.text;
  useDirtyReport(dirty, onDirty);
  const clearErrors = useCallback(() => {
    setProblem(null);
    setFailure(null);
  }, [setFailure]);
  const fail = useCallback(
    (e: unknown) => {
      const found = errorOf(e);
      if (found.line != null || draftCodes.includes(found.code))
        setProblem(found);
      else setFailure(found);
    },
    [setFailure],
  );
  const handleEditorLoadError = useCallback(
    (e: unknown) => setProblem(errorOf(e)),
    [],
  );
  const Surface = useCodeMirrorSurface(
    editable && !visual,
    handleEditorLoadError,
  );
  const show = useCallback(
    (next: PiFileView) => {
      setDoc(next);
      setText(next.text);
      setConflict(false);
      // A draft the form cannot read opens in the source editor, with the reason.
      const unreadable = next.readOnly ? null : piSyntax(next.text, next.key);
      setProblem(unreadable);
      if (unreadable) setVisual(false);
      setFailure(null);
    },
    [setFailure],
  );
  const load = useCallback(
    async (file: PiFileKey) => {
      const seq = ++loadSeq.current;
      checkSeq.current++;
      try {
        const next = await command("read_pi_file", { key: file });
        if (seq === loadSeq.current) show(next);
      } catch (e) {
        // Without a document there is nothing else to show, so this stays.
        if (seq === loadSeq.current) {
          setDoc(null);
          setProblem(errorOf(e));
        }
      }
    },
    [show],
  );
  useEffect(() => {
    void load(key);
    return () => {
      loadSeq.current++;
    };
  }, [key, load]);
  // A notice covers all three files, so it is only acted on once the file
  // shown really differs from the one the draft started from.
  const verify = useCallback(async () => {
    const seq = ++checkSeq.current;
    let next: PiFileView | null = null;
    try {
      next = await command("read_pi_file", { key: keyRef.current });
    } catch {
      /* An unreadable file is a change too. */
    }
    const current = docRef.current;
    if (seq !== checkSeq.current || !current) return;
    if (next?.key === current.key && next.revision === current.revision)
      return;
    if (!current.readOnly && textRef.current !== current.text)
      setConflict(true);
    else if (next?.key === current.key) show(next);
    else void load(keyRef.current);
  }, [load, show]);
  useEffect(() => {
    const events = subscriptions((e) => setFailure(errorOf(e)));
    events.watch("config-state", (s) => {
      if (s.clientId !== "pi") return;
      if (saving.current) heard.current = true;
      else void verify();
    });
    return () => events.dispose();
  }, [verify, setFailure]);
  const save = useCallback(async () => {
    const current = docRef.current;
    if (!current || current.readOnly || saving.current) return;
    const submitted = textRef.current;
    if (submitted === current.text) return;
    saving.current = true;
    heard.current = false;
    checkSeq.current++;
    setBusy(true);
    clearErrors();
    try {
      const next = await command("save_pi_file", {
        key: current.key,
        text: submitted,
        expectedRevision: current.revision,
      });
      docRef.current = next;
      setDoc(next);
      setText((draft) => (draft === submitted ? next.text : draft));
      setConflict(false);
      onMessage(saved[next.key]);
    } catch (e) {
      fail(e);
    } finally {
      saving.current = false;
      setBusy(false);
      if (heard.current) {
        heard.current = false;
        void verify();
      }
    }
  }, [clearErrors, fail, onMessage, verify]);
  const saveRef = useRef(save);
  saveRef.current = save;
  useEffect(() => {
    const handler = (e: KeyboardEvent) => {
      if (
        !e.defaultPrevented &&
        (e.metaKey || e.ctrlKey) &&
        e.key.toLowerCase() === "s"
      ) {
        e.preventDefault();
        if (dirty && !busy) void saveRef.current();
      }
    };
    window.addEventListener("keydown", handler);
    return () => window.removeEventListener("keydown", handler);
  }, [dirty, busy]);
  const update = (value: string) => {
    setText(
      doc?.text.includes("\r\n") ? value.replace(/\r?\n/g, "\r\n") : value,
    );
    clearErrors();
  };
  const validateText = useCallback(async (candidate: string) => {
    const wrong = piSyntax(candidate, keyRef.current);
    if (wrong) throw wrong;
  }, []);
  const switchMode = (next: boolean) => {
    if (next) {
      const wrong = piSyntax(text, key);
      // The form cannot take a draft that does not parse.
      if (wrong) return setProblem(wrong);
      clearErrors();
    }
    setVisual(next);
  };
  async function switchFile(next: PiFileKey) {
    if (next === key) return;
    if (dirty && !(await confirmAction("切换文件会丢弃未保存的修改。")))
      return;
    setDoc(null);
    setText("");
    setConflict(false);
    clearErrors();
    setKey(next);
  }
  let delta: ReturnType<typeof changes> = [];
  if (diff && doc)
    try {
      delta = changes(doc.text, text, piSecret, jsonc(key));
    } catch {
      /* Invalid drafts remain in the source editor. */
    }
  return (
    <section className="config-page dsh-config-page pi-config-page">
      <div className="config-heading">
        <ClientSelection
          visibleClients={visibleClients}
          client="pi"
          select={select}
          disabled={busy}
        />
        <div className="inline">
          {editable && (
            <div className="segmented" aria-label="编辑方式">
              <button
                aria-pressed={visual}
                disabled={busy}
                onClick={() => switchMode(true)}
              >
                可视化
              </button>
              <button
                aria-pressed={!visual}
                disabled={busy}
                onClick={() => switchMode(false)}
              >
                JSON
              </button>
            </div>
          )}
          {editable && (
            <button
              className="primary"
              disabled={!dirty || busy}
              onClick={() => void save()}
            >
              <Save size={15} />
              {busy ? "保存中…" : "保存"}
            </button>
          )}
        </div>
      </div>
      <div className="editor-toolbar">
        <div className="dsh-file-selectors">
          <label>
            文件
            <select
              aria-label="pi 配置文件"
              value={key}
              disabled={busy}
              onChange={(e) => void switchFile(e.target.value as PiFileKey)}
            >
              {files.map((file) => (
                <option key={file} value={file}>
                  {names[file]}
                </option>
              ))}
            </select>
          </label>
        </div>
        <span>
          {names[key]}
          {doc?.readOnly && " · 只读"}
          {dirty && <span className="status amber"> · 未保存</span>}
        </span>
        <div className="inline">
          {editable && dirty && (
            <button
              className="icon-button"
              aria-label="查看改动"
              title="查看改动"
              onClick={() => {
                try {
                  changes(doc!.text, text, piSecret, jsonc(key));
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
          {editable && !visual && (
            <>
              <button
                className="icon-button"
                aria-label="格式化 JSON"
                title="格式化 JSON"
                onClick={() => {
                  const wrong = piSyntax(text, key);
                  if (wrong) setProblem(wrong);
                  else update(piFormat(text));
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
          {editable && (
            <button
              className="icon-button"
              aria-label="恢复上次配置"
              title="恢复上次配置"
              disabled={!doc?.canRestore || busy}
              onClick={async () => {
                if (
                  dirty &&
                  !(await confirmAction("恢复上次配置会替换当前草稿。", "恢复"))
                )
                  return;
                void command("read_previous_pi_file", { key })
                  .then((previous) => update(previous.text))
                  .catch((e) => setFailure(errorOf(e)));
              }}
            >
              <History size={16} />
            </button>
          )}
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
                void load(key);
            }}
          >
            <RotateCcw size={16} />
          </button>
        </div>
      </div>
      {conflict && error?.code !== "CONFLICT" && (
        <div className="banner warning" role="alert">
          配置文件已被其他程序修改，草稿已保留。请重新读取后合并。
        </div>
      )}
      {doc?.warning && (
        <div className="banner warning" role="status">
          {doc.warning}
        </div>
      )}
      {error && (
        <div className="banner error" role="alert">
          {error.message}
          {error.line ? `（第 ${error.line} 行）` : ""}
        </div>
      )}
      <div className="dsh-source-editor">
        {!doc ? (
          !error && <div className="empty">正在读取配置…</div>
        ) : doc.readOnly ? (
          <AuthSummary text={doc.text} openAccounts={onOpenAccounts} />
        ) : visual ? (
          key === "models" ? (
            <PiModels
              text={text}
              onChange={update}
              managedNode={doc.managedNode}
            />
          ) : (
            <PiSettings text={text} onChange={update} />
          )
        ) : Surface ? (
          <Surface
            mode="json"
            ariaLabel="pi 配置内容"
            value={text}
            theme={theme}
            editable={!busy}
            maskSecrets={!revealed}
            secretKey={piSecretKey}
            onSave={() => void saveRef.current()}
            validateText={validateText}
            onChange={update}
          />
        ) : (
          <div className="empty">正在加载编辑器…</div>
        )}
      </div>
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
