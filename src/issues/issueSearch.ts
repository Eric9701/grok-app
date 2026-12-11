/** Client-side task search. Keeps the server order (number descending). */

export type IssueSearchHit = {
  key: string;
  number: number;
  title: string;
  description: string;
  status: string;
  priority: string;
  assigneeId?: string | null;
};

export type IssueSearchCriteria = {
  /** Free text over title, key, number, and description. */
  query?: string;
  /** `all` or an issue status. */
  status?: string;
  /** `all` or an issue priority. */
  priority?: string;
  /** `all`, `none` (unassigned), or an assignee id. */
  assigneeId?: string;
};

export function issueSearchActive(criteria: IssueSearchCriteria) {
  return Boolean(
    normalize(criteria.query ?? "") ||
      (criteria.status && criteria.status !== "all") ||
      (criteria.priority && criteria.priority !== "all") ||
      (criteria.assigneeId && criteria.assigneeId !== "all"),
  );
}

/** Stable filter: matching rows stay in their incoming order. */
export function filterIssuesBySearch<T extends IssueSearchHit>(
  issues: T[],
  criteria: IssueSearchCriteria,
) {
  const query = normalize(criteria.query ?? "");
  const tokens = query ? query.split(" ") : [];
  return issues.filter((issue) => {
    if (criteria.status && criteria.status !== "all" && issue.status !== criteria.status) {
      return false;
    }
    if (criteria.priority && criteria.priority !== "all" && issue.priority !== criteria.priority) {
      return false;
    }
    if (criteria.assigneeId && criteria.assigneeId !== "all") {
      const assignee = issue.assigneeId ?? "";
      if (criteria.assigneeId === "none") {
        if (assignee) return false;
      } else if (assignee !== criteria.assigneeId) {
        return false;
      }
    }
    if (tokens.length && !matchesQuery(issue, tokens)) return false;
    return true;
  });
}

function matchesQuery(issue: IssueSearchHit, tokens: string[]) {
  const text = haystack(issue);
  const folded = compactHaystack(issue);
  return tokens.every((token) => text.includes(token) || folded.includes(compact(token)));
}

function haystack(issue: IssueSearchHit) {
  return normalize(`${issue.key} ${issue.number} ${issue.title} ${issue.description}`);
}

function compactHaystack(issue: IssueSearchHit) {
  return compact(`${issue.key} ${issue.number} ${issue.title} ${issue.description}`);
}

function normalize(value: string) {
  return value.trim().toLowerCase().replace(/\s+/g, " ");
}

function compact(value: string) {
  return value.toLowerCase().replace(/[\s\-_【】[\]]/g, "");
}
