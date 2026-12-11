import { describe, expect, it } from "vitest";
import { zhIssueBoard } from "@/i18n/messages/zh/issueBoard";
import { formatIssuePrompt, ISSUE_PROMPT_TEMPLATE } from "./issuePrompt";

describe("issue prompt", () => {
  it("copies the key in the default template", () => {
    expect(ISSUE_PROMPT_TEMPLATE).toBe("拉取Atlas issue 【{key}】");
    expect(
      formatIssuePrompt({
        key: "T-22",
        number: 22,
        title: "忽略标题",
        description: "忽略说明",
      }),
    ).toBe("拉取Atlas issue 【T-22】");
    expect(zhIssueBoard["issueBoard.copyPrompt.template"]).toBe(ISSUE_PROMPT_TEMPLATE);
  });

  it("fills optional placeholders without expanding values twice", () => {
    const text = formatIssuePrompt(
      {
        key: "T-22",
        number: 22,
        title: "标题里有 {key}",
        description: "说明",
      },
      "【{key}】 {number} {title} {description}",
    );
    expect(text).toBe("【T-22】 22 标题里有 {key} 说明");
  });
});
