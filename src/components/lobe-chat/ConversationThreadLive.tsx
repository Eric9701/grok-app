/**
 * ConversationThread bound to sessionTranscriptStore.
 * Isolates stream token re-renders from the App shell.
 */

import { useJournalWindow } from "@/hooks/useJournalWindow";
import { sessionTranscriptStore } from "@/lib/sessionTranscriptStore";
import { memo, useSyncExternalStore } from "react";
import { ConversationThread, type ConversationThreadProps } from "./ConversationThread";
import {
  getChatFindLiveSnapshot,
  subscribeChatFindLive,
} from "@/lib/chatFindLiveStore";
import {
  useTranscriptMeta,
  useViewingMessages,
} from "@/hooks/useSessionTranscript";

function useChatFindLive() {
  return useSyncExternalStore(
    subscribeChatFindLive,
    getChatFindLiveSnapshot,
    getChatFindLiveSnapshot,
  );
}

export type ConversationThreadLiveProps = Omit<
  ConversationThreadProps,
  "messages"
>;

export const ConversationThreadLive = memo(function ConversationThreadLive(
  props: ConversationThreadLiveProps,
) {
  const tail = useViewingMessages();
  const meta = useTranscriptMeta();
  const find = useChatFindLive();
  const id = props.sessionId ?? props.sessionKey;
  const locate = useSyncExternalStore(sessionTranscriptStore.subscribeContent, sessionTranscriptStore.getLocate);
  const mid = props.locateMessageId ?? (locate?.id === id ? locate?.messageId : null);
  const { messages, controls, pending } = useJournalWindow(id, tail, mid ?? find.active?.messageId ?? null);
  const journalLoading = !!props.journalLoading || meta.journalLoading;
  return (
    <ConversationThread
      {...props}
      sessionId={props.sessionId ?? (props.hasExistingSession ? id : undefined)}
      messages={messages}
      historyControls={controls}
      locateMessageId={pending ? null : mid}
      onLocateMessage={props.onLocateMessage ?? (() => { if (id) sessionTranscriptStore.locateMessage(id); })}
      canRegenerate={!controls.latest && props.canRegenerate}
      journalLoading={journalLoading}
      findQuery={find.query}
      findHitMessageIds={find.hitIds}
      findActive={pending ? null : find.active}
    />
  );
});
