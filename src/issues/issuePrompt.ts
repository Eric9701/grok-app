/**
 * Prompt copied from a task card.
 *
 * Default text is only the key. To also include the title or description,
 * put `{title}` or `{description}` in `issueBoard.copyPrompt.template`.
 * `{number}` is the numeric id without the T- prefix.
 */
export const ISSUE_PROMPT_TEMPLATE = "拉取Atlas issue 【{key}】";

const PLACEHOLDERS = ["key", "title", "description", "number"] as const;

export function formatIssuePrompt(
  issue: { key: string; title?: string; description?: string; number?: number },
  template = ISSUE_PROMPT_TEMPLATE,
) {
  const fields: Record<(typeof PLACEHOLDERS)[number], string> = {
    key: issue.key,
    title: issue.title ?? "",
    description: issue.description ?? "",
    number: issue.number == null ? "" : String(issue.number),
  };
  return template.replace(/\{(key|title|description|number)\}/g, (token, name: string) => {
    if (name === "key" || name === "title" || name === "description" || name === "number") {
      return fields[name];
    }
    return token;
  });
}

export async function writeIssuePrompt(text: string) {
  try {
    if (!text || !navigator.clipboard?.writeText) return false;
    await navigator.clipboard.writeText(text);
    return true;
  } catch {
    return false;
  }
}
