/** @vitest-environment jsdom */
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import { nativeWebviewCoverDepth } from "@/lib/nativeWebviewCover";
import { ContextMenu } from "./ContextMenu";

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
  expect(nativeWebviewCoverDepth()).toBe(0);
});

function menu(x: number, open = true) {
  return (
    <>
      <div data-native-webview-host="" />
      <ContextMenu
        open={open}
        x={x}
        y={100}
        items={[{ label: "Export", children: [{ label: "Markdown" }] }]}
        onClose={() => {}}
      />
    </>
  );
}

it("covers the native page only while the menu or a flyout overlaps it", () => {
  vi.spyOn(HTMLElement.prototype, "getBoundingClientRect").mockImplementation(
    function (this: HTMLElement) {
      if (this.hasAttribute("data-native-webview-host")) {
        return new DOMRect(408, 0, 600, 700);
      }
      const panel = this.closest<HTMLElement>(".context-menu");
      return new DOMRect(Number.parseFloat(panel?.style.left ?? "0"), 100, 180, 200);
    },
  );
  const { rerender } = render(menu(319));
  expect(nativeWebviewCoverDepth()).toBe(1);
  fireEvent.click(screen.getByText("Export"));
  expect(nativeWebviewCoverDepth()).toBe(2);
  fireEvent.click(screen.getByText("Export"));
  expect(nativeWebviewCoverDepth()).toBe(1);
  rerender(menu(120));
  expect(nativeWebviewCoverDepth()).toBe(0);
  fireEvent.click(screen.getByText("Export"));
  expect(nativeWebviewCoverDepth()).toBe(1);
  rerender(menu(120, false));
  expect(nativeWebviewCoverDepth()).toBe(0);
});
