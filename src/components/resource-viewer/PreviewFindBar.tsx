/**
 * Find bar for the file preview column. Reuses the chat find chrome.
 * Registers Esc ownership so the workbench does not stop generation.
 */

import { useEffect } from "react";
import { ChatFindBar, type ChatFindBarLabels } from "@/components/ChatFindBar";
import { registerPreviewFindLayer } from "@/lib/previewFindLayer";

export function PreviewFindBar({
  query,
  activeIndex,
  matchCount,
  labels,
  focusNonce,
  onQueryChange,
  onPrev,
  onNext,
  onClose,
}: {
  query: string;
  activeIndex: number;
  matchCount: number;
  labels: ChatFindBarLabels;
  focusNonce: number;
  onQueryChange: (q: string) => void;
  onPrev: () => void;
  onNext: () => void;
  onClose: () => void;
}) {
  useEffect(() => {
    registerPreviewFindLayer({ isOpen: () => true, close: onClose });
    return () => registerPreviewFindLayer(null);
  }, [onClose]);

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key !== "Escape" || e.isComposing) return;
      e.preventDefault();
      e.stopPropagation();
      onClose();
    };
    document.addEventListener("keydown", onKey, true);
    return () => document.removeEventListener("keydown", onKey, true);
  }, [onClose]);

  return (
    <ChatFindBar
      className="rp-preview-find"
      query={query}
      activeIndex={activeIndex}
      matchCount={matchCount}
      labels={labels}
      focusNonce={focusNonce}
      onQueryChange={onQueryChange}
      onPrev={onPrev}
      onNext={onNext}
      onClose={onClose}
    />
  );
}
