import { useSyncExternalStore } from "react";
import { createT, type Locale } from "@/i18n";
import { useSubagents } from "@/hooks/useSubagents";
import { sessionTranscriptStore } from "@/lib/sessionTranscriptStore";
import {
  formatSubagentCount,
  formatSubagentDuration,
  subagentDisplayLabel,
} from "@/lib/session/subagents";

const owner = () => sessionTranscriptStore.getMessagesOwnerSessionId();

/** Subscribe only the live activity label. The transcript can still belong
 * to the previous chat while a session switch is loading. */
export function ChildWaitActivity({
  toolId,
  fallback,
  locale,
}: {
  toolId?: string;
  fallback: string;
  locale: Locale;
}) {
  const sessionId = useSyncExternalStore(sessionTranscriptStore.subscribeMeta, owner);
  const runs = useSubagents(sessionId);
  const t = createT(locale);
  const active = toolId
    ? runs.filter((run) => !run.finished && run.waitingToolIds?.includes(toolId))
    : [];
  const label = active.map((run) =>
    t("chat.waitingForChild", {
      name: subagentDisplayLabel(run),
      tools: formatSubagentCount(run.toolCallCount),
      errors: formatSubagentCount(run.errorCount),
      duration: formatSubagentDuration(run.durationMs),
    }),
  ).join(" · ") || fallback;
  return (
    <span className="grok-act__now" title={label}>
      {" · "}{label}
    </span>
  );
}
