import { useCallback, useEffect, useRef, useState } from "react";
import { UserRound } from "lucide-react";
import { command } from "./bridge";
import type { PiFileKey, PiFileView } from "./bridge-contracts";
import { formatJson } from "./claude-settings";
import {
  useChangesPreview,
  useDraftErrors,
  useSaveShortcut,
  withLineEnds,
} from "./config-draft";
import { configClients } from "./config-fields";
import {
  ConfigHeading,
  ConfigProblems,
  DraftTools,
} from "./ConfigToolbar";
import { useCodeMirrorSurface } from "./codeMirrorLoader";
import { confirmAction } from "./confirmation";
import { useDirtyReport } from "./draft-report";
import PiModels from "./PiModels";
import PiSettings from "./PiSettings";
import { jsonc, piSecret, piSecretKey, piSyntax } from "./pi-config";
import { subscriptions } from "./subscriptions";
import { errorOf, type ConfigClientId } from "./types";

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
  const { error, setProblem, setFailure, fail, clearErrors } =
    useDraftErrors(draftCodes);
  const [busy, setBusy] = useState(false);
  const [conflict, setConflict] = useState(false);
  const [visual, setVisual] = useState(true);
  const [revealed, setRevealed] = useState(false);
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
  const handleEditorLoadError = useCallback(
    (e: unknown) => setProblem(errorOf(e)),
    [setProblem],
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
    [setFailure, setProblem],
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
    [show, setProblem],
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
  useSaveShortcut(dirty && !busy, () => void save());
  const update = (value: string) => {
    setText(withLineEnds(doc?.text, value));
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
  const restore = () =>
    void command("read_previous_pi_file", { key })
      .then((previous) => update(previous.text))
      .catch((e) => setFailure(errorOf(e)));
  const preview = useChangesPreview(
    doc?.text,
    text,
    setProblem,
    piSecret,
    jsonc(key),
  );
  return (
    <section className="config-page dsh-config-page pi-config-page">
      <ConfigHeading
        client="pi"
        visibleClients={visibleClients}
        select={select}
        busy={busy}
        save={!editable ? undefined : dirty ? () => void save() : null}
        modes={editable ? { visual, source: "JSON", pick: switchMode } : null}
      />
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
          {editable && dirty && preview.button}
          <DraftTools
            dirty={dirty}
            busy={busy}
            json={
              editable &&
              !visual && {
                format: () => {
                  const wrong = piSyntax(text, key);
                  if (wrong) setProblem(wrong);
                  else update(formatJson(text));
                },
                revealed,
                reveal: setRevealed,
              }
            }
            restore={
              !editable ? undefined : doc?.canRestore ? restore : null
            }
            reread={() => void load(key)}
          />
        </div>
      </div>
      {doc?.warning && (
        <div className="banner warning" role="status">
          {doc.warning}
        </div>
      )}
      <ConfigProblems
        changed={conflict && "配置文件已被其他程序修改"}
        error={error}
      />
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
            onSave={() => void save()}
            validateText={validateText}
            onChange={update}
          />
        ) : (
          <div className="empty">正在加载编辑器…</div>
        )}
      </div>
      {preview.modal}
    </section>
  );
}
