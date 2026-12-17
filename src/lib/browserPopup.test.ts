import { describe, expect, it } from "vitest";
import {
  closeSideTab, emptySideWorkbenchState, openBrowserPopup, openSideTab, SIDE_TABS_MAX,
} from "./sideWorkbench";

const parent = openSideTab(emptySideWorkbenchState(), "browser", { url: "https://example.org/" });
const popup = {
  tabId: "popup_" + "a".repeat(32), label: "resource-browser-" + parent.activeId,
  url: "https://example.org/", inherit: true, confirm: false,
};

describe("managed browser popups", () => {
  it("keeps identical URLs separate and returns to the opener on close", () => {
    const next = openBrowserPopup(parent, popup);
    expect(next.activeId).toBe(popup.tabId);
    expect(next.tabs).toHaveLength(2);
    expect(next.tabs[0]).toMatchObject({ openerId: parent.activeId, inheritPopup: true });
    const other = openSideTab(next, "terminal");
    expect(closeSideTab({ ...other, activeId: popup.tabId }, popup.tabId).activeId).toBe(parent.activeId);
  });

  it("never inherits a cross-site grant or shows the signed URL in the tab title", () => {
    const next = openBrowserPopup(parent, { ...popup, url: "https://other.example/start?token=abc", confirm: true });
    expect(next.tabs[0]).toMatchObject({ name: "↗ other.example", inheritPopup: false });
  });

  it("ignores stale, invalid and duplicate requests and never evicts another tab", () => {
    for (const url of ["not a url", "https://a:b@example.com", "file:///test", "javascript:void(0)"]) {
      expect(openBrowserPopup(parent, { ...popup, url })).toBe(parent);
    }
    expect(openBrowserPopup(parent, { ...popup, label: "resource-browser-other" })).toBe(parent);
    const full = { ...parent, tabs: Array(SIDE_TABS_MAX).fill(parent.tabs[0]) };
    expect(openBrowserPopup(full, popup)).toBe(full);
    const next = openBrowserPopup(parent, popup);
    const back = { ...next, activeId: parent.activeId };
    expect(openBrowserPopup(back, popup)).toBe(back);
  });
});
