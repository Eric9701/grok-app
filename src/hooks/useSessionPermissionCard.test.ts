// @vitest-environment jsdom
import { act, cleanup, renderHook } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { sessionGetState, sessionPendingPermission } from "@/lib/api/session";
import { IDLE_SNAPSHOT, type PermissionPayload } from "@/lib/session";
import { sessionShellStore } from "@/lib/sessionShellStore";
import { sessionLiveMapStore } from "@/lib/sessionLiveMapStore";
import { projectHostIntoLiveMap } from "@/lib/sessionLiveStore";
import { useFocusedSession } from "./useSessionShell";
import { useSessionPermissionCard } from "./useSessionPermissionCard";

vi.mock("@/lib/api/host", () => ({ isTauri: () => true }));
vi.mock("@/lib/api/session", () => ({
  sessionPendingPermission: vi.fn(),
  sessionGetState: vi.fn(),
}));

const waiting = {
  ...IDLE_SNAPSHOT,
  sessionId: "s1",
  state: "awaiting_permission" as const,
};
const running = { ...waiting, state: "streaming" as const };
const gate: PermissionPayload = {
  sessionId: "s1", rpcId: 7, toolCallId: "tc", toolName: "edit",
  title: "Edit", preview: "", scopeKey: "edit:*", options: [],
};

function mountCard() {
  const viewing = { current: "s1" };
  return renderHook(() => useSessionPermissionCard(useFocusedSession(), viewing));
}

beforeEach(() => {
  vi.useFakeTimers();
  sessionShellStore.setSession(waiting);
  sessionShellStore.setLiveHost(waiting);
  sessionLiveMapStore.setMap(projectHostIntoLiveMap({}, waiting));
  vi.mocked(sessionPendingPermission).mockResolvedValue(null);
});
afterEach(() => {
  cleanup();
  vi.useRealTimers();
  vi.resetAllMocks();
  sessionShellStore.resetForTests();
  sessionLiveMapStore.resetForTests();
});

describe("permission wait recovery (T-34)", () => {
  it("applies the answer snapshot even when the state event was lost", async () => {
    const { result } = mountCard();
    act(() => {
      result.current.pendingPermBySessionRef.current.set("s1", gate);
      result.current.setPerm(gate);
    });
    act(() => result.current.settlePermission(gate, running));
    expect(result.current.perm).toBeNull();
    expect(sessionShellStore.getSession().state).toBe("streaming");
    expect(sessionShellStore.getLiveHost().state).toBe("streaming");
    expect(sessionLiveMapStore.getBusySnapshot().permissionKey).toBe("");
    await act(async () => { await vi.advanceTimersByTimeAsync(500); });
    expect(sessionPendingPermission).toHaveBeenCalledTimes(1);
    expect(sessionGetState).not.toHaveBeenCalled();
  });

  it("refreshes the target chat after a null pull and a manual retry", async () => {
    vi.mocked(sessionGetState)
      .mockResolvedValueOnce(waiting)
      .mockResolvedValueOnce({ ...running, state: "ready" });
    const { result } = mountCard();
    await act(async () => { await vi.advanceTimersByTimeAsync(300); });
    expect(sessionGetState).toHaveBeenCalledWith("s1");
    expect(sessionShellStore.getSession().state).toBe("awaiting_permission");
    await act(async () => { result.current.retry(); });
    expect(sessionShellStore.getSession().state).toBe("ready");
    expect(sessionLiveMapStore.getBusySnapshot().permissionKey).toBe("");
  });

  it("does not release the next gate on a late answer or state query", async () => {
    let finish!: (snap: typeof running) => void;
    vi.mocked(sessionGetState).mockImplementationOnce(
      () => new Promise((resolve) => { finish = resolve; }),
    );
    const { result } = mountCard();
    await act(async () => { await vi.advanceTimersByTimeAsync(300); });
    const next = { ...gate, rpcId: 8 };
    act(() => {
      result.current.pendingPermBySessionRef.current.set("s1", next);
      result.current.setPerm(next);
      result.current.settlePermission(gate, running);
    });
    await act(async () => { finish(running); });
    expect(result.current.perm).toBe(next);
    expect(sessionShellStore.getSession().state).toBe("awaiting_permission");
    expect(sessionLiveMapStore.getBusySnapshot().permissionKey).toBe("s1");
  });

  it("does not reapply a late session-open pull after an answer", async () => {
    let finish!: (card: PermissionPayload) => void;
    vi.mocked(sessionPendingPermission).mockImplementationOnce(
      () => new Promise((resolve) => { finish = resolve; }),
    );
    const { result } = mountCard();
    act(() => result.current.restorePermission("s1", () => true));
    act(() => result.current.settlePermission(gate, running));
    await act(async () => { finish(gate); });
    expect(result.current.perm).toBeNull();
    expect(result.current.pendingPermBySessionRef.current.size).toBe(0);
  });

  it("rechecks a cleared request even when the visible card was already null", async () => {
    vi.mocked(sessionGetState).mockResolvedValue(running);
    let finish!: (card: PermissionPayload) => void;
    vi.mocked(sessionPendingPermission).mockImplementationOnce(
      () => new Promise((resolve) => { finish = resolve; }),
    );
    const { result } = mountCard();
    await act(async () => { await vi.advanceTimersByTimeAsync(300); });
    act(() => result.current.setPerm(null));
    await act(async () => {
      finish(gate);
      await vi.advanceTimersByTimeAsync(300);
    });
    expect(result.current.perm).toBeNull();
    expect(sessionShellStore.getSession().state).toBe("streaming");
    expect(sessionLiveMapStore.getBusySnapshot().permissionKey).toBe("");
  });

  it("recovers a follow-up when the new permission event was missed", async () => {
    const next = { ...gate, rpcId: 8 };
    vi.mocked(sessionPendingPermission).mockResolvedValueOnce(next);
    const { result } = mountCard();
    await act(async () => { result.current.settlePermission(gate, waiting); });
    expect(result.current.perm).toEqual(next);
    expect(sessionShellStore.getSession().state).toBe("awaiting_permission");
  });

  it("never uses another chat's state or rolls back a terminal event", () => {
    const { result } = mountCard();
    act(() => result.current.settlePermission(gate, { ...running, sessionId: "other" }));
    expect(sessionShellStore.getSession().state).toBe("awaiting_permission");
    act(() => {
      sessionShellStore.setSession({ ...running, state: "ready" });
      result.current.settlePermission(gate, running);
    });
    expect(sessionShellStore.getSession().state).toBe("ready");
  });
});
