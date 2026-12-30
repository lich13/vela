import { tr } from "./i18n";
import { command } from "./bridge";
import { Pencil, Plus, Trash2 } from "lucide-react";
import EditBar from "./EditBar";
import FailureRuleDialog from "./FailureRuleDialog";
import { failureCategories, type FailureRule } from "./failure-policy-types";
import { useId, useRef, useState, type ReactNode } from "react";
import {
  errorOf,
  type ClientId,
  type GatewaySettings,
  type GatewayListener,
} from "./types";
import { useTransientError } from "./transient-error";
import { useDraft } from "./drafts";
import type { EditRevision } from "./gateway-edit";

type NumberField = Exclude<
  keyof GatewaySettings,
  "customFailureRules" | "networkProbe"
>;

type DraftValues = Partial<Record<NumberField, string>>;

function sameScalarSettings(a: GatewaySettings, b: GatewaySettings): boolean {
  for (const key of Object.keys(a) as (keyof GatewaySettings)[]) {
    if (key === "customFailureRules") continue;
    if (a[key] !== b[key]) return false;
  }
  return true;
}

/**
 * How a failure is answered, and the little that is set of the gateway
 * itself. One draft over both: it is saved from the section it was made in.
 */
export default function Advanced({
  clientId,
  settings,
  listener,
  revision,
  busy,
  save,
  children,
}: {
  /** What else is set of the gateway, among its own settings. */
  children?: ReactNode;
  clientId: ClientId;
  settings: GatewaySettings;
  listener: GatewayListener;
  revision: string;
  busy: boolean;
  save: (s: GatewaySettings, revision: EditRevision) => Promise<void>;
}) {
  const [localDraft, setLocalDraft] = useState<GatewaySettings | null>(null),
    [rawValues, setRawValues] = useState<DraftValues>({}),
    [retrySave, setRetrySave] = useState(false),
    [error, setError] = useTransientError();
  const editing = localDraft !== null || Object.keys(rawValues).length > 0;
  const draft = localDraft ?? settings;
  // The revision the draft was begun from.
  const baseRevision = useRef(revision);
  const formId = useId();
  const basic: [NumberField, string][] = [
    ["port", tr`共享本地端口`],
    ["endpointProbeSeconds", tr`端点测速间隔 / 秒`],
  ];
  // The few that decide how long a client is kept waiting; the rest folds.
  const main: [NumberField, string][] = [
    ["firstByteSeconds", tr`首字节 / 秒`],
    ["retryBudgetSeconds", tr`排队与重试等待 / 秒`],
    ["maxRetries", tr`最大重试次数`],
    ["cooldownSeconds", tr`熔断等待 / 秒`],
  ];
  const groups: {
    name: string;
    fields: [NumberField, string][];
  }[] = [
    {
      name: tr`限流与容量`,
      fields: [
        ["rateLimitSeconds", tr`限流基础等待 / 秒`],
        ["capacityRetrySeconds", tr`容量错误等待 / 秒`],
      ],
    },
    {
      name: tr`额度与认证`,
      fields: [["hardFailureCooldownSeconds", tr`额度／认证冷却 / 秒`]],
    },
    {
      name: tr`服务与网络故障`,
      fields: [
        ["failureThreshold", tr`连续失败阈值`],
        ["transientFailureThreshold", tr`5xx 连续失败阈值`],
        ["successThreshold", tr`恢复成功次数`],
        ["queueSeconds", tr`排队等待 / 秒`],
        ["maxWaiting", tr`最多等待请求`],
        ["connectSeconds", tr`连接超时 / 秒`],
        ["compactionSeconds", tr`压缩首字 / 秒`],
        ["idleSeconds", tr`流静默 / 秒`],
        ...(clientId === "claude"
          ? [["stallSeconds", tr`传输中静默 / 秒`] as [NumberField, string]]
          : []),
        ...(clientId === "codex"
          ? [
              ["websocketRetrySeconds", tr`WebSocket 断开等待 / 秒`] as [
                NumberField,
                string,
              ],
            ]
          : []),
      ],
    },
  ];
  const differs = ([key]: [NumberField, string]) =>
    key in rawValues || draft[key] !== settings[key];
  const basicEdited = editing && basic.some(differs);
  const policyEdited =
    editing &&
    (!basicEdited ||
      main.some(differs) ||
      groups.some((group) => group.fields.some(differs)) ||
      draft.networkProbe !== settings.networkProbe ||
      (["networkProbeAttempts", "holdIdleSeconds"] as const).some((key) =>
        differs([key, ""]),
      ));
  const updateDraft = (
    patch: Partial<GatewaySettings>,
    nextRaw: DraftValues = rawValues,
  ) => {
    const next = { ...(localDraft ?? settings), ...patch };
    const hasRaw = Object.keys(nextRaw).length > 0;
    if (
      !hasRaw &&
      !error &&
      !retrySave &&
      sameScalarSettings(next, settings)
    ) {
      if (editing) {
        setLocalDraft(null);
        setRawValues({});
      }
      return;
    }
    if (!editing) baseRevision.current = revision;
    setRawValues(nextRaw);
    setLocalDraft(next);
  };
  const updateNumberField = (key: NumberField, raw: string) => {
    const nextRaw = { ...rawValues };
    if (/^\d+$/.test(raw)) {
      delete nextRaw[key];
      updateDraft({ [key]: Number(raw) }, nextRaw);
    } else {
      nextRaw[key] = raw;
      updateDraft({}, nextRaw);
    }
  };
  const discard = () => {
    setLocalDraft(null);
    setRawValues({});
    setRetrySave(false);
    setError("");
  };
  const form = useRef<HTMLFormElement>(null);
  const submit = async () => {
    if (Object.keys(rawValues).length > 0) {
      setError(tr`请填写有效整数参数`);
      return false;
    }
    if (!form.current?.reportValidity()) return false;
    setError("");
    try {
      await save(
        { ...draft, customFailureRules: settings.customFailureRules },
        retrySave ? null : baseRevision.current,
      );
      discard();
      return true;
    } catch (e) {
      setRetrySave(true);
      setError(errorOf(e).message);
      return false;
    }
  };
  useDraft({ dirty: () => editing, save: submit, discard });
  const field = ([key, label]: [NumberField, string]) => (
    <label key={key} className="policy-parameter">
      <span>{label.split(" / ")[0]}</span>
      <input
        aria-label={label}
        form={formId}
        type="number"
        disabled={busy || (key === "port" && !!listener.runningClients.length)}
        required
        min={key === "maxRetries" ? 0 : key === "endpointProbeSeconds" ? 10 : 1}
        max={
          key === "maxRetries"
            ? 15
            : key === "networkProbeAttempts"
              ? 20
              : key === "transientFailureThreshold"
                ? 1000
                : key === "maxWaiting"
                  ? 10000
                  : key === "port"
                    ? 65535
                    : key.endsWith("Seconds")
                      ? 86400
                      : undefined
        }
        step={1}
        value={rawValues[key] ?? String(draft[key])}
        onInvalid={(e) => {
          let section = e.currentTarget.closest("details");
          while (section) {
            section.open = true;
            section = section.parentElement?.closest("details") ?? null;
          }
        }}
        onChange={(e) => updateNumberField(key, e.target.value)}
      />
      <span className="policy-unit">
        {key.endsWith("Seconds")
          ? tr`秒`
          : key === "maxWaiting"
            ? tr`个`
            : [
                  "maxRetries",
                  "failureThreshold",
                  "transientFailureThreshold",
                  "successThreshold",
                  "networkProbeAttempts",
                ].includes(key)
              ? tr`次`
              : ""}
      </span>
    </label>
  );
  const fields = (items: [NumberField, string][], rest?: ReactNode) => (
    <div className="policy-parameters">
      {items.map(field)}
      {rest}
    </div>
  );
  const networkProbe = (
    <>
      <label className="policy-parameter">
        <span>{tr`断网探测与暂存`}</span>
        <input
          aria-label={tr`断网探测与暂存`}
          form={formId}
          type="checkbox"
          disabled={busy}
          checked={draft.networkProbe}
          onChange={(e) => updateDraft({ networkProbe: e.target.checked })}
        />
      </label>
      {draft.networkProbe && field(["networkProbeAttempts", tr`探测次数`])}
      {draft.networkProbe && field(["holdIdleSeconds", tr`断网时静默 / 秒`])}
    </>
  );
  const saveRow = (
    <EditBar
      edit={{ dirty: editing, busy, failed: retrySave, error, discard }}
      form={formId}
    />
  );
  const rules = settings.customFailureRules;
  return (
    <>
      <form
        id={formId}
        ref={form}
        onSubmit={(e) => {
          e.preventDefault();
          void submit();
        }}
      />
      <section className="gateway-section" aria-label={tr`故障策略`}>
        <div className="group-heading">
          <h3>{tr`故障策略`}</h3>
        </div>
        <div className="group">
          {fields(main, networkProbe)}
          <details className="failure-all">
            <summary>
              {tr`全部参数`}
              {rules.length > 0 && (
                <span className="muted">{tr`自定义规则 ${rules.length} 条`}</span>
              )}
            </summary>
            <FailureRules
              clientId={clientId}
              rules={rules}
              revision={revision}
              moved={(from, to) => {
                if (baseRevision.current === from) baseRevision.current = to;
              }}
            />
            {groups.map((group) => (
              <section className="failure-policy-group" key={group.name}>
                <h4>{group.name}</h4>
                {fields(group.fields)}
              </section>
            ))}
          </details>
        </div>
        {policyEdited && saveRow}
      </section>
      <section className="gateway-section" aria-label={tr`高级设置`}>
        <div className="group-heading">
          <h3>{tr`高级设置`}</h3>
        </div>
        <div className="group">
          {fields(basic)}
          {children}
        </div>
        {basicEdited && saveRow}
      </section>
    </>
  );
}

function FailureRules({
  clientId,
  rules,
  revision,
  moved,
}: {
  clientId: ClientId;
  rules: FailureRule[];
  revision: string;
  /**
   * A rule written here took the gateway from one revision to the next. The
   * parameters' draft was not written over, so its baseline goes along.
   */
  moved: (from: string, to: string) => void;
}) {
  const [editing, setEditing] = useState<Partial<FailureRule> | null>(null),
    [deleting, setDeleting] = useState(""),
    [error, setError] = useTransientError();
  return (
    <div className="failure-catalog">
      {error && (
        <div role="alert" className="form-error">
          {error}
        </div>
      )}
      <h4>{tr`自定义规则`}</h4>
      {rules.map((rule) => (
        <div className="custom-failure-rule" key={rule.id}>
          <span>{rule.matchKind === "code" ? tr`错误码` : tr`关键词`}</span>
          <code>{rule.value}</code>
          <span>{categoryLabel(rule.category)}</span>
          <button
            className="icon-button"
            aria-label={tr`编辑 ${rule.value}`}
            onClick={() => setEditing(rule)}
          >
            <Pencil size={14} />
          </button>
          <button
            className="icon-button"
            disabled={deleting !== ""}
            aria-label={tr`删除 ${rule.value}`}
            onClick={async () => {
              setDeleting(rule.id);
              setError("");
              try {
                const next = await command("update_gateway", {
                  clientId,
                  expectedRevision: revision,
                  edit: { op: "deleteFailureRule", id: rule.id },
                });
                moved(revision, next.revision);
              } catch (e) {
                setError(errorOf(e).message);
              } finally {
                setDeleting("");
              }
            }}
          >
            <Trash2 size={14} />
          </button>
        </div>
      ))}
      <button
        type="button"
        className="text-button failure-add"
        onClick={() => setEditing({})}
      >
        <Plus size={14} />
        {tr`添加匹配条件`}
      </button>
      {editing && (
        <FailureRuleDialog
          clientId={clientId}
          initial={editing}
          close={() => setEditing(null)}
          saved={(state, from) => moved(from, state.revision)}
        />
      )}
    </div>
  );
}

function categoryLabel(category: string): string {
  return (
    failureCategories.find((c) => c.category === category)?.label ?? category
  );
}
