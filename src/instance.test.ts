import { act, renderHook } from "@testing-library/react";
import { afterEach, expect, it } from "vitest";
import type { InstanceState } from "./bridge-contracts";
import { setInstanceState, useInstance } from "./instance";
import { tokyo } from "./test-fixtures";

type Status = InstanceState["connection"]["status"];
const shown = (active: string, status: Status): InstanceState => ({
  revision: "r",
  active,
  machines: [],
  connection: { status, version: null, error: null, unsupported: [] },
});
/** The store as a page reads it, and how far its counts moved since. */
function follow() {
  const { result } = renderHook(() => useInstance());
  const start = result.current;
  return {
    set: (active: string, status: Status) =>
      act(() => setInstanceState(shown(active, status))),
    moved: () => ({
      switches: result.current.switches - start.switches,
      returns: result.current.returns - start.returns,
      key: result.current.key !== start.key,
    }),
  };
}
afterEach(() => setInstanceState(shown("local", "local")));

it("takes a server's first connection for no return", () => {
  setInstanceState(shown("m1", "connecting"));
  const store = follow();
  store.set("m1", "connected");
  expect(store.moved()).toEqual({ switches: 0, returns: 0, key: false });
});

it("counts a return once the server it lost answers, whether or not it showed connecting first", () => {
  setInstanceState(shown("m1", "connected"));
  const store = follow();
  store.set("m1", "offline");
  expect(store.moved()).toEqual({ switches: 0, returns: 0, key: false });
  store.set("m1", "connected");
  expect(store.moved()).toEqual({ switches: 0, returns: 1, key: true });

  store.set("m1", "offline");
  store.set("m1", "connecting");
  expect(store.moved().returns).toBe(1);
  store.set("m1", "connected");
  expect(store.moved().returns).toBe(2);
  // Connected all along since: nothing to come back from.
  store.set("m1", "connected");
  expect(store.moved().returns).toBe(2);
});

it("counts a return for a server that had answered and answers again, though it never showed offline", () => {
  setInstanceState(shown("m1", "connecting"));
  const store = follow();
  // The first connection, and the same state told again.
  store.set("m1", "connected");
  store.set("m1", "connected");
  expect(store.moved()).toEqual({ switches: 0, returns: 0, key: false });
  // Lost and dialed again by the desktop app, back within its grace.
  store.set("m1", "connecting");
  expect(store.moved()).toEqual({ switches: 0, returns: 0, key: false });
  store.set("m1", "connected");
  expect(store.moved()).toEqual({ switches: 0, returns: 1, key: true });
  // Away for longer: one return, however it was shown meanwhile.
  store.set("m1", "connecting");
  store.set("m1", "offline");
  store.set("m1", "connecting");
  store.set("m1", "connected");
  expect(store.moved().returns).toBe(2);
});

it("takes the first connection of another server for no return, whatever the one before had been through", () => {
  setInstanceState(shown("m1", "connected"));
  const store = follow();
  store.set("m1", "connecting");
  store.set("m2", "connecting");
  store.set("m2", "connected");
  expect(store.moved()).toEqual({ switches: 1, returns: 0, key: true });
  // And a server shown connected at once is known from then on.
  store.set("m1", "connected");
  store.set("m1", "connecting");
  store.set("m1", "connected");
  expect(store.moved()).toEqual({ switches: 2, returns: 1, key: true });
});

it("counts a return for a server first seen while it is dialed again, which the version it answered with tells", () => {
  const store = follow();
  act(() =>
    setInstanceState({
      ...shown("m1", "connecting"),
      connection: {
        status: "connecting",
        version: "0.63.1",
        error: null,
        unsupported: [],
      },
    }),
  );
  expect(store.moved()).toEqual({ switches: 1, returns: 0, key: true });
  store.set("m1", "connected");
  expect(store.moved()).toEqual({ switches: 1, returns: 1, key: true });
});

it("counts another instance shown apart, and leaves the loss with the one that had it", () => {
  setInstanceState(shown("m1", "offline"));
  const store = follow();
  store.set("local", "local");
  expect(store.moved()).toEqual({ switches: 1, returns: 0, key: true });
  store.set("m1", "connected");
  expect(store.moved()).toEqual({ switches: 2, returns: 0, key: true });
});

it("counts a server back under another address for another one, and not for its return", () => {
  const at = (sshHost: string, status: Status): InstanceState => ({
    ...shown("m1", status),
    machines: [{ ...tokyo, sshHost }],
  });
  setInstanceState(at("tokyo", "connected"));
  const store = follow();
  // Told of its new address before it is connected to.
  act(() => setInstanceState(at("osaka", "offline")));
  expect(store.moved()).toEqual({ switches: 0, returns: 0, key: false });
  act(() => setInstanceState(at("osaka", "connected")));
  expect(store.moved()).toEqual({ switches: 1, returns: 0, key: true });
  act(() => setInstanceState(at("osaka", "offline")));
  act(() => setInstanceState(at("osaka", "connected")));
  expect(store.moved()).toEqual({ switches: 1, returns: 1, key: true });
});
