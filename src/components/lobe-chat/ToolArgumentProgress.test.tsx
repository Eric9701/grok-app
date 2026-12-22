// @vitest-environment jsdom
import { act, cleanup, render } from "@testing-library/react";
import { expect, it, vi } from "vitest";
import { addToolArguments, clearToolArguments } from "@/lib/toolArgumentProgress";
import { ToolArgumentProgress } from "./ToolArgumentProgress";

it("renders progress only for the matching live session and hides it at dispatch", () => {
  vi.useFakeTimers();
  try {
    const { container } = render(<ToolArgumentProgress id="a" locale="zh" />);
    act(() => addToolArguments("b", 500));
    act(() => vi.advanceTimersByTime(1500));
    expect(container.textContent).toBe("");
    act(() => addToolArguments("a", 10));
    expect(container.textContent).toBe("");
    act(() => vi.advanceTimersByTime(1000));
    expect(container.textContent).toContain("正在生成工具参数 · 10 字节");
    act(() => addToolArguments("a", 42));
    act(() => vi.advanceTimersByTime(1000));
    expect(container.textContent).toContain("52 字节");
    act(() => clearToolArguments("a"));
    expect(container.textContent).toBe("");
  } finally {
    cleanup();
    clearToolArguments("a");
    clearToolArguments("b");
    vi.useRealTimers();
  }
});
