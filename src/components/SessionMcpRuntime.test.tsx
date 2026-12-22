// @vitest-environment jsdom
import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import { sessionMcpRuntime, type SessionMcpServer } from "@/lib/api/runtime";
import { SessionMcpRuntime } from "./SessionMcpRuntime";

vi.mock("@/lib/api/runtime", () => ({ sessionMcpRuntime: vi.fn() }));
const query = vi.mocked(sessionMcpRuntime);
const deferred: SessionMcpServer = {
  name: "atlas-terminal", state: "deferred", pid: null, startupMs: null,
  toolCount: 8, calls: 0, lastCallMs: null, lastCallFailed: false,
};

afterEach(() => {
  cleanup();
  vi.useRealTimers();
  vi.restoreAllMocks();
  query.mockReset();
});

it("refreshes live session diagnostics independently of configured server checks", async () => {
  query.mockResolvedValueOnce([deferred]).mockResolvedValueOnce([{
    ...deferred, state: "running", pid: 1234, startupMs: 96, calls: 10,
    lastCallMs: 1797900000000, lastCallFailed: true,
  }]);
  const view = render(<SessionMcpRuntime locale="zh" rerunning />);
  expect(await screen.findByText("待启动")).toBeTruthy();
  expect(screen.queryByText(/PID/)).toBeNull();
  view.rerender(<SessionMcpRuntime locale="zh" rerunning={false} />);
  expect(query).toHaveBeenCalledTimes(1);
  fireEvent.click(screen.getByRole("button"));
  expect(await screen.findByText("运行中")).toBeTruthy();
  expect(screen.getByText("PID 1234")).toBeTruthy();
  expect(screen.getByText("启动 96 毫秒")).toBeTruthy();
  expect(screen.getByText("8 个工具 · 调用 10 次")).toBeTruthy();
  expect(screen.getByText("最近一次调用失败")).toBeTruthy();
  expect(view.container.querySelector("time")?.dateTime).toBe(new Date(1797900000000).toISOString());
  expect(query).toHaveBeenCalledTimes(2);
});

it("distinguishes inactive, empty and unsupported sessions without displaying raw errors", async () => {
  query.mockResolvedValueOnce(null).mockResolvedValueOnce([]).mockRejectedValueOnce(new Error("sensitive"));
  const view = render(<SessionMcpRuntime locale="en" rerunning={false} />);
  expect(await screen.findByText("No session is connected.")).toBeTruthy();
  view.rerender(<SessionMcpRuntime locale="en" rerunning />);
  expect(await screen.findByText("No MCP servers reported.")).toBeTruthy();
  fireEvent.click(screen.getByRole("button"));
  expect(await screen.findByText(/Session status unavailable/)).toBeTruthy();
  expect(screen.queryByText(/sensitive/)).toBeNull();
});

it("ignores stale responses after rerunning diagnostics", async () => {
  let complete!: (rows: SessionMcpServer[]) => void;
  query.mockReturnValueOnce(new Promise((resolve) => { complete = resolve; }))
    .mockResolvedValueOnce([{ ...deferred, name: "atlas-browser" }]);
  const view = render(<SessionMcpRuntime locale="en" rerunning={false} />);
  view.rerender(<SessionMcpRuntime locale="en" rerunning />);
  expect(await screen.findByText("atlas-browser")).toBeTruthy();
  complete([deferred]);
  await waitFor(() => expect(screen.queryByText("atlas-terminal")).toBeNull());
});

it("shows failure details before idle services without inventing process IDs", async () => {
  query.mockResolvedValueOnce([deferred, { ...deferred, name: "atlas-wiki", state: "handshakeFailed" }]);
  render(<SessionMcpRuntime locale="zh" rerunning={false} />);
  expect(await screen.findByText("握手失败")).toBeTruthy();
  expect(screen.getAllByRole("listitem")[0].textContent).toContain("atlas-wiki");
  expect(screen.queryByText(/PID/)).toBeNull();
});

it("polls only while visible and stops polling when the modal is closed", async () => {
  vi.useFakeTimers();
  const hidden = vi.spyOn(document, "hidden", "get").mockReturnValue(false);
  query.mockResolvedValue([deferred]);
  const view = render(<SessionMcpRuntime locale="en" rerunning={false} />);
  await act(async () => { await vi.advanceTimersByTimeAsync(15000); });
  expect(query).toHaveBeenCalledTimes(2);
  hidden.mockReturnValue(true);
  await act(async () => { await vi.advanceTimersByTimeAsync(15000); });
  expect(query).toHaveBeenCalledTimes(2);
  hidden.mockReturnValue(false);
  view.unmount();
  await vi.advanceTimersByTimeAsync(30000);
  expect(query).toHaveBeenCalledTimes(2);
});
