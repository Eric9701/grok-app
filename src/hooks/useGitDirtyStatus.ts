/**
 * Workspace git dirty summary for the active project (composer chip).
 * Owns its polling lifecycle: soft poll while a project is bound, faster
 * while a turn is live, refresh on window focus (debounced), paused while hidden.
 *
 * Extracted from AppWorkbench (WP: knowledge hiding — the host only needs
 * the summary value; the poll cadence is this hook's business).
 */
import { useCallback, useEffect, useRef, useState } from "react";
import * as api from "@/lib/api";
import { startVisibilityPoll } from "@/lib/visibilityPoll";
import {
  gitDirtySummariesEqual,
  summarizeGitDirty,
  type GitDirtySummary,
} from "@/lib/workspaceGit";

/** Busy (streaming / awaiting permission): still soft, not sub-second. */
export const GIT_DIRTY_POLL_BUSY_MS = 8_000;
/** Idle project bound: chip can lag; avoid hammering large worktrees. */
export const GIT_DIRTY_POLL_IDLE_MS = 45_000;
/** Ignore rapid window focus flicker (alt-tab / OS activate bounce). */
export const GIT_DIRTY_FOCUS_DEBOUNCE_MS = 1_500;

/** True when a focus-driven refresh may run (cooldown elapsed). */
export function shouldRunFocusGitRefresh(
  lastAtMs: number,
  nowMs: number,
  debounceMs: number = GIT_DIRTY_FOCUS_DEBOUNCE_MS,
): boolean {
  return nowMs - lastAtMs >= debounceMs;
}

export type GitStatusBranchPatch = (
  path: string,
  status: Awaited<ReturnType<typeof api.gitStatus>>,
) => void;

export function useGitDirtyStatus(opts: {
  /** Absolute path of the active project; null when none. */
  projectPath: string | null | undefined;
  /** True while a turn is streaming / awaiting permission (faster poll). */
  busy: boolean;
  /**
   * Side-channel: the same poll already fetched HEAD, so the composer
   * branch chip can be patched without another spawn.
   */
  onStatus?: GitStatusBranchPatch;
  /** Change key for busy (e.g. session id) to re-arm the poll cadence. */
  busyKey?: string | number | null;
}) {
  const { projectPath, busy, onStatus, busyKey } = opts;
  const onStatusRef = useRef(onStatus);
  onStatusRef.current = onStatus;

  /** Null when not a repo, unavailable, clean, or no active project. */
  const [gitDirtySummary, setGitDirtySummary] = useState<GitDirtySummary | null>(
    null,
  );
  const reqRef = useRef(0);
  const lastFocusRefreshAtRef = useRef(0);

  const refresh = useCallback(async () => {
    const path = projectPath?.trim() || null;
    if (!path || !api.isTauri()) {
      reqRef.current += 1;
      setGitDirtySummary((prev) => (prev == null ? prev : null));
      return;
    }
    const reqId = ++reqRef.current;
    try {
      // Chip only needs tracked dirty + branch; skip untracked walk.
      const status = await api.gitStatus(path, { includeUntracked: false });
      if (reqId !== reqRef.current) return;
      // Share cooldown with focus so a poll + immediate focus don't double-hit.
      lastFocusRefreshAtRef.current = Date.now();
      const next = summarizeGitDirty(status);
      setGitDirtySummary((prev) =>
        gitDirtySummariesEqual(prev, next) ? prev : next,
      );
      onStatusRef.current?.(path, status);
    } catch {
      if (reqId !== reqRef.current) return;
      setGitDirtySummary((prev) => (prev == null ? prev : null));
    }
  }, [projectPath]);

  useEffect(() => {
    void refresh();
    // Soft poll while a project is bound; refresh sooner on focus (debounced).
    // Faster while a turn is live — agent may `git switch` mid-session.
    // Ticks pause while the window is hidden — a minimized app has nothing
    // to paint, and `git status` is a process spawn per poll.
    const path = projectPath?.trim() || null;
    if (!path || !api.isTauri()) return;
    const intervalMs = busy ? GIT_DIRTY_POLL_BUSY_MS : GIT_DIRTY_POLL_IDLE_MS;
    const poll = startVisibilityPoll({
      tick: () => void refresh(),
      setIntervalFn: (handler) => window.setInterval(handler, intervalMs),
    });
    const onFocus = () => {
      const now = Date.now();
      if (
        !shouldRunFocusGitRefresh(
          lastFocusRefreshAtRef.current,
          now,
          GIT_DIRTY_FOCUS_DEBOUNCE_MS,
        )
      ) {
        return;
      }
      lastFocusRefreshAtRef.current = now;
      void refresh();
    };
    window.addEventListener("focus", onFocus);
    return () => {
      poll.dispose();
      window.removeEventListener("focus", onFocus);
    };
  }, [projectPath, refresh, busy, busyKey]);

  return { gitDirtySummary, refreshGitDirtyStatus: refresh };
}
