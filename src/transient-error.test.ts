import { act, renderHook } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { ERROR_SHOWN_FOR_MS, useTransientError } from "./transient-error";

describe("useTransientError", () => {
  beforeEach(() => {
    vi.useFakeTimers();
  });
  afterEach(() => {
    vi.useRealTimers();
  });

  it("clears an error after eight seconds", () => {
    const { result } = renderHook(() => useTransientError());
    act(() => result.current[1]("保存失败"));
    expect(result.current[0]).toBe("保存失败");
    act(() => vi.advanceTimersByTime(ERROR_SHOWN_FOR_MS - 1));
    expect(result.current[0]).toBe("保存失败");
    act(() => vi.advanceTimersByTime(1));
    expect(result.current[0]).toBe("");
    expect(ERROR_SHOWN_FOR_MS).toBe(8000);
  });

  it("starts over when the same error is set again", () => {
    const { result } = renderHook(() => useTransientError());
    act(() => result.current[1]("保存失败"));
    act(() => vi.advanceTimersByTime(6000));
    act(() => result.current[1]("保存失败"));
    act(() => vi.advanceTimersByTime(6000));
    expect(result.current[0]).toBe("保存失败");
    act(() => vi.advanceTimersByTime(2000));
    expect(result.current[0]).toBe("");
  });

  it("clears to the given empty value and stops on an empty value", () => {
    const { result } = renderHook(() =>
      useTransientError<string | null>(null),
    );
    act(() => result.current[1]("读取失败"));
    act(() => result.current[1](null));
    expect(result.current[0]).toBeNull();
    act(() => result.current[1]("读取失败"));
    act(() => vi.advanceTimersByTime(ERROR_SHOWN_FOR_MS));
    expect(result.current[0]).toBeNull();
  });

  it("does not update after unmount", () => {
    const errors = vi.spyOn(console, "error").mockImplementation(() => {});
    const { result, unmount } = renderHook(() => useTransientError());
    act(() => result.current[1]("保存失败"));
    unmount();
    expect(vi.getTimerCount()).toBe(0);
    act(() => vi.advanceTimersByTime(ERROR_SHOWN_FOR_MS));
    expect(errors).not.toHaveBeenCalled();
    errors.mockRestore();
  });
});
