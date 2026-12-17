/**
 * Built-in **in-app** browser for the resource pane / side workbench.
 *
 * Always uses a Tauri child Webview painted over this host element
 * (WKWebView / WebView2 / webkit2gtk). External Chrome processes are
 * intentionally not used — automation must target the same embedded surface.
 *
 * Stable label: `resource-browser` or `resource-browser-<instanceId>`
 * so host commands (`side_browser_*`) can drive navigate / eval / snapshot.
 *
 * Creation goes through host `side_browser_create` (not frontend `new Webview`)
 * so downloads get a native save dialog via wry/Tauri `on_download`.
 *
 * Lifecycle (perf):
 * - Create once per label; URL changes use `side_browser_navigate` (not recreate).
 * - Reload uses `side_browser_reload` (full document refresh without tear-down).
 * - Pane hide parks the child outside the window, then hides it. On Windows a
 *   hidden WebView2 keeps hit-testing its last rect, which covers the caption
 *   buttons (z-index cannot win). Show places it again in one setBounds.
 *   The host also returns HTTRANSPARENT for the caption button band, so
 *   minimize / maximize / close still reach this page while the child is up.
 *
 * Bounds: host ResizeObserver + ancestor observers + window resize, coalesced
 * through a trailing single-flight so setPosition/setSize never interleave
 * (sidebar drag used to jitter / leave a white gap).
 *
 * Non-Tauri (dev UI only): falls back to iframe + open-external affordance.
 */

import { useEffect, useRef, useState } from "react";
import {
  isTauri,
  sideBrowserClose,
  sideBrowserCreate,
  sideBrowserEval,
  sideBrowserSetBounds,
  sideBrowserInstallDownloadHook,
  sideBrowserNavigate,
  sideBrowserReload,
} from "@/lib/api";
import type {
  SideBrowserDownloadEvent,
  SideBrowserExternalOpenEvent,
  SideBrowserPageLoadEvent,
} from "@/lib/api";
import { createT, type Locale } from "@/i18n";
import { IconExternalLink, IconRefresh } from "@/components/icons";
import { Spinner } from "@/components/ui/spinner";
import {
  applyFloatExcludeToBounds,
  getNativeWebviewFloatExclude,
  isNativeWebviewCovered,
  subscribeNativeWebviewCover,
  subscribeNativeWebviewFloatExclude,
} from "@/lib/nativeWebviewCover";
import {
  boundsNearlyEqual,
  clipHostRectAgainstLeftResizers,
  clipHostRectBelowTop,
  clipHostRectToAncestor,
  createTrailingSingleFlight,
  isAsideWebviewSuppressed,
  PARKED_CHILD_WEBVIEW_BOUNDS,
  snapBounds,
  type BoundsPx,
  type HostRectPx,
} from "@/lib/nativeWebviewBounds";
import {
  isPaneSplitMotionActive,
  runAfterPaneSplitMotion,
} from "@/lib/paneSplitMotion";

/** Collect visible vertical pane resizers that may sit under this host. */
function leftPaneResizersNear(hostEl: HTMLElement): HostRectPx[] {
  const out: HostRectPx[] = [];
  const aside = hostEl.closest(".aside");
  if (!aside) return out;
  const nodes = aside.querySelectorAll(".aside-resizer");
  for (let i = 0; i < nodes.length; i++) {
    const el = nodes[i] as HTMLElement;
    try {
      const style = window.getComputedStyle(el);
      if (style.display === "none" || style.visibility === "hidden") continue;
    } catch {
      continue;
    }
    const r = el.getBoundingClientRect();
    if (r.width < 1 || r.height < 1) continue;
    out.push({
      left: r.left,
      top: r.top,
      right: r.right,
      bottom: r.bottom,
      width: r.width,
      height: r.height,
    });
  }
  return out;
}

/** Keep the 1px aside border hairline visible under native child Webviews. */
const ASIDE_BROWSER_LEFT_INSET_PX = 1;

function hostRectForWebview(hostEl: HTMLElement): HostRectPx | null {
  const rect = hostEl.getBoundingClientRect();
  let base: HostRectPx = {
    left: rect.left,
    top: rect.top,
    right: rect.right,
    bottom: rect.bottom,
    width: rect.width,
    height: rect.height,
  };
  const aside = hostEl.closest(".aside");
  if (aside instanceof HTMLElement) {
    if (isAsideWebviewSuppressed(aside)) return null;
    const clipped = clipHostRectToAncestor(base, aside.getBoundingClientRect());
    if (!clipped) return null;
    base = clipped;
  }
  base = clipHostRectAgainstLeftResizers(base, leftPaneResizersNear(hostEl));
  // Side-pane browser only: shrink 1px from the left so the divider line shows.
  if (aside && base.width > ASIDE_BROWSER_LEFT_INSET_PX) {
    base = {
      ...base,
      left: base.left + ASIDE_BROWSER_LEFT_INSET_PX,
      width: base.width - ASIDE_BROWSER_LEFT_INSET_PX,
    };
  }
  return base;
}

const WEBVIEW_LABEL_DEFAULT = "resource-browser";
const DOWNLOAD_EVENT = "side-browser://download";
const PAGE_LOAD_EVENT = "side-browser://page-load";
const EXTERNAL_OPEN_EVENT = "side-browser://external-open";
const CREATE_TIMEOUT_MS = 15_000;
const CLOSE_GRACE_MS = 150;
/** Drop loading UI if host never emits Finished (network hang / offline). */
const PAGE_LOAD_TIMEOUT_MS = 45_000;

// React StrictMode and quick pane remounts run effect cleanup immediately
// before mounting the same label again. Closing the native WebView in that
// gap can overlap the next WebView2 add_child call on Windows. Delay the close
// briefly and cancel it when the same label is mounted again.
const pendingCloseTimers = new Map<string, number>();

function cancelPendingClose(label: string) {
  const timer = pendingCloseTimers.get(label);
  if (timer === undefined) return;
  window.clearTimeout(timer);
  pendingCloseTimers.delete(label);
}

function scheduleClose(label: string) {
  cancelPendingClose(label);
  const timer = window.setTimeout(() => {
    if (pendingCloseTimers.get(label) !== timer) return;
    pendingCloseTimers.delete(label);
    void sideBrowserClose(label).catch((e) => {
      console.warn("[EmbeddedBrowser] delayed close failed", e);
    });
  }, CLOSE_GRACE_MS);
  pendingCloseTimers.set(label, timer);
}

async function withTimeout<T>(
  operation: Promise<T>,
  timeoutMs: number,
  message: string,
): Promise<T> {
  let timer = 0;
  try {
    return await Promise.race([
      operation,
      new Promise<T>((_, reject) => {
        timer = window.setTimeout(() => reject(new Error(message)), timeoutMs);
      }),
    ]);
  } finally {
    window.clearTimeout(timer);
  }
}

/** How many parent elements to observe so pane/splitter moves re-sync position. */
const ANCESTOR_OBSERVE_DEPTH = 6;

type DpiMod = typeof import("@tauri-apps/api/dpi");

let dpiModPromise: Promise<DpiMod> | null = null;

function loadDpi(): Promise<DpiMod> {
  if (!dpiModPromise) {
    dpiModPromise = import("@tauri-apps/api/dpi");
  }
  return dpiModPromise;
}

/**
 * HTML opacity / visibility does not apply to a child HWND. A sidebar that
 * has faded out or been set to `display: none` still shows the last webview
 * rect on top of the chat unless we park it.
 */
function ancestorPaintHidden(el: HTMLElement): boolean {
  let node: HTMLElement | null = el;
  for (let i = 0; node && i < 8; i++) {
    const style = window.getComputedStyle(node);
    if (style.display === "none" || style.visibility === "hidden") return true;
    const opacity = Number(style.opacity);
    if (Number.isFinite(opacity) && opacity < 0.05) return true;
    node = node.parentElement;
  }
  return false;
}

/** Bottom edge of one chrome strip, or 0 when it is not on screen. */
function elementBottom(el: Element | null): number {
  if (!(el instanceof HTMLElement)) return 0;
  const style = window.getComputedStyle(el);
  if (style.display === "none" || style.visibility === "hidden") return 0;
  const rect = el.getBoundingClientRect();
  if (rect.width < 2 || rect.height < 2) return 0;
  return rect.bottom;
}

/**
 * Lowest chrome the child must stay under: caption buttons, and the title
 * row of the column this host lives in. A native webview paints above that
 * HTML, so a rect that starts inside the row hides the session title.
 */
function chromeBottomLimit(host: HTMLElement | null): number {
  if (typeof document === "undefined") return 0;
  let limit = elementBottom(document.querySelector(".window-controls"));
  const column = host?.closest(".main, .settings-page");
  if (column) {
    limit = Math.max(
      limit,
      elementBottom(column.querySelector(":scope > .main__top")),
      elementBottom(column.querySelector(":scope > .settings-page__chrome")),
      elementBottom(column.querySelector(":scope > .settings-page__titlebar")),
    );
  }
  return limit;
}

/**
 * Move a child webview in one host call.
 * The JS API only has setSize and setPosition. setSize re-reads the origin,
 * and on Windows that read can still be (0, 0), so a large size covers the
 * caption buttons and the later move never wins.
 */
async function moveChildWebview(label: string, next: BoundsPx): Promise<void> {
  await sideBrowserSetBounds({
    label,
    x: next.x,
    y: next.y,
    width: Math.max(next.width, 1),
    height: Math.max(next.height, 1),
  });
}

export interface EmbeddedBrowserProps {
  url: string;
  title?: string;
  locale?: Locale;
  /** When false, native webview is hidden (inactive tab / collapsed pane). */
  active?: boolean;
  className?: string;
  /**
   * Unique webview label suffix per browser tab (multi-instance).
   * Full label = `resource-browser-${instanceId}`.
   */
  instanceId?: string;
  /**
   * When false, the chrome bar omits the address. Refresh and
   * open-externally stay. Default true (resource browser).
   */
  showAddress?: boolean;
  /**
   * Bump to force a full document reload without changing `url`
   * (address-bar Enter on same URL / explicit refresh).
   */
  reloadKey?: number;
  /** Notify parent chrome (side BrowserTab) when document load state changes. */
  onLoadingChange?: (loading: boolean) => void;
  /**
   * Hide the address bar while the page is up. A short status strip stays
   * for the first load, a download, or an error.
   */
  hideChromeBar?: boolean;
}

/** Public label scheme for automation / host commands. */
export function sideBrowserWebviewLabel(instanceId?: string | null): string {
  if (!instanceId) return WEBVIEW_LABEL_DEFAULT;
  return sanitizeLabel(`resource-browser-${instanceId}`);
}

function sanitizeLabel(s: string): string {
  return s.replace(/[^a-zA-Z0-9\-_:/]/g, "-").slice(0, 64) || "resource-browser";
}

async function openExternalUrl(url: string) {
  try {
    if (isTauri()) {
      const api = await import("@/lib/api");
      await api.openExternalUrl(url);
      return;
    }
  } catch {
    /* fall through */
  }
  window.open(url, "_blank", "noopener,noreferrer");
}

export function EmbeddedBrowser({
  url,
  title,
  locale = "en",
  active = true,
  className = "",
  instanceId,
  showAddress = true,
  reloadKey = 0,
  onLoadingChange,
  hideChromeBar = false,
}: EmbeddedBrowserProps) {
  const hostRef = useRef<HTMLDivElement>(null);
  // Dynamic import type — keep loose to avoid hard coupling on Tauri version.
  // eslint-disable-next-line @typescript-eslint/no-explicit-any
  const webviewRef = useRef<any>(null);
  const currentUrlRef = useRef<string>("");
  const bootUrlRef = useRef(url.trim());
  const [error, setError] = useState<string | null>(null);
  const [ready, setReady] = useState(false);
  /**
   * Document navigation in flight — chrome progress only.
   * Never hide/show the native webview for this flag: WK/WebView2 page-load
   * events fire per frame/redirect and hide thrash makes the pane flicker.
   */
  const [pageLoading, setPageLoading] = useState(true);
  /** Short status for download save result (host event). */
  const [downloadStatus, setDownloadStatus] = useState<string | null>(null);
  /** Iframe preview has no host reload; bumping this remounts the frame. */
  const [previewReload, setPreviewReload] = useState(0);
  /** DOM overlays (floating menus) that must paint above native Webviews. */
  const [covered, setCovered] = useState(() => isNativeWebviewCovered());
  const tr = createT(locale);
  const webviewLabel = sideBrowserWebviewLabel(instanceId);
  const activeRef = useRef(active);
  const coveredRef = useRef(covered);
  const pageLoadingRef = useRef(pageLoading);
  const lastBoundsRef = useRef<BoundsPx | null>(null);
  /** Last applied visibility — skip redundant hide/show IPC on every RO tick. */
  const lastVisibleRef = useRef<boolean | null>(null);
  const scheduleRef = useRef<ReturnType<typeof createTrailingSingleFlight> | null>(
    null,
  );
  const applyBoundsRef = useRef<() => Promise<void>>(async () => undefined);
  const roRafRef = useRef(0);
  const downloadStatusTimerRef = useRef(0);
  const pageLoadTimeoutRef = useRef(0);
  /** Coalesce Finished bursts (iframe / redirect chains). */
  const pageLoadIdleTimerRef = useRef(0);
  const injectTimersRef = useRef<number[]>([]);
  /** Last reloadKey we already applied (skip 0 / initial). */
  const appliedReloadKeyRef = useRef(0);
  const onLoadingChangeRef = useRef(onLoadingChange);
  activeRef.current = active;
  // `coveredRef` is written by the cover subscription, which runs before
  // React commits `covered`. Assigning from state here would put it back
  // to false and a bounds sync would show the child over settings.
  pageLoadingRef.current = pageLoading;
  bootUrlRef.current = url.trim();
  onLoadingChangeRef.current = onLoadingChange;

  const flashDownloadStatus = (msg: string) => {
    setDownloadStatus(msg);
    window.clearTimeout(downloadStatusTimerRef.current);
    downloadStatusTimerRef.current = window.setTimeout(() => {
      setDownloadStatus(null);
    }, 4200);
  };

  const clearPageLoadTimeout = () => {
    window.clearTimeout(pageLoadTimeoutRef.current);
    pageLoadTimeoutRef.current = 0;
  };

  const clearPageLoadIdleTimer = () => {
    window.clearTimeout(pageLoadIdleTimerRef.current);
    pageLoadIdleTimerRef.current = 0;
  };

  /**
   * Update loading chrome only — never touches native webview visibility.
   * No-ops when state is unchanged to avoid parent chrome thrash.
   */
  const markPageLoading = (loading: boolean) => {
    if (loading) {
      clearPageLoadIdleTimer();
      if (pageLoadingRef.current) {
        // Already loading: only refresh the hang timeout.
        clearPageLoadTimeout();
        pageLoadTimeoutRef.current = window.setTimeout(() => {
          if (!pageLoadingRef.current) return;
          pageLoadingRef.current = false;
          setPageLoading(false);
          onLoadingChangeRef.current?.(false);
        }, PAGE_LOAD_TIMEOUT_MS);
        return;
      }
      pageLoadingRef.current = true;
      setPageLoading(true);
      onLoadingChangeRef.current?.(true);
      clearPageLoadTimeout();
      pageLoadTimeoutRef.current = window.setTimeout(() => {
        if (!pageLoadingRef.current) return;
        pageLoadingRef.current = false;
        setPageLoading(false);
        onLoadingChangeRef.current?.(false);
      }, PAGE_LOAD_TIMEOUT_MS);
      return;
    }

    // Finished: brief settle so iframe/redirect Started→Finished pairs do not
    // strobe the progress bar (and BrowserTab status) on every subresource.
    clearPageLoadTimeout();
    clearPageLoadIdleTimer();
    pageLoadIdleTimerRef.current = window.setTimeout(() => {
      pageLoadIdleTimerRef.current = 0;
      if (!pageLoadingRef.current) return;
      pageLoadingRef.current = false;
      setPageLoading(false);
      onLoadingChangeRef.current?.(false);
    }, 120);
  };

  const clearInjectTimers = () => {
    for (const id of injectTimersRef.current) window.clearTimeout(id);
    injectTimersRef.current = [];
  };

  const scheduleDownloadHookInject = () => {
    clearInjectTimers();
    // Non-blocking reinject after paint (host eval no longer waits 15s).
    // ChatCut is a slow SPA — reinject a few times until hooks stick.
    const injectHook = () => {
      void sideBrowserInstallDownloadHook(webviewLabel).catch(() => undefined);
    };
    injectTimersRef.current = [
      window.setTimeout(injectHook, 500),
      window.setTimeout(injectHook, 2000),
      window.setTimeout(injectHook, 5000),
    ];
  };

  const setWebviewVisible = async (
    // eslint-disable-next-line @typescript-eslint/no-explicit-any
    wv: any,
    wantShow: boolean,
    force = false,
  ) => {
    // A skipped hide leaves the HWND up after wry replays bounds on resize.
    if (!force && lastVisibleRef.current === wantShow) return;
    try {
      if (wantShow) await wv.show();
      else await wv.hide();
      lastVisibleRef.current = wantShow;
    } catch {
      /* ignore — leave lastVisible so next tick can retry */
      if (force) lastVisibleRef.current = null;
    }
  };

  // Park outside the parent, then hide. hide() alone leaves the last rect
  // hit-testable on Windows, which is how Octo / Atlas Cloud kill the caption
  // buttons after the pane stays mounted. Always re-send both: a window
  // resize can undo the last park while these refs still say "already hidden".
  const concealWebview = async (
    // eslint-disable-next-line @typescript-eslint/no-explicit-any
    wv: any,
  ) => {
    try {
      await moveChildWebview(webviewLabel, PARKED_CHILD_WEBVIEW_BOUNDS);
      lastBoundsRef.current = PARKED_CHILD_WEBVIEW_BOUNDS;
      await setWebviewVisible(wv, false, true);
    } catch {
      /* next apply retries */
      lastBoundsRef.current = null;
      lastVisibleRef.current = null;
    }
  };

  const childMustHide = () => {
    if (!activeRef.current || coveredRef.current) return true;
    const el = hostRef.current;
    if (!el) return true;
    const aside = el.closest(".aside");
    if (isAsideWebviewSuppressed(aside)) return true;
    if (aside instanceof HTMLElement) {
      const box = aside.getBoundingClientRect();
      if (box.width < 2 || box.height < 2) return true;
    }
    return ancestorPaintHidden(el);
  };

  /**
   * Apply host rect → native webview. Always re-reads DOM at start so trailing
   * coalesced runs pick up the latest sidebar/window size.
   */
  applyBoundsRef.current = async () => {
    const el = hostRef.current;
    const wv = webviewRef.current;
    if (!el || !wv || !isTauri()) return;

    const aside = el.closest(".aside");
    if (childMustHide()) {
      await concealWebview(wv);
      return;
    }

    // Clip past left-edge pane resizers first (native webviews paint above DOM).
    const measured = hostRectForWebview(el);
    const rect = measured
      ? clipHostRectBelowTop(measured, chromeBottomLimit(el))
      : null;
    if (!rect || rect.width < 2 || rect.height < 2) {
      await concealWebview(wv);
      return;
    }

    if (isPaneSplitMotionActive()) {
      const asideBox =
        aside instanceof HTMLElement ? aside.getBoundingClientRect() : null;
      const last = lastBoundsRef.current;
      const shrinking =
        !!asideBox &&
        !!last &&
        last.x > -1 &&
        (asideBox.width + 1 < last.width || asideBox.height + 1 < last.height);
      // Opening can wait until the CSS transition ends. Closing must clip
      // now: the child paints outside the shrinking pane and covers chat.
      if (!shrinking) {
        runAfterPaneSplitMotion(() => {
          scheduleRef.current?.schedule();
        });
        return;
      }
    }

    const clipped = applyFloatExcludeToBounds(
      {
        left: rect.left,
        top: rect.top,
        right: rect.right,
        bottom: rect.bottom,
        width: rect.width,
        height: rect.height,
      },
      getNativeWebviewFloatExclude(),
      10,
    );

    if (clipped.width < 2 || clipped.height < 2) {
      await concealWebview(wv);
      return;
    }

    const next = snapBounds({
      x: clipped.left,
      y: clipped.top,
      width: clipped.width,
      height: clipped.height,
    });

    // Keep webview visible during document loads — progress lives in chrome.
    // Tying visibility to pageLoading caused hide/show flicker on every
    // redirect / iframe PageLoadEvent.
    const boundsSame = boundsNearlyEqual(lastBoundsRef.current, next, 0.5);

    if (boundsSame) {
      if (childMustHide()) {
        await concealWebview(wv);
        return;
      }
      await setWebviewVisible(wv, true);
      if (childMustHide()) {
        await concealWebview(wv);
      }
      return;
    }

    try {
      // One bounds update. A later setSize would re-read the origin, and on
      // Windows that read can still be (0, 0) and cover the caption buttons.
      await moveChildWebview(webviewLabel, next);
      // Settings (and other covers) can open while this move is in flight.
      // Showing the rect we measured before that covers the page underneath.
      if (childMustHide()) {
        await concealWebview(wv);
        return;
      }
      lastBoundsRef.current = next;
      await setWebviewVisible(wv, true);
      if (childMustHide()) {
        await concealWebview(wv);
      }
    } catch (e) {
      console.error("[EmbeddedBrowser] syncBounds", e);
    }
  };

  // Stable flight controller for this mount lifetime (always calls latest apply).
  if (!scheduleRef.current) {
    scheduleRef.current = createTrailingSingleFlight(() =>
      applyBoundsRef.current(),
    );
  }

  const scheduleSync = () => {
    scheduleRef.current?.schedule();
  };

  const scheduleSyncRaf = () => {
    cancelAnimationFrame(roRafRef.current);
    roRafRef.current = requestAnimationFrame(() => {
      scheduleSync();
    });
  };

  useEffect(() => {
    return subscribeNativeWebviewCover((next) => {
      coveredRef.current = next;
      setCovered(next);
      // Join the bounds flight. A direct conceal here races an in-flight
      // show and the child stays on top of settings.
      scheduleSync();
    });
    // scheduleSync reads a ref; the subscription stays for the mount.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  // Floating composer moved / sized — re-clip native webview without full hide.
  useEffect(() => {
    return subscribeNativeWebviewFloatExclude(() => {
      scheduleSyncRaf();
    });
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  // Download status from host on_download (save dialog + finish).
  useEffect(() => {
    if (!isTauri()) return;
    let unlisten: (() => void) | undefined;
    let cancelled = false;
    void (async () => {
      try {
        const { listen } = await import("@tauri-apps/api/event");
        const off = await listen<SideBrowserDownloadEvent>(
          DOWNLOAD_EVENT,
          (ev) => {
            const p = ev.payload;
            if (!p || p.label !== webviewLabel) return;
            if (p.phase === "requested") {
              const name = p.fileName || "file";
              flashDownloadStatus(
                tr("resources.browserDownloadStarted", { name }),
              );
            } else if (p.phase === "finished") {
              if (p.success) {
                const name =
                  p.fileName ||
                  (p.path ? p.path.split(/[/\\]/).pop() : "") ||
                  "file";
                flashDownloadStatus(
                  tr("resources.browserDownloadSaved", { name }),
                );
              } else {
                flashDownloadStatus(tr("resources.browserDownloadFailed"));
              }
            } else if (p.phase === "cancelled") {
              flashDownloadStatus(tr("resources.browserDownloadCancelled"));
            }
          },
        );
        if (cancelled) off();
        else unlisten = off;
      } catch {
        /* ignore */
      }
    })();
    return () => {
      cancelled = true;
      unlisten?.();
      window.clearTimeout(downloadStatusTimerRef.current);
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [webviewLabel, locale]);

  // Page load start/finish from host (WKWebView / WebView2 PageLoadEvent).
  // Chrome-only: never scheduleSync / hide webview here (flicker source).
  useEffect(() => {
    if (!isTauri()) return;
    let unlisten: (() => void) | undefined;
    let cancelled = false;
    void (async () => {
      try {
        const { listen } = await import("@tauri-apps/api/event");
        const off = await listen<SideBrowserPageLoadEvent>(
          PAGE_LOAD_EVENT,
          (ev) => {
            const p = ev.payload;
            if (!p || p.label !== webviewLabel) return;
            if (p.phase === "started") {
              markPageLoading(true);
            } else if (p.phase === "finished") {
              markPageLoading(false);
            }
          },
        );
        if (cancelled) off();
        else unlisten = off;
      } catch {
        /* ignore */
      }
    })();
    return () => {
      cancelled = true;
      unlisten?.();
      clearPageLoadTimeout();
      clearPageLoadIdleTimer();
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [webviewLabel]);

  // Google Sign-In handoff (#1154): host cancels in-webview load and opens
  // the system browser; surface a short status so the user knows why.
  useEffect(() => {
    if (!isTauri()) return;
    let unlisten: (() => void) | undefined;
    let cancelled = false;
    void (async () => {
      try {
        const { listen } = await import("@tauri-apps/api/event");
        const off = await listen<SideBrowserExternalOpenEvent>(
          EXTERNAL_OPEN_EVENT,
          (ev) => {
            const p = ev.payload;
            if (!p || p.label !== webviewLabel) return;
            if (p.reason === "google_auth") {
              flashDownloadStatus(tr("resources.browserGoogleAuthExternal"));
              markPageLoading(false);
            }
          },
        );
        if (cancelled) off();
        else unlisten = off;
      } catch {
        /* ignore */
      }
    })();
    return () => {
      cancelled = true;
      unlisten?.();
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [webviewLabel, locale]);

  // Create once per label. URL changes navigate in-place (do not tear down WKWebView).
  useEffect(() => {
    if (!isTauri()) return;
    const initialUrl = bootUrlRef.current;
    if (!initialUrl) return;

    let cancelled = false;
    let resizeObs: ResizeObserver | null = null;
    let io: IntersectionObserver | null = null;

    lastBoundsRef.current = null;
    lastVisibleRef.current = null;

    const boot = async () => {
      cancelPendingClose(webviewLabel);
      setError(null);
      setReady(false);
      markPageLoading(true);
      try {
        // Warm dpi module before create so first drag frames don't pay import cost.
        void loadDpi();
        const { Webview } = await import("@tauri-apps/api/webview");
        const { getCurrentWindow } = await import("@tauri-apps/api/window");
        const win = getCurrentWindow();

        // Do not close before create. The host reuses a live label, which avoids
        // overlapping WebView2 controller teardown with a new add_child call.
        webviewRef.current = null;
        currentUrlRef.current = "";
        lastVisibleRef.current = null;
        if (cancelled) return;

        const el = hostRef.current;
        const measured = el ? hostRectForWebview(el) : null;
        const fitted = measured
          ? clipHostRectBelowTop(measured, chromeBottomLimit(el))
          : null;
        // No layout yet: do not spawn a child at (0, 0). That rect grows over
        // the caption buttons before the first real sync.
        const x = fitted ? Math.round(fitted.left) : PARKED_CHILD_WEBVIEW_BOUNDS.x;
        const y = fitted ? Math.round(fitted.top) : PARKED_CHILD_WEBVIEW_BOUNDS.y;
        const w = fitted
          ? Math.max(Math.round(fitted.width), 1)
          : PARKED_CHILD_WEBVIEW_BOUNDS.width;
        const h = fitted
          ? Math.max(Math.round(fitted.height), 1)
          : PARKED_CHILD_WEBVIEW_BOUNDS.height;

        // Use latest desired URL in case props changed while we awaited imports.
        const target = bootUrlRef.current || initialUrl;

        await withTimeout(
          sideBrowserCreate({
            label: webviewLabel,
            url: target,
            windowLabel: win.label,
            x,
            y,
            width: w,
            height: h,
          }),
          CREATE_TIMEOUT_MS,
          `side browser create timed out after ${CREATE_TIMEOUT_MS / 1000}s (${webviewLabel})`,
        );

        if (cancelled) {
          try {
            await sideBrowserClose(webviewLabel);
          } catch {
            /* ignore */
          }
          return;
        }

        const webview = await Webview.getByLabel(webviewLabel);
        if (!webview) {
          throw new Error("side browser webview missing after create");
        }

        webviewRef.current = webview;
        currentUrlRef.current = target;
        const placed = { x, y, width: w, height: h };
        lastBoundsRef.current = placed;
        await moveChildWebview(webviewLabel, placed);
        // Show as soon as the child exists — do not wait on pageLoading
        // (that path caused navigate-time hide/show flicker).
        // A collapsed / faded sidebar must not flash the page over chat.
        if (childMustHide()) {
          await moveChildWebview(webviewLabel, PARKED_CHILD_WEBVIEW_BOUNDS);
          lastBoundsRef.current = PARKED_CHILD_WEBVIEW_BOUNDS;
          await webview.hide();
          lastVisibleRef.current = false;
        } else {
          await webview.show();
          lastVisibleRef.current = true;
        }
        setReady(true);

        scheduleDownloadHookInject();

        // Layout may have changed while we awaited create — apply latest once.
        scheduleSync();

        // If URL changed during boot, navigate once (no recreate).
        const latest = bootUrlRef.current;
        const navigatedDuringBoot = !!(latest && latest !== target);
        if (navigatedDuringBoot) {
          try {
            markPageLoading(true);
            await sideBrowserNavigate(webviewLabel, latest);
            currentUrlRef.current = latest;
            scheduleDownloadHookInject();
          } catch (e) {
            console.error("[EmbeddedBrowser] post-boot navigate", e);
          }
        }

        // Race fix: when reusing an already-complete webview (no navigate),
        // PageLoad Finished may never re-fire. Probe readyState once. Skip
        // after boot navigates — host page-load events own that path.
        if (!cancelled && pageLoadingRef.current && !navigatedDuringBoot) {
          try {
            const raw = await sideBrowserEval(
              webviewLabel,
              "(function(){try{return document.readyState||''}catch(e){return ''}})()",
            );
            const state = String(raw || "")
              .replace(/^"|"$/g, "")
              .trim()
              .toLowerCase();
            if (
              !cancelled &&
              pageLoadingRef.current &&
              (state === "complete" || state === "interactive")
            ) {
              markPageLoading(false);
            }
          } catch {
            /* ignore — host page-load events still drive the common path */
          }
        }

        if (hostRef.current && typeof ResizeObserver !== "undefined") {
          resizeObs = new ResizeObserver(() => {
            scheduleSyncRaf();
          });
          // Host + ancestors: sidebar/aside width is often applied on a parent;
          // host size may lag a frame, and position-only moves need parent RO.
          let node: HTMLElement | null = hostRef.current;
          for (let i = 0; i < ANCESTOR_OBSERVE_DEPTH && node; i++) {
            resizeObs.observe(node);
            node = node.parentElement;
          }
        }
        if (hostRef.current && typeof IntersectionObserver !== "undefined") {
          io = new IntersectionObserver(
            (entries) => {
              if (isPaneSplitMotionActive()) {
                runAfterPaneSplitMotion(() => scheduleSyncRaf());
                return;
              }
              const vis = entries.some(
                (e) => e.isIntersecting && e.intersectionRatio > 0.05,
              );
              const wv = webviewRef.current;
              if (!wv) return;
              if (!vis || !activeRef.current) {
                void concealWebview(wv);
              } else {
                scheduleSyncRaf();
              }
            },
            { threshold: [0, 0.05, 0.5, 1] },
          );
          io.observe(hostRef.current);
        }
        window.addEventListener("resize", onResize);
      } catch (e) {
        if (!cancelled) {
          console.error("[EmbeddedBrowser] create failed", e);
          setError(String(e));
          setReady(false);
          markPageLoading(false);
        }
      }
    };

    const onResize = () => {
      scheduleSyncRaf();
    };

    void boot();

    return () => {
      cancelled = true;
      cancelAnimationFrame(roRafRef.current);
      clearInjectTimers();
      clearPageLoadTimeout();
      resizeObs?.disconnect();
      io?.disconnect();
      window.removeEventListener("resize", onResize);
      webviewRef.current = null;
      currentUrlRef.current = "";
      lastBoundsRef.current = null;
      lastVisibleRef.current = null;
      // Single delayed host close path (do not also call frontend Webview.close).
      // A same-label remount cancels this timer and reuses the existing WebView.
      if (isTauri()) {
        scheduleClose(webviewLabel);
      }
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [webviewLabel]);

  // In-place navigate when URL changes (keeps process / session / caches warm).
  useEffect(() => {
    if (!isTauri() || !ready) return;
    const target = url.trim();
    if (!target) return;
    if (target === currentUrlRef.current) return;
    if (!webviewRef.current) return;

    let cancelled = false;
    // Chrome progress only — leave native webview painted (no hide/show).
    markPageLoading(true);
    void (async () => {
      try {
        await sideBrowserNavigate(webviewLabel, target);
        if (cancelled) return;
        currentUrlRef.current = target;
        setError(null);
        scheduleDownloadHookInject();
      } catch (e) {
        if (!cancelled) {
          console.error("[EmbeddedBrowser] navigate failed", e);
          setError(String(e));
          markPageLoading(false);
        }
      }
    })();
    return () => {
      cancelled = true;
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [url, ready, webviewLabel]);

  // Explicit reload (refresh button / Enter on same URL).
  useEffect(() => {
    if (!isTauri() || !ready) return;
    if (!reloadKey || reloadKey === appliedReloadKeyRef.current) return;
    appliedReloadKeyRef.current = reloadKey;
    if (!webviewRef.current) return;

    let cancelled = false;
    markPageLoading(true);
    void (async () => {
      try {
        await sideBrowserReload(webviewLabel);
        if (cancelled) return;
        setError(null);
        scheduleDownloadHookInject();
      } catch (e) {
        if (!cancelled) {
          console.error("[EmbeddedBrowser] reload failed", e);
          setError(String(e));
          markPageLoading(false);
        }
      }
    })();
    return () => {
      cancelled = true;
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [reloadKey, ready, webviewLabel]);

  // Tray restore conceals every side browser. Show again if this one is active.
  useEffect(() => {
    if (!isTauri()) return;
    let unlisten: (() => void) | undefined;
    let cancelled = false;
    void import("@tauri-apps/api/event").then(async ({ listen }) => {
      const stop = await listen("app://main-shown", () => {
        // Re-measure. A raw show() paints the last rect over chat when the
        // sidebar is collapsed, and it desyncs the visibility cache.
        scheduleSync();
      });
      if (cancelled) stop();
      else unlisten = stop;
    });
    return () => {
      cancelled = true;
      unlisten?.();
    };
  }, [webviewLabel]);

  // Hide parks the child. Leaving the last rect in place keeps it under
  // the caption buttons on Windows even after hide().
  useEffect(() => {
    if (!isTauri()) return;
    scheduleSync();
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [active, covered]);

  // Class / aria-hidden flips do not always resize the host (expanded pane
  // keeps its width and only fades the HTML). The child HWND ignores that.
  useEffect(() => {
    if (!isTauri()) return;
    const aside = hostRef.current?.closest(".aside");
    if (!aside || typeof MutationObserver === "undefined") return;
    const obs = new MutationObserver(() => {
      scheduleSync();
    });
    obs.observe(aside, {
      attributes: true,
      attributeFilter: ["class", "aria-hidden", "hidden"],
    });
    return () => obs.disconnect();
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [webviewLabel]);

  // Dispose flight only on unmount (not on url change — shared scheduleRef).
  useEffect(() => {
    return () => {
      scheduleRef.current?.dispose();
      scheduleRef.current = null;
      clearInjectTimers();
      clearPageLoadTimeout();
      clearPageLoadIdleTimer();
    };
  }, []);

  const openExternal = () => {
    void openExternalUrl(url);
  };

  const reload = () => {
    if (!isTauri()) {
      setError(null);
      markPageLoading(true);
      setPreviewReload((n) => n + 1);
      return;
    }
    if (!webviewRef.current) return;
    void (async () => {
      try {
        setError(null);
        markPageLoading(true);
        await sideBrowserReload(webviewLabel);
        scheduleDownloadHookInject();
      } catch (e) {
        setError(String(e));
        markPageLoading(false);
      }
    })();
  };

  // Full-host spinner only while the child webview is being created.
  // In-navigation feedback is chrome progress only (native surface stays up).
  const showBootLoading = !ready && !error;
  const showChromeBar =
    !hideChromeBar || Boolean(error) || Boolean(downloadStatus) || showBootLoading;
  const displayUrl = url.trim();
  const addressNode = showAddress ? (
    <span className="embedded-browser__url" title={url}>
      {url}
    </span>
  ) : (
    <span className="embedded-browser__bar-fill" aria-hidden="true" />
  );

  // Dev / browser preview: iframe has no host page-load events.
  useEffect(() => {
    if (isTauri()) return;
    markPageLoading(true);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [url, reloadKey]);

  if (!isTauri()) {
    return (
      <div className={"embedded-browser " + className}>
        <div className="embedded-browser__bar">
          {addressNode}
          {pageLoading ? (
            <span
              className="embedded-browser__load-status"
              role="status"
              aria-live="polite"
            >
              <Spinner size={12} />
              {tr("resources.browserLoading")}
            </span>
          ) : null}
          <button
            type="button"
            className="chrome-btn"
            onClick={reload}
            title={tr("resources.browserReload")}
            aria-busy={pageLoading}
          >
            <span
              className={pageLoading ? "embedded-browser__reload-spin" : undefined}
            >
              <IconRefresh size={14} />
            </span>
          </button>
          <button
            type="button"
            className="chrome-btn"
            onClick={openExternal}
            title={tr("resources.openExternal")}
          >
            <IconExternalLink size={14} />
          </button>
        </div>
        <div
          className="embedded-browser__progress"
          data-active={pageLoading ? "1" : "0"}
          role="progressbar"
          aria-hidden={!pageLoading}
          aria-label={tr("resources.browserLoadingAria")}
        >
          {pageLoading ? (
            <div className="embedded-browser__progress-bar" />
          ) : null}
        </div>
        <iframe
          key={`${url}::${reloadKey}::${previewReload}`}
          className="rp-preview__frame rp-preview__frame--browser"
          title={title || url}
          src={url}
          referrerPolicy="no-referrer"
          allow="fullscreen"
          onLoad={() => markPageLoading(false)}
        />
        <div className="embedded-browser__hint">
          {tr("resources.browserIframeHint")}
        </div>
      </div>
    );
  }

  return (
    <div
      className={"embedded-browser embedded-browser--native " + className}
      data-webview-label={webviewLabel}
      data-page-loading={pageLoading ? "1" : "0"}
    >
      {showChromeBar ? (
      <div className="embedded-browser__bar">
        {addressNode}
        {downloadStatus ? (
          <span
            className="embedded-browser__download-status"
            role="status"
            title={downloadStatus}
          >
            {downloadStatus}
          </span>
        ) : pageLoading ? (
          <span
            className="embedded-browser__load-status"
            role="status"
            aria-live="polite"
          >
            <Spinner size={12} />
            {tr("resources.browserLoading")}
          </span>
        ) : null}
        <button
          type="button"
          className="chrome-btn"
          onClick={reload}
          title={tr("resources.browserReload")}
          aria-busy={pageLoading}
        >
          <span
            className={pageLoading ? "embedded-browser__reload-spin" : undefined}
          >
            <IconRefresh size={14} />
          </span>
        </button>
        <button
          type="button"
          className="chrome-btn"
          onClick={openExternal}
          title={tr("resources.openExternal")}
        >
          <IconExternalLink size={14} />
        </button>
      </div>
      ) : null}
      <div
        className="embedded-browser__progress"
        data-active={pageLoading || showBootLoading ? "1" : "0"}
        role="progressbar"
        aria-hidden={!(pageLoading || showBootLoading)}
        aria-label={tr("resources.browserLoadingAria")}
      >
        <div className="embedded-browser__progress-bar" />
      </div>
      <div
        ref={hostRef}
        className="embedded-browser__host"
        data-native-webview-host=""
        data-webview-label={webviewLabel}
        data-ready={ready ? "1" : "0"}
        data-page-loading={pageLoading ? "1" : "0"}
        data-webview-covered={covered ? "1" : "0"}
        aria-label={title || url}
        aria-busy={pageLoading || showBootLoading}
      >
        {error ? (
          <div className="rp-preview__msg" role="alert">
            <p>{tr("resources.browserFailed")}</p>
            <p className="embedded-browser__err">{error}</p>
            <button
              type="button"
              className="btn btn--primary"
              onClick={openExternal}
            >
              {tr("resources.openExternal")}
            </button>
          </div>
        ) : showBootLoading ? (
          <div
            className="embedded-browser__loading"
            role="status"
            aria-live="polite"
          >
            <Spinner size={22} />
            <div className="embedded-browser__loading-text">
              {tr("resources.loading")}
            </div>
            {showAddress && displayUrl ? (
              <div className="embedded-browser__loading-url" title={displayUrl}>
                {displayUrl}
              </div>
            ) : null}
          </div>
        ) : (
          <div className="embedded-browser__host-fill" aria-hidden />
        )}
      </div>
    </div>
  );
}
