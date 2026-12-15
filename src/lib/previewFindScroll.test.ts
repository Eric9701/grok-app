/**
 * @vitest-environment jsdom
 */
import { describe, expect, it, vi } from "vitest";
import {
  codePreviewStickyGutterWidth,
  scrollHitIntoNestedScroller,
} from "./previewFindScroll";

function fakeRect(
  partial: Partial<DOMRect> & Pick<DOMRect, "top" | "left" | "bottom" | "right">,
): DOMRect {
  const width = partial.width ?? partial.right - partial.left;
  const height = partial.height ?? partial.bottom - partial.top;
  return {
    x: partial.left,
    y: partial.top,
    top: partial.top,
    left: partial.left,
    bottom: partial.bottom,
    right: partial.right,
    width,
    height,
    toJSON: () => ({}),
  };
}

describe("scrollHitIntoNestedScroller", () => {
  it("scrolls horizontally when the hit is past the right edge", () => {
    const parent = {
      scrollTop: 0,
      scrollLeft: 0,
      getBoundingClientRect: () =>
        fakeRect({ top: 0, left: 0, bottom: 200, right: 300 }),
    } as HTMLElement;

    scrollHitIntoNestedScroller(
      parent,
      fakeRect({ top: 40, left: 400, bottom: 56, right: 440 }),
      { block: "nearest", inline: "nearest" },
    );

    expect(parent.scrollLeft).toBe(148); // 440 - (300 - 8)
    expect(parent.scrollTop).toBe(0);
  });

  it("scrolls left when the hit is under the sticky gutter", () => {
    const parent = {
      scrollTop: 100,
      scrollLeft: 200,
      getBoundingClientRect: () =>
        fakeRect({ top: 0, left: 0, bottom: 200, right: 300 }),
    } as HTMLElement;

    scrollHitIntoNestedScroller(
      parent,
      fakeRect({ top: 40, left: 20, bottom: 56, right: 60 }),
      { stickyLeft: 44, inline: "nearest", block: "nearest" },
    );

    // leftEdge = 0 + 44 + 8 = 52; hit.left 20 → delta -32
    expect(parent.scrollLeft).toBe(168);
  });

  it("pins vertically to the top when block=start", () => {
    const parent = {
      scrollTop: 50,
      scrollLeft: 0,
      getBoundingClientRect: () =>
        fakeRect({ top: 100, left: 0, bottom: 400, right: 300 }),
    } as HTMLElement;

    scrollHitIntoNestedScroller(
      parent,
      fakeRect({ top: 250, left: 10, bottom: 266, right: 40 }),
      { block: "start", inline: "nearest" },
    );

    // topEdge = 100 + 8; delta = 250 - 108 = 142; scrollTop = 50 + 142
    expect(parent.scrollTop).toBe(192);
  });
});

describe("codePreviewStickyGutterWidth", () => {
  it("reads the line-number gutter width when present", () => {
    const ln = {
      getBoundingClientRect: () =>
        fakeRect({ top: 0, left: 0, bottom: 20, right: 44 }),
    };
    const parent = {
      querySelector: vi.fn((sel: string) =>
        sel === ".rp-code__ln" ? ln : null,
      ),
    } as unknown as HTMLElement;
    expect(codePreviewStickyGutterWidth(parent)).toBe(44);
  });

  it("returns 0 when there is no gutter", () => {
    const parent = {
      querySelector: vi.fn(() => null),
    } as unknown as HTMLElement;
    expect(codePreviewStickyGutterWidth(parent)).toBe(0);
  });
});
