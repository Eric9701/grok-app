/** @vitest-environment jsdom */
import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import "@/test/jsdomStubs";
import { nativeWebviewCoverDepth } from "@/lib/nativeWebviewCover";
import { BrowserControlBar, type BrowserControlBarProps } from "./BrowserControlBar";

function props(over: Partial<BrowserControlBarProps> = {}): BrowserControlBarProps {
  return {
    locale: "en",
    enabled: true,
    platformOk: true,
    nodeOk: true,
    reasonKey: "settings.browserAutomationReady",
    mode: "manual",
    origin: "http://127.0.0.1:5173",
    checkingPage: false,
    sessionId: "sess-1",
    projectPath: "E:/demo",
    activity: [],
    error: null,
    busy: false,
    canPause: false,
    canResume: false,
    canTakeover: false,
    canGrant: true,
    canInteract: true,
    canRemember: false,
    onGrant: vi.fn(),
    onPause: vi.fn(),
    onResume: vi.fn(),
    onTakeover: vi.fn(),
    onStop: vi.fn(),
    onDecide: vi.fn(),
    ...over,
  };
}

describe("BrowserControlBar", () => {
  afterEach(() => cleanup());

  it("parks only for the grant dialog and keeps the page visible during click confirmation", () => {
    const ui = render(<BrowserControlBar {...props()} />);
    expect(nativeWebviewCoverDepth()).toBe(0);
    fireEvent.click(screen.getByTestId("side-browser-automation-allow"));
    expect(nativeWebviewCoverDepth()).toBe(1);
    fireEvent.click(screen.getByTestId("side-browser-automation-grant-interact"));
    expect(nativeWebviewCoverDepth()).toBe(0);

    const approval = {
      approvalId: "click-1", viewId: "view-1", generation: 1,
      origin: "http://127.0.0.1:5173", role: "button", name: "Save",
    };
    const onDecide = vi.fn();
    ui.rerender(<BrowserControlBar {...props({ mode: "confirming", approval, onDecide })} />);
    expect(nativeWebviewCoverDepth()).toBe(0);
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(screen.getByRole("group").textContent).toContain("Save");
    expect(screen.getByRole("group").textContent).toContain(approval.origin);
    expect(onDecide).not.toHaveBeenCalled();
    fireEvent.click(screen.getByTestId("side-browser-automation-approve"));
    expect(onDecide).toHaveBeenCalledWith(true);
    ui.rerender(<BrowserControlBar {...props({ mode: "interactive" })} />);
    expect(nativeWebviewCoverDepth()).toBe(0);
  });

  it("shows the exact Enter preview, destination and possible broadcast scope", () => {
    const onDecide = vi.fn();
    const approval = {
      approvalId: "enter-1", viewId: "v11", generation: 1, origin: "https://qa.example:443",
      role: "textbox", name: "Broadcast", terminal: true, enterText: "demo  <value>",
    };
    const ui = render(<BrowserControlBar {...props({mode:"confirming",approval,onDecide})} />);
    const prompt = screen.getByRole("group", { name: /all SSH terminals/ });
    expect(prompt.querySelector("code")?.textContent).toBe(approval.enterText);
    expect(prompt.textContent).toContain("v11");
    expect(prompt.textContent).toContain(approval.origin);
    fireEvent.click(screen.getByRole("button", { name: "Press Enter" }));
    expect(onDecide).toHaveBeenCalledExactlyOnceWith(true);
    ui.rerender(<BrowserControlBar {...props({mode:"trusted"})} />);
    expect(screen.queryByRole("group")).toBeNull();
  });

  it("still rejects on Escape and never approves a busy action", () => {
    const approval = {
      approvalId: "a", viewId: "v", generation: 1, origin: "https://example.org:443",
      role: "link", name: "Models",
    };
    const onDecide = vi.fn();
    const bar = props({ mode: "confirming", approval, onDecide });
    const ui = render(<BrowserControlBar {...bar} busy />);
    fireEvent.click(screen.getByTestId("side-browser-automation-approve"));
    expect(onDecide).not.toHaveBeenCalled();
    ui.rerender(<BrowserControlBar {...bar} />);
    fireEvent.keyDown(window, { key: "Escape" });
    expect(onDecide).toHaveBeenCalledExactlyOnceWith(false);
  });

  it("connects a draft once, waits for the new view, then asks for explicit permission", async () => {
    let finish!: (id: string) => void;
    const ensureBrowserSession = vi.fn(() => new Promise<string>((resolve) => { finish = resolve; }));
    const onGrant = vi.fn();
    const draft = props({ sessionId: null, ensureBrowserSession, onGrant, generation: 1 });
    const ui = render(<BrowserControlBar {...draft} />);
    const allow = screen.getByTestId("side-browser-automation-allow");
    expect(ensureBrowserSession).not.toHaveBeenCalled();
    fireEvent.click(allow);
    fireEvent.click(allow);
    expect(ensureBrowserSession).toHaveBeenCalledTimes(1);
    expect(ensureBrowserSession).toHaveBeenCalledWith(null);
    expect(screen.queryByRole("dialog")).toBeNull();
    const connected = { ...draft, sessionId: "new-chat", generation: 2 };
    ui.rerender(<BrowserControlBar {...connected} checkingPage origin={null} canGrant={false} />);
    await act(async () => { finish("new-chat"); });
    expect(screen.queryByRole("dialog")).toBeNull();
    ui.rerender(<BrowserControlBar {...connected} />);
    expect(screen.getByRole("dialog").textContent).toContain("new-chat");
    expect(onGrant).not.toHaveBeenCalled();
    fireEvent.click(screen.getByTestId("side-browser-automation-grant-read"));
    expect(onGrant).toHaveBeenCalledWith("read", false);
  });

  it("does not reopen a pending grant after changing the site or session", async () => {
    for (const change of [{ origin: "https://other.example.org:443" }, { sessionId: "other" }]) {
      let finish!: (id: string) => void;
      const ensureBrowserSession = () => new Promise<string>((resolve) => { finish = resolve; });
      const draft = props({ sessionId: null, ensureBrowserSession });
      const ui = render(<BrowserControlBar {...draft} />);
      fireEvent.click(screen.getByTestId("side-browser-automation-allow"));
      ui.rerender(<BrowserControlBar {...draft} {...change} />);
      await act(async () => { finish("new-chat"); });
      ui.rerender(<BrowserControlBar {...draft} sessionId="new-chat" />);
      expect(screen.queryByRole("dialog")).toBeNull();
      ui.unmount();
    }
  });

  it("allows retry after a failed connect without authorizing the page", async () => {
    const ensureBrowserSession = vi.fn().mockResolvedValueOnce(null).mockResolvedValue("created");
    const draft = props({ sessionId: null, ensureBrowserSession });
    const ui = render(<BrowserControlBar {...draft} />);
    fireEvent.click(screen.getByTestId("side-browser-automation-allow"));
    await screen.findByRole("status");
    expect(screen.queryByRole("dialog")).toBeNull();
    ui.rerender(<BrowserControlBar {...draft} sessionId="created" />);
    fireEvent.click(screen.getByTestId("side-browser-automation-allow"));
    await screen.findByRole("dialog");
    expect(ensureBrowserSession).toHaveBeenLastCalledWith("created");
    expect(draft.onGrant).not.toHaveBeenCalled();
  });

  it("stays hidden while the feature is off", () => {
    const { container } = render(<BrowserControlBar {...props({ enabled: false })} />);
    expect(container.querySelector("[data-testid='side-browser-automation']")).toBeNull();
  });

  it("does not blame site permissions for a native WebView failure", () => {
    const { container } = render(<BrowserControlBar {...props({
      locale: "zh",
      origin: null,
      canGrant: false,
      error: "current webview is not a WebviewWindow",
    })} />);
    expect(screen.getByRole("status").textContent).toBe("浏览器自动化现在不可用。");
    expect(container.textContent).not.toContain("side.browser.automation.err");
    expect(screen.queryByTestId("side-browser-automation-ineligible")).toBeNull();
  });

  it("waits for the host before offering interaction on an eligible LAN site", () => {
    const ui = render(<BrowserControlBar {...props({ origin: null, checkingPage: true })} />);
    expect(screen.queryByTestId("side-browser-automation-ineligible")).toBeNull();
    expect(screen.queryByTestId("side-browser-automation-allow")).toBeNull();
    const onGrant = vi.fn();
    ui.rerender(<BrowserControlBar {...props({ origin: "http://192.168.1.20:22256", onGrant })} />);
    fireEvent.click(screen.getByTestId("side-browser-automation-allow"));
    fireEvent.click(screen.getByTestId("side-browser-automation-grant-interact"));
    expect(onGrant).toHaveBeenCalledWith("interact", false);
  });

  it("explains an ineligible page and does not offer a grant", () => {
    render(<BrowserControlBar {...props({ origin: null, canGrant: false })} />);
    expect(screen.getByTestId("side-browser-automation-ineligible")).toBeTruthy();
    expect(screen.queryByTestId("side-browser-automation-allow")).toBeNull();
  });

  it("can request an upgrade from read-only without reusing a hidden grant dialog", () => {
    const ui = render(<BrowserControlBar {...props({ mode: "readOnly" })} />);
    fireEvent.click(screen.getByTestId("side-browser-automation-allow"));
    expect(screen.getByTestId("side-browser-automation-grant-interact")).toBeTruthy();
    ui.rerender(<BrowserControlBar {...props({ mode: "paused", canGrant: false })} />);
    expect(screen.queryByTestId("side-browser-automation-grant-interact")).toBeNull();
  });

  it("requires an explicit trust choice and shows the active grant with takeover", () => {
    const onGrant = vi.fn();
    const onTakeover = vi.fn();
    const ui = render(<BrowserControlBar {...props({ onGrant })} />);
    fireEvent.click(screen.getByTestId("side-browser-automation-allow"));
    expect(screen.getByText(/without asking again/)).toBeTruthy();
    expect(onGrant).not.toHaveBeenCalled();
    fireEvent.click(screen.getByRole("button", { name: "Full trust" }));
    expect(onGrant).toHaveBeenCalledExactlyOnceWith("trusted", false);
    ui.rerender(<BrowserControlBar {...props({
      mode: "trusted", canTakeover: true, canPause: true, onTakeover,
    })} />);
    expect(screen.getByText("Full trust")).toBeTruthy();
    expect(screen.queryByTestId("side-browser-automation-approve")).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "Take over" }));
    expect(onTakeover).toHaveBeenCalledOnce();
  });

  it("only follows same-origin popups when opted in for this grant", () => {
    const onGrant = vi.fn();
    render(<BrowserControlBar {...props({ onGrant })} />);
    fireEvent.click(screen.getByTestId("side-browser-automation-allow"));
    fireEvent.click(screen.getByText(/Transfer full trust/));
    fireEvent.click(screen.getByRole("button", { name: "Full trust" }));
    expect(onGrant).toHaveBeenCalledExactlyOnceWith("trustedPopups", false);
    fireEvent.click(screen.getByTestId("side-browser-automation-allow"));
    fireEvent.click(screen.getByRole("button", { name: "Full trust" }));
    expect(onGrant).toHaveBeenLastCalledWith("trusted", false);
  });

  it("authorizes native windows separately from popup tabs", () => {
    const onGrant = vi.fn();
    render(<BrowserControlBar {...props({ onGrant })} />);
    for (const both of [false, true]) {
      fireEvent.click(screen.getByTestId("side-browser-automation-allow"));
      fireEvent.click(screen.getByRole("checkbox", { name: /Also trust/ }));
      if (both) fireEvent.click(screen.getByRole("checkbox", { name: /Transfer full trust/ }));
      fireEvent.click(screen.getByTestId("side-browser-automation-grant-trusted"));
      expect(onGrant).toHaveBeenLastCalledWith(both ? "trustedAll" : "trustedWindows", false);
    }
  });

  it("hides interaction on a read-only site", () => {
    render(<BrowserControlBar {...props({ origin: "https://docs.example.org:443", canInteract: false })} />);
    fireEvent.click(screen.getByTestId("side-browser-automation-allow"));
    expect(screen.getByText(/docs.example.org/)).toBeTruthy();
    expect(screen.queryByTestId("side-browser-automation-grant-interact")).toBeNull();
    expect(screen.queryByTestId("side-browser-automation-grant-trusted")).toBeNull();
    expect(screen.queryByRole("checkbox")).toBeNull();
  });

  it("saves the chosen ceiling only on explicit request", () => {
    const onGrant = vi.fn();
    render(<BrowserControlBar {...props({ onGrant, canRemember: true })} />);
    fireEvent.click(screen.getByTestId("side-browser-automation-allow"));
    const remember = screen.getByRole("checkbox", { name: /Save this site/ });
    expect(remember.getAttribute("aria-checked")).toBe("false");
    const transfer = screen.getByRole("checkbox", { name: /Transfer full trust/ });
    expect(transfer.getAttribute("aria-checked")).toBe("false");
    fireEvent.click(remember);
    expect(transfer.getAttribute("aria-checked")).toBe("false");
    fireEvent.click(screen.getByTestId("side-browser-automation-grant-interact"));
    expect(onGrant).toHaveBeenCalledWith("interact", true);
  });

  it("asks before granting read or click access", () => {
    const onGrant = vi.fn();
    render(<BrowserControlBar {...props({ onGrant })} />);
    fireEvent.click(screen.getByTestId("side-browser-automation-allow"));
    expect(screen.getByText("Allow this chat to use the page")).toBeTruthy();
    fireEvent.click(screen.getByTestId("side-browser-automation-grant-read"));
    expect(onGrant).toHaveBeenCalledWith("read", false);
  });
});
