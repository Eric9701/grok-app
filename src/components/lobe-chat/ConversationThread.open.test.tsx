// @vitest-environment jsdom
import { cleanup, render } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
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
