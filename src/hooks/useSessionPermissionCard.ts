import {
  useCallback,
  useRef,
  useState,
  type RefObject,
  type SetStateAction,
} from "react";
import { isTauri } from "@/lib/api/host";
import { sessionGetState, sessionPendingPermission } from "@/lib/api/session";
import {
  parkedPermissionAfterSettle,
  visiblePermissionAfterSettle,
} from "@/lib/permissionSettle";
import type { PermissionPayload, SessionSnapshot } from "@/lib/session";
import { restoreSessionGate } from "@/lib/sessionGateRestore";
import { sessionLiveMapStore } from "@/lib/sessionLiveMapStore";
import { projectHostIntoLiveMap } from "@/lib/sessionLiveStore";
import { sessionShellStore } from "@/lib/sessionShellStore";
import { usePermissionCardRestore } from "./usePermissionCardRestore";

// Only repair a stale wait. A newer state event, especially Ready after a
// completed turn, must win over an earlier RPC result.
function syncPermissionState(id: string, snap: SessionSnapshot) {
  if (snap.sessionId !== id || snap.state === "awaiting_permission") return;
  const update = (prev: SessionSnapshot) =>
    prev.sessionId === id && prev.state === "awaiting_permission"
      ? {
          ...prev,
          state: snap.state,
          streamingMessageId: snap.streamingMessageId,
          lastError: snap.lastError,
        }
      : prev;
  sessionShellStore.setSession(update);
  sessionShellStore.setLiveHost(update);
  sessionLiveMapStore.setLiveMap((prev) =>
    prev[id]?.state === "awaiting_permission"
      ? projectHostIntoLiveMap(prev, snap)
      : prev,
  );
}

export function useSessionPermissionCard(
  session: SessionSnapshot,
  viewing: RefObject<string | null>,
) {
  const [perm, setVisible] = useState<PermissionPayload | null>(null);
  const parked = useRef(new Map<string, PermissionPayload>());
  const openAttempt = useRef(0);
  const { retry, invalidate } = usePermissionCardRestore({
    sessionId: session.sessionId,
    awaiting: session.state === "awaiting_permission",
    enabled: isTauri(),
    perm,
    pull: sessionPendingPermission,
    readState: sessionGetState,
    apply: (gate) => {
      const id = gate.sessionId;
      if (viewing.current !== id || parked.current.has(id)) return;
      parked.current.set(id, gate);
      setVisible(gate);
    },
    sync: (id, snap) => {
      if (viewing.current === id && !parked.current.has(id)) {
        syncPermissionState(id, snap);
      }
    },
  });

  // Invalidate both pull paths immediately, even when React batches a
  // permission event and its dismissal into the same render.
  const setPerm = useCallback(
    (next: SetStateAction<PermissionPayload | null>) => {
      openAttempt.current++;
      invalidate();
      setVisible(next);
    },
    [invalidate],
  );

  const restorePermission = useCallback(
    (id: string, stillOpen: () => boolean) => {
      const attempt = ++openAttempt.current;
      restoreSessionGate(id, () => attempt === openAttempt.current && stillOpen(), {
        parked,
        apply: setVisible,
        pull: sessionPendingPermission,
        enabled: isTauri(),
      });
    },
    [],
  );

  const settlePermission = useCallback(
    (gate: PermissionPayload, snap?: SessionSnapshot) => {
      const id = gate.sessionId;
      const kept = parkedPermissionAfterSettle(parked.current, id, gate.rpcId);
      if (viewing.current === id) {
        setPerm((cur) => visiblePermissionAfterSettle(cur, gate, kept));
      }
      if (kept) return;
      if (snap) syncPermissionState(id, snap);
      // Keep the immediate pull for a missed follow-up permission event.
      if (viewing.current === id) {
        restorePermission(id, () => viewing.current === id);
      }
    },
    [setPerm, restorePermission, viewing],
  );

  return {
    perm,
    setPerm,
    pendingPermBySessionRef: parked,
    restorePermission,
    settlePermission,
    retry,
  };
}
