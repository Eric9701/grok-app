/**
 * In-chat find island — query, matches, and stream ticks stay off the shell.
 */

import { useEffect, useMemo, useState } from "react";
import { ChatFindBar, type ChatFindBarLabels } from "@/components/ChatFindBar";
import {
  stepChatFindIndex,
} from "@/lib/chatFind";
import {
  publishChatFindCounts,
  resetChatFindLive,
} from "@/lib/chatFindLiveStore";
import { sessionFindMessages } from "@/lib/api/session";
import { sessionTranscriptStore } from "@/lib/sessionTranscriptStore";

export function ChatFindLive({
  labels,
  focusNonce,
  onClose,
}: {
  labels: ChatFindBarLabels;
  focusNonce: number;
  onClose: () => void;
}) {
  const [query, setQuery] = useState("");
  const [index, setIndex] = useState(0);
  const [liveTick, setLiveTick] = useState(0);

  useEffect(() => {
    let raf = 0;
    const unsub = sessionTranscriptStore.subscribeContent(() => {
      cancelAnimationFrame(raf);
      raf = requestAnimationFrame(() => setLiveTick((n) => n + 1));
    });
    return () => {
      cancelAnimationFrame(raf);
      unsub();
    };
  }, []);

  const id = sessionTranscriptStore.getMessagesOwnerSessionId();
  const paged = !!sessionTranscriptStore.historyCursor(id);
  const [history, setHistory] = useState<{ id: string; query: string; hits: [string, number][] }>();
  useEffect(() => {
    if (!id || !paged || !query.trim()) return;
    let cancelled = false;
    const timer = setTimeout(() => {
      void sessionFindMessages(id, query).then((hits) => {
        if (!cancelled) setHistory({ id, query, hits });
      }).catch(() => { /* keep live matches searchable */ });
    }, 180);
    return () => { cancelled = true; clearTimeout(timer); };
  }, [id, query, paged]);

  const matches = useMemo(() => {
    void liveTick;
    const live = sessionTranscriptStore.getMessages();
    const q = query.trim().toLowerCase();
    const recent: [string, number][] = [];
    if (!q) return recent;
    for (const m of live) {
      if (m.role !== "user" && m.role !== "assistant") continue;
      const text = m.content.toLowerCase();
      let count = 0;
      for (let pos = text.indexOf(q); pos >= 0; pos = text.indexOf(q, pos + q.length)) count++;
      if (count) recent.push([m.id, count]);
    }
    if (!paged || history?.id !== id || history?.query !== query) return recent;
    const loaded = new Set(live.map((m) => m.id));
    const older = history.hits.filter(([mid]) => !loaded.has(mid));
    return [...older, ...recent];
  }, [query, liveTick, history, id, paged]);

  const total = matches.reduce((n, [, count]) => n + count, 0);
  const clamped =
    total === 0
      ? 0
      : index >= 0 && index < total
        ? index
        : 0;

  useEffect(() => {
    if (clamped !== index) setIndex(clamped);
  }, [clamped, index]);

  useEffect(() => {
    publishChatFindCounts(query, clamped, matches);
  }, [query, clamped, matches]);

  useEffect(() => {
    return () => {
      resetChatFindLive();
    };
  }, []);

  return (
    <ChatFindBar
      focusNonce={focusNonce}
      query={query}
      activeIndex={clamped}
      matchCount={total}
      labels={labels}
      onQueryChange={(q) => {
        setQuery(q);
        setIndex(0);
      }}
      onPrev={() =>
        setIndex((i) => stepChatFindIndex(i, total, -1))
      }
      onNext={() =>
        setIndex((i) => stepChatFindIndex(i, total, 1))
      }
      onClose={onClose}
    />
  );
}
