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
import { confirmAction } from "./confirmation";
import type { AppError, ConfigClientId } from "./types";

/** The top row of a config page: whose files are edited, and the form or the source. */
export function ConfigHeading({
  busy,
  modes,
  save,
  ...platforms
}: {
  client: ConfigClientId;
  visibleClients: readonly ConfigClientId[];
  select: (id: ConfigClientId) => void;
  busy: boolean;
  /** None for a file without a form of its own. */
  modes: {
    visual: boolean;
    source: "JSON" | "原文";
    pick: (visual: boolean) => void;
  } | null;
  /** Null while there is no draft; none where the save is not up here. */
  save?: (() => void) | null;
}) {
  return (
    <div className="config-heading">
      <ClientSelection {...platforms} disabled={busy} />
      <div className="inline">
        {modes && (
          <div className="segmented" role="group" aria-label="编辑方式">
            {[true, false].map((visual) => (
              <button
                key={String(visual)}
                aria-pressed={modes.visual === visual}
                disabled={busy}
                onClick={() => modes.pick(visual)}
              >
                {visual ? "可视化" : modes.source}
              </button>
            ))}
          </div>
        )}
        {save !== undefined && (
          <button
            className="primary"
            disabled={!save || busy}
            onClick={() => save?.()}
          >
            <Save size={15} />
            {busy ? "保存中…" : "保存"}
          </button>
        )}
      </div>
    </div>
  );
}

function Tool({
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
    <button className="icon-button" aria-label={label} title={label} {...rest}>
      <Icon size={16} />
    </button>
  );
}

/** What else can be done to a draft; each that would replace it asks first. */
export function DraftTools({
  dirty,
  busy,
  json,
  restore,
  reread,
}: {
  dirty: boolean;
  busy: boolean;
  /** While the JSON source is shown. */
  json: false | {
    format: () => void;
    revealed: boolean;
    reveal: (revealed: boolean) => void;
  };
  /** Takes the file as it was before the last save into the draft; null while there is none. */
  restore?: (() => void) | null;
  reread: () => void;
}) {
  const over = async (question: string, label: string, go: () => void) => {
    if (!dirty || (await confirmAction(question, label))) go();
  };
  return (
    <>
      {json && (
        <>
          <Tool label="格式化 JSON" icon={Braces} onClick={json.format} />
          <Tool
            label={json.revealed ? "隐藏敏感值" : "显示敏感值"}
            icon={json.revealed ? EyeOff : Eye}
            onClick={() => json.reveal(!json.revealed)}
          />
        </>
      )}
      {restore !== undefined && (
        <Tool
          label="恢复上次配置"
          icon={History}
          disabled={!restore || busy}
          onClick={() =>
            restore &&
            void over("恢复上次配置会替换当前草稿。", "恢复", restore)
          }
        />
      )}
      <Tool
        label={dirty ? "撤销草稿并重新读取" : "重新读取配置"}
        icon={RotateCcw}
        disabled={busy}
        onClick={() =>
          void over("重新读取会丢弃未保存的草稿。", "放弃修改", reread)
        }
      />
    </>
  );
}

/** What is wrong: the file was `changed` under the draft, or an error. */
export function ConfigProblems({
  changed,
  error,
  kept = false,
}: {
  changed?: string | false;
  error: AppError | null;
  /** The error leaves a draft on the page, which is to be said. */
  kept?: boolean;
}) {
  return (
    <>
      {changed && error?.code !== "CONFLICT" && (
        <div className="banner warning" role="alert">
          {changed}，草稿已保留。请重新读取后合并。
        </div>
      )}
      {error && (
        <div className="banner error" role="alert">
          {error.message}
          {error.line ? `（第 ${error.line} 行）` : ""}
          {kept && "；草稿已保留"}
        </div>
      )}
    </>
  );
}
