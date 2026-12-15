/**
 * Scroll a nested overflow parent so a find hit is visible — both axes.
 * Does not call scrollIntoView (avoids walking outer panes).
 */

export type PreviewFindScrollAlign = "start" | "nearest";

export function scrollHitIntoNestedScroller(
  scrollParent: HTMLElement,
  hit: DOMRectReadOnly,
  opts?: {
    block?: PreviewFindScrollAlign;
    inline?: PreviewFindScrollAlign;
    marginX?: number;
    marginY?: number;
    /** Sticky left inset (e.g. code line-number gutter). */
    stickyLeft?: number;
  },
): void {
  const marginX = opts?.marginX ?? 8;
  const marginY = opts?.marginY ?? 8;
  const stickyLeft = opts?.stickyLeft ?? 0;
  const block = opts?.block ?? "nearest";
  const inline = opts?.inline ?? "nearest";
  const parentRect = scrollParent.getBoundingClientRect();

  const topEdge = parentRect.top + marginY;
  const bottomEdge = parentRect.bottom - marginY;
  if (block === "start") {
    scrollParent.scrollTop += hit.top - topEdge;
  } else if (hit.top < topEdge) {
    scrollParent.scrollTop += hit.top - topEdge;
  } else if (hit.bottom > bottomEdge) {
    scrollParent.scrollTop += hit.bottom - bottomEdge;
  }

  const leftEdge = parentRect.left + stickyLeft + marginX;
  const rightEdge = parentRect.right - marginX;
  if (inline === "start") {
    scrollParent.scrollLeft += hit.left - leftEdge;
  } else if (hit.left < leftEdge) {
    scrollParent.scrollLeft += hit.left - leftEdge;
  } else if (hit.right > rightEdge) {
    scrollParent.scrollLeft += hit.right - rightEdge;
  }
}

/** Width of a sticky line-number gutter inside a code preview scroller. */
export function codePreviewStickyGutterWidth(scrollParent: HTMLElement): number {
  const ln = scrollParent.querySelector(".rp-code__ln");
  if (!ln || typeof (ln as HTMLElement).getBoundingClientRect !== "function") {
    return 0;
  }
  return (ln as HTMLElement).getBoundingClientRect().width;
}
