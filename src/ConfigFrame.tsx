import { clauses, tr } from "./i18n";
import { useState, type ReactNode } from "react";
import {
  Braces,
  Eye,
  EyeOff,
  History,
  RotateCcw,
  Save,
  type LucideIcon,
} from "lucide-react";
import ClientSelection from "./ClientSelection";
import { formatJson, type Path } from "./claude-settings";
import { useChangesPreview } from "./config-draft";
import type { ConfigFile } from "./config-file";
import { SourcePlace } from "./config-place";
import { confirmAction } from "./confirmation";
import PageBar from "./PageBar";
import Skeleton from "./Skeleton";
import type { ConfigClientId } from "./types";

/** The platforms the page switches among, and the one it is on. */
export type Platforms = {
  client: ConfigClientId;
  visibleClients: readonly ConfigClientId[];
  select: (id: ConfigClientId) => void;
};

export function Tool({
  label,
  icon: Icon,
  ...rest
}: {
  label: string;
  icon: LucideIcon;
  disabled?: boolean;
  onClick: () => void;
}) {
  return (
    <button
      type="button"
      className="icon-button"
      aria-label={label}
      title={label}
      {...rest}
    >
      <Icon size={16} />
    </button>
  );
}

/** What is there while an editor is fetched, and while its file is read. */
export const ConfigWaiting = ({ platforms }: { platforms: Platforms }) => (
  <section className="page config-page">
    <PageBar title={tr`配置`}>
      <ClientSelection {...platforms} />
    </PageBar>
  </section>
);

/**
 * The page around one configuration file: whose it is, its form or its
 * source, what can be done to the draft, and what is wrong with it.
 */
export default function ConfigFrame({
  platforms,
  file,
  files,
  source,
  json,
  restore,
  tools,
  kept = false,
  locked = false,
  children,
}: {
  platforms: Platforms;
  file: ConfigFile;
  /** Which of the platform's files is shown. */
  files: ReactNode;
  /** What the source is called; none for a file without a form. */
  source?: string;
  /** A JSON file: which of its values are masked, and whether it takes comments. */
  json?: { secret?: (path: Path) => boolean; jsonc?: boolean };
  /** Whether the file as it was before the last save can be put into the draft. */
  restore?: boolean;
  tools?: ReactNode;
  /** An error leaves the draft on the page, which is to be said. */
  kept?: boolean;
  /** Takes nothing more in while a save is out. */
  locked?: boolean;
  children: ReactNode;
}) {
  const { doc, text, dirty, busy, error } = file;
  const waiting = busy || !doc;
  const readOnly = !!doc?.readOnly;
  const preview = useChangesPreview(
    doc?.text,
    text,
    file.setProblem,
    json?.secret,
    json?.jsonc,
  );
  const over = async (question: string, label: string, go: () => void) => {
    if (!dirty || (await confirmAction(question, label))) go();
  };
  const reread = () =>
    void over(tr`重新读取会丢弃未保存的草稿。`, tr`放弃修改`, () =>
      void file.load(),
    );
  const rereading = (
    <button
      type="button"
      className="text-button"
      disabled={busy}
      onClick={reread}
    >
      {tr`重新读取`}
    </button>
  );
  /** What the source was last asked to open on, and in which reading of the file. */
  const [asked, setAsked] = useState<{ at: Path; doc: unknown } | null>(null);
  const place = {
    locate: (at: Path) => {
      setAsked({ at, doc });
      void file.show(false);
    },
    at: asked?.doc === doc ? asked?.at : undefined,
  };
  return (
    <section className="page config-page">
      <PageBar
        title={tr`配置`}
        end={
          <>
            {source && !readOnly && (
              <div className="segmented" role="group" aria-label={tr`编辑方式`}>
                {[true, false].map((visual) => (
                  <button
                    key={String(visual)}
                    type="button"
                    aria-pressed={file.visual === visual}
                    disabled={waiting}
                    onClick={() => {
                      setAsked(null);
                      void file.show(visual);
                    }}
                  >
                    {visual ? tr`可视化` : source}
                  </button>
                ))}
              </div>
            )}
            <Tool
              label={dirty ? tr`撤销草稿并重新读取` : tr`重新读取配置`}
              icon={RotateCcw}
              disabled={busy || file.loading}
              onClick={reread}
            />
            {!readOnly && (
              <button
                type="button"
                className="primary"
                aria-label={busy ? undefined : tr`保存`}
                disabled={!dirty || busy}
                onClick={() => void file.save()}
              >
                <Save size={14} />
                <span>{busy ? tr`保存中…` : tr`保存`}</span>
              </button>
            )}
          </>
        }
      >
        <ClientSelection {...platforms} disabled={busy} />
      </PageBar>
      <div className="config-bar">
        <div className="config-files">
          {files}
          {readOnly && <span className="tag">{tr`只读`}</span>}
          {dirty && <span className="tag warning">{tr`未保存`}</span>}
        </div>
        <div className="config-tools">
          {json && dirty && preview.button}
          {json && !readOnly && !file.visual && (
            <>
              <Tool
                label={tr`格式化 JSON`}
                icon={Braces}
                onClick={() => void file.rewrite(formatJson)}
              />
              <Tool
                label={file.revealed ? tr`隐藏敏感值` : tr`显示敏感值`}
                icon={file.revealed ? EyeOff : Eye}
                onClick={() => file.reveal(!file.revealed)}
              />
            </>
          )}
          {restore !== undefined && !readOnly && (
            <Tool
              label={tr`恢复上次配置`}
              icon={History}
              disabled={!restore || busy}
              onClick={() =>
                void over(tr`恢复上次配置会替换当前草稿。`, tr`恢复`, file.restore)
              }
            />
          )}
          {tools}
        </div>
      </div>
      {file.changed && error?.code !== "CONFLICT" && (
        <div className="banner warning" role="alert">
          <span>{tr`配置文件已被其他操作修改（如网关接管），草稿已保留。`}</span>
          {rereading}
        </div>
      )}
      {error && (
        <div className="banner error" role="alert">
          <span>
            {clauses([
              error.line
                ? tr`${error.message}（第 ${error.line} 行）`
                : error.message,
              kept && dirty && tr`草稿已保留`,
            ])}
          </span>
          {error.code === "CONFLICT" && rereading}
        </div>
      )}
      <div className="config-body" inert={locked && busy}>
        {doc ? (
          <SourcePlace value={place}>{children}</SourcePlace>
        ) : (
          file.loading && (
            <div className="config-waiting">
              <Skeleton rows={6} label={tr`正在读取配置…`} />
            </div>
          )
        )}
      </div>
      {preview.modal}
    </section>
  );
}
