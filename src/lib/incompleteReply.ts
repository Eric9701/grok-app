/**
 * Assistant bubbles that were frozen before a final answer.
 *
 * A progress sentence becomes the visible reply when the turn is cut by Stop
 * (`turn_cancelled` / `turn_end`) or by a mid-turn steer (`interjection`).
 * A later user prompt, an auto-wake, or another assistant row means this
 * bubble was not that kind of cut.
 */

import { isEndOfTurnMarker } from "@/lib/endOfTurn";
import { isContextCompactMessage } from "@/lib/contextUsage";
import { isToolStepMessage, type ChatMessage } from "@/lib/session";

export type IncompleteAssistantCut = "stopped" | "interjected";

function isSkippableJournalRow(message: ChatMessage): boolean {
  if (isContextCompactMessage(message)) return true;
  if (isToolStepMessage(message)) return true;
  return false;
}

function isHardEndRow(message: ChatMessage): boolean {
  if (isEndOfTurnMarker(message.marker)) return true;
  const content = message.content || "";
  return (
    content.startsWith("turn_cancelled") || content.startsWith("turn_end|")
  );
}

/**
 * Why this assistant row was closed before a final answer, if it was.
 * Live Stop / Steer and a journal reload use the same following rows.
 */
export function resolveIncompleteAssistantCut(
  messages: readonly ChatMessage[],
  assistantIndex: number,
): IncompleteAssistantCut | null {
  const current = messages[assistantIndex];
  if (!current || current.role !== "assistant") return null;
  if (current.streaming || current.isError) return null;

  for (let i = assistantIndex + 1; i < messages.length; i++) {
    const next = messages[i];
    if (!next || isSkippableJournalRow(next)) continue;
    if (isHardEndRow(next)) {
      // A chip is a hard end. Successful `end_turn` does not write one.
      return "stopped";
    }
    if (next.role === "user") {
      return next.marker === "interjection" ? "interjected" : null;
    }
    if (next.role === "assistant") return null;
  }
  return null;
}
