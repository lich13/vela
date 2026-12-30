import { tr } from "./i18n";
import { useRef, useState } from "react";
import { CalendarDays, ChevronDown } from "lucide-react";
import {
  cycleBrief,
  cycleExact,
  type ClaudeCycle,
  type ClaudeCycles,
} from "./usage-cycles";
import { OPERATION_LABELS } from "./usage-operations";
import { clientName, ownEntryKey } from "./usage-types";
import type { UsageView } from "./usage-view";
import UsageTimeRange, { ranges } from "./UsageTimeRange";

const clients = ["codex", "claude", "antigravity", "grok", "dsh", "pi"];

/** What the usage page is narrowed to: whose requests, of what kind and when. */
export default function UsageFilters({
  view,
  narrow,
  independent,
  curved,
  providers,
  name,
  keyed,
  entryKey,
  keyOptions,
  keyLabel,
  range,
  picked,
  cycles,
}: {
  view: UsageView;
  narrow: (next: Partial<UsageView>) => void;
  /** A client's own page: it is of that client, and counts by no key. */
  independent: boolean;
  /** The curves know nothing of a request but its client and provider. */
  curved: boolean;
  /** The providers the page can be narrowed to, by name. */
  providers: Record<string, string>;
  name: (id: string | null) => string;
  /** The page says something of keys. */
  keyed: boolean;
  entryKey: string;
  keyOptions: string[];
  keyLabel: (id: string) => string;
  range: string;
  /** The cycle of Claude's in force, if one is. */
  picked: ClaudeCycle | null;
  cycles: ClaudeCycles;
}) {
  const [timeOpen, setTimeOpen] = useState(false);
  const timeButton = useRef<HTMLButtonElement>(null);
  const { client, provider, operation, tab } = view;
  return (
    <div
      className={[
        "usage-filters",
        keyed && "with-key",
        picked && !picked.live && "cycle-wide",
      ]
        .filter(Boolean)
        .join(" ")}
    >
      <select
        aria-label={tr`用量客户端`}
        value={client}
        disabled={independent}
        onChange={(e) =>
          narrow({
            client: e.target.value,
            provider: "",
            curvePick: "",
            entryKey: "",
          })
        }
      >
        <option value="">{tr`全部客户端`}</option>
        {clients.map((id) => (
          <option key={id} value={id}>
            {id === "dsh" ? "DeepSeek Harness" : clientName(id)}
          </option>
        ))}
      </select>
      <select
        aria-label={tr`用量供应商`}
        value={provider}
        onChange={(e) => narrow({ provider: e.target.value, curvePick: "" })}
      >
        <option value="">{tr`全部供应商`}</option>
        {Object.entries(providers).map(([id, n]) => (
          <option key={id} value={id}>
            {n}
          </option>
        ))}
        {/* The curves list every provider the records know: one deleted
            since, and under Antigravity the agy gateway's, where the
            choices are its accounts. Chosen there, it is a choice here. */}
        {provider &&
          provider !== "session" &&
          !Object.hasOwn(providers, provider) && (
            <option value={provider}>{name(provider)}</option>
          )}
        {(["antigravity", "claude", "pi"].includes(client) ||
          tab === "antigravity" ||
          provider === "session") && (
          <option value="session">{tr`本机会话（未归属）`}</option>
        )}
      </select>
      <select
        aria-label={tr`请求类型`}
        value={operation}
        disabled={curved}
        onChange={(e) => narrow({ operation: e.target.value })}
      >
        <option value="">{tr`全部类型`}</option>
        {Object.entries(OPERATION_LABELS).map(([value, label]) => (
          <option key={value} value={value}>
            {label.short}
          </option>
        ))}
      </select>
      {keyed && (
        <select
          aria-label={tr`用量 Key`}
          value={entryKey}
          disabled={independent || curved}
          onChange={(e) => narrow({ entryKey: e.target.value })}
        >
          <option value="">{tr`全部 Key`}</option>
          <option value={ownEntryKey}>{tr`本机 Key`}</option>
          {keyOptions.map((id) => (
            <option key={id} value={id}>
              {keyLabel(id)}
            </option>
          ))}
        </select>
      )}
      <button
        ref={timeButton}
        type="button"
        className="usage-time-button"
        aria-label={tr`用量时间范围`}
        aria-haspopup="dialog"
        aria-expanded={timeOpen}
        title={picked ? cycleExact(picked) : undefined}
        onClick={() => setTimeOpen(true)}
      >
        <CalendarDays size={13} aria-hidden="true" />
        <span>
          {picked
            ? cycleBrief(picked)
            : ranges.find(([id]) => id === range)?.[1]}
        </span>
        <ChevronDown size={13} aria-hidden="true" />
      </button>
      {timeOpen && (
        <UsageTimeRange
          range={range}
          from={view.from}
          to={view.to}
          live={view.live}
          cycles={tab === "claude" && cycles.supported ? cycles : undefined}
          chosen={picked}
          anchor={timeButton.current}
          close={() => setTimeOpen(false)}
          apply={(next) => {
            narrow(next);
            setTimeOpen(false);
          }}
        />
      )}
    </div>
  );
}
