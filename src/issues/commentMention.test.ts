import { describe, expect, it } from "vitest";
import { filterAgents, insertMention, mentionAtCursor, mentionedAgent } from "./commentMention";

const agents = [
  { id: "a1", name: "Atlas" },
  { id: "a2", name: "Atlas Review" },
  { id: "human", name: "人" },
  { id: "c1", name: "Cursor" },
];

describe("comment mentions", () => {
  it("opens a query only for an @ at a token boundary", () => {
    expect(mentionAtCursor("看一下 @Cur", 8)).toEqual({ start: 4, end: 8, query: "Cur" });
    expect(mentionAtCursor("邮件a@b", 5)).toBeNull();
    expect(mentionAtCursor("已写 @Atlas 完", "已写 @Atlas 完".length)).toBeNull();
  });

  it("filters agents and skips the person row", () => {
    expect(filterAgents(agents, "at").map((agent) => agent.id)).toEqual(["a1", "a2"]);
    expect(filterAgents(agents, "").some((agent) => agent.id === "human")).toBe(false);
  });

  it("assigns the later mention, preferring the longer name", () => {
    expect(mentionedAgent("先 @Atlas 再 @Cursor", agents)?.id).toBe("c1");
    expect(mentionedAgent("@Atlas Review 看一下", agents)?.id).toBe("a2");
    expect(mentionedAgent("@a1 请看", agents)?.id).toBe("a1");
    expect(mentionedAgent("没有提及", agents)).toBeNull();
  });

  it("replaces the open @ with the agent name", () => {
    const span = mentionAtCursor("@Cur", 4);
    expect(span && insertMention("@Cur", span, "Cursor")).toEqual({
      text: "@Cursor ",
      cursor: 8,
    });
  });
});
