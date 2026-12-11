import { describe, expect, it } from "vitest";
import { filterIssuesBySearch, issueSearchActive, type IssueSearchHit } from "./issueSearch";

const rows: IssueSearchHit[] = [
  {
    key: "T-30",
    number: 30,
    title: "Ship the board",
    description: "Kanban columns",
    status: "done",
    priority: "low",
    assigneeId: "agent-a",
  },
  {
    key: "T-24",
    number: 24,
    title: "任务列表检索",
    description: "按标题和说明查找",
    status: "todo",
    priority: "medium",
    assigneeId: null,
  },
  {
    key: "T-22",
    number: 22,
    title: "Copy prompt",
    description: "Clipboard text",
    status: "in_progress",
    priority: "high",
    assigneeId: "human",
  },
];

describe("issue search", () => {
  it("matches title, key, number, and description without reordering", () => {
    expect(filterIssuesBySearch(rows, { query: "kanban" }).map((row) => row.key)).toEqual(["T-30"]);
    expect(filterIssuesBySearch(rows, { query: "T-24" }).map((row) => row.key)).toEqual(["T-24"]);
    expect(filterIssuesBySearch(rows, { query: "t24" }).map((row) => row.key)).toEqual(["T-24"]);
    expect(filterIssuesBySearch(rows, { query: "22" }).map((row) => row.key)).toEqual(["T-22"]);
    expect(filterIssuesBySearch(rows, { query: "说明" }).map((row) => row.key)).toEqual(["T-24"]);
    expect(filterIssuesBySearch(rows, { query: "任务 检索" }).map((row) => row.key)).toEqual(["T-24"]);
  });

  it("combines status, priority, and assignee and keeps number order", () => {
    const matched = filterIssuesBySearch(rows, {
      status: "todo",
      priority: "medium",
      assigneeId: "none",
      query: "列表",
    });
    expect(matched.map((row) => row.key)).toEqual(["T-24"]);
    expect(filterIssuesBySearch(rows, { assigneeId: "human" }).map((row) => row.key)).toEqual(["T-22"]);
    expect(filterIssuesBySearch(rows, { priority: "urgent" })).toEqual([]);
    expect(filterIssuesBySearch(rows, {}).map((row) => row.number)).toEqual([30, 24, 22]);
  });

  it("treats an empty query and the all filters as inactive", () => {
    expect(issueSearchActive({})).toBe(false);
    expect(issueSearchActive({ query: "  ", status: "all", priority: "all", assigneeId: "all" })).toBe(false);
    expect(issueSearchActive({ query: "t" })).toBe(true);
    expect(issueSearchActive({ status: "done" })).toBe(true);
    expect(issueSearchActive({ assigneeId: "none" })).toBe(true);
  });
});
