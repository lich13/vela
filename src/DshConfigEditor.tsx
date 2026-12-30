import { tr } from "./i18n";
import { useRef, useState } from "react";
import { History } from "lucide-react";
import type { DshFileKey, DshFileView } from "./bridge-contracts";
import { readTree, useConfigFile } from "./config-file";
import ConfigSource from "./ConfigSource";
import ConfigFrame, { Tool, type Platforms } from "./ConfigFrame";
import ConfigTreeSettings from "./ConfigTreeSettings";
import { confirmAction } from "./confirmation";
import { settleDrafts } from "./drafts";
import { preferredDshProfile, rememberDshProfile } from "./dsh-profile";
import Modal from "./Modal";
import { useCommand } from "./pinned";
import { errorOf } from "./types";

const names: Record<DshFileKey, string> = {
  profilePatch: "profile · cordis.patch.yml",
  homePatch: "home · cordis.patch.yml",
  settings: tr`旧版 settings.yaml`,
  environment: ".env",
  credentials: ".credentials.yaml",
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
  platforms,
  theme,
  onDirty,
  onMessage,
}: {
  platforms: Platforms;
  theme: "light" | "dark";
  onDirty: (dirty: boolean) => void;
  onMessage: (message: string) => void;
}) {
  const command = useCommand();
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
    saved: () => tr`DSH 配置已保存`,
    onDirty,
    onMessage,
  });
  const { doc, text, busy, loading } = file;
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
  const yaml = doc
    ? formed(doc)
    : key !== "environment" && key !== "credentials";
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
    if (!(await settleDrafts(tr`切换文件或 profile 会丢弃未保存的修改。`))) return;
    rememberDshProfile(nextProfile);
    ask({ profile: nextProfile, key: selectedKey });
  }
  async function restore() {
    if (
      await confirmAction(
        tr`恢复上一版会替换当前文件和未保存草稿，是否继续？`,
        tr`恢复`,
      )
    )
      void file.save({
        write: (doc) => command("restore_dsh_file", at(doc)),
        said: tr`DSH 配置已恢复`,
      });
  }
  return (
    <ConfigFrame
      platforms={platforms}
      file={file}
      source={yaml ? tr`原文` : undefined}
      kept
      locked
      files={
        <>
          <select
            aria-label={tr`DSH 配置 profile`}
            value={profile}
            disabled={busy || loading}
            onChange={(e) => void switchFile(e.target.value, "profilePatch")}
          >
            <option value="">{tr`请选择 profile`}</option>
            {profiles.map((p) => (
              <option key={p}>{p}</option>
            ))}
          </select>
          {files.some((file) => file !== "profilePatch") ? (
            <select
              aria-label={tr`DSH 配置文件`}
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
          ) : (
            <span className="config-name">{names[key]}</span>
          )}
        </>
      }
      tools={
        !doc?.readOnly && (
          <Tool
            label={tr`上一版`}
            icon={History}
            disabled={busy || !doc?.canRestore}
            onClick={() =>
              void command("read_previous_dsh_file", { profile, key }).then(
                (text) => setPrevious({ doc: doc!, text }),
                (e) => file.setFailure(errorOf(e)),
              )
            }
          />
        )
      }
    >
      {yaml && file.visual ? (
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
          ariaLabel={tr`DSH 配置内容`}
          value={text}
          theme={theme}
          editable={!busy && !doc?.readOnly}
          onChange={file.update}
          onLoadError={(e) => file.setProblem(errorOf(e))}
        />
      )}
      {doc && previous?.doc === doc && (
        <Modal title={tr`DSH 上一版配置`} close={() => setPrevious(null)}>
          <pre className="dsh-previous">{previous.text}</pre>
          <div className="modal-actions">
            <button className="secondary" onClick={() => setPrevious(null)}>
              {tr`关闭`}
            </button>
            <button
              className="primary"
              disabled={busy}
              onClick={() => void restore()}
            >
              {tr`恢复上一版`}
            </button>
          </div>
        </Modal>
      )}
    </ConfigFrame>
  );
}
