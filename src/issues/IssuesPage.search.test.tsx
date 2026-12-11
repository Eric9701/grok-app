/** @vitest-environment jsdom */
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import "@/test/jsdomStubs";
import { IssuesPage } from "./IssuesPage";

afterEach(() => {
  cleanup();
});

describe("IssuesPage search", () => {
  it("filters the empty board and clears back to the full view", async () => {
    render(<IssuesPage locale="zh" sidebarProjects={[]} />);
    expect(await screen.findByText("这个视图里没有任务")).toBeTruthy();
    const input = screen.getByRole("searchbox", { name: "检索" });
    fireEvent.change(input, { target: { value: "不存在" } });
    expect(await screen.findByText("没有符合条件的任务。")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "清空条件" }));
    expect(await screen.findByText("这个视图里没有任务")).toBeTruthy();
    expect((input as HTMLInputElement).value).toBe("");

    fireEvent.click(screen.getByRole("button", { name: "状态" }));
    fireEvent.click(screen.getByRole("button", { name: "待办" }));
    expect(await screen.findByText("没有符合条件的任务。")).toBeTruthy();
    expect(screen.getByRole("button", { name: "状态" }).textContent).toContain("待办");
    fireEvent.click(screen.getByRole("button", { name: "清空条件" }));
    expect(screen.getByRole("button", { name: "状态" }).textContent).toContain("全部状态");
  });
});