/**
 * Highlight helpers for preview find.
 * Code lines splice `<mark>` into highlight.js HTML.
 * Markdown uses CSS highlights when the webview has them, otherwise `<mark>`.
 */

import { splitHighlightParts } from "@/lib/chatFind";

export const PREVIEW_FIND_HIGHLIGHT = "preview-find";
export const PREVIEW_FIND_HIGHLIGHT_CURRENT = "preview-find-current";

function escapeHtml(code: string): string {
  return code
    .replace(/&/g, "&amp;")
    .replace(/</g, "&lt;")
    .replace(/>/g, "&gt;");
}

/**
 * Highlight one source line. Non-match slices keep syntax highlighting;
 * matches are plain `<mark>` so the hit stays visible inside tokens.
 */
export function highlightLineWithFind(
  plain: string,
  query: string,
  activeOccurrence: number | null,
  highlightPlain: (segment: string) => string,
): string {
  const parts = splitHighlightParts(plain, query);
  if (parts.length === 0) return "";
  if (parts.length === 1 && !parts[0]?.match) {
    return highlightPlain(plain);
  }
  let html = "";
  for (const part of parts) {
    if (!part.match) {
      if (part.text) html += highlightPlain(part.text);
      continue;
    }
    const current =
      activeOccurrence != null && part.occurrence === activeOccurrence;
    const cls =
      "chat-find-mark" + (current ? " chat-find-mark--current" : "");
    const flag = current ? "current" : "hit";
    html += `<mark class="${cls}" data-find-mark="${flag}">${escapeHtml(part.text)}</mark>`;
  }
  return html;
}

export function textRangesForQuery(root: HTMLElement, query: string): Range[] {
  const q = query.trim().toLowerCase();
  if (!q || typeof document === "undefined") return [];
  const ranges: Range[] = [];
  const walker = document.createTreeWalker(root, NodeFilter.SHOW_TEXT);
  let node = walker.nextNode();
  while (node) {
    const text = node.textContent ?? "";
    const lower = text.toLowerCase();
    let from = 0;
    while (from < text.length) {
      const at = lower.indexOf(q, from);
      if (at < 0) break;
      const range = document.createRange();
      range.setStart(node, at);
      range.setEnd(node, at + q.length);
      ranges.push(range);
      from = at + q.length;
    }
    node = walker.nextNode();
  }
  return ranges;
}

type HighlightSet = {
  set: (name: string, value: unknown) => void;
  delete: (name: string) => void;
};

function highlightSet(): { api: HighlightSet; ctor: new (...r: Range[]) => unknown } | null {
  const css = (globalThis as { CSS?: { highlights?: HighlightSet } }).CSS;
  const ctor = (globalThis as { Highlight?: new (...r: Range[]) => unknown }).Highlight;
  if (!css?.highlights || typeof ctor !== "function") return null;
  return { api: css.highlights, ctor };
}

export function clearPreviewFindCssHighlights(): void {
  const found = highlightSet();
  if (!found) return;
  found.api.delete(PREVIEW_FIND_HIGHLIGHT);
  found.api.delete(PREVIEW_FIND_HIGHLIGHT_CURRENT);
}

/** Returns true when CSS highlights were applied (DOM left untouched). */
export function applyPreviewFindCssHighlights(
  ranges: Range[],
  current: Range | null,
): boolean {
  const found = highlightSet();
  if (!found) return false;
  const rest = current ? ranges.filter((range) => range !== current) : ranges;
  if (rest.length > 0) {
    found.api.set(PREVIEW_FIND_HIGHLIGHT, new found.ctor(...rest));
  } else {
    found.api.delete(PREVIEW_FIND_HIGHLIGHT);
  }
  if (current) {
    found.api.set(PREVIEW_FIND_HIGHLIGHT_CURRENT, new found.ctor(current));
  } else {
    found.api.delete(PREVIEW_FIND_HIGHLIGHT_CURRENT);
  }
  return true;
}

export function clearPreviewFindMarks(root: HTMLElement): void {
  const marks = root.querySelectorAll("mark.chat-find-mark");
  marks.forEach((mark) => {
    const parent = mark.parentNode;
    if (!parent) return;
    while (mark.firstChild) parent.insertBefore(mark.firstChild, mark);
    parent.removeChild(mark);
    parent.normalize();
  });
}

/** Wrap ranges from the end so earlier offsets in the same text node stay valid. */
export function applyPreviewFindMarks(ranges: Range[], current: Range | null): void {
  for (let i = ranges.length - 1; i >= 0; i--) {
    const range = ranges[i]!;
    const mark = document.createElement("mark");
    const isCurrent = range === current;
    mark.className =
      "chat-find-mark" + (isCurrent ? " chat-find-mark--current" : "");
    mark.setAttribute("data-find-mark", isCurrent ? "current" : "hit");
    try {
      range.surroundContents(mark);
    } catch {
      /* Range crosses an element boundary — skip that hit. */
    }
  }
}
