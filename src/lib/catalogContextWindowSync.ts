import type { ModelOption } from "@/lib/grokCatalog";
import { patchSessionUsageContextWindows } from "@/lib/contextUsageSnapshot";

export interface CatalogContextWindowChange {
  id: string;
  contextWindow: number;
}

interface SessionModelRow {
  id: string;
  modelId?: string | null;
}

function positiveWindow(value: number | null | undefined): number | null {
  if (value == null || !Number.isFinite(value) || value <= 0) return null;
  return Math.floor(value);
}

/**
 * Editable Atlas models whose saved context window changed.
 * A first appearance is not a change — only an edit of a model already listed.
 */
export function changedEditableContextWindows(
  previous: readonly ModelOption[],
  next: readonly ModelOption[],
): CatalogContextWindowChange[] {
  const prior = new Map(previous.map((model) => [model.id, model]));
  const changes: CatalogContextWindowChange[] = [];
  for (const model of next) {
    if (!model.editable) continue;
    const before = prior.get(model.id);
    if (!before) continue;
    const from = positiveWindow(before.contextWindow);
    const to = positiveWindow(model.contextWindow);
    if (from == null || to == null || from === to) continue;
    changes.push({ id: model.id, contextWindow: to });
  }
  return changes;
}

/** Sessions whose stored model is `modelId`, plus the open chat when it matches. */
export function sessionIdsForContextWindow(
  sessions: readonly SessionModelRow[],
  modelId: string,
  openSessionId: string | null,
  openModelId: string,
): string[] {
  const ids = sessions
    .filter((session) => session.modelId === modelId)
    .map((session) => session.id);
  if (openSessionId && openModelId === modelId && !ids.includes(openSessionId)) {
    ids.push(openSessionId);
  }
  return ids;
}

interface ContextWindowPin {
  modelId: string;
  tokens: number;
  sessionIds: string[];
}

let contextWindowPin: ContextWindowPin | null = null;

/** Remember a settings edit so a later CLI usage event cannot restore the old size. */
export function pinEditableContextWindow(
  modelId: string,
  tokens: number,
  sessionIds: readonly string[],
): void {
  contextWindowPin = {
    modelId,
    tokens,
    sessionIds: [...sessionIds],
  };
}

export function clearEditableContextWindowPin(): void {
  contextWindowPin = null;
}

/** Pinned size when this session or model was just edited; otherwise null. */
export function pinnedContextWindow(
  modelId: string | null | undefined,
  sessionId: string | null | undefined,
): number | null {
  const pin = contextWindowPin;
  if (!pin) return null;
  if (sessionId && pin.sessionIds.includes(sessionId)) return pin.tokens;
  if (modelId && modelId === pin.modelId) return pin.tokens;
  return null;
}

/**
 * Keep the edited window when the agent still reports the previous size.
 * A matching report keeps the agent's own percentage.
 */
export function alignReportedContextWindow(
  modelId: string | null | undefined,
  sessionId: string | null | undefined,
  contextWindow: number | null | undefined,
  percentage: number | null | undefined,
): {
  contextWindow: number | null | undefined;
  percentage: number | null | undefined;
} {
  const pinned = pinnedContextWindow(modelId, sessionId);
  if (
    pinned == null ||
    contextWindow == null ||
    !Number.isFinite(contextWindow) ||
    Math.floor(contextWindow) === pinned
  ) {
    return { contextWindow, percentage };
  }
  return { contextWindow: pinned, percentage: undefined };
}

/** Patch stored rings and pin the edited size. Returns session ids that use the model. */
export function rememberEditableContextWindow(opts: {
  change: CatalogContextWindowChange;
  sessions: readonly SessionModelRow[];
  openSessionId: string | null;
  openModelId: string;
  storage?: Storage | null;
}): string[] {
  const ids = sessionIdsForContextWindow(
    opts.sessions,
    opts.change.id,
    opts.openSessionId,
    opts.openModelId,
  );
  patchSessionUsageContextWindows(ids, opts.change.contextWindow, opts.storage);
  pinEditableContextWindow(opts.change.id, opts.change.contextWindow, ids);
  return ids;
}
