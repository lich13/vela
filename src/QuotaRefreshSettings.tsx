import { useEffect, useRef, useState } from "react";
import { command } from "./bridge";
import { errorOf } from "./types";

export default function QuotaRefreshSettings({
  seconds,
  onDirtyChange,
}: {
  seconds: number;
  onDirtyChange?: (dirty: boolean) => void;
}) {
  const [draft, setDraft] = useState<{
    enabled: boolean;
    input: string;
  } | null>(null);
  const [committed, setCommitted] = useState<{
    seq: number;
    value: number;
  } | null>(null);
  const prevSeconds = useRef(seconds);
  const propSeq = useRef(0);
  if (prevSeconds.current !== seconds) {
    prevSeconds.current = seconds;
    propSeq.current += 1;
  }
  const savedSeconds =
    committed && committed.seq === propSeq.current ? committed.value : seconds;
  const editing = draft !== null;
  const enabled = draft ? draft.enabled : savedSeconds !== 0;
  const input = draft ? draft.input : String(savedSeconds || 60);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const [retry, setRetry] = useState(false);
  const baseline = useRef(savedSeconds);
  if (!editing && !busy && !retry && !error) baseline.current = savedSeconds;
  useEffect(() => () => onDirtyChange?.(false), [onDirtyChange]);
  const updateDraft = (next: { enabled: boolean; input: string }) => {
    if (!retry && error) setError("");
    if (
      !retry &&
      next.enabled === (savedSeconds !== 0) &&
      (!next.enabled || next.input === String(savedSeconds))
    ) {
      if (editing) {
        setDraft(null);
        onDirtyChange?.(false);
      }
      return;
    }
    if (!editing) {
      baseline.current = savedSeconds;
      onDirtyChange?.(true);
    }
    setDraft(next);
  };
  const save = async () => {
    const value = enabled ? Number(input) : 0;
    if (enabled && (!Number.isInteger(value) || value < 10 || value > 86400)) {
      setError("额度刷新间隔需为 10–86400 秒");
      return;
    }
    const submitSeq = propSeq.current;
    setBusy(true);
    setError("");
    try {
      await command("set_quota_refresh", {
        seconds: value,
        expectedSeconds: retry ? savedSeconds : baseline.current,
      });
      baseline.current = value;
      setCommitted({ seq: submitSeq, value });
      setRetry(false);
      setDraft(null);
      onDirtyChange?.(false);
    } catch (e) {
      if (!editing) onDirtyChange?.(true);
      setDraft((prev) => prev ?? { enabled, input });
      setError(errorOf(e).message);
      setRetry(true);
    } finally {
      setBusy(false);
    }
  };
  return (
    <form
      className="quota-refresh-settings"
      onSubmit={(e) => {
        e.preventDefault();
        void save();
      }}
    >
      <label className="setting-row">
        <span>额度自动刷新</span>
        <input
          type="checkbox"
          checked={enabled}
          disabled={busy}
          onChange={(e) => updateDraft({ enabled: e.target.checked, input })}
        />
      </label>
      {enabled && (
        <label className="setting-row">
          <span>间隔 / 秒</span>
          <input
            aria-label="额度刷新间隔"
            type="number"
            min={10}
            max={86400}
            step={1}
            value={input}
            disabled={busy}
            onChange={(e) => updateDraft({ enabled, input: e.target.value })}
          />
        </label>
      )}
      {error && (
        <div role="alert" className="form-error">
          {error}
        </div>
      )}
      <button className="secondary" disabled={busy}>
        {busy ? "保存中…" : retry ? "重试" : "保存刷新设置"}
      </button>
    </form>
  );
}
