/** @vitest-environment jsdom */
import { cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import "@/test/jsdomStubs";
import { IssuesPage } from "./IssuesPage";

const task = {
  id: "one",
  number: 42,
  key: "T-42",
  projectId: "project",
  title: "核对发布清单",
  description: "",
  categoryId: "development",
  status: "todo",
  priority: "urgent",
  comments: [],
  runs: [{ id: "run", status: "completed", createdAtMs: 1000 }],
};

vi.mock("@/lib/api", async (importOriginal) => ({
  ...(await importOriginal<typeof import("@/lib/api")>()),
  isTauri: () => true,
  listen: async () => () => {},
  issueBoardProjects: async () => [{ id: "project", name: "AtlasBuddy" }],
  issueBoardAgents: async () => [],
  issueBoardCategories: async () => [{ id: "development", name: "", swatch: "blue" }],
  issueBoardIssues: async () => [
    task,
    { ...task, id: "two", title: "已归档的任务", key: "T-41", number: 41, status: "done" },
  ],
  issueBoardIssueGet: async () => task,
}));

afterEach(cleanup);

describe("IssuesPage views", () => {
  it("shows only populated groups and keeps status filters across view switches", async () => {
    render(<IssuesPage locale="zh" sidebarProjects={[]} />);
    const board = within(await screen.findByRole("region", { name: "看板视图" }));
    expect(board.getAllByRole("heading")).toHaveLength(2);
    expect(board.getByRole("button", { name: /T-42.*紧急.*核对发布清单.*AtlasBuddy/ })).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "状态" }));
    fireEvent.click(screen.getByRole("button", { name: "待办" }));
    fireEvent.click(screen.getByRole("button", { name: "列表视图" }));
    const list = within(screen.getByRole("region", { name: "列表视图" }));
    expect(list.getAllByRole("heading")).toHaveLength(1);
    expect(list.queryByText("已归档的任务")).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "清空条件" }));
    expect(list.getByText("已归档的任务")).toBeTruthy();
  });

  it("keeps the draft when switching between comments and runs", async () => {
    render(<IssuesPage locale="zh" sidebarProjects={[]} />);
    fireEvent.click(await screen.findByText("核对发布清单"));
    const detail = within(await screen.findByRole("dialog"));
    fireEvent.change(detail.getByRole("textbox"), { target: { value: "保留这条草稿" } });
    fireEvent.click(detail.getByRole("button", { name: /运行 1/ }));
    expect(detail.queryByRole("textbox")).toBeNull();
    expect(detail.getByRole("button", { name: "查看日志" })).toBeTruthy();
    fireEvent.click(detail.getByRole("button", { name: /评论 0/ }));
    expect((detail.getByRole("textbox") as HTMLTextAreaElement).value).toBe("保留这条草稿");
  });
});
