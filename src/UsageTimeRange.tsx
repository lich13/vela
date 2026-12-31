import { tr } from "./i18n";
import { useEffect, useRef, useState } from "react";
import { CalendarDays, ChevronDown } from "lucide-react";
import { useDialogFocus } from "./Modal";
import { useTransientError } from "./transient-error";
import {
  currentCycle,
  cycleBrief,
  cycleDays,
  cycleExact,
  cycleSpan,
  type ClaudeCycle,
  type ClaudeCycles,
} from "./usage-cycles";
import { today } from "./usage-view";

const ranges = [
  ["today", tr`今日`],
  ["1", tr`最近 24 小时`],
  ["7", tr`7 天`],
  ["14", tr`14 天`],
  ["30", tr`30 天`],
  ["all", tr`全部`],
  ["custom", tr`自定义`],
];

type Chosen = { range: string; from: string; to: string; live: boolean };

/** A range of its own by its days, and by its times where it is not all of them. */
function customBrief({ from, to, live }: Chosen) {
  const whole = from.endsWith("T00:00") && (live || to.endsWith("T23:59"));
  const day = (at: string) => at.slice(5, 10).replace("-", "/");
  const clock = (at: string) => at.slice(11, 16);
  const moment = (at: string) => (whole ? day(at) : `${day(at)} ${clock(at)}`);
  if (live) return tr`${moment(from)} 起`;
  if (from.slice(0, 10) !== to.slice(0, 10))
    return `${moment(from)} – ${moment(to)}`;
  return whole ? day(from) : `${moment(from)} – ${clock(to)}`;
}

/** When the page is of: a button that says so, and the menu under it. */
export default function UsageTimeRange({
  picked,
  onPick,
  ...of
}: Chosen & {
  cycles?: ClaudeCycles;
  /** The cycle of Claude's in force, if one is. */
  picked: ClaudeCycle | null;
  onPick: (next: Chosen) => void;
}) {
  const [open, setOpen] = useState(false);
  const button = useRef<HTMLButtonElement>(null);
  return (
    <>
      <button
        ref={button}
        type="button"
        className={`secondary usage-time-button${of.range === today.range ? "" : " is-set"}`}
        aria-label={tr`时间范围`}
        aria-haspopup="dialog"
        aria-expanded={open}
        title={picked ? cycleExact(picked) : undefined}
        onClick={() => setOpen(true)}
      >
        <CalendarDays size={14} aria-hidden="true" />
        <span>
          {picked
            ? cycleBrief(picked)
            : of.range === "custom"
              ? customBrief(of)
              : ranges.find(([id]) => id === of.range)?.[1]}
        </span>
        <ChevronDown size={13} aria-hidden="true" />
      </button>
      {open && (
        <Menu
          {...of}
          anchor={button.current}
          close={() => setOpen(false)}
          apply={(next) => {
            onPick(next);
            setOpen(false);
          }}
        />
      )}
    </>
  );
}

function Menu({
  range,
  from,
  to,
  live,
  cycles,
  anchor,
  close,
  apply,
}: Chosen & {
  /** Claude Code's, where the page is of it alone. */
  cycles?: ClaudeCycles;
  anchor: HTMLButtonElement | null;
  close: () => void;
  apply: (next: Chosen) => void;
}) {
  const [draft, setDraft] = useState({ range, from, to, live }),
    // The months before this one open on the one in force.
    [pastOpen, setPastOpen] = useState(range.startsWith(`${currentCycle}:`)),
    [error, setError] = useTransientError();
  const { ref, dialog, backdrop } = useDialogFocus({ onClose: close });
  const customExpanded = draft.range === "custom";
  // A cycle is listed with its bounds beside its name.
  const wide = customExpanded || cycles != null;
  const listed = pastOpen ? (cycles?.past.length ?? 0) : 0;
  useEffect(() => {
    const placed = ref.current;
    if (placed && anchor) {
      const rect = anchor.getBoundingClientRect();
      const width = wide ? 316 : 196;
      placed.style.left = `${Math.max(12, Math.min(rect.right - width, window.innerWidth - width - 12))}px`;
      placed.style.top = `${Math.min(rect.bottom + 6, Math.max(12, window.innerHeight - placed.offsetHeight - 12))}px`;
    }
    // Placed again as it grows taller, to stay within the window.
  }, [anchor, wide, customExpanded, listed, ref]);
  useEffect(() => {
    return () => {
      if (anchor?.isConnected) anchor.focus({ preventScroll: true });
    };
  }, [anchor]);
  const submit = (e: React.FormEvent) => {
    e.preventDefault();
    if (
      !Number.isFinite(new Date(draft.from).getTime()) ||
      !Number.isFinite(new Date(draft.to).getTime()) ||
      new Date(draft.from).getTime() >
        (draft.live ? Date.now() : new Date(draft.to).getTime())
    ) {
      setError(tr`请选择有效时间范围`);
      return;
    }
    apply({ ...draft, range: "custom" });
  };
  const preset = ([v, n]: string[]) => {
    const active = draft.range === v;
    return (
      <button
        type="button"
        key={v}
        className={`usage-range-option${active ? " active" : ""}`}
        aria-pressed={active}
        onClick={() => {
          setError("");
          if (v === "custom") {
            setDraft((prev) => ({ ...prev, range: "custom" }));
            return;
          }
          apply({ range: v, from, to, live: true });
        }}
      >
        <span>{n}</span>
      </button>
    );
  };
  /** A cycle to choose by `name`, or why there is none to choose. */
  const cycleOption = (
    name: string,
    cycle: ClaudeCycle | null,
    bounds: string | null,
    missing?: string | null,
  ) => {
    const active = cycle != null && draft.range === cycle.id;
    return (
      <button
        type="button"
        key={cycle?.id ?? name}
        className={`usage-range-option${active ? " active" : ""}`}
        aria-label={name}
        aria-pressed={active}
        disabled={!cycle}
        title={cycle ? cycleExact(cycle) : (missing ?? undefined)}
        onClick={() => {
          if (cycle) apply({ range: cycle.id, from, to, live: true });
        }}
      >
        <span>{name}</span>
        {bounds && <small>{bounds}</small>}
      </button>
    );
  };
  return (
    <dialog
      {...dialog}
      {...backdrop}
      className={`usage-range-dialog${wide ? " custom-open" : ""}`}
      aria-label={tr`选择时间范围`}
    >
      <div className="usage-range-menu" role="group" aria-label={tr`时间范围选项`}>
        {ranges.filter(([v]) => v !== "custom").map(preset)}
        {cycles && (
          <div
            className="usage-range-cycles"
            role="group"
            aria-label={tr`Claude 周期`}
          >
            {cycleOption(
              cycles.week?.label ?? tr`当前 7d 周期`,
              cycles.week,
              cycles.week && cycleSpan(cycles.week),
              cycles.missing.week,
            )}
            {cycleOption(
              tr`当前订阅周期`,
              cycles.current,
              cycles.current && cycleSpan(cycles.current),
              cycles.missing.current,
            )}
            <button
              type="button"
              className="usage-range-option"
              aria-label={tr`过往订阅周期`}
              aria-expanded={listed > 0}
              disabled={!cycles.past.length}
              title={cycles.missing.past ?? undefined}
              onClick={() => setPastOpen((open) => !open)}
            >
              <span>{tr`过往订阅周期`}</span>
              <ChevronDown size={13} />
            </button>
            {listed > 0 && (
              <div
                className="usage-range-past"
                role="group"
                aria-label={tr`过往订阅周期`}
              >
                {cycles.past.map((cycle) =>
                  cycleOption(cycleDays(cycle), cycle, null),
                )}
              </div>
            )}
          </div>
        )}
        {ranges.filter(([v]) => v === "custom").map(preset)}
      </div>
      {customExpanded && (
        <form className="usage-range-custom" onSubmit={submit}>
          <div className="usage-range-fields">
            <label className="usage-field">
              {tr`开始时间`}
              <input
                type="datetime-local"
                value={draft.from}
                onChange={(e) => setDraft({ ...draft, from: e.target.value })}
              />
            </label>
            <label className="usage-field">
              {tr`结束时间`}
              <input
                type="datetime-local"
                value={draft.to}
                disabled={draft.live}
                onChange={(e) => setDraft({ ...draft, to: e.target.value })}
              />
            </label>
            <label className="usage-range-live">
              <input
                type="checkbox"
                checked={draft.live}
                onChange={(e) => setDraft({ ...draft, live: e.target.checked })}
              />
              {tr`跟随当前`}
            </label>
          </div>
          {error && (
            <p role="alert" className="form-error">
              {error}
            </p>
          )}
          <div className="form-actions">
            <button type="button" className="secondary compact" onClick={close}>
              {tr`取消`}
            </button>
            <button className="primary compact">{tr`确定`}</button>
          </div>
        </form>
      )}
    </dialog>
  );
}
