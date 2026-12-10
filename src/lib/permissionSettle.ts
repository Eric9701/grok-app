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
