/** Who a stored comment actor should show as in the task detail. */

export type CommentActorKind = "user" | "human" | "system" | "agent" | "external";

export type CommentActorRef = {
  id: string;
  name: string;
};

export type CommentRunRef = {
  agentId: string;
  createdAtMs: number;
  startedAtMs?: number | null;
  finishedAtMs?: number | null;
};

const GENERIC = new Set(["user", "human", "system", "external", "agent"]);

/** A comment written as the process exits still belongs to that run. */
const RUN_GRACE_MS = 2 * 60 * 1000;

export function resolveCommentActor(
  actor: string,
  agents: CommentActorRef[],
  options: {
    assigneeId?: string | null;
    runs?: CommentRunRef[];
    commentAtMs: number;
  },
): { kind: CommentActorKind; name?: string } {
  const raw = actor.trim();
  const key = raw.toLowerCase();
  if (key === "user") return { kind: "user" };
  if (key === "human") return { kind: "human" };
  if (key === "system") return { kind: "system" };

  const named = findAgent(agents, raw);
  if (named && !GENERIC.has(key)) {
    return { kind: "agent", name: displayName(named) };
  }

  if (key === "external" || key === "agent" || raw === "") {
    const fromRun = agentOnRun(options.commentAtMs, options.runs ?? [], agents);
    if (fromRun) return { kind: "agent", name: fromRun };
    const assignee = agents.find((agent) => agent.id === (options.assigneeId ?? ""));
    if (assignee) return { kind: "agent", name: displayName(assignee) };
    return { kind: "external" };
  }

  return { kind: "agent", name: raw };
}

function findAgent(agents: CommentActorRef[], raw: string): CommentActorRef | undefined {
  const key = raw.trim().toLowerCase();
  return (
    agents.find((agent) => agent.id === raw) ??
    agents.find((agent) => agent.name.trim().toLowerCase() === key && agent.name.trim() !== "")
  );
}

function displayName(agent: CommentActorRef): string {
  const name = agent.name.trim();
  return name || agent.id;
}

function agentOnRun(at: number, runs: CommentRunRef[], agents: CommentActorRef[]): string | null {
  const ranked = runs
    .map((run) => ({ run, start: run.startedAtMs ?? run.createdAtMs }))
    .filter((item) => item.start <= at)
    .sort((a, b) => b.start - a.start);
  const hit = ranked.find((item) => {
    const end = item.run.finishedAtMs;
    return end == null || at <= end + RUN_GRACE_MS;
  });
  if (!hit) return null;
  const agent = agents.find((item) => item.id === hit.run.agentId);
  return agent ? displayName(agent) : null;
}
