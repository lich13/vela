import { act, render } from "@testing-library/react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { calls, mock } from "./test-bridge";
vi.mock("./bridge", async () => (await import("./test-bridge")).bridge);
import { refit, useQuickHeight } from "./quick-height";

/** What the panel holds, by the class of each part. */
let high: Record<string, number>;
let resized: () => void;
const part = (el: HTMLElement) => high[el.className] ?? 0;
/** The window the native side gives, between its two limits. */
const answer = () => {
  const asked = calls("resize_quick").at(-1)?.[1].height as number;
  window.innerHeight = Math.min(860, Math.max(300, asked));
};

function Panel({ settled }: { settled: boolean }) {
  const list = useQuickHeight(settled);
  return (
    <div className="panel">
      <div className="head" />
      <div className="scroll">
        <div className="list" ref={list} />
      </div>
      <div className="foot" />
    </div>
  );
}
/** The list has become this high, and the panel has been told so. */
const holds = (list: number) => {
  high.list = list;
  act(() => resized());
  answer();
};
const asks = async () => {
  await act(async () => {
    refit();
    await new Promise((done) => requestAnimationFrame(done));
  });
  answer();
};

beforeEach(() => {
  mock.command.mockReset();
  high = { head: 164, list: 300, foot: 36 };
  window.innerHeight = 300;
  vi.spyOn(HTMLElement.prototype, "offsetHeight", "get").mockImplementation(
    function (this: HTMLElement) {
      return part(this);
    },
  );
  vi.spyOn(HTMLElement.prototype, "offsetTop", "get").mockImplementation(
    // Only the foot is asked: it ends the window.
    () => window.innerHeight - high.foot,
  );
  vi.spyOn(Element.prototype, "clientHeight", "get").mockImplementation(
    () => window.innerHeight - high.head - high.foot,
  );
  vi.stubGlobal(
    "ResizeObserver",
    class {
      constructor(told: () => void) {
        resized = told;
      }
      observe() {}
      disconnect() {}
    },
  );
});
afterEach(() => {
  vi.restoreAllMocks();
  window.innerHeight = 768;
});

it("takes the height of what it holds, grows by itself and is made lower only by the user", async () => {
  render(<Panel settled />);
  answer();
  expect(window.innerHeight).toBe(500);
  // Five of six providers gone: nothing moves under the pointer.
  holds(60);
  expect(window.innerHeight).toBe(500);
  holds(420);
  expect(window.innerHeight).toBe(620);
  holds(60);
  await asks();
  expect(calls("resize_quick").at(-1)![1]).toEqual({ height: 260 });
  expect(window.innerHeight).toBe(300);
  // Past what it may be it is not asked for the same over and over.
  holds(900);
  const asked = calls("resize_quick").length;
  act(() => resized());
  expect(window.innerHeight).toBe(860);
  expect(calls("resize_quick")).toHaveLength(asked);
});

it("keeps its height while what is shown is read, and takes that of what comes", () => {
  high.list = 420;
  const first = render(<Panel settled />);
  answer();
  first.unmount();
  // Another platform's: not read yet, there is little to be seen.
  high.list = 40;
  const { rerender } = render(<Panel settled={false} />);
  expect(window.innerHeight).toBe(620);
  high.list = 100;
  rerender(<Panel settled />);
  answer();
  expect(window.innerHeight).toBe(300);
});

it("stays as it is while a row is dragged, and follows once it is let go", () => {
  vi.useFakeTimers();
  try {
    render(<Panel settled />);
    answer();
    const row = document.querySelector(".list")!;
    row.innerHTML = '<div class="is-dragging"></div>';
    holds(420);
    expect(window.innerHeight).toBe(500);
    row.innerHTML = "";
    act(() => vi.advanceTimersByTime(200));
    answer();
    expect(window.innerHeight).toBe(620);
  } finally {
    vi.useRealTimers();
  }
});
