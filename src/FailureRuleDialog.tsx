import { tr } from "./i18n";
import { useEffect, useRef, useState } from "react";
import Modal from "./Modal";
import { errorOf, type ClientId, type GatewayState } from "./types";
import { useCommand } from "./pinned";
import { useTransientError } from "./transient-error";
import { useWindowDialog } from "./window-dialogs";
import { failureCategories, type FailureRule } from "./failure-policy-types";

export default function FailureRuleDialog({
  clientId,
  initial,
  close,
  saved,
}: {
  clientId: ClientId;
  initial?: Partial<FailureRule>;
  close: () => void;
  /** The state the rule was saved into, and the revision it was saved over. */
  saved?: (state: GatewayState, from: string) => void;
}) {
  const command = useCommand();
  const [rule, setRule] = useState<FailureRule>(() => ({
    id: crypto.randomUUID(),
    matchKind: "code",
    value: "",
    category: "",
    ...initial,
  }));
  const opened = useRef(rule);
  const [revision, setRevision] = useState<string | null>(null);
  const [ready, setReady] = useState(false),
    [busy, setBusy] = useState(false),
    [error, setError] = useTransientError(),
    // The form cannot save without the revision, so this one stays.
    [readError, setReadError] = useState("");
  useWindowDialog(close, busy, () => rule !== opened.current);
  useEffect(() => {
    let active = true;
    void command("get_gateway", { clientId })
      .then((state) => {
        if (!active) return;
        setRevision(state.revision);
        setReady(true);
      })
      .catch((e) => {
        if (active) setReadError(errorOf(e).message);
      });
    return () => {
      active = false;
    };
  }, [clientId, command]);
  return (
    <Modal
      compact
      title={initial?.id ? tr`编辑故障规则` : tr`加入故障规则`}
      close={close}
      busy={busy}
      className="failure-rule-dialog"
    >
      <form
        onSubmit={async (e) => {
          e.preventDefault();
          if (busy) return;
          setBusy(true);
          setError("");
          try {
            const expectedRevision =
              revision ?? (await command("get_gateway", { clientId })).revision;
            const state = await command("update_gateway", {
              clientId,
              expectedRevision,
              edit: {
                op: "upsertFailureRule",
                rule: { ...rule, value: rule.value.trim() },
              },
            });
            saved?.(state, expectedRevision);
            close();
          } catch (e) {
            setRevision(null);
            setError(errorOf(e).message);
          } finally {
            setBusy(false);
          }
        }}
      >
        <label>
          {tr`匹配方式`}
          <select
            value={rule.matchKind}
            disabled={busy}
            onChange={(e) =>
              setRule({
                ...rule,
                matchKind: e.target.value as FailureRule["matchKind"],
              })
            }
          >
            <option value="code">{tr`错误码精确匹配`}</option>
            <option value="keyword">{tr`消息包含关键词`}</option>
          </select>
        </label>
        <label>
          {rule.matchKind === "code" ? tr`错误码` : tr`关键词`}
          <input
            required
            maxLength={256}
            value={rule.value}
            disabled={busy}
            onChange={(e) => setRule({ ...rule, value: e.target.value })}
          />
        </label>
        <label>
          {tr`错误类别`}
          <select
            required
            value={rule.category}
            disabled={busy}
            onChange={(e) => setRule({ ...rule, category: e.target.value })}
          >
            <option value="">{tr`选择类别`}</option>
            {failureCategories.map((c) => (
              <option key={c.category} value={c.category}>
                {c.label}
              </option>
            ))}
          </select>
        </label>
        {(error || readError) && (
          <div role="alert" className="form-error">
            {error || readError}
          </div>
        )}
        <div className="modal-actions">
          <button
            type="button"
            className="secondary"
            disabled={busy}
            onClick={close}
          >
            {tr`取消`}
          </button>
          <button className="primary" disabled={busy || !ready}>
            {busy
              ? tr`保存中…`
              : revision === null && ready
                ? tr`重试`
                : tr`保存规则`}
          </button>
        </div>
      </form>
    </Modal>
  );
}
