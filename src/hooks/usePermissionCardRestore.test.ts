/**
 * @vitest-environment jsdom
 */
import { act, renderHook } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { usePermissionCardRestore } from "./usePermissionCardRestore";
import type { PermissionPayload } from "@/lib/session";

const card: PermissionPayload = {
  rpcId: 7,
  sessionId: "s1",
  toolCallId: "tc",
  toolName: "search_replace",
  title: "Edit",
  preview: "",
  scopeKey: "search_replace:*",
  options: [],
};

afterEach(() => {
  vi.useRealTimers();
});

describe("usePermissionCardRestore", () => {
  it("pulls the card when awaiting and none is shown", async () => {
    vi.useFakeTimers();
    const pull = vi.fn(async () => card);
    const apply = vi.fn();
    renderHook(() =>
      usePermissionCardRestore({
        sessionId: "s1",
        awaiting: true,
        perm: null,
        enabled: true,
        pull,
        apply,
      }),
    );
    expect(pull).not.toHaveBeenCalled();
    await act(async () => {
      vi.advanceTimersByTime(300);
      await Promise.resolve();
    });
    expect(pull).toHaveBeenCalledWith("s1");
    expect(apply).toHaveBeenCalledWith(card);
  });

  it("does not pull while a card is already visible", async () => {
    vi.useFakeTimers();
    const pull = vi.fn(async () => card);
    renderHook(() =>
      usePermissionCardRestore({
        sessionId: "s1",
        awaiting: true,
        perm: card,
        enabled: true,
        pull,
        apply: vi.fn(),
      }),
    );
    await act(async () => {
      vi.advanceTimersByTime(1000);
    });
    expect(pull).not.toHaveBeenCalled();
  });

  it.each(["settled", "replaced", "switched", "unmounted"])(
    "ignores an in-flight restore when %s",
    async (change) => {
      vi.useFakeTimers();
      let finish!: (gate: PermissionPayload) => void;
      const pull = () => new Promise<PermissionPayload>((resolve) => {
        finish = resolve;
      });
      const apply = vi.fn();
      const props = {
        sessionId: "s1",
        awaiting: true,
        perm: null as PermissionPayload | null,
        enabled: true,
        pull,
        apply,
      };
      const { rerender, unmount } = renderHook(usePermissionCardRestore, {
        initialProps: props,
      });
      await act(async () => { await vi.advanceTimersByTimeAsync(300); });
      if (change === "unmounted") unmount();
      else rerender({
        ...props,
        sessionId: change === "switched" ? "s2" : "s1",
        awaiting: change === "replaced",
        perm: change === "replaced" ? { ...card, rpcId: 8 } : null,
      });
      await act(async () => { finish(card); });
      expect(apply).not.toHaveBeenCalled();
    },
  );

  it("retry pulls again after the automatic attempt", async () => {
    vi.useFakeTimers();
    const pull = vi.fn(async () => null);
    const { result } = renderHook(() =>
      usePermissionCardRestore({
        sessionId: "s1",
        awaiting: true,
        perm: null,
        enabled: true,
        pull,
        apply: vi.fn(),
      }),
    );
    await act(async () => {
      vi.advanceTimersByTime(300);
      await Promise.resolve();
    });
    expect(pull).toHaveBeenCalledTimes(1);
    act(() => {
      result.current.retry();
    });
    await act(async () => {
      await Promise.resolve();
    });
    expect(pull).toHaveBeenCalledTimes(2);
  });
});
