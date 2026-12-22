import { expect, it, vi } from "vitest";
import { addToolArguments, clearToolArguments, toolArgumentBytes, toolArgumentStart } from "./toolArgumentProgress";

it("keeps tool generation separate across sessions and clears stale counters", () => {
  vi.useFakeTimers();
  try {
    addToolArguments("one", 4);
    const start = toolArgumentStart("one");
    vi.advanceTimersByTime(1000);
    addToolArguments("one", 12);
    addToolArguments("one", -7);
    addToolArguments("two", 8);
    expect(toolArgumentStart("one")).toBe(start);
    expect(toolArgumentBytes("one")).toBe(16);
    clearToolArguments("one");
    expect(toolArgumentBytes("one")).toBe(0);
    expect(toolArgumentBytes("two")).toBe(8);
    vi.advanceTimersByTime(15_000);
    expect(toolArgumentStart("two")).toBeNull();
  } finally {
    vi.useRealTimers();
  }
});
