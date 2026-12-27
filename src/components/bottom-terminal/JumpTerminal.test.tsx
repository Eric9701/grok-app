// @vitest-environment jsdom
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { BottomTerminal } from "./BottomTerminal";
import type { TerminalTabProps } from "@/components/side-workbench/TerminalTab";
import { JumpConnect, JumpControl } from "./JumpTerminal";
import { addBottomTerminalTab, emptyBottomTerminalState, takeBottomTerminalProjectSlice } from "@/lib/bottomTerminal";

const { invoke } = vi.hoisted(() => ({ invoke: vi.fn() }));
vi.mock("@/lib/api/host", () => ({ invoke, isDesktopHost: () => true }));

// Replace xterm + the SSH process, retaining the real share controls and modal portals.
vi.mock("@/components/side-workbench/TerminalTab", () => ({
  TerminalTab: ({ tabId, chatId, jump, active, sharePanelOpen, reviewId, onShareChange }: TerminalTabProps) =>
    jump && sharePanelOpen ? <JumpControl locale="en" sid={tabId} tabId={tabId} chat={chatId!}
      profile={jump} visible={active} reviewId={reviewId} onShareChange={onShareChange} /> : null,
}));

const profile = { name: "demo", host: "gateway.example.org", user: "user", port: 2222 };
beforeEach(() => {
  invoke.mockReset();
  localStorage.clear();
});
afterEach(cleanup);

describe("JumpServer", () => {
  it("verifies a new target without asking for policy", async () => {
    invoke.mockResolvedValue({ grant: { mode: "relaxed", chat: "chat", asset: "e90", pending: null, interaction: "verifyTarget", revision: "demo:3" } });
    render(<JumpControl locale="en" sid="pty" chat="chat" profile={profile} />);
    fireEvent.click(await screen.findByText("Confirm target"));
    expect(screen.getByText("e90 · Relaxed")).toBeTruthy();
    expect(screen.queryByText("Allow this chat")).toBeNull();
    const input = screen.getByLabelText("Current asset name or IP") as HTMLInputElement;
    expect(input.value).toBe("");
    fireEvent.change(input, { target: { value: "e91" } });
    fireEvent.click(within(screen.getByRole("dialog")).getByRole("button", { name: "Confirm target" }));
    await waitFor(() => expect(invoke).toHaveBeenCalledWith("jump_terminal_control", {
      request: expect.objectContaining({ action: "resume", asset: "e91", requestId: "demo:3" }),
    }));
  });

  it.each([
    ["editing", "Manual input"], ["awaitPrompt", "Manual input"], ["sensitive", "Sensitive prompt"],
  ])("shows %s while keeping the revoke button available", async (interaction, label) => {
    invoke.mockResolvedValue({ grant: { mode: "confirm", chat: "chat", asset: "e90", pending: null, interaction } });
    render(<JumpControl locale="en" sid="pty" chat="chat" profile={profile} />);
    expect(await screen.findByText(label)).toBeTruthy();
    expect(screen.getByText("e90 · Strict")).toBeTruthy();
    fireEvent.click(screen.getByText("Take over"));
    expect(invoke).toHaveBeenCalledWith("jump_terminal_control", {
      request: expect.objectContaining({ action: "revoke", sid: "pty" }),
    });
  });

  it("keeps the existing grant visible during a heartbeat pause", async () => {
    invoke.mockResolvedValue({ grant: { mode: "relaxed", chat: "chat", asset: "e90", pending: null, paused: true } });
    render(<JumpControl locale="en" sid="pty" chat="chat" profile={profile} />);
    expect(await screen.findByText("Paused")).toBeTruthy();
    expect(screen.getByText("e90 · Relaxed")).toBeTruthy();
    expect(screen.queryByText("Allow this chat")).toBeNull();
    expect(screen.getByText("Take over")).toBeTruthy();
  });

  it("keeps only the profile when explicitly saved and does not restore a gateway on project switches", () => {
    const connect = vi.fn();
    render(<JumpConnect locale="en" connect={connect} />);
    fireEvent.click(screen.getByText("Remote terminal"));
    fireEvent.click(screen.getByText("JumpServer"));
    expect(document.querySelector("input[type=password]")).toBeNull();
    for (const [field, value] of [["Name", profile.name], ["Gateway host", profile.host], ["Username", profile.user]]) {
      fireEvent.change(screen.getByLabelText(field), { target: { value } });
    }
    expect(localStorage.getItem("atlas.jumpServer.profiles.v1")).toBeNull();
    fireEvent.click(screen.getByText("Save"));
    expect(JSON.parse(localStorage.getItem("atlas.jumpServer.profiles.v1")!)).toEqual([profile]);
    fireEvent.click(screen.getByText("Connect"));
    expect(connect).toHaveBeenCalledWith(profile);
    const local = addBottomTerminalTab(emptyBottomTerminalState());
    const both = addBottomTerminalTab(local, { jump: profile });
    expect(both.tabs[1].jump).toEqual(profile);
    expect(takeBottomTerminalProjectSlice(both)).toEqual({ tabs: local.tabs, activeId: local.activeId });
  });

  it("does not evict a connected gateway when adding local shell tabs", () => {
    let state = addBottomTerminalTab(emptyBottomTerminalState(), { jump: profile, chatId: "a", id: "gateway" });
    state = addBottomTerminalTab(state, { id: "old" }, 1);
    state = addBottomTerminalTab(state, { id: "new" }, 1);
    expect(state.tabs.map(t => t.id)).toEqual(["gateway", "new"]);
  });

  it("keeps two same-profile grants active and queues only one review at a time", async () => {
    const jump = { ...profile, name: "MY" };
    const tabs = ["e90", "e91"].map(id => ({ jump, id, chatId: "a", name: jump.name, sessionKey: id }));
    const pending = new Set(["e90", "e91"]);
    invoke.mockImplementation(async (_cmd, { request: { sid, action } }) => {
      if (action === "approve") pending.delete(sid);
      if (action !== "status") return null;
      return { grant: { mode: "confirm", chat: "a", asset: sid,
        pending: pending.has(sid) ? { id: "req-" + sid, command: sid === "e90" ? "pwd" : "uptime" } : null } };
    });
    const panel = (activeId: string, chatId = "a", open = true) => (
      <BottomTerminal locale="en" chatId={chatId}
        state={{ open, activeId, height: 240, tabs: chatId === "a" ? tabs : [] }}
        parkedTabs={chatId === "a" ? [] : tabs}
        onAddTab={vi.fn()} onActivateTab={vi.fn()} onCloseTab={vi.fn()}
        onCloseAllTabs={vi.fn()} onClosePanel={vi.fn()} onHeightChange={vi.fn()} />
    );
    const { rerender } = render(panel("e91"));
    fireEvent.click(screen.getByText("Remote terminal"));
    await waitFor(() => expect(screen.getAllByRole("tab").map(t => t.title)).toEqual(["MY · e90", "MY · e91"]));
    const connection = screen.getByRole("dialog");
    expect(connection.textContent).toContain("Remote terminal");
    expect(screen.queryByText("pwd")).toBeNull();
    fireEvent.click(within(connection).getByRole("button", { name: "Close" }));
    expect((await screen.findByRole("dialog")).textContent).toContain("MY · e90");
    expect(screen.getByText("pwd")).toBeTruthy();
    expect(screen.queryByText("uptime")).toBeNull();
    rerender(panel("e90"));
    const requests = (action: string) => invoke.mock.calls.map(([, {request}]) => request)
      .filter(r => r.action === action);
    expect(requests("pause")).toHaveLength(0);
    fireEvent.click(screen.getByText("Allow once"));
    await screen.findByText("uptime");
    expect(requests("approve")).toEqual([expect.objectContaining({ sid: "e90", requestId: "req-e90" })]);
    expect(screen.getByRole("dialog").textContent).toContain("MY · e91");
    rerender(panel("e90", "b"));
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(requests("pause").map(r => r.sid).sort()).toEqual(["e90", "e91"]);
    rerender(panel("e90"));
    await screen.findByText("uptime");
    rerender(panel("e90", "a", false));
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(requests("pause")).toHaveLength(4);
    expect(requests("approve")).toHaveLength(1);
  });

  it("requires explicit RSA/SHA-1 opt-in per gateway and resets it for a different address or port", () => {
    const connect = vi.fn();
    localStorage.setItem("atlas.jumpServer.profiles.v1", JSON.stringify([profile]));
    render(<JumpConnect locale="en" connect={connect} />);
    const selectSaved = () => fireEvent.click(screen.getByText("Edit"));
    const option = () => screen.getByRole("checkbox", { name: /ssh-rsa/ });
    fireEvent.click(screen.getByText("Remote terminal"));
    selectSaved();
    expect(option().getAttribute("aria-checked")).toBe("false");
    fireEvent.click(option());
    expect(screen.getByText(/SHA-1 is weak/)).toBeTruthy();
    fireEvent.click(screen.getByText("Save"));
    fireEvent.click(screen.getByText("Connect"));
    expect(connect).toHaveBeenCalledWith({ ...profile, legacyHostKey: true });
    fireEvent.click(screen.getByText("Remote terminal"));
    selectSaved();
    expect(option().getAttribute("aria-checked")).toBe("true");
    fireEvent.change(screen.getByLabelText("Port"), { target: { value: "52222" } });
    expect(option().getAttribute("aria-checked")).toBe("false");
    fireEvent.click(screen.getByText("Cancel"));
    selectSaved();
    fireEvent.change(screen.getByLabelText("Gateway host"), { target: { value: "other.example.org" } });
    expect(option().getAttribute("aria-checked")).toBe("false");
  });

  it("shows the exact command and approves only the request ID, then pauses on unmount", async () => {
    invoke.mockResolvedValueOnce({ history: [], grant: {
      chat: "chat", mode: "confirm", asset: "demo",
      pending: { id: "one", command: "cd /opt && pwd" },
    } }).mockResolvedValue(null);
    const { unmount } = render(<JumpControl locale="en" sid="pty" chat="chat" profile={profile} />);
    await screen.findByText("cd /opt && pwd");
    expect(invoke).toHaveBeenCalledTimes(1);
    fireEvent.click(screen.getByText("Allow once"));
    await waitFor(() => expect(invoke).toHaveBeenCalledWith("jump_terminal_control", {
      request: expect.objectContaining({ sid: "pty", chat: "chat", requestId: "one", action: "approve" }),
    }));
    expect(invoke.mock.calls[1][1].request).not.toHaveProperty("command");
    unmount();
    expect(invoke).toHaveBeenLastCalledWith("jump_terminal_control", {
      request: expect.objectContaining({ action: "pause", sid: "pty" }),
    });
  });

  it("reuses saved gateways without a form and renames one without duplicating it", () => {
    const connect = vi.fn();
    localStorage.setItem("atlas.jumpServer.profiles.v1", JSON.stringify([{ ...profile, password: "discard" }]));
    render(<JumpConnect locale="en" connect={connect} />);
    fireEvent.click(screen.getByText("Remote terminal"));
    expect(screen.queryByLabelText("Gateway host")).toBeNull();
    fireEvent.click(screen.getByText("Connect"));
    expect(connect).toHaveBeenCalledWith(profile);
    fireEvent.click(screen.getByText("Remote terminal"));
    fireEvent.click(screen.getByText("Edit"));
    fireEvent.change(screen.getByLabelText("Name"), { target: { value: "renamed" } });
    fireEvent.click(screen.getByText("Save"));
    expect(JSON.parse(localStorage.getItem("atlas.jumpServer.profiles.v1")!)).toEqual([{ ...profile, name: "renamed" }]);
    fireEvent.click(screen.getByText("New connection"));
    expect((screen.getByLabelText("Host") as HTMLInputElement).value).toBe("");
  });

  it("offers all modes and requests a relaxed grant only on user selection", async () => {
    invoke.mockResolvedValue({ grant: null });
    render(<JumpControl locale="en" sid="pty" chat="chat" profile={profile} />);
    fireEvent.click(screen.getByText("Allow this chat"));
    fireEvent.change(screen.getByLabelText("Current asset name or IP"), { target: { value: "demo" } });
    expect(screen.getByText("Strict")).toBeTruthy();
    expect(screen.getByText("Read only")).toBeTruthy();
    fireEvent.click(screen.getByText("Relaxed"));
    await waitFor(() => expect(invoke).toHaveBeenCalledWith("jump_terminal_control", {
      request: expect.objectContaining({ action: "relaxed", asset: "demo" }),
    }));
  });

  it("consumes a host-classified query by ID only and shows its sent history", async () => {
    invoke.mockImplementation(async (_cmd, { request }) => {
      if (request.action === "status") return { grant: { mode: "relaxed", chat: "chat", asset: "demo",
        pending: { id: "query", command: "pwd", automatic: true } } };
      if (request.action === "history") return { history: [
        { kind: "sent", asset: "demo", mode: "relaxed", automatic: true, command: "pwd", at: Date.now() },
        { kind: "reject", asset: "demo", mode: "confirm", command: null, at: Date.now() },
      ] };
      return null;
    });
    render(<JumpControl locale="en" sid="pty" chat="chat" profile={profile} />);
    await waitFor(() => expect(invoke).toHaveBeenCalledWith("jump_terminal_control", {
      request: expect.objectContaining({ action: "auto", requestId: "query" }),
    }));
    expect(invoke.mock.calls[1][1].request).not.toHaveProperty("command");
    expect(screen.queryByText("Allow once")).toBeNull();
    fireEvent.click(screen.getByText("Command history"));
    expect(await screen.findByText("pwd")).toBeTruthy();
    expect(screen.getByText("••••••")).toBeTruthy();
    expect(screen.getByText(/Sent · Automatic/)).toBeTruthy();
  });

  it("asks for confirmation for a change in relaxed mode", async () => {
    invoke.mockResolvedValue({ grant: { mode: "relaxed", chat: "chat", asset: "demo",
      pending: { id: "change", command: "mkdir test", automatic: false } } });
    render(<JumpControl locale="en" sid="pty" chat="chat" profile={profile} />);
    expect(await screen.findByText("mkdir test")).toBeTruthy();
    expect(screen.getByText("Allow once")).toBeTruthy();
    expect(invoke.mock.calls.some(([, {request}]) => request.action === "auto")).toBe(false);
  });
});
