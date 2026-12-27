import { invoke, isDesktopHost } from "./api/host";

export type JournalStatus = { sessionId: string; dirty: boolean; diskFull: boolean };

export async function journalStatus(id: string): Promise<JournalStatus | null> {
  if (!isDesktopHost()) return null;
  return invoke<JournalStatus>("session_journal_status", { id }).catch(() => null);
}

export function retryJournal(id: string) {
  return invoke<JournalStatus>("session_journal_retry", { id });
}

export function unsavedReply(id: string) {
  return invoke<string>("session_journal_copy", { id });
}
