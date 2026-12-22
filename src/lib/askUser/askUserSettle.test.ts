import { describe, expect, it, vi } from "vitest";
import {
  askUserDismissLocked,
  canClaimAskUserSettle,
  clearMatchingAskUser,
  settleAskUserDecision,
  shouldClearAskUserGate,
  shouldRestoreAskUserOnError,
} from "./askUserSettle";

const payload = { rpcId: 7, sessionId: "s1" };

describe("askUserDismissLocked", () => {
  it("never locks Dismiss / X while accept IPC is in flight (#844)", () => {
    expect(askUserDismissLocked(false)).toBe(false);
    expect(askUserDismissLocked(true)).toBe(false);
  });
});

describe("canClaimAskUserSettle", () => {
  it("lets the first accept or cancel claim the request", () => {
    expect(canClaimAskUserSettle(null, 7)).toBe(true);
  });

  it("rejects a second settle for the same rpcId", () => {
    expect(canClaimAskUserSettle(7, 7)).toBe(false);
  });
});

describe("shouldRestoreAskUserOnError", () => {
  it("restores a failed accept on the same chat", () => {
    expect(
      shouldRestoreAskUserOnError({
        decision: "accepted",
        payload,
        viewingSessionId: "s1",
        currentRpcId: null,
      }),
    ).toBe(true);
  });

  it("does not restore a failed cancel", () => {
    expect(
      shouldRestoreAskUserOnError({
        decision: "cancelled",
        payload,
        viewingSessionId: "s1",
        currentRpcId: null,
      }),
    ).toBe(false);
  });

  it("does not restore after the user left the chat", () => {
    expect(
      shouldRestoreAskUserOnError({
        decision: "accepted",
        payload,
        viewingSessionId: "s2",
        currentRpcId: null,
      }),
    ).toBe(false);
  });

  it("does not restore over a newer questionnaire", () => {
    expect(
      shouldRestoreAskUserOnError({
        decision: "accepted",
        payload,
        viewingSessionId: "s1",
        currentRpcId: 8,
      }),
    ).toBe(false);
  });
});

describe("shouldClearAskUserGate", () => {
  it("clears when nothing newer is showing", () => {
    expect(shouldClearAskUserGate({ settledRpcId: 7, currentRpcId: null })).toBe(
      true,
    );
    expect(shouldClearAskUserGate({ settledRpcId: 7, currentRpcId: 7 })).toBe(
      true,
    );
  });

  it("keeps a newer questionnaire that arrived during IPC", () => {
    expect(shouldClearAskUserGate({ settledRpcId: 7, currentRpcId: 8 })).toBe(
      false,
    );
  });
});

describe("settleAskUserDecision", () => {
  it("dismisses after a successful accept", async () => {
    const resolve = vi.fn().mockResolvedValue(undefined);
    const out = await settleAskUserDecision({
      payload,
      decision: "accepted",
      answers: { q: "yes" },
      viewingSessionId: () => "s1",
      currentRpcId: () => null,
      resolve,
    });
    expect(out).toEqual({ kind: "dismiss" });
    expect(resolve).toHaveBeenCalledWith({
      decision: "accepted",
      answers: { q: "yes" },
      rpcId: 7,
      sessionId: "s1",
    });
  });

  it("restores a failed accept so the user can retry", async () => {
    const err = new Error("stdin write timeout");
    const out = await settleAskUserDecision({
      payload,
      decision: "accepted",
      viewingSessionId: () => "s1",
      currentRpcId: () => null,
      resolve: vi.fn().mockRejectedValue(err),
    });
    expect(out).toEqual({ kind: "restore", error: err });
  });

  it("does not restore over a newer questionnaire that arrived during IPC", async () => {
    const out = await settleAskUserDecision({
      payload,
      decision: "accepted",
      viewingSessionId: () => "s1",
      currentRpcId: () => 8,
      resolve: vi.fn().mockRejectedValue(new Error("timeout")),
    });
    expect(out).toEqual({ kind: "dismiss" });
  });

  it("still hides after a failed cancel", async () => {
    const out = await settleAskUserDecision({
      payload,
      decision: "cancelled",
      viewingSessionId: () => "s1",
      currentRpcId: () => null,
      resolve: vi.fn().mockRejectedValue(new Error("gone")),
    });
    expect(out).toEqual({ kind: "dismiss" });
  });
});

describe("CLI questionnaire expiry", () => {
  it("does not send late answers or an automatic cancellation", async () => {
    const resolve = vi.fn();
    for (const decision of ["accepted", "cancelled"] as const) {
      expect(await settleAskUserDecision({
        payload: { ...payload, expiresAtMs: Date.now() - 1 },
        decision,
        viewingSessionId: () => "s1",
        currentRpcId: () => null,
        resolve,
      })).toEqual({ kind: "expired" });
    }
    expect(resolve).not.toHaveBeenCalled();
  });

  it("does not restore an answer rejected by the host as stale", async () => {
    const resolve = vi.fn().mockRejectedValue(new Error("ask_user_expired"));
    expect(await settleAskUserDecision({
      payload: { ...payload, toolCallId: "t1" },
      decision: "accepted",
      viewingSessionId: () => "s1",
      currentRpcId: () => null,
      resolve,
    })).toEqual({ kind: "expired" });
    expect(resolve).toHaveBeenCalledWith(expect.objectContaining({ toolCallId: "t1" }));
  });

  it("only removes the matching background question even when RPC zero is reused", () => {
    const q = { sessionId: "s1", rpcId: 0, toolCallId: "new" };
    const pending = new Map([["s1", q], ["s2", { ...q, sessionId: "s2" }]]);
    expect(clearMatchingAskUser(pending, { ...q, toolCallId: "old" })).toBe(false);
    expect(clearMatchingAskUser(pending, { ...q, rpcId: 1 })).toBe(false);
    expect(clearMatchingAskUser(pending, q)).toBe(true);
    expect([...pending.keys()]).toEqual(["s2"]);
  });
});
