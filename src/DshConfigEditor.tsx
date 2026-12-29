import { useRef, useState } from "react";
import { Save, RotateCcw, History } from "lucide-react";
import { command } from "./bridge";
import type { DshFileKey, DshFileView } from "./bridge-contracts";
import { configClients } from "./config-fields";
import { readTree, useConfigFile } from "./config-file";
import ConfigSource from "./ConfigSource";
import { ConfigHeading, ConfigProblems } from "./ConfigToolbar";
import ConfigTreeSettings from "./ConfigTreeSettings";
import { confirmAction } from "./confirmation";
import { settleDrafts } from "./drafts";
import { preferredDshProfile, rememberDshProfile } from "./dsh-profile";
import Modal from "./Modal";
import { errorOf, type ConfigClientId } from "./types";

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

const at = (doc: DshFileView) => ({
  profile: doc.profile,
  key: doc.key,
  expectedRevision: doc.revision,
});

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
  const [asked, ask] = useState<{ profile: string; key: DshFileKey }>(() => ({
    profile: preferredDshProfile(),
    key: "profilePatch",
  }));
  // The YAML files have a visual form; `.env` and the credentials file do not.
  const formed = (doc: DshFileView) =>
    !doc.readOnly && doc.key !== "environment" && doc.key !== "credentials";
  const file = useConfigFile<DshFileView>({
    id: `${asked.key}:${asked.profile}`,
    read: () =>
      command("read_dsh_file", {
        profile: asked.profile || null,
        key: asked.key,
      }),
    save: (doc, text) => command("save_dsh_file", { ...at(doc), text }),
    parse: (text, doc) => (formed(doc) ? readTree("yaml", text) : null),
    draftCodes,
    saved: () => "DSH 配置已保存",
    onDirty,
    onMessage,
  });
  const { doc, text, dirty, busy, loading, visual } = file;
  // A profile that is gone, or none yet, is answered with the file there is.
  const { profile, key } = doc
    ? { profile: doc.profile ?? "", key: doc.key }
    : asked;
  // What there is to choose from stays while another file is read.
  const choices = useRef<Pick<DshFileView, "profiles" | "files">>({
    profiles: [],
    files: ["profilePatch"],
  });
  if (doc) choices.current = doc;
  const { profiles, files } = choices.current;
  const yaml = !!doc && formed(doc);
  /** The file before the last save, and the one it is of. */
  const [previous, setPrevious] = useState<{
    doc: DshFileView;
    text: string;
  } | null>(null);
  async function switchFile(nextProfile: string, nextKey: DshFileKey) {
    const selectedKey =
      !nextProfile && nextKey === "profilePatch" ? "homePatch" : nextKey;
    if (nextProfile === profile && selectedKey === key) {
      if (!doc) file.load();
      return;
    }
    if (!(await settleDrafts("切换文件或 profile 会丢弃未保存的修改。"))) return;
    rememberDshProfile(nextProfile);
    ask({ profile: nextProfile, key: selectedKey });
  }
  async function restore() {
    if (
      await confirmAction(
        "恢复上一版会替换当前文件和未保存草稿，是否继续？",
        "恢复",
      )
    )
      void file.save({
        write: (doc) => command("restore_dsh_file", at(doc)),
        said: "DSH 配置已恢复",
      });
  }
  return (
    <section className="config-page dsh-config-page">
      <ConfigHeading
        client="dsh"
        visibleClients={visibleClients}
        select={select}
        busy={busy || loading}
        modes={
          yaml
            ? { visual, source: "原文", pick: (next) => void file.show(next) }
            : null
        }
      />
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
              {profiles.map((p) => (
                <option key={p}>{p}</option>
              ))}
            </select>
          </label>
          {files.some((file) => file !== "profilePatch") && (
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
                {files.map((file) => (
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
          <button
            disabled={busy || loading}
            onClick={async () => {
              if (!dirty || (await confirmAction("重新读取会丢弃未保存草稿。")))
                void file.load();
            }}
          >
            <RotateCcw size={14} />
            重新读取
          </button>
          <button
            disabled={busy || !doc?.canRestore}
            onClick={() =>
              void command("read_previous_dsh_file", { profile, key }).then(
                (text) => setPrevious({ doc: doc!, text }),
                (e) => file.setFailure(errorOf(e)),
              )
            }
          >
            <History size={14} />
            上一版
          </button>
          <button
            disabled={busy || !doc?.canRestore}
            onClick={() => void restore()}
          >
            恢复上一版
          </button>
          <button
            className="primary"
            disabled={!dirty || busy}
            onClick={() => void file.save()}
          >
            <Save size={15} />
            {busy ? "保存中…" : "保存"}
          </button>
        </div>
      </div>
      <ConfigProblems error={file.error} kept={dirty} />
      <div className="dsh-source-editor" inert={busy}>
        {!doc ? (
          loading && <div className="empty">正在读取配置…</div>
        ) : yaml && visual ? (
          <ConfigTreeSettings
            format="yaml"
            text={text}
            initialTree={file.seed}
            onChange={file.update}
            controlRef={file.treeControl}
            onPendingChange={file.setTreePending}
          />
        ) : (
          <ConfigSource
            mode="yaml"
            ariaLabel="DSH 配置内容"
            value={text}
            theme={theme}
            editable={!busy && !doc.readOnly}
            onChange={file.update}
            onLoadError={(e) => file.setProblem(errorOf(e))}
          />
        )}
      </div>
      {doc && previous?.doc === doc && (
        <Modal title="DSH 上一版配置" close={() => setPrevious(null)}>
          <pre className="dsh-previous">{previous.text}</pre>
          <div className="form-actions">
            <button onClick={() => setPrevious(null)}>关闭</button>
            <button disabled={busy} onClick={() => void restore()}>
              恢复上一版
            </button>
          </div>
        </Modal>
      )}
    </section>
  );
}
