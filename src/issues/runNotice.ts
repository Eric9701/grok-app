import type { MessageKey } from "@/i18n";

/** Host event after a task run reaches a terminal state. */
export const ISSUE_RUN_FINISHED_EVENT = "issue-board://run-finished";

/** In-app request to open one task. The board may not be mounted yet. */
export const ISSUE_FOCUS_EVENT = "issue-board://focus";

export type IssueRunNotice = {
  issueId: string;
  key: string;
  title: string;
  outcome: string;
  reason?: string;
};

let pendingIssueId: string | null = null;

export function runNoticeMessageKey(outcome: string): MessageKey {
  if (outcome === "failed") return "issueBoard.runNotice.failed";
  if (outcome === "cancelled") return "issueBoard.runNotice.cancelled";
  return "issueBoard.runNotice.completed";
}

export function requestOpenIssue(issueId: string): void {
  const id = issueId.trim();
  if (!id || typeof window === "undefined") return;
  pendingIssueId = id;
  if (window.location.hash !== "#/issues") {
    window.location.hash = "#/issues";
  }
  window.dispatchEvent(
    new CustomEvent(ISSUE_FOCUS_EVENT, { detail: { issueId: id } }),
  );
}

/** Read and clear the task a notice asked to open before the board mounted. */
export function consumePendingIssueFocus(): string | null {
  const id = pendingIssueId;
  pendingIssueId = null;
  return id;
}
