import { useCallback, useEffect, useRef, useState } from "react";
import * as api from "@/lib/api";
import type {
  BrowserAutomationEvent,
  BrowserGrantMode,
  BrowserAutomationState,
  BrowserReadiness,
} from "@/lib/api/browserAutomation";
import { reduceAutomationEvent, rememberBrowserSite } from "@/lib/browserAutomation";

export type BrowserActivityItem = {
  seq: number;
  phase: string;
  tool: string;
  error: string | null;
};

// All mounts in a window share a sequence, including Strict Mode remounts.
let nextClientSeq = 0;

type BoundView = {
  sessionId: string | null;
  viewId: string;
  generation: number;
};

function errorCode(err: unknown): string {
  if (typeof err === "string" && err.trim()) return err.trim();
  if (err instanceof Error && err.message.trim()) return err.message.trim();
  return "BRIDGE_UNAVAILABLE";
}

/**
 * Bind one side-browser tab to the host automation registry.
 * Hiding the tab, design mode, or a hidden document pauses the grant.
 * Coming back does not resume it.
 */
export function useBrowserAutomation(opts: {
  tabId: string;
  sessionId: string | null;
  active: boolean;
  designMode: boolean;
  native?: boolean;
  inheritPopup: boolean;
  pageLoading: boolean;
}) {
  const { tabId, sessionId, active, designMode, inheritPopup, pageLoading } = opts;
  const native = !!opts.native;
  const [readiness, setReadiness] = useState<BrowserReadiness | null>(null);
  const [state, setState] = useState<BrowserAutomationState | null>(null);
  const [activity, setActivity] = useState<BrowserActivityItem[]>([]);
  const [stateError, setStateError] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [hidden, setHidden] = useState(
    () => typeof document !== "undefined" && document.hidden,
  );
  const enabled = !!tabId && !!readiness?.enabled && api.isTauri();
  const [view, setView] = useState<BoundView | null>(null);
  const viewRef = useRef<BoundView | null>(null);
  const stateRequest = useRef(0);
  const lastSeq = useRef(0);

  const refreshState = useCallback(async () => {
    const target = viewRef.current;
    if (!target || !api.isTauri()) return;
    const request = ++stateRequest.current;
    try {
      const next = await api.browserAutomationState(tabId);
      if (request !== stateRequest.current || target !== viewRef.current ||
          next.viewId !== target.viewId || next.generation !== target.generation ||
          next.seq < lastSeq.current) return;
      lastSeq.current = next.seq;
      setStateError(null);
      setState(next);
    } catch (err) {
      if (request === stateRequest.current) setStateError(errorCode(err));
    }
  }, [tabId]);

  useEffect(() => {
    if (!tabId || !api.isTauri()) return;
    let stop = false;
    const tick = async () => {
      try {
        const next = await api.browserAutomationReadiness();
        if (!stop) setReadiness(next);
      } catch {
        /* the bar stays hidden until the host answers */
      }
    };
    void tick();
    const timer = window.setInterval(() => void tick(), 4000);
    return () => {
      stop = true;
      window.clearInterval(timer);
    };
  }, [tabId]);

  useEffect(() => {
    if (!api.isTauri() || !enabled) return;
    const seq = ++nextClientSeq;
    let cancelled = false;
    // Native windows are registered and destroyed by the host. Switching
    // the controls in the parent must not detach or re-create their grants.
    const attach = native
      ? api.browserAutomationState(tabId).then(({viewId, generation}) => {
          if (!viewId) throw new Error("VIEW_GONE");
          return { viewId, generation, ignored: false };
        })
      : api.browserAutomationAttach(tabId, seq);
    void attach
      .then((result) => {
        if (cancelled) {
          if (!native && !result.ignored) {
            void api.browserAutomationDetach(result.viewId, result.generation).catch(() => {});
          }
          return;
        }
        if (result.ignored) return;
        const bound = { viewId: result.viewId, generation: result.generation, sessionId };
        viewRef.current = bound;
        setView(bound);
        lastSeq.current = 0;
        setActivity([]);
        void refreshState();
      })
      .catch((err) => {
        if (!cancelled) setError(errorCode(err));
      });
    return () => {
      cancelled = true;
      stateRequest.current += 1;
      setState(null);
      setStateError(null);
      setError(null);
      setActivity([]);
      const current = viewRef.current;
      viewRef.current = null;
      setView(null);
      if (!native && current) {
        void api.browserAutomationDetach(current.viewId, current.generation).catch(() => {});
      }
    };
  }, [enabled, refreshState, tabId, sessionId, native]);

  useEffect(() => {
    const onHide = () => setHidden(document.hidden);
    document.addEventListener("visibilitychange", onHide);
    return () => document.removeEventListener("visibilitychange", onHide);
  }, []);

  const wantsVisible = enabled && active && !designMode && !hidden;
  useEffect(() => {
    if (!view || native || !api.isTauri()) return;
    void api
      .browserAutomationVisibility(view.viewId, view.generation, wantsVisible)
      .then(() => { if (view === viewRef.current) void refreshState(); })
      .catch(() => {});
  }, [view, wantsVisible, refreshState, native]);

  useEffect(() => {
    if (!enabled || !api.isTauri()) return;
    const timer = window.setInterval(() => void refreshState(), 1500);
    return () => window.clearInterval(timer);
  }, [enabled, refreshState]);

  useEffect(() => {
    if (!enabled || !api.isTauri()) return;
    let unlisten = () => {};
    let stop = false;
    void api.listenBrowserAutomation((event: BrowserAutomationEvent) => {
      const view = viewRef.current;
      if (!view || event.viewId !== view.viewId) return;
      const decision = reduceAutomationEvent(lastSeq.current, view.generation, event);
      if (!decision.accept) return;
      lastSeq.current = decision.nextSeq;
      setActivity((prev) =>
        [
          ...prev,
          {
            seq: event.seq,
            phase: event.phase,
            tool: event.summaryKey,
            error: event.errorCode || null,
          },
        ].slice(-8),
      );
      if (decision.gap || event.phase !== "running") void refreshState();
    }).then((done) => {
      if (stop) done();
      else unlisten = done;
    });
    return () => {
      stop = true;
      unlisten();
    };
  }, [enabled, refreshState]);

  const withView = useCallback(
    async (fn: (view: BoundView) => Promise<void>) => {
      const view = viewRef.current;
      if (!view) {
        setError("VIEW_GONE");
        return;
      }
      setBusy(true);
      setError(null);
      try {
        await fn(view);
        if (view === viewRef.current) await refreshState();
      } catch (err) {
        if (view === viewRef.current) setError(errorCode(err));
      } finally {
        setBusy(false);
      }
    },
    [refreshState],
  );

  const grant = useCallback(
    (sessionId: string, mode: BrowserGrantMode, expectedOrigin: string, remember = false) =>
      withView(async () => {
        if (remember) {
          const settings = await api.settingsGet();
          if (!settings.browserAutomationEnabled) throw new Error("BRIDGE_UNAVAILABLE");
          const browserAutomationPolicy = rememberBrowserSite(settings.browserAutomationPolicy, expectedOrigin, mode);
          await api.settingsSet({ ...settings, browserAutomationPolicy });
        }
        await api.browserAutomationGrant({ tabId, sessionId, mode, expectedOrigin });
      }),
    [tabId, withView],
  );

  // Only try once, on the initial visible load. The host pins the transfer
  // to the exact tab, original live grant, window, chat and final origin.
  const pendingPopup = useRef(inheritPopup ? sessionId : null);
  useEffect(() => {
    if (!pendingPopup.current) return;
    if (!active || hidden || designMode || pendingPopup.current !== sessionId || state?.bound) {
      pendingPopup.current = null;
      return;
    }
    if (pageLoading || !view || !state?.eligibleOrigin || !state.canGrantInteract || !sessionId) return;
    pendingPopup.current = null;
    const expectedOrigin = state.eligibleOrigin;
    void withView(async () => {
      await api.browserAutomationGrant({ tabId, sessionId, mode: "inheritPopup", expectedOrigin });
    });
  }, [active, hidden, designMode, pageLoading, view, sessionId, tabId, state, withView]);

  const control = useCallback(
    (op: "pause" | "resumeReadOnly" | "takeover") =>
      withView(async (view) => {
        await api.browserAutomationControl(view.viewId, view.generation, op);
      }),
    [withView],
  );

  const stop = useCallback(
    (sessionId: string) =>
      withView(async (view) => {
        await api.browserAutomationControl(view.viewId, view.generation, "takeover");
        await api.sessionStop(sessionId);
      }),
    [withView],
  );

  const decide = useCallback(
    (approvalId: string, allow: boolean) =>
      withView(async () => {
        await api.browserAutomationDecide(approvalId, allow);
      }),
    [withView],
  );

  return {
    readiness,
    state: stateError || view?.sessionId !== sessionId ? null : state,
    activity,
    error: stateError ?? error,
    busy,
    grant,
    control,
    stop,
    decide,
  };
}
