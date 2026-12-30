import { tr } from "./i18n";
import { useEffect, useRef, useState } from "react";
import { useDraft } from "./drafts";
import EditBar from "./EditBar";
import { errorOf } from "./types";
import { useCommand } from "./pinned";
import { useTransientError } from "./transient-error";

/** How often every provider's quota is asked for, or that it is not. */
export default function QuotaRefreshSettings({ seconds }: { seconds: number }) {
  const command = useCommand();
  const [draft, setDraft] = useState<{
    enabled: boolean;
    input: string;
  } | null>(null);
  const [committed, setCommitted] = useState<{
    fromSeconds: number;
    value: number;
  } | null>(null);
  const savedSeconds =
    committed && committed.fromSeconds === seconds ? committed.value : seconds;
  const editing = draft !== null;
  const enabled = draft ? draft.enabled : savedSeconds !== 0;
  const input = draft ? draft.input : String(savedSeconds || 60);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useTransientError();
  const [retry, setRetry] = useState(false);
  const baseline = useRef(savedSeconds);
  useEffect(() => {
    if (!editing && !busy && !retry && !error) baseline.current = savedSeconds;
  }, [editing, busy, retry, error, savedSeconds]);
  const updateDraft = (next: { enabled: boolean; input: string }) => {
    if (!retry && error) setError("");
    if (
      !retry &&
      next.enabled === (savedSeconds !== 0) &&
      (!next.enabled || next.input === String(savedSeconds))
    ) {
      if (editing) setDraft(null);
      return;
    }
    if (!editing) baseline.current = savedSeconds;
    setDraft(next);
  };
  const save = async () => {
    const value = enabled ? Number(input) : 0;
    if (enabled && (!Number.isInteger(value) || value < 10 || value > 86400)) {
      setError(tr`额度刷新间隔需为 10–86400 秒`);
      return false;
    }
    const submitFrom = seconds;
    setBusy(true);
    setError("");
    try {
      await command("set_quota_refresh", {
        seconds: value,
        expectedSeconds: retry ? savedSeconds : baseline.current,
      });
      baseline.current = value;
      setCommitted({ fromSeconds: submitFrom, value });
      setRetry(false);
      setDraft(null);
      return true;
    } catch (e) {
      setDraft((prev) => prev ?? { enabled, input });
      setError(errorOf(e).message);
      setRetry(true);
      return false;
    } finally {
      setBusy(false);
    }
  };
  const discard = () => {
    setDraft(null);
    setRetry(false);
    setError("");
  };
  useDraft({ dirty: () => editing, save, discard });
  return (
    <form
      className="policy-parameters quota-refresh-settings"
      onSubmit={(e) => {
        e.preventDefault();
        void save();
      }}
    >
      <label className="policy-parameter">
        <span>{tr`额度自动刷新`}</span>
        <input
          type="checkbox"
          checked={enabled}
          disabled={busy}
          onChange={(e) => updateDraft({ enabled: e.target.checked, input })}
        />
      </label>
      {enabled && (
        <label className="policy-parameter">
          <span>{tr`刷新间隔`}</span>
          <input
            aria-label={tr`额度刷新间隔`}
            type="number"
            min={10}
            max={86400}
            step={1}
            value={input}
            disabled={busy}
            onChange={(e) => updateDraft({ enabled, input: e.target.value })}
          />
          <span className="policy-unit">{tr`秒`}</span>
        </label>
      )}
      <EditBar edit={{ dirty: editing, busy, failed: retry, error, discard }} />
    </form>
  );
}
