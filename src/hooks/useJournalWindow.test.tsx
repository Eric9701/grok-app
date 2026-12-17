// @vitest-environment jsdom
import { cleanup, renderHook, act, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { sessionMessagePage, type JournalPage } from "@/lib/api/session";
import { sessionTranscriptStore as store } from "@/lib/sessionTranscriptStore";
import { getChatFindLiveSnapshot, publishChatFindCounts } from "@/lib/chatFindLiveStore";
import { useJournalWindow } from "./useJournalWindow";

vi.mock("@/lib/api/session", () => ({ sessionMessagePage: vi.fn() }));

const row = (id: string) => ({ id, content: id, role: "user" as const, createdAt: "2026-01-01T00:00:00Z" });
const page = (ids: string[], before = false, after = false): JournalPage => ({
  rows: ids.map(row),
  before: before ? { id: ids[0], end: 42 } : null,
  after: after ? ids.at(-1)! : null,
});
const read = vi.mocked(sessionMessagePage);
const tail = [row("5"), row("6")];

function open(target: string | null = null) {
  store.setHistoryCursor("a", { id: "5", end: 84 });
  return renderHook(({ id, mid }) => useJournalWindow(id, id === "a" ? tail : [row("other")], mid),
    { initialProps: { id: "a", mid: target } });
}

afterEach(() => {
  cleanup();
  store.resetForTests();
  read.mockReset();
});

describe("journal window", () => {
  it("prepends once per cursor, preserves the live tail and stops at the first message", async () => {
    read.mockResolvedValueOnce(page(["3", "4"], true)).mockResolvedValueOnce(page(["1", "2"]));
    const { result } = open();
    expect(read).not.toHaveBeenCalled();
    await act(async () => { result.current.controls.older!(); result.current.controls.older!(); });
    expect(read).toHaveBeenCalledTimes(1);
    expect(read).toHaveBeenCalledWith("a", { before: { id: "5", end: 84 } });
    await act(async () => { result.current.controls.older!(); });
    expect(result.current.messages.map((m) => m.id)).toEqual(["1","2","3","4","5","6"]);
    expect(result.current.messages.at(-1)).toBe(tail[1]);
    expect(result.current.controls.older).toBeUndefined();
  });

  it("requests a distant match directly and rejoins the live page without overlap", async () => {
    read.mockResolvedValueOnce(page(["1", "2"], false, true)).mockResolvedValueOnce(page(["3", "4", "5"]));
    const { result } = open("1");
    await waitFor(() => expect(result.current.pending).toBe(false));
    expect(read).toHaveBeenCalledWith("a", { around: "1" });
    expect(result.current.messages.map((m) => m.id)).toEqual(["1", "2"]);
    await act(async () => { result.current.controls.newer!(); });
    expect(result.current.messages.map((m) => m.id)).toEqual(["1","2","3","4","5","6"]);
    expect(result.current.messages.at(-2)).toBe(tail[0]);
  });

  it("returns to latest without immediately jumping back to the active search result", async () => {
    read.mockResolvedValueOnce(page(["1"], false, true));
    const { result } = open("1");
    await waitFor(() => expect(result.current.controls.latest).toBeDefined());
    act(() => result.current.controls.latest!());
    expect(result.current.messages).toBe(tail);
    expect(read).toHaveBeenCalledTimes(1);
  });

  it("allows retry and ignores a response after switching sessions", async () => {
    let resolve!: (value: JournalPage) => void;
    read.mockRejectedValueOnce(new Error("io")).mockReturnValueOnce(new Promise((r) => { resolve = r; }));
    const { result, rerender } = open();
    await act(async () => { result.current.controls.older!(); });
    expect(result.current.controls.failed).toBe(true);
    act(() => { result.current.controls.older!(); });
    rerender({ id: "b", mid: null });
    await act(async () => resolve(page(["1"])));
    expect(result.current.messages.map((m) => m.id)).toEqual(["other"]);
    expect(result.current.controls.loading).toBe(false);
  });

  it("drops an outstanding jump after selecting an already loaded match", async () => {
    let resolve!: (value: JournalPage) => void;
    read.mockReturnValueOnce(new Promise((r) => { resolve = r; }));
    const { result, rerender } = open("1");
    rerender({ id: "a", mid: "5" });
    await act(async () => resolve(page(["1"], false, true)));
    expect(result.current.messages).toBe(tail);
    expect(result.current.controls.loading).toBe(false);
  });

  it("indexes occurrences without allocating a row per historical match", () => {
    publishChatFindCounts("x", 1000001, [["first", 1000000], ["last", 3]]);
    expect(getChatFindLiveSnapshot()).toMatchObject({ matchCount: 1000003, active: { messageId: "last", occurrence: 1 } });
  });
});
