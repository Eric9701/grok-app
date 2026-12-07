/** @vitest-environment jsdom */
import { cleanup, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import "@/test/jsdomStubs";
import { createT } from "@/i18n";
import { RunLog } from "./RunLog";

afterEach(() => {
  cleanup();
});

const tr = createT("zh");

describe("RunLog", () => {
  it("shows an empty hint before the agent writes anything", () => {
    render(<RunLog steps={[]} tr={(key) => tr(key)} />);
    expect(screen.getByText(tr("issueBoard.logEmpty"))).toBeTruthy();
  });

  it("shows thought, tool, and reply text from a cursor run", () => {
    render(
      <RunLog
        tr={(key) => tr(key)}
        steps={[
          { kind: "status", text: "cursor · grok-4.7" },
          { kind: "thought", text: "先看目录" },
          {
            kind: "tool",
            text: "ok",
            title: "Shell",
            status: "completed",
          },
          { kind: "message", text: "审核通过" },
          { kind: "stderr", text: "cwd_untrusted" },
        ]}
      />,
    );
    expect(screen.getByText("先看目录")).toBeTruthy();
    expect(screen.getByText("审核通过")).toBeTruthy();
    expect(screen.getByText("ok")).toBeTruthy();
    expect(screen.getByText(/Shell/)).toBeTruthy();
    expect(screen.getByText(tr("issueBoard.reason.cwd_untrusted"))).toBeTruthy();
    expect(screen.getByText("cursor · grok-4.7")).toBeTruthy();
  });
});
