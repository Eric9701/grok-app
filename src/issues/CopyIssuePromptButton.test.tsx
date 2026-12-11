/** @vitest-environment jsdom */
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import "@/test/jsdomStubs";
import { CopyIssuePromptButton } from "./CopyIssuePromptButton";

afterEach(() => {
  cleanup();
});

function stubClipboard(writeText: ReturnType<typeof vi.fn>) {
  Object.defineProperty(navigator, "clipboard", {
    configurable: true,
    value: { writeText },
  });
}

const issue = {
  key: "T-22",
  number: 22,
  title: "复制",
  description: "说明",
};

describe("CopyIssuePromptButton", () => {
  it("writes the prompt and leaves the card click alone", async () => {
    const writeText = vi.fn().mockResolvedValue(undefined);
    stubClipboard(writeText);
    const open = vi.fn();
    render(
      <div onClick={open}>
        <CopyIssuePromptButton
          issue={issue}
          template="拉取Atlas issue 【{key}】"
          label="复制成提示词"
          copiedLabel="已复制"
          failedLabel="没能复制提示词。"
          variant="icon"
        />
      </div>,
    );
    fireEvent.click(screen.getByRole("button", { name: "复制成提示词" }));
    expect(open).not.toHaveBeenCalled();
    expect(writeText).toHaveBeenCalledWith("拉取Atlas issue 【T-22】");
    expect(await screen.findByRole("button", { name: "已复制" })).toBeTruthy();
  });

  it("shows a failure without throwing", async () => {
    stubClipboard(vi.fn().mockRejectedValue(new Error("denied")));
    render(
      <CopyIssuePromptButton
        issue={issue}
        template="拉取Atlas issue 【{key}】"
        label="复制成提示词"
        copiedLabel="已复制"
        failedLabel="没能复制提示词。"
        variant="text"
      />,
    );
    fireEvent.click(screen.getByRole("button", { name: "复制成提示词" }));
    expect(await screen.findByRole("button", { name: "没能复制提示词。" })).toBeTruthy();
  });
});
