/**
 * Find-in-file state for the files workspace. Lives next to the preview,
 * not on the app shell.
 */

import { useCallback, useEffect, useMemo, useState } from "react";
import {
  findPreviewMatches,
  stepPreviewFindIndex,
  type PreviewFindMatch,
} from "@/lib/previewFind";

export function usePreviewFind(opts: {
  tabId: string | null;
  text: string;
  enabled: boolean;
}) {
  const { tabId, text, enabled } = opts;
  const [open, setOpen] = useState(false);
  const [query, setQuery] = useState("");
  const [index, setIndex] = useState(0);
  const [focusNonce, setFocusNonce] = useState(0);

  const matches = useMemo(
    () => (open && enabled ? findPreviewMatches(text, query) : []),
    [open, enabled, text, query],
  );
  const activeIndex =
    matches.length === 0 ? 0 : Math.min(Math.max(index, 0), matches.length - 1);
  const active: PreviewFindMatch | null = matches[activeIndex] ?? null;

  const closeFind = useCallback(() => {
    setOpen(false);
    setQuery("");
    setIndex(0);
  }, []);

  const openFind = useCallback(() => {
    setOpen(true);
    setFocusNonce((n) => n + 1);
  }, []);

  const toggleFind = useCallback(() => {
    setOpen((was) => {
      if (was) {
        setQuery("");
        setIndex(0);
        return false;
      }
      setFocusNonce((n) => n + 1);
      return true;
    });
  }, []);

  const onQueryChange = useCallback((next: string) => {
    setQuery(next);
    setIndex(0);
  }, []);

  const goPrev = useCallback(() => {
    setIndex((i) => stepPreviewFindIndex(i, matches.length, -1));
  }, [matches.length]);

  const goNext = useCallback(() => {
    setIndex((i) => stepPreviewFindIndex(i, matches.length, 1));
  }, [matches.length]);

  useEffect(() => {
    setIndex(0);
  }, [tabId]);

  useEffect(() => {
    if (!enabled) closeFind();
  }, [enabled, closeFind]);

  return {
    open: open && enabled,
    query,
    focusNonce,
    matchCount: matches.length,
    activeIndex,
    active,
    openFind,
    closeFind,
    toggleFind,
    onQueryChange,
    goPrev,
    goNext,
  };
}
