import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { sessionMessagePage, type JournalCursor } from "@/lib/api/session";
import { withJournalLoadDeadline, SESSION_JOURNAL_LOAD_TIMEOUT_MS } from "@/lib/sessionJournalTimeout";
import { mapStoredMessagesToChat } from "@/lib/mapStoredMessages";
import type { ChatMessage } from "@/lib/session";
import { sessionTranscriptStore } from "@/lib/sessionTranscriptStore";

type WindowState = {
  key: string;
  rows: ChatMessage[];
  before: JournalCursor | null;
  // A random-access window has no live tail until it meets the latest page.
  after: string | null;
};

export type HistoryControls = {
  older?: () => void;
  newer?: () => void;
  latest?: () => void;
  loading: boolean;
  failed: boolean;
};

export function useJournalWindow(
  id: string | undefined,
  tail: ChatMessage[],
  target: string | null,
) {
  const cursor = sessionTranscriptStore.historyCursor(id);
  const key = JSON.stringify([id, cursor?.id]);
  const [history, setHistory] = useState<WindowState | null>(null);
  const [loading, setLoading] = useState(false);
  const [failed, setFailed] = useState(false);
  const request = useRef(0);
  const busy = useRef(false);
  const active = history?.key === key ? history : null;
  const before = active ? active.before : cursor;
  const after = active?.after;
  const messages = useMemo(() => {
    if (!active) return tail;
    if (active.after) return active.rows;
    return [...active.rows, ...tail];
  }, [active, tail]);

  const latest = useCallback(() => {
    request.current++;
    busy.current = false;
    setLoading(false);
    setFailed(false);
    setHistory(null);
  }, []);

  useEffect(() => {
    latest();
    return () => { request.current++; };
  }, [key, latest]);

  const load = useCallback(async (direction: "older" | "newer" | "jump", around?: string) => {
    if (!id || (busy.current && !around)) return;
    const seq = ++request.current;
    busy.current = true;
    setLoading(true);
    setFailed(false);
    try {
      const page = await withJournalLoadDeadline(
        sessionMessagePage(id, around ? { around } :
          direction === "older" ? { before: before! } : { after: after! }),
        SESSION_JOURNAL_LOAD_TIMEOUT_MS,
      );
      if (seq !== request.current) return;
      const incoming = mapStoredMessagesToChat(page.rows);
      if (around && !incoming.some((m) => m.id === around)) throw new Error("missing target");
      const prev = active?.rows ?? [];
      if (direction === "older") {
        setHistory({ key, rows: [...incoming, ...prev], before: page.before, after: after ?? null });
      } else {
        // Rejoin at the first common row; keep live streaming content authoritative.
        const overlap = incoming.findIndex((m) => m.id === tail[0]?.id);
        const rows = overlap < 0 ? incoming : incoming.slice(0, overlap);
        setHistory({
          key,
          rows: direction === "jump" ? rows : [...prev, ...rows],
          before: direction === "jump" ? page.before : before,
          after: overlap < 0 ? page.after : null,
        });
      }
    } catch {
      if (seq === request.current) setFailed(true);
    } finally {
      if (seq === request.current) {
        busy.current = false;
        setLoading(false);
      }
    }
  }, [active, after, before, id, key, tail]);

  // A new prompt always resumes the live transcript, even from an isolated search window.
  const prompt = useMemo(() => {
    for (let i = tail.length - 1; i >= 0; i--) {
      if (tail[i].role === "user") return tail[i].id;
    }
    return null;
  }, [tail]);
  const previousPrompt = useRef(prompt);
  const [dismissed, setDismissed] = useState<string | null>(null);
  useEffect(() => { setDismissed(null); }, [target, key]);
  useEffect(() => {
    if (after && prompt && previousPrompt.current !== prompt) {
      setDismissed(target);
      latest();
    }
    previousPrompt.current = prompt;
  }, [after, prompt, target, latest]);
  const located = !target || messages.some((m) => m.id === target);
  const pending = !!cursor && !located && dismissed !== target;
  const loadRef = useRef(load);
  loadRef.current = load;
  // A newer selection (including a match already on screen) cancels any
  // outstanding random-access read. A stale result must not replace that page.
  const inTail = !!target && tail.some((m) => m.id === target);
  useEffect(() => {
    if (!pending || !target) return;
    if (inTail) latest();
    else {
      void loadRef.current("jump", target);
      const seq = request.current;
      return () => {
        if (seq !== request.current || !busy.current) return;
        request.current++;
        busy.current = false;
        setLoading(false);
      };
    }
  }, [key, pending, target, inTail, latest]);

  const controls: HistoryControls = {
    older: before ? () => void load("older") : undefined,
    newer: after ? () => void load("newer") : undefined,
    latest: after ? () => { setDismissed(target); latest(); } : undefined,
    loading,
    failed,
  };
  return { messages, controls, pending: pending && !failed };
}
