/** Sidebar → fleet page handoff. Not persisted. */

export type FleetNavRequest =
  | { kind: "open"; id: string }
  | { kind: "new"; agentId: string };

let pending: FleetNavRequest | null = null;
let activeId: string | null = null;
const listeners = new Set<() => void>();

function emit() {
  for (const listener of listeners) listener();
}

export function requestFleetConversation(request: FleetNavRequest) {
  pending = request;
  if (request.kind === "open") activeId = request.id;
  if (!(window.location.hash || "").startsWith("#/fleet")) {
    window.location.hash = "#/fleet";
  }
  emit();
}

export function setFleetActiveConversation(id: string | null) {
  if (activeId === id) return;
  activeId = id;
  emit();
}

export function getFleetActiveConversation() {
  return activeId;
}

export function subscribeFleetNav(listener: () => void) {
  listeners.add(listener);
  return () => {
    listeners.delete(listener);
  };
}

export function takeFleetNav(): FleetNavRequest | null {
  const next = pending;
  pending = null;
  return next;
}
