import type { KeyboardEvent } from "react";

/** A tab: its id, its name and the accent it is told by, where it has one. */
export type Tab<Id extends string> = readonly [id: Id, name: string, tone?: string];

/**
 * The tabs of a page or a dialog. One of them is in the tab order; the arrow
 * keys, Home and End go to the others and open them.
 */
export default function Tabs<Id extends string>({
  label,
  tabs,
  shown,
  onPick,
  className = "",
  ids,
}: {
  label: string;
  tabs: readonly Tab<Id>[];
  shown: Id;
  onPick: (id: Id) => void;
  className?: string;
  /** What the ids of the tabs and of the one panel they show begin with. */
  ids?: string;
}) {
  const move = (e: KeyboardEvent<HTMLButtonElement>, index: number) => {
    const next = {
      ArrowRight: (index + 1) % tabs.length,
      ArrowLeft: (index + tabs.length - 1) % tabs.length,
      Home: 0,
      End: tabs.length - 1,
    }[e.key];
    if (next == null) return;
    e.preventDefault();
    e.currentTarget.parentElement
      ?.querySelectorAll<HTMLElement>("[role=tab]")
      [next]?.focus();
    onPick(tabs[next][0]);
  };
  return (
    <div
      className={className ? `tabs ${className}` : "tabs"}
      role="tablist"
      aria-label={label}
    >
      {tabs.map(([id, name, tone], index) => (
        <button
          key={id}
          type="button"
          role="tab"
          id={ids && `${ids}-${id}`}
          data-tab={id}
          data-tone={tone}
          aria-selected={shown === id}
          aria-controls={ids && `${ids}-panel`}
          tabIndex={shown === id ? 0 : -1}
          onClick={() => onPick(id)}
          onKeyDown={(e) => move(e, index)}
        >
          {name}
        </button>
      ))}
    </div>
  );
}
