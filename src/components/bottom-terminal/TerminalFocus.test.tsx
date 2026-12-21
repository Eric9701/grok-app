// @vitest-environment jsdom
import { cleanup, render, screen } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";

const host = vi.hoisted(() => ({
  invoke: vi.fn(),
  write: vi.fn(async (_sid: string, _data: string) => {}),
  resize: vi.fn(async () => {}),
}));
vi.mock("@/lib/api/host", () => ({ invoke: host.invoke, isDesktopHost: () => true }));
vi.mock("@/lib/api", () => ({
  isTauri: () => true,
  terminalPtyWrite: host.write,
  terminalPtyResize: host.resize,
  terminalPtyKill: async () => {},
}));
vi.mock("@xterm/addon-webgl", () => ({ WebglAddon: class { constructor() { throw Error("no GPU"); } } }));

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

it("keeps live xterms mounted and only forwards focus reports when switching shared tabs", async () => {
  vi.stubGlobal("__TAURI_INTERNALS__", { transformCallback: vi.fn(() => 1) });
  vi.stubGlobal("matchMedia", () => ({ matches: false, addListener() {}, removeListener() {},
    addEventListener() {}, removeEventListener() {} }));
  vi.spyOn(HTMLCanvasElement.prototype, "getContext").mockReturnValue(null);
  const { Terminal } = await import("@xterm/xterm");
  const opened = vi.spyOn(Terminal.prototype, "open");
  const { BottomTerminal } = await import("./BottomTerminal");
  const tabs = ["e90", "e91"].map(id => ({
    id, chatId: "a", name: "MY", sessionKey: id,
    jump: { name: "MY", host: "example.org", user: id, port: 2222 },
  }));
  host.invoke.mockImplementation(async (cmd, args) => {
    if (cmd === "jump_terminal_spawn") {
      return { sessionId: args.profile.user, cols: args.cols, rows: args.rows, cwd: "/" };
    }
    if (cmd === "jump_terminal_control") {
      return { grant: { mode: "relaxed", chat: "a", asset: args.request.sid, pending: null } };
    }
    throw Error(cmd);
  });
  const panel = (activeId: string) => <BottomTerminal locale="en" chatId="a"
    state={{ tabs, activeId, open: true, height: 240 }}
    onAddTab={vi.fn()} onActivateTab={vi.fn()} onCloseTab={vi.fn()}
    onCloseAllTabs={vi.fn()} onClosePanel={vi.fn()} onHeightChange={vi.fn()} />;
  const { rerender } = render(panel("e90"));
  await screen.findByTitle("MY · e90");
  await screen.findByTitle("MY · e91");
  const terms = opened.mock.contexts.filter(term => term instanceof Terminal);
  expect(terms).toHaveLength(2);
  // Exercise xterm's actual DECSET 1004 parser, focus handlers and onData.
  await Promise.all(terms.map(term => new Promise<void>(done => term.write("\x1b[?1004h", done))));
  host.write.mockClear();
  host.resize.mockClear();
  rerender(panel("e91"));
  rerender(panel("e90"));
  await new Promise<void>(done => requestAnimationFrame(() => requestAnimationFrame(() => done())));
  expect(host.write.mock.calls).toEqual([
    ["e90", "\x1b[O"], ["e91", "\x1b[I"], ["e91", "\x1b[O"], ["e90", "\x1b[I"],
  ]);
  expect(host.resize).not.toHaveBeenCalled();
  expect(host.invoke.mock.calls.filter(([cmd]) => cmd === "jump_terminal_spawn")).toHaveLength(2);
  expect(host.invoke.mock.calls.some(([, args]) => args.request?.action === "pause")).toBe(false);
  terms[0].input("p");
  expect(host.write).toHaveBeenLastCalledWith("e90", "p");
});
