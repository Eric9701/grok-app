/**
 * Re-fetch a permission card the window no longer has.
 *
 * `session://permission` is one-shot. Switching away after the toast, or a
 * reload, leaves the chat in `awaiting_permission` with no card to click.
 * Opening the chat pulls once; if the state is still awaiting and the card
 * never arrived, pull again after a short gap and expose a manual retry.
 */

import { useCallback, useLayoutEffect, useReducer, useRef, useState } from "react";
import type { PermissionPayload, SessionSnapshot } from "@/lib/session";

const RESTORE_GAP_MS = 300;

export function usePermissionCardRestore(opts: {
  sessionId: string | null;
  awaiting: boolean;
  perm: PermissionPayload | null;
  enabled: boolean;
  pull: (sessionId: string) => Promise<PermissionPayload | null>;
  apply: (gate: PermissionPayload) => void;
  readState?: (sessionId: string) => Promise<SessionSnapshot>;
  sync?: (sessionId: string, snapshot: SessionSnapshot) => void;
}) {
  const { sessionId, awaiting, perm, enabled } = opts;
  const [restoring, setRestoring] = useState(false);
  const attemptRef = useRef(0);
  const latest = useRef(opts);
  latest.current = opts;
  // A clear can arrive while the visible card is already null. React then
  // skips that state update, but a missing state event still needs a recheck.
  const [revision, recheck] = useReducer((value: number) => value + 1, 0);
  const invalidate = useCallback(() => {
    attemptRef.current++;
    recheck();
  }, []);

  const run = useCallback(
    (id: string, attempt: number) => {
      if (!enabled) return;
      setRestoring(true);
      void latest.current
        .pull(id)
        .then(async (gate) => {
          if (attemptRef.current !== attempt) return;
          if (gate) {
            if (gate.sessionId === id) latest.current.apply(gate);
            return;
          }
          // A null card can race a new request. Never infer Ready from it.
          const snap = await latest.current.readState?.(id);
          if (snap?.sessionId === id && attemptRef.current === attempt) {
            latest.current.sync?.(id, snap);
          }
        })
        .catch(() => {
          // Keep the placeholder; the user can retry.
        })
        .finally(() => {
          if (attemptRef.current === attempt) setRestoring(false);
        });
    },
    [enabled],
  );

  useLayoutEffect(() => {
    if (!sessionId || !awaiting || perm || !enabled) {
      setRestoring(false);
      return;
    }
    const attempt = attemptRef.current + 1;
    attemptRef.current = attempt;
    const timer = window.setTimeout(() => {
      if (attemptRef.current !== attempt) return;
      run(sessionId, attempt);
    }, RESTORE_GAP_MS);
    return () => {
      window.clearTimeout(timer);
      // A request which already left the renderer can outlive its timer.
      attemptRef.current++;
    };
  }, [sessionId, awaiting, perm, enabled, run, revision]);

  const retry = useCallback(() => {
    if (!sessionId || !enabled || !awaiting || perm) return;
    const attempt = attemptRef.current + 1;
    attemptRef.current = attempt;
    run(sessionId, attempt);
  }, [sessionId, enabled, awaiting, perm, run]);

  return { restoring, retry, invalidate };
}
