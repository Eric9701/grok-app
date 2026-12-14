/**
 * Permission-bar settle policy.
 *
 * A successful `session_resolve_permission` used to clear every gate for the
 * chat. When the agent raises the next `session/request_permission` before
 * that IPC returns, the success callback wiped the new card and the turn sat
 * on "Needs permission" with nothing to click.
 *
 * Same rule as ask-user (#844): only drop the request that was just answered.
 */

/** Drop the visible bar only when it still shows the request we just settled. */
export function shouldClearPermissionGate(input: {
  settledRpcId: number;
  currentRpcId: number | null | undefined;
}): boolean {
  return (
    input.currentRpcId == null || input.currentRpcId === input.settledRpcId
  );
}

/**
 * Remove the parked card for `sessionId` only when it is the settled request.
 * A newer card that arrived during the IPC stays parked and is returned.
 */
export function parkedPermissionAfterSettle<T extends { rpcId: number }>(
  parked: Map<string, T>,
  sessionId: string,
  settledRpcId: number,
): T | null {
  const current = parked.get(sessionId);
  if (!current || current.rpcId === settledRpcId) {
    parked.delete(sessionId);
    return null;
  }
  return current;
}

/**
 * Next visible permission bar after a successful settle.
 *
 * A parked newer card wins. Otherwise clear only the settled request on this
 * chat; a bar for another chat is left alone.
 */
export function visiblePermissionAfterSettle<
  T extends { rpcId: number; sessionId: string },
>(
  current: T | null,
  settled: { rpcId: number; sessionId: string },
  keptParked: T | null,
): T | null {
  if (keptParked) return keptParked;
  if (!current || current.sessionId !== settled.sessionId) return current;
  if (current.rpcId === settled.rpcId) return null;
  return current;
}

/**
 * Why a `session_resolve_permission` failure happened.
 *
 * `gone` — the request already timed out, was cancelled, or the agent is
 * dead. The bar must close.
 * `stale` — this card is not the live request. Drop it and restore whatever
 * the host still has.
 * `retryable` — the answer may still be deliverable (stdin timeout, etc.).
 */
export type PermissionResolveFailure = "gone" | "stale" | "retryable";

/** Host token: the gate was released because it can no longer be answered. */
export const PERMISSION_GATE_GONE = "PERMISSION_GATE_GONE";

export function classifyPermissionResolveFailure(
  message: string,
): PermissionResolveFailure {
  const m = message.toLowerCase();
  if (m.includes(PERMISSION_GATE_GONE.toLowerCase())) return "gone";
  if (m.includes("stale permission")) return "stale";
  if (
    m.includes("no pending permission") ||
    m.includes("request expired") ||
    m.includes("was cancelled") ||
    m.includes("was canceled") ||
    m.includes("no longer running") ||
    m.includes("no agent process")
  ) {
    return "gone";
  }
  return "retryable";
}

export function shouldDismissPermissionOnFailure(
  kind: PermissionResolveFailure,
): boolean {
  return kind === "gone" || kind === "stale";
}

/**
 * Whether the permission bar is still on screen after an allow / deny /
 * timeout. Success, an already-dead request, and deny-or-timeout (even when
 * delivery fails) all close it. A failed Allow stays up so the user can retry.
 */
export function permissionBarAfterAction(input: {
  action: "allow" | "deny" | "timeout";
  delivered: boolean;
  errorMessage?: string;
}): "closed" | "open" {
  if (input.delivered) return "closed";
  const kind = classifyPermissionResolveFailure(input.errorMessage ?? "");
  if (shouldDismissPermissionOnFailure(kind)) return "closed";
  if (input.action === "deny" || input.action === "timeout") return "closed";
  return "open";
}
