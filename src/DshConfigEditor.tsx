import { preferredDshProfile, rememberDshProfile } from "./dsh-profile";
import { useCallback, useEffect, useRef, useState } from "react";
import { Save, RotateCcw, History } from "lucide-react";
import { command, local } from "./bridge";
import { useSaveShortcut, withLineEnds } from "./config-draft";
import { useDirtyReport } from "./draft-report";
import type { DshFileKey, DshFileView } from "./bridge-contracts";
import ClientSelection from "./ClientSelection";
import { configClients } from "./config-fields";
import ConfigTreeSettings, {
  type ConfigTreeControl,
} from "./ConfigTreeSettings";
import type { ConfigTreeNode } from "./config-tree";
import { errorOf, type ConfigClientId } from "./types";
import { useTransientError } from "./transient-error";
import { confirmAction } from "./confirmation";
import Modal from "./Modal";
import { useCodeMirrorSurface } from "./codeMirrorLoader";

const names: Record<DshFileKey, string> = {
  profilePatch: "profile · cordis.patch.yml",
  homePatch: "home · cordis.patch.yml",
  settings: "旧版 settings.yaml",
  environment: ".env · 只读",
  credentials: ".credentials.yaml · 只读",
};

/**
 * Codes of errors that describe the draft itself rather than an action. DSH
 * reports YAML syntax, document shape and duplicate keys as `CONFIG`, without
 * a line.
 */
const draftCodes = ["TOML", "JSON", "YAML", "CONFIG_TYPE", "CONFIG"];

export default function DshConfigEditor({
  select,
  visibleClients = configClients,
  theme,
  onDirty,
  onMessage,
}: {
  select: (id: ConfigClientId) => void;
  /** The switcher's platforms; every one where it is not said. */
  visibleClients?: readonly ConfigClientId[];
  theme: "light" | "dark";
  onDirty: (dirty: boolean) => void;
  onMessage: (message: string) => void;
}) {
  const [profile, setProfile] = useState(preferredDshProfile);
  const [key, setKey] = useState<DshFileKey>("profilePatch");
  const [doc, setDoc] = useState<DshFileView | null>(null);
  const normalizedSelection = useRef<{
    profile: string;
    key: DshFileKey;
  } | null>(null);
  const [choices, setChoices] = useState<
    Pick<DshFileView, "profiles" | "files">
  >({
    profiles: [],
    files: ["profilePatch"],
  });
  const [text, setText] = useState("");
  const [initialTree, setInitialTree] = useState<{
    text: string;
    tree: ConfigTreeNode;
  } | null>(null);
  // What is wrong with the file or the draft (unreadable, YAML syntax) stays
  // until the text changes or reads cleanly; a failed action goes after a while.
  const [problem, setProblem] = useState("");
  const [failure, setFailure] = useTransientError();
  const error = failure || problem;
  const clearErrors = useCallback(() => {
    setProblem("");
    setFailure("");
  }, [setFailure]);
  const fail = (e: unknown) => {
    const found = errorOf(e);
    if (found.line != null || draftCodes.includes(found.code))
      setProblem(found.message);
    else setFailure(found.message);
  };
  const edit = (next: string) => {
    setText(withLineEnds(doc?.text, next));
    setProblem("");
  };
  const [busy, setBusy] = useState(false);
  const saving = useRef(false);
  const refocus = useRef<HTMLElement | null>(null);
  const [loading, setLoading] = useState(false);
  const [previous, setPrevious] = useState<string | null>(null);
  const handleEditorLoadError = useCallback(
    (e: unknown) => setProblem(errorOf(e).message),
    [],
  );
  const treeControlRef = useRef<ConfigTreeControl | null>(null);
  const [treePending, setTreePending] = useState(false);
  const dirty = !!doc && !doc.readOnly && (treePending || text !== doc.text);
  const [visual, setVisual] = useState(true);
  // The YAML files have a visual form; `.env` and the credentials file do not.
  const yaml =
    !!doc && !doc.readOnly && key !== "environment" && key !== "credentials";
  const Surface = useCodeMirrorSurface(
    !!doc && (!yaml || !visual),
    handleEditorLoadError,
  );
  async function switchMode(next: boolean) {
    if (!next && treeControlRef.current) {
      try {
        await treeControlRef.current.flush();
      } catch {
        return;
      }
    }
    if (next)
      try {
        const tree = await local.command("read_config_tree", {
          format: "yaml",
          text,
        });
        setInitialTree({ text, tree });
        clearErrors();
      } catch (e) {
        setProblem(errorOf(e).message);
        return;
      }
    setVisual(next);
  }
  useDirtyReport(dirty, onDirty);
  useEffect(() => {
    const normalized = normalizedSelection.current;
    normalizedSelection.current = null;
    if (normalized?.profile === profile && normalized.key === key) return;
    let gone = false;
    setLoading(true);
    clearErrors();
    void command("read_dsh_file", { profile: profile || null, key })
      .then(async (value) => {
        const isYaml =
          !value.readOnly &&
          value.key !== "environment" &&
          value.key !== "credentials";
        let loadedTree: { text: string; tree: ConfigTreeNode } | null = null;
        let unreadable = "";
        if (isYaml) {
          try {
            const tree = await local.command("read_config_tree", {
              format: "yaml",
              text: value.text,
            });
            loadedTree = { text: value.text, tree };
          } catch (e) {
            unreadable = errorOf(e).message;
          }
        }
        if (!gone) {
          if (profile !== (value.profile ?? "") || key !== value.key) {
            normalizedSelection.current = {
              profile: value.profile ?? "",
              key: value.key,
            };
          }
          setDoc(value);
          setChoices(value);
          setText(value.text);
          setInitialTree(loadedTree);
          if (unreadable) {
            setVisual(false);
            setProblem(unreadable);
          }
          setProfile(value.profile ?? "");
          setKey(value.key);
          setLoading(false);
        }
      })
      .catch((e) => {
        if (!gone) {
          // Without a document there is nothing else to show, so this stays.
          setProblem(errorOf(e).message);
          setDoc(null);
        }
      })
      .finally(() => {
        if (!gone) setLoading(false);
      });
    return () => {
      gone = true;
    };
  }, [profile, key]);
  async function switchFile(nextProfile: string, nextKey: DshFileKey) {
    const selectedKey =
      !nextProfile && nextKey === "profilePatch" ? "homePatch" : nextKey;
    if (nextProfile === profile && selectedKey === key) {
      if (!doc) await reload();
      return;
    }
    if (
      dirty &&
      !(await confirmAction("切换文件或 profile 会丢弃未保存的修改。"))
    )
      return;
    treeControlRef.current?.discard();
    setDoc(null);
    setText("");
    setInitialTree(null);
    setPrevious(null);
    rememberDshProfile(nextProfile);
    setProfile(nextProfile);
    setKey(selectedKey);
  }
  async function save(restore = false) {
    if (!doc || busy || loading || doc.readOnly || saving.current) return;
    // Taken before the first wait: a second save started meanwhile would send
    // the revision this one is about to replace.
    saving.current = true;
    // The editor takes nothing more in while this is out, as what the file
    // comes back with replaces the draft; it gives the focus up with that.
    const focused = document.activeElement;
    if (!restore) setBusy(true);
    try {
      let currentText = text;
      if (!restore && treeControlRef.current) {
        try {
          currentText = await treeControlRef.current.flush();
        } catch {
          return;
        }
      }
      if (
        restore &&
        !(await confirmAction(
          "恢复上一版会替换当前文件和未保存草稿，是否继续？",
          "恢复",
        ))
      )
        return;
      if (restore) {
        treeControlRef.current?.discard();
      }
      if (restore) setBusy(true);
      clearErrors();
      const args = {
        profile: profile || null,
        key,
        expectedRevision: doc.revision,
      };
      const next = restore
        ? await command("restore_dsh_file", args)
        : await command("save_dsh_file", { ...args, text: currentText });
      setInitialTree(null);
      setDoc(next);
      setChoices(next);
      setText(next.text);
      setPrevious(null);
      onMessage(restore ? "DSH 配置已恢复" : "DSH 配置已保存");
    } catch (e) {
      fail(e);
    } finally {
      saving.current = false;
      refocus.current = focused instanceof HTMLElement ? focused : null;
      setBusy(false);
    }
  }
  useEffect(() => {
    if (busy) return;
    if (document.activeElement === document.body) refocus.current?.focus();
    refocus.current = null;
  }, [busy]);
  useSaveShortcut(dirty && !busy && !loading, () => void save());
  async function reload() {
    if (dirty && !(await confirmAction("重新读取会丢弃未保存草稿。"))) return;
    treeControlRef.current?.discard();
    setBusy(true);
    clearErrors();
    try {
      const next = await command("read_dsh_file", {
        profile: profile || null,
        key,
      });
      setInitialTree(null);
      setDoc(next);
      setChoices(next);
      setText(next.text);
    } catch (e) {
      setFailure(errorOf(e).message);
    } finally {
      setBusy(false);
    }
  }
  return (
    <section className="config-page dsh-config-page">
      <div className="config-heading">
        <ClientSelection
          visibleClients={visibleClients}
          client="dsh"
          select={select}
          disabled={busy || loading}
        />
        {yaml && (
          <div className="segmented" aria-label="编辑方式">
            <button
              aria-pressed={visual}
              disabled={busy || loading}
              onClick={() => void switchMode(true)}
            >
              可视化
            </button>
            <button
              aria-pressed={!visual}
              disabled={busy || loading}
              onClick={() => void switchMode(false)}
            >
              原文
            </button>
          </div>
        )}
      </div>
      <div className="editor-toolbar">
        <div className="dsh-file-selectors">
          <label>
            profile
            <select
              aria-label="DSH 配置 profile"
              value={profile}
              disabled={busy || loading}
              onChange={(e) => void switchFile(e.target.value, "profilePatch")}
            >
              <option value="">请选择 profile</option>
              {choices.profiles.map((p) => (
                <option key={p}>{p}</option>
              ))}
            </select>
          </label>
          {choices.files.some((file) => file !== "profilePatch") && (
            <label>
              高级文件
              <select
                aria-label="DSH 配置文件"
                value={key}
                disabled={busy || loading}
                onChange={(e) =>
                  void switchFile(profile, e.target.value as DshFileKey)
                }
              >
                {choices.files.map((file) => (
                  <option
                    key={file}
                    value={file}
                    disabled={file === "profilePatch" && !profile}
                  >
                    {names[file]}
                  </option>
                ))}
              </select>
            </label>
          )}
        </div>
        <span>
          {names[key]}
          {dirty && <span className="status amber"> · 未保存</span>}
        </span>
        <div className="inline dsh-editor-actions">
          <button disabled={busy || loading} onClick={() => void reload()}>
            <RotateCcw size={14} />
            重新读取
          </button>
          <button
            disabled={busy || loading || !doc?.canRestore}
            onClick={() => {
              setBusy(true);
              void command("read_previous_dsh_file", {
                profile: profile || null,
                key,
              })
                .then(setPrevious)
                .catch((e) => setFailure(errorOf(e).message))
                .finally(() => setBusy(false));
            }}
          >
            <History size={14} />
            上一版
          </button>
          <button
            disabled={busy || loading || !doc?.canRestore}
            onClick={() => void save(true)}
          >
            恢复上一版
          </button>
          <button
            className="primary"
            disabled={!dirty || busy || loading}
            onClick={() => void save()}
          >
            <Save size={15} />
            {busy ? "保存中…" : "保存"}
          </button>
        </div>
      </div>
      {error && (
        <p className="banner error" role="alert">
          {error}
          {dirty && "；草稿已保留"}
        </p>
      )}
      <div className="dsh-source-editor" inert={busy}>
        {loading || !doc ? (
          (loading || !error) && <div className="empty">正在读取配置…</div>
        ) : yaml && visual ? (
          <ConfigTreeSettings
            format="yaml"
            text={text}
            initialTree={initialTree}
            onChange={edit}
            controlRef={treeControlRef}
            onPendingChange={setTreePending}
          />
        ) : Surface ? (
          <Surface
            mode="yaml"
            ariaLabel="DSH 配置内容"
            value={text}
            theme={theme}
            editable={!busy && !loading && !!doc && !doc.readOnly}
            onChange={edit}
          />
        ) : (
          <div className="empty">正在加载编辑器…</div>
        )}
      </div>
      {previous != null && (
        <Modal title="DSH 上一版配置" close={() => setPrevious(null)}>
          <pre className="dsh-previous">{previous}</pre>
          <div className="form-actions">
            <button onClick={() => setPrevious(null)}>关闭</button>
            <button disabled={busy} onClick={() => void save(true)}>
              恢复上一版
            </button>
          </div>
        </Modal>
      )}
    </section>
  );
}
