// @vitest-environment jsdom
import { cleanup, render } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import * as host from "@/lib/api/host";
import { sessionMessagePage } from "@/lib/api/session";
import { projectJournalToChat } from "@/lib/sessionJournalHydrate";
import { ConversationThread, type ConversationThreadProps } from "./ConversationThread";

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

const props: ConversationThreadProps = {
  sessionKey: "session",
  sessionState: "ready",
  locale: "en",
  messages: [],
  attachLabels: { open: "", reveal: "", copyPath: "", copyImage: "", addToComposer: "", remove: "" },
};

function measure(n: number) {
  const serialized = JSON.stringify(Array.from({ length: n }, (_, i) => ({
    id: String(i), role: i % 2 ? "assistant" : "user",
    content: "x".repeat(1024), createdAt: "2026-01-01T00:00:00Z",
  })));
  const view = render(<ConversationThread {...props} />);
  const t = performance.now();
  const messages = projectJournalToChat({ stored: JSON.parse(serialized), cached: [], liveState: "ready" });
  view.rerender(<ConversationThread {...props} messages={messages} journalHydrated />);
  const elapsed = performance.now() - t;
  const mounted = view.container.querySelectorAll("[data-message-id]").length;
  view.unmount();
  expect(mounted).toBeGreaterThan(0);
  expect(mounted).toBeLessThan(64);
  return elapsed;
}

function setup() {
  vi.spyOn(HTMLElement.prototype, "clientHeight", "get").mockReturnValue(720);
  vi.stubGlobal("ResizeObserver", class { observe() {} unobserve() {} disconnect() {} });
  vi.stubGlobal("IntersectionObserver", class { observe() {} unobserve() {} disconnect() {} });
}

it("mounts a virtual window on first journal commit", () => {
  setup();
  measure(64);
});

it("opens a 111-row journal ending in 82 hidden tool steps on the latest answer", async () => {
  setup();
  const rows = Array.from({ length: 111 }, (_, i) => ({
    id: String(i),
    role: [0, 25, 27].includes(i) ? "user" : [1, 26, 28].includes(i) ? "assistant" : "tool",
    content: i === 28 ? "Latest answer" : i <= 1 || (i >= 25 && i < 28) ? "Text " + i : "tool_step|completed|shell|step " + i,
    createdAt: "2026-01-01T00:00:00Z",
  }));
  const before = { id: "47", end: 1234 };
  const invoke = vi.spyOn(host, "invoke")
    .mockResolvedValueOnce({ rows: rows.slice(47), before, after: null })
    .mockResolvedValueOnce({ rows: rows.slice(0, 47), before: null, after: null });
  const page = await sessionMessagePage("session");
  const messages = projectJournalToChat({ stored: page.rows, cached: [], liveState: "ready" });
  const view = render(<ConversationThread {...props} messages={messages} journalHydrated />);
  expect(view.container.querySelector('[data-message-id="28"]')).toBeTruthy();
  expect(page.rows).toEqual(rows);
  expect(page.before).toBeNull();
  expect(invoke).toHaveBeenCalledTimes(2);
});

it("crosses consecutive tool pages once, keeping the outer cursors and reconciling only once", async () => {
  const row = (id: string, role = "tool") => ({ id, role, content: id, createdAt: "" });
  const cursor = (id: string) => ({ id, end: Number(id) });
  const invoke = vi.spyOn(host, "invoke")
    .mockResolvedValueOnce({ rows: [row("4")], before: cursor("4"), after: null })
    .mockResolvedValueOnce({ rows: [row("3")], before: cursor("3"), after: "3" })
    .mockResolvedValueOnce({ rows: [row("2", "assistant")], before: cursor("2"), after: "2" });
  const page = await sessionMessagePage("session", { reconcile: true });
  expect(page.rows.map((m) => m.id)).toEqual(["2", "3", "4"]);
  expect(page.before).toEqual(cursor("2"));
  expect(page.after).toBeNull();
  expect(invoke.mock.calls.map(([, args]) => args?.reconcile)).toEqual([true, false, false]);
});

it("keeps targeted tool reads and ordinary pages bounded", async () => {
  const invoke = vi.spyOn(host, "invoke").mockResolvedValue({
    rows: [{ id: "tool-1", role: "tool" }], before: { id: "tool-1", end: 11 }, after: null,
  });
  await sessionMessagePage("session", { around: "tool-1" });
  invoke.mockResolvedValue({ rows: [{ id: "a", role: "assistant" }], before: { id: "a", end: 4 }, after: null });
  await sessionMessagePage("session");
  expect(invoke).toHaveBeenCalledTimes(2);
});

it.skipIf(!process.env.ATLAS_BENCH_OPEN)("compares full and paged journal through first React commit", () => {
  setup();
  measure(64);
  const full = [], paged = [];
  for (let i = 0; i < 5; i++) {
    full.push(measure(10000));
    paged.push(measure(64));
  }
  console.log("OPEN_MEDIANS_MS", full.sort((a,b) => a-b)[2], paged.sort((a,b) => a-b)[2]);
}, 120000);
