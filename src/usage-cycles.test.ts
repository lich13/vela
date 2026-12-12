import { describe, expect, it } from "vitest";
import {
  claudeCycles,
  cycleBrief,
  cycleDays,
  cycleExact,
  cycleSpan,
  findCycle,
  isCycle,
} from "./usage-cycles";
import type { ClaudeUsageQuota } from "./usage-types";

// Local times, so the labels read the same in whatever zone the tests run.
const at = (...parts: [number, number, number, number?, number?, number?]) =>
  new Date(...parts).getTime();
const weekStart = at(2026, 11, 5, 13, 59, 59);
const weekEnd = at(2026, 11, 12, 13, 59, 59);
const months = [
  at(2026, 9, 5, 10, 17),
  at(2026, 10, 5, 10, 17),
  at(2026, 11, 5, 10, 17),
  at(2027, 0, 5, 10, 17),
];

function quota(overrides: Partial<ClaudeUsageQuota> = {}): ClaudeUsageQuota {
  return {
    account: "f***@example.invalid",
    plan: "Max",
    error: null,
    windows: [
      { id: "five_hour", label: "当前 5h", usedPercent: 0, resetsAt: null },
      {
        id: "seven_day",
        label: "当前 7d",
        usedPercent: 48.2,
        startsAt: weekStart,
        resetsAt: weekEnd,
      },
    ],
    subscription: {
      createdAt: months[0],
      cycles: [
        { start: months[2], end: months[3], current: true },
        { start: months[1], end: months[2], current: false },
        { start: months[0], end: months[1], current: false },
      ],
    },
    ...overrides,
  };
}

describe("claudeCycles", () => {
  it("waits for the quota before it offers any cycle", () => {
    const reading = "正在读取官方额度…";
    expect(claudeCycles(null)).toEqual({
      supported: true,
      week: null,
      current: null,
      past: [],
      missing: { week: reading, current: reading, past: reading },
    });
  });

  it("offers none for an instance that tells of no subscription", () => {
    const { subscription: _, ...old } = quota();
    const cycles = claudeCycles(old);
    expect(cycles.supported).toBe(false);
    expect(cycles.current).toBeNull();
    expect(cycles.past).toEqual([]);
  });

  it("reads the seven days and the subscription months, newest first", () => {
    const cycles = claudeCycles(quota());
    expect(cycles.supported).toBe(true);
    expect(cycles.week).toEqual({
      id: "claude:7d",
      label: "当前 7d 周期",
      start: weekStart,
      until: weekEnd,
      live: true,
    });
    expect(cycles.current).toEqual({
      id: "claude:cycle",
      label: "当前订阅周期",
      start: months[2],
      until: months[3],
      live: true,
    });
    expect(cycles.past).toEqual([
      {
        id: `claude:cycle:${months[1]}`,
        label: "订阅周期 2026/11/05 — 2026/12/05",
        start: months[1],
        until: months[2],
        live: false,
      },
      {
        id: `claude:cycle:${months[0]}`,
        label: "订阅周期 2026/10/05 — 2026/11/05",
        start: months[0],
        until: months[1],
        live: false,
      },
    ]);
    expect(cycles.missing).toEqual({ week: null, current: null, past: null });
    // The time button names a month gone by without its years.
    expect(cycles.past.map(cycleBrief)).toEqual([
      "订阅周期 11/05 — 12/05",
      "订阅周期 10/05 — 11/05",
    ]);
    expect(cycleBrief(cycles.week!)).toBe("当前 7d 周期");
    expect(cycleBrief(cycles.current!)).toBe("当前订阅周期");
  });

  it("names the seven days reset ahead of their time, which begin at the reset", () => {
    const reset = at(2026, 11, 9, 8, 30);
    const cycles = claudeCycles(
      quota({
        windows: [
          {
            id: "seven_day",
            label: "当前 7d",
            usedPercent: 3,
            startsAt: reset,
            restartedAt: reset,
            resetsAt: weekEnd,
          },
        ],
      }),
    );
    expect(cycles.week).toEqual({
      id: "claude:7d",
      label: "当前 7d 周期（重置后）",
      start: reset,
      until: weekEnd,
      live: true,
    });
    // The time button is a column wide: it keeps the short name.
    expect(cycleBrief(cycles.week!)).toBe("当前 7d 周期");
    expect(cycleSpan(cycles.week!)).toBe("12/09 08:30 — 12/12 13:59");
    // Another period's reset is not the seven days'.
    const fable = claudeCycles(
      quota({
        windows: [
          ...quota().windows,
          {
            id: "weekly_scoped:fable",
            label: "Fable · 当前 7d",
            usedPercent: 1,
            startsAt: reset,
            restartedAt: reset,
            resetsAt: weekEnd,
          },
        ],
      }),
    );
    expect(fable.week?.label).toBe("当前 7d 周期");
    expect(fable.week?.start).toBe(weekStart);
  });

  it("orders the months before this one itself and drops what has no length", () => {
    const cycles = claudeCycles(
      quota({
        subscription: {
          createdAt: months[0],
          cycles: [
            { start: months[0], end: months[1], current: false },
            { start: months[2], end: months[3], current: true },
            { start: months[1], end: months[1], current: false },
            { start: months[1], end: months[2], current: false },
          ],
        },
      }),
    );
    expect(cycles.past.map((cycle) => cycle.start)).toEqual([
      months[1],
      months[0],
    ]);
  });

  it("says why the seven days cannot be chosen", () => {
    expect(
      claudeCycles(quota({ windows: [], error: "Claude 登录已失效" })).missing
        .week,
    ).toBe("Claude 登录已失效");
    const none = "没有进行中的 7d 周期";
    expect(claudeCycles(quota({ windows: [] })).missing.week).toBe(none);
    // The seven days saved from before a failed reading are still a cycle.
    expect(
      claudeCycles(quota({ error: "Claude 登录已失效", stale: true })).week,
    ).not.toBeNull();
    for (const sevenDay of [
      { idle: true, startsAt: null, resetsAt: null },
      { startsAt: null, resetsAt: weekEnd },
      { startsAt: weekStart, resetsAt: null },
    ]) {
      const cycles = claudeCycles(
        quota({
          windows: [
            { id: "seven_day", label: "当前 7d", usedPercent: 0, ...sevenDay },
          ],
        }),
      );
      expect(cycles.week).toBeNull();
      expect(cycles.missing.week).toBe(none);
    }
  });

  it("says why the subscription months cannot be chosen", () => {
    const unknown = claudeCycles(quota({ subscription: null }));
    expect(unknown.supported).toBe(true);
    expect(unknown.current).toBeNull();
    expect(unknown.missing.current).toBe("Claude Code 没有记录订阅建立时间");
    expect(unknown.missing.past).toBe("还没有过往的订阅周期");
    const first = claudeCycles(
      quota({
        subscription: {
          createdAt: months[2],
          cycles: [{ start: months[2], end: months[3], current: true }],
        },
      }),
    );
    expect(first.missing.current).toBeNull();
    expect(first.missing.past).toBe("还没有过往的订阅周期");
  });
});

describe("findCycle", () => {
  it("finds a cycle by the range the page holds and none once it is gone", () => {
    const cycles = claudeCycles(quota());
    expect(findCycle(cycles, "claude:7d")).toBe(cycles.week);
    expect(findCycle(cycles, "claude:cycle")).toBe(cycles.current);
    expect(findCycle(cycles, `claude:cycle:${months[0]}`)).toBe(cycles.past[1]);
    expect(findCycle(cycles, "claude:cycle:1")).toBeNull();
    expect(findCycle(claudeCycles(null), "claude:7d")).toBeNull();
    expect(findCycle(cycles, "today")).toBeNull();
  });

  it("tells a cycle from the page's other ranges", () => {
    expect(isCycle("claude:7d")).toBe(true);
    expect(isCycle(`claude:cycle:${months[0]}`)).toBe(true);
    for (const range of ["today", "7", "all", "custom"])
      expect(isCycle(range)).toBe(false);
  });
});

describe("cycle bounds", () => {
  it("writes the seven days to the minute and a month by the day", () => {
    const cycles = claudeCycles(quota());
    expect(cycleSpan(cycles.week!)).toBe("12/05 13:59 — 12/12 13:59");
    expect(cycleSpan(cycles.current!)).toBe("2026/12/05 — 2027/01/05");
    expect(cycleDays(cycles.past[0])).toBe("2026/11/05 — 2026/12/05");
    expect(cycleExact(cycles.week!)).toBe(
      "2026/12/05 13:59:59 — 2026/12/12 13:59:59",
    );
  });

  it("writes midnight as 00", () => {
    const cycles = claudeCycles(
      quota({
        windows: [
          {
            id: "seven_day",
            label: "当前 7d",
            usedPercent: 1,
            startsAt: at(2026, 11, 5),
            resetsAt: at(2026, 11, 12),
          },
        ],
      }),
    );
    expect(cycleSpan(cycles.week!)).toBe("12/05 00:00 — 12/12 00:00");
  });
});
