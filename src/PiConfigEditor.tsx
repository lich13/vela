import { said, tr } from "./i18n";
import { useState } from "react";
import { UserRound } from "lucide-react";
import type { PiFileKey, PiFileView } from "./bridge-contracts";
import ConfigFrame, { type Platforms } from "./ConfigFrame";
import { useConfigFile } from "./config-file";
import ConfigSource from "./ConfigSource";
import { settleDrafts } from "./drafts";
import PiModels from "./PiModels";
import PiSettings from "./PiSettings";
import { useCommand } from "./pinned";
import { jsonc, piSecret, piSecretKey, piSyntax } from "./pi-config";
import { errorOf } from "./types";

const files: PiFileKey[] = ["settings", "models", "auth"];
const names: Record<PiFileKey, string> = {
  settings: "settings.json",
  models: "models.json",
  auth: "auth.json",
};
const saved: Record<PiFileKey, string> = {
  settings: tr`settings.json 已保存，新会话生效`,
  models: tr`models.json 已保存，pi 下次打开 /model 时生效`,
  auth: "",
};
/** Codes of errors that describe the draft itself rather than an action. */
const draftCodes = ["JSON", "CONFIG_TYPE", "MANAGED"];

type Login = { type?: string; expired?: boolean | null };
const kinds: Record<string, string> = {
  oauth: tr`登录`,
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
  if (!logins) return <div className="empty">{said(text)}</div>;
  return (
    <div className="config-scroll">
      <div className="config-content">
        {logins.length === 0 ? (
          <div className="empty">{tr`auth.json 暂无登录`}</div>
        ) : (
          <div className="group">
            {logins.map(([provider, login]) => (
              <div className="group-row" key={provider}>
                <span className="row-copy">{provider}</span>
                <span className="muted">
                  {kinds[login.type ?? ""] ?? tr`未知`}
                </span>
                {login.type === "oauth" && login.expired != null && (
                  <span className={login.expired ? "tag warning" : "tag"}>
                    {login.expired ? tr`已过期` : tr`有效`}
                  </span>
                )}
              </div>
            ))}
          </div>
        )}
        {openAccounts && (
          <div className="form-actions">
            <button className="secondary" onClick={openAccounts}>
              <UserRound size={14} />
              {tr`到账号页管理`}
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
  platforms,
  theme,
  onDirty,
  onMessage,
  onOpenAccounts,
}: {
  platforms: Platforms;
  theme: "light" | "dark";
  onDirty: (dirty: boolean) => void;
  onMessage: (message: string) => void;
  /** Opens pi's logins on the accounts page. */
  onOpenAccounts?: () => void;
}) {
  const command = useCommand();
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
  const { doc, text, update } = file;
  return (
    <ConfigFrame
      platforms={platforms}
      file={file}
      source={key === "auth" ? undefined : "JSON"}
      json={{ secret: piSecret, jsonc: jsonc(key) }}
      restore={!!doc?.canRestore}
      files={
        <select
          aria-label={tr`pi 配置文件`}
          value={key}
          disabled={file.busy}
          onChange={async (e) => {
            const next = e.target.value as PiFileKey;
            if (await settleDrafts(tr`切换文件会丢弃未保存的修改。`))
              setKey(next);
          }}
        >
          {files.map((file) => (
            <option key={file} value={file}>
              {names[file]}
            </option>
          ))}
        </select>
      }
    >
      {doc?.warning && (
        <div className="banner warning" role="status">
          {said(doc.warning)}
        </div>
      )}
      {doc?.readOnly ? (
        <AuthSummary text={doc.text} openAccounts={onOpenAccounts} />
      ) : !file.visual ? (
        <ConfigSource
          mode="json"
          ariaLabel={tr`pi 配置内容`}
          value={text}
          theme={theme}
          editable={!file.busy}
          maskSecrets={!file.revealed}
          secretKey={piSecretKey}
          onSave={() => void file.save()}
          validateText={async (text) => void parse(text)}
          onChange={update}
          onLoadError={(e) => file.setProblem(errorOf(e))}
        />
      ) : key === "models" ? (
        <PiModels
          text={text}
          onChange={update}
          managedNode={!!doc?.managedNode}
        />
      ) : (
        <PiSettings text={text} onChange={update} />
      )}
    </ConfigFrame>
  );
}
