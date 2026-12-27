/** @vitest-environment jsdom */
import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { createT } from "@/i18n";
import { JournalRecoveryBanner } from "./JournalRecoveryBanner";
import type { JournalStatus } from "@/lib/journalRecovery";

const api = vi.hoisted(() => ({
  listen: vi.fn(), journalStatus: vi.fn(), retryJournal: vi.fn(), unsavedReply: vi.fn(),
}));
vi.mock("@/lib/api", () => ({ listen: api.listen }));
vi.mock("@/lib/journalRecovery", () => api);

const tr = createT("zh");
const dirty = { sessionId: "chat", dirty: true, diskFull: true };
let emit: (s: JournalStatus) => void;
beforeEach(() => {
  api.listen.mockImplementation(async (_: string, handler: typeof emit) => {
    emit = handler;
    return () => {};
  });
  api.journalStatus.mockResolvedValue(dirty);
});
afterEach(() => {
  cleanup();
  vi.resetAllMocks();
  vi.unstubAllGlobals();
});

it("R09 shows disk-full details, retains the banner on failure and copies only this chat", async () => {
  const writeText = vi.fn().mockResolvedValue(undefined);
  vi.stubGlobal("navigator", { clipboard: { writeText } });
  api.unsavedReply.mockResolvedValue("recovered reply");
  api.retryJournal.mockRejectedValue(new Error("disk full"));
  render(<JournalRecoveryBanner id="chat" tr={tr} />);
  expect((await screen.findByRole("alert")).textContent).toContain(tr("journal.diskFull"));
  fireEvent.click(screen.getByText(tr("error.action.retry")));
  await screen.findByText(tr("activity.failed"));
  fireEvent.click(screen.getByText(tr("message.copy")));
  await screen.findByText(tr("message.copied"));
  expect(api.unsavedReply).toHaveBeenCalledWith("chat");
  expect(writeText).toHaveBeenCalledWith("recovered reply");
  expect(screen.getByRole("alert")).toBeTruthy();
});

it("R10 clears the notice after saving and ignores events for other sessions", async () => {
  api.retryJournal.mockResolvedValue({ ...dirty, dirty: false });
  render(<JournalRecoveryBanner id="chat" tr={tr} />);
  await screen.findByRole("alert");
  act(() => emit({ ...dirty, sessionId: "other", dirty: false }));
  fireEvent.click(screen.getByText(tr("error.action.retry")));
  await waitFor(() => expect(screen.queryByRole("alert")).toBeNull());
  expect(api.retryJournal).toHaveBeenCalledWith("chat");
  act(() => emit({ ...dirty, diskFull: false }));
  expect(screen.getByRole("alert").textContent).toContain(tr("journal.keepOpen"));
  act(() => emit({ ...dirty, dirty: false }));
  expect(screen.queryByRole("alert")).toBeNull();
});
