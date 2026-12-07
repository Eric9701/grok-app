/** @vitest-environment jsdom */
import { describe, expect, it } from "vitest";
import { createT } from "@/i18n";
import {
  consumePendingIssueFocus,
  requestOpenIssue,
  runNoticeMessageKey,
} from "./runNotice";

describe("runNoticeMessageKey", () => {
  it("names the outcome and keeps an unknown end as finished", () => {
    expect(runNoticeMessageKey("completed")).toBe(
      "issueBoard.runNotice.completed",
    );
    expect(runNoticeMessageKey("failed")).toBe("issueBoard.runNotice.failed");
    expect(runNoticeMessageKey("cancelled")).toBe(
      "issueBoard.runNotice.cancelled",
    );
    expect(runNoticeMessageKey("other")).toBe("issueBoard.runNotice.completed");
  });

  it("fills the key and title in Chinese", () => {
    const tr = createT("zh");
    expect(
      tr(runNoticeMessageKey("completed"), { key: "T-5", title: "修好登录" }),
    ).toBe("T-5 运行结束：修好登录");
    expect(
      tr(runNoticeMessageKey("failed"), { key: "T-5", title: "修好登录" }),
    ).toBe("T-5 运行失败：修好登录");
  });
});

describe("requestOpenIssue", () => {
  it("remembers the task until the board reads it", () => {
    window.location.hash = "#/workbench";
    requestOpenIssue("abc");
    expect(window.location.hash).toBe("#/issues");
    expect(consumePendingIssueFocus()).toBe("abc");
    expect(consumePendingIssueFocus()).toBeNull();
  });
});
