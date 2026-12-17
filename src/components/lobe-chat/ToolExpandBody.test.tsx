/**
 * @vitest-environment jsdom
 */
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import * as api from "@/lib/api/session";
import { sessionTranscriptStore } from "@/lib/sessionTranscriptStore";
import { compactToolOutputForMemory } from "@/lib/toolOutputMemory";
import { toolExpandBody } from "@/lib/toolDisplay";
import { ToolExpandBody } from "./ToolExpandBody";

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
  sessionTranscriptStore.resetForTests();
});

describe("ToolExpandBody copy", () => {
  beforeEach(() => {
    Object.assign(navigator, {
      clipboard: { writeText: vi.fn().mockResolvedValue(undefined) },
    });
  });

  it("shows a bash command without stdout and copies it", async () => {
    const body = toolExpandBody(
      {
        toolKind: "run_terminal_command",
        input: "pwd",
      },
      false,
    );
    const { container } = render(
      <ToolExpandBody body={body} locale="en" />,
    );
    expect(screen.getByText("pwd")).toBeTruthy();
    expect(screen.queryByTestId("tool-output")).toBeNull();
    expect(
      container.firstElementChild?.classList.contains("chat-block-enter"),
    ).toBe(true);
    // One node keeps a single animation: detail entrance never stacks on top
    // of block entrance.
    expect(
      container.firstElementChild?.classList.contains("chat-detail-enter"),
    ).toBe(false);
    fireEvent.click(screen.getByTestId("tool-copy-command"));
    await waitFor(() => {
      expect(navigator.clipboard.writeText).toHaveBeenCalledWith("pwd");
    });
  });

  it("keeps large single lines out of the DOM until expanded", () => {
    const output = "x".repeat(20000);
    render(<ToolExpandBody body={toolExpandBody({ output }, false)} />);
    const pre = screen.getByTestId("tool-output");
    expect(pre.textContent!.length).toBeLessThan(8100);
    fireEvent.click(screen.getByRole("button", { expanded: false }));
    expect(pre.textContent).toBe(output);
    fireEvent.click(screen.getByRole("button", { expanded: true }));
    expect(pre.textContent).not.toBe(output);
  });

  it("recovers the middle of compacted tool output on demand", async () => {
    sessionTranscriptStore.setViewingSessionId("chat");
    sessionTranscriptStore.setMessages([]);
    const output = "x".repeat(9000) + "missing middle" + "y".repeat(9000);
    const body = toolExpandBody({ output: compactToolOutputForMemory(output) }, false);
    const fetch = vi.spyOn(api, "sessionMessagePage").mockResolvedValue({
      rows: [{ id: "tool-abc", role: "tool", createdAt: "", content: "tool_step|completed|shell|stdout\n\u0001output\n" + output }],
      before: null, after: null,
    });
    render(<ToolExpandBody toolCallId="abc" body={body} />);
    expect(fetch).not.toHaveBeenCalled();
    expect(screen.getByTestId("tool-output").textContent).not.toContain("missing middle");
    fireEvent.click(screen.getByRole("button", { expanded: false }));
    await waitFor(() => expect(screen.getByTestId("tool-output").textContent).toBe(output));
    expect(fetch).toHaveBeenCalledWith("chat", { around: "tool-abc" });
  });

  it("copies full stdout, not the elided view", async () => {
    const long = Array.from({ length: 1000 }, (_, i) => `line ${i}`).join("\n");
    const body = toolExpandBody(
      {
        toolKind: "run_terminal_command",
        input: "seq 1000",
        output: long,
      },
      false,
    );
    expect(body.outputBody).toMatch(/more lines/);
    expect(body.outputFull).not.toMatch(/more lines/);
    render(<ToolExpandBody body={body} locale="en" />);
    fireEvent.click(screen.getByTestId("tool-copy-output"));
    await waitFor(() => {
      expect(navigator.clipboard.writeText).toHaveBeenCalledWith(body.outputFull);
    });
  });
});
