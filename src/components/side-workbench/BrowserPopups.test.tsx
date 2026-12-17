// @vitest-environment jsdom
import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import "@/test/jsdomStubs";
import { emptySideWorkbenchState, openSideTab, type BrowserPopupRequest } from "@/lib/sideWorkbench";
import { BrowserPopups } from "./BrowserPopups";

const events = vi.hoisted(() => ({ listen: vi.fn(), off: vi.fn() }));
vi.mock("@tauri-apps/api/event", () => ({ listen: events.listen }));
vi.mock("@/lib/api/host", async (original) => ({
  ...await original<typeof import("@/lib/api/host")>(), isTauri: () => true,
}));

const state = openSideTab(emptySideWorkbenchState(), "browser", { url: "https://app.example/" });
const popup = {
  label: "resource-browser-" + state.activeId, tabId: "popup_" + "a".repeat(32),
  url: "https://app.example/view", inherit: true, confirm: false,
};

async function mount() {
  const onChange = vi.fn();
  events.listen.mockResolvedValue(events.off);
  const ui = render(<BrowserPopups state={state} locale="en" onChange={onChange} />);
  await waitFor(() => expect(events.listen).toHaveBeenCalledWith("side-browser://popup", expect.any(Function)));
  const receive = events.listen.mock.calls[0][1];
  const send = (payload: BrowserPopupRequest) => act(() => { receive({ payload }); });
  return { ui, onChange, send };
}

describe("side browser popup routing", () => {
  afterEach(() => { cleanup(); vi.clearAllMocks(); });

  it("activates the child once and ignores later messages from its background opener", async () => {
    const { ui, onChange, send } = await mount();
    send(popup);
    send(popup);
    expect(onChange).toHaveBeenCalledOnce();
    expect(onChange.mock.calls[0][0].activeId).toBe(popup.tabId);
    expect(screen.queryByRole("dialog")).toBeNull();
    ui.unmount();
    expect(events.off).toHaveBeenCalledOnce();
  });

  it("asks before opening a different origin and never transfers trust to it", async () => {
    const { onChange, send } = await mount();
    const external = { ...popup, url: "https://remote.example/?token=hidden", confirm: true };
    send(external);
    expect(screen.getByRole("dialog").textContent).toContain("https://remote.example");
    expect(screen.getByRole("dialog").textContent).not.toContain("token=");
    fireEvent.click(screen.getByRole("button", { name: "Cancel" }));
    expect(onChange).not.toHaveBeenCalled();
    send(external);
    fireEvent.click(screen.getByRole("button", { name: "Confirm" }));
    expect(onChange.mock.calls[0][0].tabs[0].inheritPopup).toBe(false);
  });
});
