import { sense, tr } from "./i18n";
import type { ReactNode } from "react";
import { X } from "lucide-react";
import { OPERATION_LABELS } from "./usage-operations";
import { slotName } from "./usage-trend";
import { clientName, ownEntryKey } from "./usage-types";
import { unfiltered, type UsageView } from "./usage-view";

const clients = ["codex", "claude", "antigravity", "grok", "dsh", "pi"];

function Filter({
  label,
  all,
  value,
  onPick,
  children,
}: {
  label: string;
  /** What it says while it narrows nothing. */
  all: string;
  value: string;
  onPick: (value: string) => void;
  children: ReactNode;
}) {
  return (
    <select
      className={value ? "compact is-set" : "compact"}
      aria-label={label}
      value={value}
      onChange={(e) => onPick(e.target.value)}
    >
      <option value="">{all}</option>
      {children}
    </select>
  );
}

/** What the usage page is narrowed to beside its time. */
export default function UsageFilters({
  view,
  narrow,
  providers,
  providerName,
  models,
  keyed,
  entryKey,
  keyOptions,
  keyLabel,
}: {
  view: UsageView;
  narrow: (next: Partial<UsageView>) => void;
  /** The providers the page can be narrowed to, by name. */
  providers: Record<string, string>;
  providerName: (id: string | null) => string;
  models: string[];
  /** The page says something of keys. */
  keyed: boolean;
  entryKey: string;
  keyOptions: string[];
  keyLabel: (id: string) => string;
}) {
  const { tab, client, provider, model, operation, status } = view;
  // The curves know nothing of a request but its client and provider.
  const whole = tab !== "stability";
  const slot = whole ? view.slots.at(-1) : undefined;
  const set =
    client ||
    provider ||
    (whole && (model || operation || entryKey)) ||
    (tab === "requests" && status) ||
    slot;
  return (
    <div className="usage-filters" role="group" aria-label={tr`筛选`}>
      {slot && (
        <button
          type="button"
          className="usage-slot"
          title={tr`取消按时段筛选`}
          onClick={() => narrow({ slots: view.slots.slice(0, -1) })}
        >
          {slotName(slot)}
          <X size={12} aria-hidden="true" />
        </button>
      )}
      <Filter
        label={tr`平台${sense}`}
        all={tr`全部平台`}
        value={client}
        onPick={(client) =>
          narrow({ client, provider: "", curvePick: "", entryKey: "" })
        }
      >
        {clients.map((id) => (
          <option key={id} value={id}>
            {id === "dsh" ? "DeepSeek Harness" : clientName(id)}
          </option>
        ))}
      </Filter>
      <Filter
        label={tr`供应商`}
        all={tr`全部供应商`}
        value={provider}
        onPick={(provider) => narrow({ provider, curvePick: "" })}
      >
        {Object.entries(providers).map(([id, name]) => (
          <option key={id} value={id}>
            {name}
          </option>
        ))}
        {/* The chart and the curves name every provider the records know: one
            deleted since, and under Antigravity the agy gateway's, where the
            choices are its accounts. Chosen there, it is a choice here. */}
        {provider &&
          provider !== "session" &&
          !Object.hasOwn(providers, provider) && (
            <option value={provider}>{providerName(provider)}</option>
          )}
        {(["antigravity", "claude", "pi"].includes(client) ||
          provider === "session") && (
          <option value="session">{tr`本机会话（未归属）`}</option>
        )}
      </Filter>
      {whole && (
        <>
          <Filter
            label={tr`模型`}
            all={tr`全部模型`}
            value={model}
            onPick={(model) => narrow({ model })}
          >
            {(model && !models.includes(model) ? [model, ...models] : models).map(
              (id) => (
                <option key={id} value={id}>
                  {id}
                </option>
              ),
            )}
          </Filter>
          <Filter
            label={tr`请求类型`}
            all={tr`全部类型`}
            value={operation}
            onPick={(operation) => narrow({ operation })}
          >
            {Object.entries(OPERATION_LABELS).map(([value, label]) => (
              <option key={value} value={value}>
                {label.name}
              </option>
            ))}
          </Filter>
          {keyed && (
            <Filter
              label="Key"
              all={tr`全部 Key`}
              value={entryKey}
              onPick={(entryKey) => narrow({ entryKey })}
            >
              <option value={ownEntryKey}>{tr`本机 Key`}</option>
              {keyOptions.map((id) => (
                <option key={id} value={id}>
                  {keyLabel(id)}
                </option>
              ))}
            </Filter>
          )}
        </>
      )}
      {tab === "requests" && (
        <Filter
          label={tr`请求状态`}
          all={tr`全部状态`}
          value={status}
          onPick={(status) => narrow({ status })}
        >
          {["2xx", "4xx", "5xx"].map((value) => (
            <option key={value}>{value}</option>
          ))}
          <option value="none">{tr`会话 / 无状态码`}</option>
        </Filter>
      )}
      {set && (
        <button
          type="button"
          className="text-button"
          onClick={() => narrow({ ...unfiltered, slots: [] })}
        >
          {tr`清除筛选`}
        </button>
      )}
    </div>
  );
}
