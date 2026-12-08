/** `@` in an issue comment: pick an agent, then assign on submit. */

export type MentionSpan = {
  start: number;
  end: number;
  query: string;
};

export type MentionAgent = {
  id: string;
  name: string;
};

const BOUND = /[\s]/;

export function mentionAtCursor(text: string, cursor: number): MentionSpan | null {
  const pos = Math.max(0, Math.min(cursor, text.length));
  const upto = text.slice(0, pos);
  const at = upto.lastIndexOf("@");
  if (at < 0) return null;
  if (at > 0 && !BOUND.test(upto[at - 1] ?? "")) return null;
  const query = upto.slice(at + 1);
  if (/[\s@]/.test(query)) return null;
  return { start: at, end: pos, query };
}

export function filterAgents<T extends MentionAgent>(agents: T[], query: string): T[] {
  const q = query.trim().toLowerCase();
  return agents.filter((agent) => {
    const name = agent.name.trim();
    if (!name || agent.id === "human") return false;
    if (!q) return true;
    return name.toLowerCase().includes(q) || agent.id.toLowerCase().includes(q);
  });
}

/** Last exact `@name` or `@id`. A longer name wins when both start at the same `@`. */
export function mentionedAgent<T extends MentionAgent>(text: string, agents: T[]): T | null {
  const usable = agents.filter((agent) => agent.id !== "human" && agent.name.trim());
  const byLength = [...usable].sort((a, b) => b.name.trim().length - a.name.trim().length);
  // A holder, not a `let` assigned inside the callback: control-flow analysis
  // collapses that `let` to `never` and then `best.agent` fails to typecheck.
  const best: { index: number; agent: T | null } = { index: -1, agent: null };
  const take = (index: number, agent: T) => {
    if (index > best.index) {
      best.index = index;
      best.agent = agent;
    }
  };
  for (const agent of byLength) {
    const name = agent.name.trim();
    let from = 0;
    const needle = `@${name}`;
    while (from < text.length) {
      const index = text.indexOf(needle, from);
      if (index < 0) break;
      if (bounded(text, index, needle.length)) take(index, agent);
      from = index + 1;
    }
  }
  for (const agent of usable) {
    const needle = `@${agent.id}`;
    let from = 0;
    while (from < text.length) {
      const index = text.indexOf(needle, from);
      if (index < 0) break;
      if (bounded(text, index, needle.length)) take(index, agent);
      from = index + 1;
    }
  }
  return best.agent;
}

export function insertMention(text: string, span: MentionSpan, name: string): { text: string; cursor: number } {
  const insertion = `@${name.trim()} `;
  return {
    text: text.slice(0, span.start) + insertion + text.slice(span.end),
    cursor: span.start + insertion.length,
  };
}

function bounded(text: string, index: number, length: number): boolean {
  if (index > 0 && !BOUND.test(text[index - 1] ?? "")) return false;
  const after = index + length;
  return after === text.length || BOUND.test(text[after] ?? "");
}
