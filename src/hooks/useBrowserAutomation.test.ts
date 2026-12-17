// @vitest-environment jsdom
import { cleanup, renderHook, waitFor } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import { useBrowserAutomation } from "./useBrowserAutomation";

const grant = vi.hoisted(() => vi.fn());
vi.mock("@/lib/api", () => ({
  isTauri: () => true,
  browserAutomationReadiness: async () => ({ enabled: true }),
  browserAutomationAttach: async () => ({ viewId: "child", generation: 1 }),
  browserAutomationDetach: async () => {},
  browserAutomationVisibility: async () => {},
  browserAutomationState: async () => ({
    generation: 1, viewId: "child", seq: 0, bound: false,
    eligibleOrigin: "https://app.example:443", canGrantInteract: true,
  }),
  browserAutomationGrant: grant,
  listenBrowserAutomation: async () => () => {},
}));

afterEach(() => { cleanup(); grant.mockReset(); });

const initialProps = {
  tabId: "popup_1", sessionId: "chat", active: true, designMode: false,
  inheritPopup: true, pageLoading: true,
};

it("requests a single handoff after the child has loaded", async () => {
  const ui = renderHook(useBrowserAutomation, { initialProps });
  await waitFor(() => expect(ui.result.current.state?.viewId).toBe("child"));
  expect(grant).not.toHaveBeenCalled();
  ui.rerender({ ...initialProps, pageLoading: false });
  await waitFor(() => expect(grant).toHaveBeenCalledExactlyOnceWith({
    tabId: "popup_1", sessionId: "chat", mode: "inheritPopup", expectedOrigin: "https://app.example:443",
  }));
  ui.rerender(initialProps);
  ui.rerender({ ...initialProps, pageLoading: false });
  expect(grant).toHaveBeenCalledOnce();
});

it("does not request a transfer after switching away during load", async () => {
  const ui = renderHook(useBrowserAutomation, { initialProps });
  await waitFor(() => expect(ui.result.current.state?.viewId).toBe("child"));
  ui.rerender({ ...initialProps, active: false });
  ui.rerender({ ...initialProps, pageLoading: false });
  expect(grant).not.toHaveBeenCalled();
});
