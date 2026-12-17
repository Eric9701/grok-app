/**
 * Shared expanded body for a tool step — one implementation for the bare
 * TimelineToolRow and the in-phase GrokActivityStepRow so live and history
 * look identical.
 *
 * Layout (terminal transcript order):
 *   [fail hint]
 *   $ command          ← shell tools, even when stdout is still empty
 *   <tool output>      ← ACP content[]; scrolls internally, elided in the middle
 *   <legacy detail>    ← only when no real output was captured
 *
 * Copy uses the full captured stdout, not the elided DOM view.
 */

import { useMemo, useState } from "react";
import { sessionMessagePage } from "@/lib/api/session";
import { parseToolStepContent } from "@/lib/session";
import { sessionTranscriptStore } from "@/lib/sessionTranscriptStore";
import { toolFullOutput, type toolExpandBody } from "@/lib/toolDisplay";
import { TOOL_OUTPUT_MEMORY_MAX_CHARS } from "@/lib/toolOutputMemory";
import { CopyIconButton } from "@/components/CopyIconButton";
import { createT, type Locale } from "@/i18n";
import { cn } from "@/lib/utils";

export type ToolExpandBodyModel = ReturnType<typeof toolExpandBody>;

export function ToolExpandBody({
  body,
  toolCallId,
  className = "lobe-timeline-tool__body",
  locale = "en",
}: {
  body: ToolExpandBodyModel;
  toolCallId?: string;
  className?: string;
  locale?: Locale;
}) {
  const tr = useMemo(() => createT(locale), [locale]);
  const { failHint, failHintShort, detailTail, outputBody, outputFull, command } =
    body;
  const showDetail =
    !!detailTail && detailTail !== failHint && detailTail !== failHintShort;
  const [full, setFull] = useState<string>();
  const [state, setState] = useState<"idle" | "loading" | "failed">("idle");
  const compacted = /\n…(?: \d+ more lines …)?\n/.test(outputFull);
  const preview = outputBody.length > TOOL_OUTPUT_MEMORY_MAX_CHARS
    ? outputBody.slice(0, TOOL_OUTPUT_MEMORY_MAX_CHARS) + "…"
    : outputBody;
  const toggle = async () => {
    if (full) return setFull(undefined);
    const id = sessionTranscriptStore.getMessagesOwnerSessionId();
    if (!compacted || !toolCallId || !id) return setFull(outputFull);
    setState("loading");
    try {
      const around = "tool-" + toolCallId;
      const page = await sessionMessagePage(id, { around });
      const row = page.rows.find((m) => m.id === around);
      const output = row && toolFullOutput(parseToolStepContent(row.content)?.output);
      if (!output) throw new Error("missing journal output");
      if (id === sessionTranscriptStore.getMessagesOwnerSessionId()) setFull(output);
      setState("idle");
    } catch {
      setState("failed");
    }
  };
  const copyOutput = full || outputFull || (showDetail ? detailTail : "");
  const copiedLabel = tr("message.copied");
  return (
    // The expand panel reuses block entrance; one node keeps a single
    // animation, so detail entrance only applies to bodies without the block
    // entrance class.
    <div className={cn(className, "chat-block-enter")}>
      {failHintShort ? (
        <div className="lobe-timeline-tool__fail-hint" title={failHint}>
          {failHintShort}
        </div>
      ) : null}
      {command ? (
        <div className="lobe-timeline-tool__pane">
          <pre className="lobe-timeline-tool__cmd">
            <span className="lobe-timeline-tool__cmd-sigil" aria-hidden>
              ${" "}
            </span>
            {command}
          </pre>
          <CopyIconButton
            text={command}
            copyLabel={tr("chat.tool.copyCommand")}
            copiedLabel={copiedLabel}
            className="lobe-timeline-tool__copy"
            testId="tool-copy-command"
          />
        </div>
      ) : null}
      {outputBody ? (
        <div className="lobe-timeline-tool__pane">
          <pre className="lobe-timeline-tool__output" data-testid="tool-output">
            {full ?? preview}
          </pre>
          {(outputFull !== preview || (compacted && toolCallId)) && (
            <button type="button" className="btn btn--ghost" disabled={state === "loading"}
              aria-expanded={!!full} onClick={toggle}>
              {tr(state === "failed" ? "error.action.retry" : state === "loading" ? "automations.loading" :
                full ? "inspect.collapse" : "sidebar.showMore")}
            </button>
          )}
          <CopyIconButton
            text={copyOutput}
            copyLabel={tr("chat.tool.copyOutput")}
            copiedLabel={copiedLabel}
            className="lobe-timeline-tool__copy"
            testId="tool-copy-output"
          />
        </div>
      ) : null}
      {showDetail ? (
        <div className="lobe-timeline-tool__pane">
          <pre className="lobe-timeline-tool__detail">{detailTail}</pre>
          <CopyIconButton
            text={detailTail}
            copyLabel={tr("chat.tool.copyOutput")}
            copiedLabel={copiedLabel}
            className="lobe-timeline-tool__copy"
            testId="tool-copy-detail"
          />
        </div>
      ) : null}
    </div>
  );
}
