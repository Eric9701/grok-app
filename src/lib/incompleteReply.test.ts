import { describe, expect, it } from "vitest";
import type { ChatMessage } from "./session";
import { resolveIncompleteAssistantCut } from "./incompleteReply";

function row(partial: ChatMessage): ChatMessage {
  return partial;
}

describe("resolveIncompleteAssistantCut", () => {
  it("marks the assistant before a stop chip, skipping tool steps", () => {
    const messages = [
      row({ id: "u", role: "user", content: "问题" }),
      row({ id: "a", role: "assistant", content: "先查证：" }),
      row({
        id: "t",
        role: "tool",
        marker: "tool_step",
        content: "tool_step|completed|grep",
      }),
      row({
        id: "c",
        role: "tool",
        marker: "context_compact",
        content: "context_compact|auto|tokens:1->1",
      }),
      row({
        id: "e",
        role: "tool",
        marker: "turn_cancelled",
        content: "turn_cancelled|user_stop",
      }),
    ];
    expect(resolveIncompleteAssistantCut(messages, 1)).toBe("stopped");
  });

  it("marks a host_exit chip and a local turn_end stop the same way", () => {
    const hostExit = [
      row({ id: "a", role: "assistant", content: "进度" }),
      row({
        id: "e",
        role: "tool",
        marker: "turn_cancelled",
        content: "turn_cancelled|host_exit",
      }),
    ];
    const localStop = [
      row({ id: "a", role: "assistant", content: "进度", streaming: false }),
      row({
        id: "e",
        role: "tool",
        marker: "turn_end",
        content: "turn_end|user_stop",
      }),
    ];
    expect(resolveIncompleteAssistantCut(hostExit, 0)).toBe("stopped");
    expect(resolveIncompleteAssistantCut(localStop, 0)).toBe("stopped");
  });

  it("marks the assistant frozen by a mid-turn steer", () => {
    const messages = [
      row({ id: "a", role: "assistant", content: "先定位：" }),
      row({
        id: "s",
        role: "user",
        marker: "interjection",
        content: "你先停一下",
      }),
      row({ id: "a2", role: "assistant", content: "直接回答。" }),
    ];
    expect(resolveIncompleteAssistantCut(messages, 0)).toBe("interjected");
    expect(resolveIncompleteAssistantCut(messages, 2)).toBeNull();
  });

  it("does not treat auto-wake or the next user prompt as a cut", () => {
    const wake = [
      row({ id: "a", role: "assistant", content: "完整结论。" }),
      row({ id: "w", role: "user", marker: "auto_wake", content: "继续" }),
    ];
    const nextPrompt = [
      row({ id: "a", role: "assistant", content: "完整结论。" }),
      row({ id: "u", role: "user", content: "下一个问题" }),
    ];
    expect(resolveIncompleteAssistantCut(wake, 0)).toBeNull();
    expect(resolveIncompleteAssistantCut(nextPrompt, 0)).toBeNull();
  });

  it("ignores a still-streaming or errored assistant", () => {
    const streaming = [
      row({ id: "a", role: "assistant", content: "进度", streaming: true }),
      row({
        id: "e",
        role: "tool",
        marker: "turn_cancelled",
        content: "turn_cancelled|user_stop",
      }),
    ];
    const errored = [
      row({ id: "a", role: "assistant", content: "失败", isError: true }),
      row({
        id: "e",
        role: "tool",
        marker: "turn_cancelled",
        content: "turn_cancelled|error",
      }),
    ];
    expect(resolveIncompleteAssistantCut(streaming, 0)).toBeNull();
    expect(resolveIncompleteAssistantCut(errored, 0)).toBeNull();
  });

  it("leaves an in-flight bubble with no following boundary unmarked", () => {
    const messages = [
      row({ id: "a", role: "assistant", content: "重启 PG 恢复数据库。" }),
      row({
        id: "t",
        role: "tool",
        marker: "tool_step",
        content: "tool_step|completed|shell",
      }),
    ];
    expect(resolveIncompleteAssistantCut(messages, 0)).toBeNull();
  });
});
