import { useState } from "react";
import { UserRound } from "lucide-react";
import { command } from "./bridge";
import type { PiFileKey, PiFileView } from "./bridge-contracts";
import { formatJson } from "./claude-settings";
import { useChangesPreview } from "./config-draft";
import { configClients } from "./config-fields";
import {
  ConfigHeading,
  ConfigProblems,
  DraftTools,
} from "./ConfigToolbar";
import { useConfigFile } from "./config-file";
import ConfigSource from "./ConfigSource";
import { confirmAction } from "./confirmation";
import PiModels from "./PiModels";
import PiSettings from "./PiSettings";
import { jsonc, piSecret, piSecretKey, piSyntax } from "./pi-config";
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
  const parse = (text: string) => {
    const wrong = piSyntax(text, key);
    if (wrong) throw wrong;
    return null;
  };
  const file = useConfigFile<PiFileView>({
    id: key,
    watched: "pi",
    read: () => command("read_pi_file", { key }),
    save: (doc, text) =>
      command("save_pi_file", {
        key: doc.key,
        text,
        expectedRevision: doc.revision,
      }),
    previous: async () => (await command("read_previous_pi_file", { key })).text,
    parse,
    draftCodes,
    saved: (doc) => saved[doc.key],
    onDirty,
    onMessage,
  });
  const { doc, text, dirty, busy, update } = file;
  const editable = !!doc && !doc.readOnly;
  async function switchFile(next: PiFileKey) {
    if (
      next !== key &&
      (!dirty || (await confirmAction("切换文件会丢弃未保存的修改。")))
    )
      setKey(next);
  }
  const preview = useChangesPreview(
    doc?.text,
    text,
    file.setProblem,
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
        save={!editable ? undefined : dirty ? () => void file.save() : null}
        modes={
          editable
            ? {
                visual: file.visual,
                source: "JSON",
                pick: (next) => void file.show(next),
              }
            : null
        }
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
              !file.visual && {
                format: () => {
                  const wrong = piSyntax(text, key);
                  if (wrong) file.setProblem(wrong);
                  else update(formatJson(text));
                },
                revealed: file.revealed,
                reveal: file.reveal,
              }
            }
            restore={
              !editable ? undefined : doc.canRestore ? file.restore : null
            }
            reread={() => void file.load()}
          />
        </div>
      </div>
      {doc?.warning && (
        <div className="banner warning" role="status">
          {doc.warning}
        </div>
      )}
      <ConfigProblems
        changed={file.changed && "配置文件已被其他程序修改"}
        error={file.error}
      />
      <div className="dsh-source-editor">
        {!doc ? (
          file.loading && <div className="empty">正在读取配置…</div>
        ) : doc.readOnly ? (
          <AuthSummary text={doc.text} openAccounts={onOpenAccounts} />
        ) : file.visual ? (
          key === "models" ? (
            <PiModels
              text={text}
              onChange={update}
              managedNode={doc.managedNode}
            />
          ) : (
            <PiSettings text={text} onChange={update} />
          )
        ) : (
          <ConfigSource
            mode="json"
            ariaLabel="pi 配置内容"
            value={text}
            theme={theme}
            editable={!busy}
            maskSecrets={!file.revealed}
            secretKey={piSecretKey}
            onSave={() => void file.save()}
            validateText={async (text) => void parse(text)}
            onChange={update}
            onLoadError={(e) => file.setProblem(errorOf(e))}
          />
        )}
      </div>
      {preview.modal}
    </section>
  );
}
