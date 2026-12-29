import { vi } from "vitest";
import { GATEWAY_CLIENTS, type ClientId } from "./types";

const command = vi.fn();

/** What a test drives: the stubs and the listeners the page registered. */
export const mock = {
  command,
  /**
   * `local.command`: this machine whichever instance is shown. It answers as
   * `command` does until a test gives it answers of its own.
   */
  local: vi.fn((...args: any[]): any => command(...args)),
  /** For `vi.mock("./confirmation", () => ({ confirmAction: mock.confirm }))`. */
  confirm: vi.fn(),
  listeners: new Map<string, (value?: unknown) => void>(),
};

/** Every call of one command so far, oldest first, each as `[name, args]`. */
export const calls = (name: string) =>
  command.mock.calls.filter(([called]) => called === name);

type Answer = (...args: any[]) => any;
/** The directory of the gateways a test answers `get_gateway` with, where it answers none itself. */
const directoryOf = async () => {
  // Of all its answers, laid over one another: not told of as a call.
  const answers = command.getMockImplementation();
  const gateway = async (clientId: ClientId) => {
    const state = await answers?.("get_gateway", { clientId });
    return { providers: state?.providers ?? [], entryKeys: state?.entryKeys ?? [] };
  };
  return Object.fromEntries(
    await Promise.all(
      GATEWAY_CLIENTS.map(async (clientId) => [
        clientId,
        await gateway(clientId).catch(() => undefined),
      ]),
    ),
  );
};
const wrapCommandImpl =
  (impl?: Answer) =>
  async (name: string, ...rest: unknown[]) => {
    if (name !== "get_gateway_directory") return impl?.(name, ...rest);
    try {
      return (await impl?.(name, ...rest)) ?? (await directoryOf());
    } catch (err) {
      if (
        err instanceof Error &&
        /^Unexpected (?:fixture )?command: /.test(err.message)
      )
        return directoryOf();
      throw err;
    }
  };

const rawMockImpl = mock.command.mockImplementation.bind(mock.command);
const rawMockReset = mock.command.mockReset.bind(mock.command);
const defaultCommandImpl = wrapCommandImpl();
rawMockImpl(defaultCommandImpl);
mock.command.mockImplementation = ((fn?: Answer) =>
  rawMockImpl(fn ? wrapCommandImpl(fn) : defaultCommandImpl)) as typeof mock.command.mockImplementation;
mock.command.mockReset = (() => {
  rawMockReset();
  rawMockImpl(defaultCommandImpl);
  return mock.command;
}) as typeof mock.command.mockReset;

/**
 * Answers one command with `fn`, called with the command's arguments, from
 * here on. Every other command is answered as it was.
 */
export function answer(name: string, fn: (...args: any[]) => unknown) {
  const usual = command.getMockImplementation()!;
  mock.command.mockImplementation(async (called: string, ...rest: unknown[]) =>
    called === name ? fn(...rest) : usual(called, ...rest),
  );
}

/** A promise the test settles when it chooses to. */
export function deferred<T = void>() {
  let resolve!: (value: T) => void;
  let reject!: (reason: unknown) => void;
  const promise = new Promise<T>((done, fail) => {
    resolve = done;
    reject = fail;
  });
  return { promise, resolve, reject };
}

type Listener = (value?: unknown) => void;
/** One event's listeners, told together by calling it. */
type Told = Listener & { all: Set<Listener> };

function tellAll(): Told {
  const all = new Set<Listener>();
  return Object.assign(
    (value?: unknown) => {
      for (const one of [...all]) one(value);
    },
    { all },
  );
}

/**
 * Stands in for `./bridge`:
 * `vi.mock("./bridge", async () => (await import("./test-bridge")).bridge)`.
 */
export const bridge = {
  preview: false,
  command: mock.command,
  local: { command: mock.local },
  /**
   * Every listener of an event hears it, as in the app: `mock.listeners` holds
   * one function per event that tells them all, until the last one leaves.
   */
  subscribe: vi.fn(async (name: string, listener: Listener) => {
    const known = mock.listeners.get(name) as Told | undefined;
    const told = known?.all ? known : tellAll();
    mock.listeners.set(name, told);
    told.all.add(listener);
    return () => {
      told.all.delete(listener);
      if (!told.all.size && mock.listeners.get(name) === told) {
        mock.listeners.delete(name);
      }
    };
  }),
};

/** `bridge` for pages that also read the freeze state: no client is frozen. */
export const unfrozenBridge = {
  ...bridge,
  command: (name: string, args?: unknown) =>
    name === "get_gateway_freeze"
      ? Promise.resolve({
          clients: GATEWAY_CLIENTS.map((clientId) => ({
            clientId,
            frozen: false,
          })),
        })
      : mock.command(name, args),
};

/** `bridge` for pages that also show the official quota: none has been read. */
export const unaskedBridge = {
  ...bridge,
  command: (name: string, ...args: unknown[]) =>
    name === "get_official_quota"
      ? Promise.resolve({ instance: "local", clients: [] })
      : mock.command(name, ...args),
};
