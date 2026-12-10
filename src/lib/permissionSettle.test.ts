import { describe, expect, it } from "vitest";

import {
  parkedPermissionAfterSettle,
  shouldClearPermissionGate,
  visiblePermissionAfterSettle,
} from "./permissionSettle";

type Card = { rpcId: number; sessionId: string; title: string };

function card(rpcId: number, sessionId = "s1", title = "tool"): Card {
  return { rpcId, sessionId, title };
}

describe("shouldClearPermissionGate", () => {
  it("clears when the bar still shows the settled request", () => {
    expect(
      shouldClearPermissionGate({ settledRpcId: 7, currentRpcId: 7 }),
    ).toBe(true);
    expect(
      shouldClearPermissionGate({ settledRpcId: 7, currentRpcId: null }),
    ).toBe(true);
  });

  it("keeps a newer request that arrived during IPC", () => {
    expect(
      shouldClearPermissionGate({ settledRpcId: 7, currentRpcId: 8 }),
    ).toBe(false);
  });
});

describe("parkedPermissionAfterSettle", () => {
  it("drops the parked card when it is the request just settled", () => {
    const parked = new Map<string, Card>([["s1", card(7)]]);
    expect(parkedPermissionAfterSettle(parked, "s1", 7)).toBeNull();
    expect(parked.has("s1")).toBe(false);
  });

  it("clears a missing park entry", () => {
    const parked = new Map<string, Card>();
    expect(parkedPermissionAfterSettle(parked, "s1", 7)).toBeNull();
    expect(parked.has("s1")).toBe(false);
  });

  it("keeps a newer card that replaced the settled one", () => {
    const newer = card(8, "s1", "next");
    const parked = new Map<string, Card>([["s1", newer]]);
    expect(parkedPermissionAfterSettle(parked, "s1", 7)).toEqual(newer);
    expect(parked.get("s1")).toEqual(newer);
  });

  it("does not touch another chat", () => {
    const other = card(3, "s2");
    const parked = new Map<string, Card>([["s2", other]]);
    expect(parkedPermissionAfterSettle(parked, "s1", 7)).toBeNull();
    expect(parked.get("s2")).toEqual(other);
  });
});

describe("visiblePermissionAfterSettle", () => {
  it("shows the newer parked card", () => {
    const newer = card(8, "s1", "next");
    expect(visiblePermissionAfterSettle(card(7), card(7), newer)).toEqual(
      newer,
    );
  });

  it("clears the bar when it still shows the settled request", () => {
    expect(visiblePermissionAfterSettle(card(7), card(7), null)).toBeNull();
  });

  it("keeps a newer visible card that is not the settled request", () => {
    const newer = card(8, "s1", "next");
    expect(visiblePermissionAfterSettle(newer, card(7), null)).toEqual(newer);
  });

  it("leaves another chat's bar alone", () => {
    const other = card(4, "s2");
    expect(visiblePermissionAfterSettle(other, card(7, "s1"), null)).toEqual(
      other,
    );
  });
});
