import { memo, useEffect, useLayoutEffect, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { Check, Gauge, LoaderCircle, Plus } from "lucide-react";
import { errorOf, type Provider, type ClientId } from "./types";
import { useTransientError } from "./transient-error";
import type { ProviderCommit } from "./SortableProviders";

function ProviderControls({
  provider,
  clientId,
  revision,
  disabled,
  visible = true,
  commit,
  report,
}: {
  provider: Provider;
  clientId: ClientId;
  revision: string;
  disabled: boolean;
  visible?: boolean;
  commit: ProviderCommit;
  report: (message: string) => void;
}) {
  const [draft, setDraft] = useState<{
    kind: "concurrency" | "rpm";
    value: string;
    revision: string | null;
  } | null>(null);
  const [error, setError] = useTransientError();
  const [saving, setSaving] = useState(false);
  const pending = useRef(false);
  const composing = useRef(false);
  const compositionEndedAt = useRef(-Infinity);
  const focusOnClose = useRef<"concurrency" | "rpm" | null>(null);
  const concurrencyRef = useRef<HTMLButtonElement>(null),
    rpmRef = useRef<HTMLButtonElement>(null),
    popover = useRef<HTMLDivElement>(null),
    input = useRef<HTMLInputElement>(null);
  const activeAnchor = () =>
    draft?.kind === "rpm" ? rpmRef.current : concurrencyRef.current;
  const [position, setPosition] = useState({ top: 0, left: 0 });
  const close = (focus = true) => {
    focusOnClose.current = focus ? (draft?.kind ?? null) : null;
    setDraft(null);
    setError("");
  };
  useEffect(() => {
    if (!draft && !saving && !disabled && focusOnClose.current) {
      const target =
        focusOnClose.current === "rpm" ? rpmRef.current : concurrencyRef.current;
      focusOnClose.current = null;
      target?.focus({ preventScroll: true });
    }
  }, [draft, saving, disabled]);
  useEffect(() => {
    if (!visible) close(false);
  }, [visible]);
  useEffect(() => {
    if (!draft) return;
    input.current?.focus();
    input.current?.select();
    const outside = (event: PointerEvent) => {
      if (
        (event.target as Element)?.closest?.(
          "[data-client-switch], [data-confirmation]",
        )
      )
        return;
      if (
        !pending.current &&
        !popover.current?.contains(event.target as Node) &&
        !concurrencyRef.current?.contains(event.target as Node) &&
        !rpmRef.current?.contains(event.target as Node)
      )
        close(false);
    };
    document.addEventListener("pointerdown", outside);
    return () => document.removeEventListener("pointerdown", outside);
  }, [draft?.kind]);
  useLayoutEffect(() => {
    if (!draft) return;
    const reposition = () => {
      const a = activeAnchor()?.getBoundingClientRect(),
        p = popover.current?.getBoundingClientRect();
      if (!a || !p) return;
      const nextLeft = Math.max(
        8,
        Math.min(a.right - p.width, window.innerWidth - p.width - 8),
      );
      const nextTop = Math.max(
        8,
        a.bottom + p.height + 14 <= window.innerHeight
          ? a.bottom + 6
          : a.top - p.height - 6,
      );
      setPosition((prev) =>
        prev.left === nextLeft && prev.top === nextTop
          ? prev
          : { left: nextLeft, top: nextTop },
      );
    };
    reposition();
    window.addEventListener("resize", reposition);
    window.addEventListener("scroll", reposition, true);
    const observer = new ResizeObserver(reposition);
    if (popover.current) observer.observe(popover.current);
    return () => {
      observer.disconnect();
      window.removeEventListener("resize", reposition);
      window.removeEventListener("scroll", reposition, true);
    };
  }, [draft?.kind]);
  const update = async (queue: boolean) => {
    if (pending.current || disabled) return;
    if (
      !queue &&
      (!draft || !/^\d+$/.test(draft.value) || Number(draft.value) > 100000)
    ) {
      setError("请输入 0–100000 的整数");
      return;
    }
    pending.current = true;
    setSaving(true);
    setError("");
    try {
      await commit(
        queue
          ? { op: "queueProvider", id: provider.id, queued: !provider.queued }
          : draft!.kind === "rpm"
            ? {
                op: "rpmProvider",
                id: provider.id,
                maxRpm: Number(draft!.value),
              }
            : {
                op: "concurrencyProvider",
                id: provider.id,
                maxConcurrency: Number(draft!.value),
              },
        queue ? revision : draft!.revision,
      );
      if (!queue) close();
    } catch (e) {
      if (queue) report(errorOf(e).message);
      else setError(errorOf(e).message);
      // The parent refreshes authoritative state on failure. Retain the typed value;
      // only an explicit subsequent save may retry against that current revision.
      if (!queue) setDraft((d) => (d ? { ...d, revision: null } : null));
    } finally {
      pending.current = false;
      setSaving(false);
    }
  };
  const togglePolicy = async (
    field: "handoffAfterCompaction" | "takeNewThreads",
  ) => {
    if (pending.current || disabled) return;
    pending.current = true;
    setSaving(true);
    try {
      await commit(
        {
          op: "takeoverProvider",
          id: provider.id,
          [field]: !provider[field],
        },
        revision,
      );
    } catch (e) {
      report(errorOf(e).message);
    } finally {
      pending.current = false;
      setSaving(false);
    }
  };
  // A thread is owned by a provider that takes ordinary requests: one kept
  // for what it takes over is offered neither.
  const owns = !provider.specialOnly;
  // pi's sessions are told apart, so a provider may take new ones; pi sends
  // no session with Gemini, and its summaries carry none to hand off after.
  const newThreads =
    owns &&
    (clientId === "codex" ||
      clientId === "claude" ||
      (clientId === "pi" && provider.protocol !== "gemini_native"));
  return (
    <div className="provider-controls">
      {owns && (clientId === "codex" || clientId === "claude") && (
        <button
          type="button"
          className="provider-takeover"
          aria-label={`${provider.name} 压缩后接管`}
          title="压缩后接管"
          aria-pressed={provider.handoffAfterCompaction}
          disabled={disabled || saving}
          onClick={() => void togglePolicy("handoffAfterCompaction")}
        >
          <span className="policy-dot" />
          压缩后
        </button>
      )}
      {newThreads && (
        <button
          type="button"
          className="provider-takeover"
          aria-label={`${provider.name} 新线程接管`}
          title="新线程接管"
          aria-pressed={provider.takeNewThreads}
          disabled={disabled || saving}
          onClick={() => void togglePolicy("takeNewThreads")}
        >
          <span className="policy-dot" />
          新线程
        </button>
      )}
      <button
        ref={concurrencyRef}
        type="button"
        className="provider-concurrency"
        disabled={disabled || saving}
        aria-label={`${provider.name} 并发上限`}
        aria-expanded={draft?.kind === "concurrency"}
        aria-haspopup="dialog"
        onClick={() => {
          setError("");
          setDraft((prev) =>
            prev?.kind === "concurrency"
              ? null
              : {
                  kind: "concurrency",
                  value: String(provider.maxConcurrency),
                  revision,
                },
          );
        }}
      >
        并发 {provider.activeRequests}/
        {provider.maxConcurrency || "∞"}
      </button>
      <button
        ref={rpmRef}
        type="button"
        className="provider-concurrency provider-rpm"
        disabled={disabled || saving}
        aria-label={`${provider.name} RPM 上限`}
        aria-expanded={draft?.kind === "rpm"}
        aria-haspopup="dialog"
        onClick={() => {
          setError("");
          setDraft((prev) =>
            prev?.kind === "rpm"
              ? null
              : { kind: "rpm", value: String(provider.maxRpm), revision },
          );
        }}
      >
        <Gauge size={12} /> RPM {provider.rpmUsed}/{provider.maxRpm || "∞"}
      </button>
      <button
        type="button"
        className="provider-queue"
        disabled={disabled || saving}
        aria-label={`${provider.name} ${provider.queued ? "移出队列" : "加入队列"}`}
        aria-pressed={provider.queued}
        onClick={() => void update(true)}
      >
        {saving && !draft ? (
          <LoaderCircle size={12} className="spin" />
        ) : provider.queued ? (
          <Check size={12} />
        ) : (
          <Plus size={12} />
        )}
        {provider.queued ? "已入队" : "加入队列"}
      </button>
      {draft &&
        createPortal(
          <div
            ref={popover}
            role="dialog"
            data-provider-draft
            aria-label={`${provider.name} ${draft.kind === "rpm" ? "RPM 上限" : "并发上限"}`}
            className="concurrency-popover"
            style={position}
            onCompositionStart={() => {
              composing.current = true;
            }}
            onCompositionEnd={() => {
              composing.current = false;
              compositionEndedAt.current = performance.now();
            }}
            onKeyDown={(event) => {
              if (event.key === "Escape") {
                if (
                  composing.current ||
                  performance.now() - compositionEndedAt.current < 80 ||
                  event.nativeEvent.isComposing ||
                  event.keyCode === 229
                ) {
                  event.preventDefault();
                  event.stopPropagation();
                  return;
                }
                event.preventDefault();
                event.stopPropagation();
                if (!saving) close();
              }
              if (event.key === "Tab") {
                const buttons = [
                  ...(popover.current?.querySelectorAll<HTMLElement>(
                    "input:not(:disabled), button:not(:disabled)",
                  ) ?? []),
                ];
                const first = buttons[0],
                  last = buttons[buttons.length - 1];
                if (event.shiftKey && document.activeElement === first) {
                  event.preventDefault();
                  last?.focus();
                } else if (!event.shiftKey && document.activeElement === last) {
                  event.preventDefault();
                  first?.focus();
                }
              }
            }}
          >
            <form
              noValidate
              onSubmit={(event) => {
                event.preventDefault();
                void update(false);
              }}
            >
              <label>
                上限（0 不限）
                <input
                  ref={input}
                  type="number"
                  min={0}
                  max={100000}
                  step={1}
                  value={draft.value}
                  disabled={saving}
                  onChange={(event) =>
                    setDraft({ ...draft, value: event.target.value })
                  }
                />
              </label>
              {error && (
                <div className="form-error" role="alert">
                  {error}
                </div>
              )}
              <div className="concurrency-actions">
                <button
                  type="button"
                  className="secondary"
                  disabled={saving}
                  onClick={() => close()}
                >
                  取消
                </button>
                <button type="submit" className="primary" disabled={saving}>
                  {saving ? "保存中…" : "保存"}
                </button>
              </div>
            </form>
          </div>,
          document.body,
        )}
    </div>
  );
}

export default memo(ProviderControls);
