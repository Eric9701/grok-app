/** Issue ledger: projects, issues, agents, and the local MCP snippet. */

import { invoke } from "./host";

export type IssueStatus =
  | "backlog"
  | "todo"
  | "in_progress"
  | "in_review"
  | "blocked"
  | "done"
  | "cancelled";

export type IssuePriority = "none" | "low" | "medium" | "high" | "urgent";

export type IssueCategory = {
  id: string;
  name: string;
  sortOrder: number;
  swatch: string;
  createdAtMs: number;
  updatedAtMs: number;
};

export type IssueProject = {
  id: string;
  name: string;
  description: string;
  cwd: string;
  createdAtMs: number;
  updatedAtMs: number;
};

export type IssueAgent = {
  id: string;
  name: string;
  instructions: string;
  runtimeProfileId: string;
  model: string;
  maxConcurrent: number;
  createdAtMs: number;
  updatedAtMs: number;
};

export type IssueRun = {
  id: string;
  issueId: string;
  agentId: string;
  status: string;
  error?: string | null;
  failureReason?: string | null;
  createdAtMs: number;
  startedAtMs?: number | null;
  finishedAtMs?: number | null;
};

export type IssueRunLogStep = {
  kind: string;
  text: string;
  title?: string | null;
  status?: string | null;
  toolCallId?: string | null;
};

export type IssueRecord = {
  id: string;
  number: number;
  key: string;
  projectId?: string | null;
  title: string;
  description: string;
  status: IssueStatus;
  assigneeId?: string | null;
  priority: IssuePriority;
  categoryId: string;
  createdAtMs: number;
  updatedAtMs: number;
};

export type IssueSummary = IssueRecord & {
  latestRun?: IssueRun | null;
};

export type IssueComment = {
  id: string;
  issueId: string;
  actor: string;
  body: string;
  createdAtMs: number;
};

export type IssueDetail = IssueRecord & {
  comments: IssueComment[];
  runs: IssueRun[];
};

export type IssueWrite = {
  issue: IssueDetail;
  reused: boolean;
  runId?: string | null;
};

export type IssueMcpConfig = {
  scriptPath: string;
  cursorJson: string;
  codexToml: string;
  claudeJson: string;
};

export type IssueMcpStatus = {
  tone: "ok" | "error" | string;
  code: string;
  detail: string;
  node: string;
  scriptPath: string;
  toolCount: number;
  live: string;
};

export const ISSUE_STATUSES: IssueStatus[] = [
  "backlog",
  "todo",
  "in_progress",
  "in_review",
  "blocked",
  "done",
  "cancelled",
];

export const ISSUE_PRIORITIES: IssuePriority[] = [
  "none",
  "low",
  "medium",
  "high",
  "urgent",
];

export function issueBoardProjects() {
  return invoke<IssueProject[]>("issue_board_projects");
}

export function issueBoardProjectCreate(input: {
  name: string;
  description?: string;
  cwd?: string;
}) {
  return invoke<IssueProject>("issue_board_project_create", { input });
}

export function issueBoardProjectUpdate(input: {
  id: string;
  name?: string;
  description?: string;
  cwd?: string;
}) {
  return invoke<IssueProject>("issue_board_project_update", { input });
}

export function issueBoardIssues(query: {
  projectId?: string;
  unscoped?: boolean;
  status?: string;
  assigneeId?: string;
  categoryId?: string;
}) {
  return invoke<IssueSummary[]>("issue_board_issues", { query });
}

export function issueBoardIssueGet(id: string) {
  return invoke<IssueDetail>("issue_board_issue_get", { id });
}

export function issueBoardIssueCreate(input: {
  projectId?: string | null;
  title: string;
  description?: string;
  status?: IssueStatus;
  priority?: IssuePriority;
  categoryId?: string | null;
  assigneeId?: string | null;
  start?: boolean;
  allowDuplicate?: boolean;
}) {
  return invoke<IssueWrite>("issue_board_issue_create", { input });
}

export function issueBoardComment(input: {
  issueId: string;
  body: string;
  actor?: string;
}) {
  return invoke<IssueComment>("issue_board_comment", { input });
}

export function issueBoardAssign(input: {
  issueId: string;
  assigneeId?: string | null;
  start?: boolean;
}) {
  return invoke<IssueWrite>("issue_board_assign", { input });
}

export function issueBoardIssueProject(input: {
  issueId: string;
  projectId?: string | null;
}) {
  return invoke<IssueWrite>("issue_board_issue_project", { input });
}

export function issueBoardCategories() {
  return invoke<IssueCategory[]>("issue_board_categories");
}

export function issueBoardCategoryCreate(input: { name: string; swatch?: string | null }) {
  return invoke<IssueCategory>("issue_board_category_create", { input });
}

export function issueBoardCategoryUpdate(input: {
  id: string;
  name?: string;
  sortOrder?: number;
  swatch?: string;
  direction?: "up" | "down";
}) {
  return invoke<IssueCategory>("issue_board_category_update", { input });
}

export function issueBoardCategoryDelete(id: string) {
  return invoke<void>("issue_board_category_delete", { id });
}

export function issueBoardIssueCategory(input: { issueId: string; categoryId: string }) {
  return invoke<IssueWrite>("issue_board_issue_category", { input });
}

export function issueBoardStatus(input: {
  issueId: string;
  status: IssueStatus;
  start?: boolean;
}) {
  return invoke<IssueWrite>("issue_board_status", { input });
}

export function issueBoardAgents() {
  return invoke<IssueAgent[]>("issue_board_agents");
}

export function issueBoardAgentSave(input: {
  id?: string | null;
  name: string;
  instructions?: string;
  runtimeProfileId?: string;
  model?: string;
  maxConcurrent?: number;
}) {
  return invoke<IssueAgent>("issue_board_agent_save", { input });
}

export function issueBoardCancelRun(id: string) {
  return invoke<IssueRun>("issue_board_cancel_run", { id });
}

export function issueBoardRunLog(id: string) {
  return invoke<IssueRunLogStep[]>("issue_board_run_log", { id });
}

export function issueBoardMcpConfig() {
  return invoke<IssueMcpConfig>("issue_board_mcp_config");
}

export function issueBoardMcpStatus() {
  return invoke<IssueMcpStatus>("issue_board_mcp_status");
}

export function issueBoardMcpRestart() {
  return invoke<IssueMcpStatus>("issue_board_mcp_restart");
}
