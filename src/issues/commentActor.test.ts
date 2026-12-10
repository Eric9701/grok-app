import { describe, expect, it } from "vitest";
import { resolveCommentActor, type CommentActorRef, type CommentRunRef } from "./commentActor";

const reviewer: CommentActorRef = { id: "agent-review", name: "审核员" };
const coder: CommentActorRef = { id: "agent-code", name: "开发" };

function run(agentId: string, start: number, end: number | null): CommentRunRef {
  return { agentId, createdAtMs: start, startedAtMs: start, finishedAtMs: end };
}

describe("resolveCommentActor", () => {
  it("keeps a person and the system as their own roles", () => {
    expect(resolveCommentActor("user", [reviewer], { commentAtMs: 10 }).kind).toBe("user");
    expect(resolveCommentActor("system", [reviewer], { commentAtMs: 10 }).kind).toBe("system");
    expect(resolveCommentActor("human", [reviewer], { commentAtMs: 10 }).kind).toBe("human");
  });

  it("shows an agent id as that agent's name", () => {
    expect(resolveCommentActor("agent-review", [reviewer], { commentAtMs: 10 })).toEqual({
      kind: "agent",
      name: "审核员",
    });
  });

  it("attributes external to the run that was active, not a later assignee", () => {
    const runs = [run("agent-review", 100, 200), run("agent-code", 500, 600)];
    expect(
      resolveCommentActor("external", [reviewer, coder], {
        assigneeId: "agent-code",
        runs,
        commentAtMs: 150,
      }),
    ).toEqual({ kind: "agent", name: "审核员" });
  });

  it("uses the assignee when the comment is not inside a run", () => {
    expect(
      resolveCommentActor("external", [reviewer, coder], {
        assigneeId: "agent-review",
        runs: [run("agent-code", 100, 120)],
        commentAtMs: 200_000,
      }),
    ).toEqual({ kind: "agent", name: "审核员" });
  });

  it("keeps a generic external label when no agent can be named", () => {
    expect(resolveCommentActor("external", [], { commentAtMs: 10 })).toEqual({ kind: "external" });
  });
});
