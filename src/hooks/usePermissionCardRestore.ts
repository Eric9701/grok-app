/**
 * Re-fetch a permission card the window no longer has.
 *
 * `session://permission` is one-shot. Switching away after the toast, or a
 * reload, leaves the chat in `awaiting_permission` with no card to click.
 * Opening the chat pulls once; if the state is still awaiting and the card
 * never arrived, pull again after a short gap and expose a manual retry.
 */

import { useCallback, useEffect, useRef, useState } from "react";
import type { PermissionPayload } from "@/lib/session";

const RESTORE_GAP_MS = 300;

export function usePermissionCardRestore(opts: {
  sessionId: string | null;
  awaiting: boolean;
  perm: PermissionPayload | null;
  enabled: boolean;
  pull: (sessionId: string) => Promise<PermissionPayload | null>;
  apply: (gate: PermissionPayload) => void;
}): { restoring: boolean; retry: () => void } {
  const { sessionId, awaiting, perm, enabled, pull, apply } = opts;
  const [restoring, setRestoring] = useState(false);
  const attemptRef = useRef(0);
  const applyRef = useRef(apply);
  applyRef.current = apply;
  const pullRef = useRef(pull);
  pullRef.current = pull;

  const run = useCallback(
    (id: string, attempt: number) => {
      if (!enabled) return;
      setRestoring(true);
      void pullRef
        .current(id)
        .then((gate) => {
          if (attemptRef.current !== attempt) return;
          if (gate && gate.sessionId === id) applyRef.current(gate);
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

  useEffect(() => {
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
    return () => window.clearTimeout(timer);
  }, [sessionId, awaiting, perm, enabled, run]);

  const retry = useCallback(() => {
    if (!sessionId || !enabled) return;
    const attempt = attemptRef.current + 1;
    attemptRef.current = attempt;
    run(sessionId, attempt);
  }, [sessionId, enabled, run]);

  return { restoring, retry };
}
