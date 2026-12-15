/**
 * Resource markdown preview — short files are one tree; long files window sections.
 */

import {
  useCallback,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
} from "react";
import { MarkdownBody } from "@/components/MarkdownBody";
import type { Locale } from "@/i18n";
import {
  MARKDOWN_PREVIEW_VIRTUALIZE_THRESHOLD,
  MARKDOWN_SECTION_OVERSCAN,
  computeMarkdownSectionWindow,
  countMarkdownLines,
  initialMarkdownSectionWindow,
  markdownSectionLayout,
  markdownWindowAroundSection,
  shouldWindowMarkdownPreview,
  splitMarkdownSections,
  type MarkdownSectionWindow,
} from "@/lib/markdownPreviewWindow";
import { ordinalInText, sectionIndexForLine } from "@/lib/previewFind";
import {
  applyPreviewFindCssHighlights,
  applyPreviewFindMarks,
  clearPreviewFindCssHighlights,
  clearPreviewFindMarks,
  textRangesForQuery,
} from "@/lib/previewFindHighlight";
import { scrollHitIntoNestedScroller } from "@/lib/previewFindScroll";

function findScrollParent(el: HTMLElement | null): HTMLElement | null {
  let node: HTMLElement | null = el?.parentElement ?? null;
  while (node) {
    const { overflowY } = getComputedStyle(node);
    if (
      overflowY === "auto" ||
      overflowY === "scroll" ||
      overflowY === "overlay"
    ) {
      return node;
    }
    node = node.parentElement;
  }
  return null;
}

function windowsEqual(a: MarkdownSectionWindow, b: MarkdownSectionWindow): boolean {
  return (
    a.start === b.start &&
    a.end === b.end &&
    a.paddingTop === b.paddingTop &&
    a.paddingBottom === b.paddingBottom &&
    a.totalHeight === b.totalHeight
  );
}

export function MarkdownPreview({
  children,
  locale = "en",
  findQuery = null,
  findLine = null,
  findOccurrenceOnLine = null,
}: {
  children: string;
  locale?: Locale;
  /** Case-insensitive query. Empty skips marks. */
  findQuery?: string | null;
  /** 1-based source line of the active match. Scrolls that section into view. */
  findLine?: number | null;
  /** 0-based occurrence of the query on `findLine`. */
  findOccurrenceOnLine?: number | null;
}) {
  const text = children || "";
  const lineCount = useMemo(() => countMarkdownLines(text), [text]);
  const windowed = shouldWindowMarkdownPreview(lineCount);
  const sections = useMemo(
    () => (windowed ? splitMarkdownSections(text) : []),
    [text, windowed],
  );
  const layout = useMemo(
    () => (windowed ? markdownSectionLayout(sections) : null),
    [sections, windowed],
  );

  const rootRef = useRef<HTMLDivElement | null>(null);
  const scrollParentRef = useRef<HTMLElement | null>(null);
  const [win, setWin] = useState<MarkdownSectionWindow>(() =>
    initialMarkdownSectionWindow(sections.length, windowed),
  );

  const recompute = useCallback(() => {
    if (!windowed || !layout) {
      setWin((prev) => {
        const next = initialMarkdownSectionWindow(0, false);
        next.end = 0;
        return windowsEqual(prev, next) ? prev : next;
      });
      return;
    }
    const root = rootRef.current;
    if (!root) return;
    const scrollParent = scrollParentRef.current ?? findScrollParent(root);
    scrollParentRef.current = scrollParent;
    if (!scrollParent) {
      setWin((prev) => {
        const next = initialMarkdownSectionWindow(
          sections.length,
          true,
          MARKDOWN_SECTION_OVERSCAN,
        );
        return windowsEqual(prev, next) ? prev : next;
      });
      return;
    }
    const rootRect = root.getBoundingClientRect();
    const parentRect = scrollParent.getBoundingClientRect();
    const next = computeMarkdownSectionWindow({
      offsets: layout.offsets,
      heights: layout.heights,
      totalHeight: layout.total,
      scrollOffset: parentRect.top - rootRect.top,
      viewportHeight: scrollParent.clientHeight,
      overscan: MARKDOWN_SECTION_OVERSCAN,
    });
    setWin((prev) => (windowsEqual(prev, next) ? prev : next));
  }, [layout, sections.length, windowed]);

  useLayoutEffect(() => {
    if (!windowed) return;
    const root = rootRef.current;
    if (!root) return;
    const scrollParent = findScrollParent(root);
    scrollParentRef.current = scrollParent;
    const onScroll = () => recompute();
    scrollParent?.addEventListener("scroll", onScroll, { passive: true });
    const ro = new ResizeObserver(() => recompute());
    ro.observe(root);
    if (scrollParent) ro.observe(scrollParent);
    recompute();
    return () => {
      scrollParent?.removeEventListener("scroll", onScroll);
      ro.disconnect();
    };
  }, [recompute, windowed, sections.length]);

  const query = findQuery?.trim() ?? "";
  const revealSection =
    windowed && findLine != null ? sectionIndexForLine(sections, findLine) : -1;
  const ordinal = useMemo(() => {
    if (!query || findLine == null || findOccurrenceOnLine == null) return -1;
    if (!windowed) {
      return ordinalInText(text, query, findLine, findOccurrenceOnLine);
    }
    const section = revealSection >= 0 ? sections[revealSection] : undefined;
    if (!section) return -1;
    const localLine = findLine - section.startLine + 1;
    return ordinalInText(
      section.source,
      query,
      localLine,
      findOccurrenceOnLine,
    );
  }, [
    query,
    findLine,
    findOccurrenceOnLine,
    windowed,
    text,
    sections,
    revealSection,
  ]);
  const sectionMounted =
    !windowed ||
    revealSection < 0 ||
    (revealSection >= win.start && revealSection < win.end);

  useLayoutEffect(() => {
    if (!windowed || findLine == null || !layout) return;
    const idx = sectionIndexForLine(sections, findLine);
    const root = rootRef.current;
    if (!root) return;
    const scrollParent = scrollParentRef.current ?? findScrollParent(root);
    if (scrollParent) scrollParentRef.current = scrollParent;
    setWin((prev) => {
      if (idx >= prev.start && idx < prev.end) return prev;
      const next = markdownWindowAroundSection(idx, sections);
      return windowsEqual(prev, next) ? prev : next;
    });
    if (!scrollParent) return;
    const top = layout.offsets[idx] ?? 0;
    const rootRect = root.getBoundingClientRect();
    const parentRect = scrollParent.getBoundingClientRect();
    const visualOffset = parentRect.top - rootRect.top;
    const view = scrollParent.clientHeight;
    const inView = top >= visualOffset - 8 && top < visualOffset + view - 8;
    if (!inView) scrollParent.scrollTop += top - visualOffset;
  }, [windowed, findLine, sections, layout]);

  const scrollKey = `${query}|${findLine ?? ""}|${ordinal}`;
  const lastScrolledRef = useRef("");

  useLayoutEffect(() => {
    const root = rootRef.current;
    if (!root) return;
    clearPreviewFindMarks(root);
    clearPreviewFindCssHighlights();
    if (!query) {
      lastScrolledRef.current = "";
      return;
    }
    if (windowed && !sectionMounted) return;
    const startLine =
      revealSection >= 0 ? sections[revealSection]?.startLine : undefined;
    const scope =
      windowed && startLine != null
        ? (root.querySelector(
            `[data-md-section="${startLine}"]`,
          ) as HTMLElement | null)
        : root;
    if (!scope) return;
    const ranges = textRangesForQuery(scope, query);
    const current =
      ordinal >= 0 && ordinal < ranges.length ? ranges[ordinal]! : null;
    const usedCss = applyPreviewFindCssHighlights(ranges, current);
    if (!usedCss) applyPreviewFindMarks(ranges, current);
    const anchor = current ?? ranges[0];
    if (anchor && lastScrolledRef.current !== scrollKey) {
      // Nested preview scroller only — do not walk outer panes (#1041).
      // Pin hit near the top and bring wide table cells into horizontal view.
      const scrollParent =
        scrollParentRef.current ?? findScrollParent(root);
      if (scrollParent) {
        scrollParentRef.current = scrollParent;
        try {
          scrollHitIntoNestedScroller(
            scrollParent,
            anchor.getBoundingClientRect(),
            { block: "start", inline: "nearest" },
          );
        } catch {
          /* jsdom has no layout */
        }
      }
      lastScrolledRef.current = scrollKey;
    }
    return () => {
      clearPreviewFindMarks(root);
      clearPreviewFindCssHighlights();
    };
  }, [
    query,
    scrollKey,
    sectionMounted,
    windowed,
    ordinal,
    revealSection,
    sections,
  ]);

  if (!windowed) {
    return (
      <div ref={rootRef} className="md-preview">
        <MarkdownBody locale={locale}>{text}</MarkdownBody>
      </div>
    );
  }

  const slice = sections.slice(win.start, win.end);

  return (
    <div
      ref={rootRef}
      className="md-preview md-preview--windowed"
      data-virtualized="1"
      data-sections={String(sections.length)}
    >
      {win.paddingTop > 0 ? (
        <div
          className="md-preview__spacer"
          style={{ height: win.paddingTop }}
          aria-hidden
        />
      ) : null}
      {slice.map((section, i) => (
        <div
          key={`${section.startLine}-${win.start + i}`}
          className="md-preview__section"
          data-md-section={section.startLine}
        >
          <MarkdownBody locale={locale}>{section.source}</MarkdownBody>
        </div>
      ))}
      {win.paddingBottom > 0 ? (
        <div
          className="md-preview__spacer"
          style={{ height: win.paddingBottom }}
          aria-hidden
        />
      ) : null}
    </div>
  );
}

export { MARKDOWN_PREVIEW_VIRTUALIZE_THRESHOLD };
