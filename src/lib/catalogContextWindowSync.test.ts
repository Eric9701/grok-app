import { describe, expect, it, afterEach } from "vitest";
import {
  alignReportedContextWindow,
  changedEditableContextWindows,
  clearEditableContextWindowPin,
  pinEditableContextWindow,
  rememberEditableContextWindow,
  sessionIdsForContextWindow,
} from "./catalogContextWindowSync";
import {
  loadSessionUsageSnapshot,
  saveSessionUsageSnapshot,
} from "./contextUsageSnapshot";
import type { ModelOption } from "./grokCatalog";

function storage(): Storage {
  const store = new Map<string, string>();
  return {
    get length() {
      return store.size;
    },
    clear: () => store.clear(),
    getItem: (key: string) => store.get(key) ?? null,
    key: (index: number) => Array.from(store.keys())[index] ?? null,
    removeItem: (key: string) => {
      store.delete(key);
    },
    setItem: (key: string, value: string) => {
      store.set(key, value);
    },
  } as Storage;
}

const kimi = (contextWindow: number): ModelOption => ({
  id: "self-kimi-2",
  label: "self-kimi-2",
  editable: true,
  contextWindow,
});

describe("changedEditableContextWindows", () => {
  afterEach(() => {
    clearEditableContextWindowPin();
  });

  it("reports an edited atlas model and ignores official windows", () => {
    const previous = [
      kimi(200_000),
      { id: "grok-4.7", label: "Grok 4.7", contextWindow: 256_000 },
    ];
    const next = [
      kimi(2_000_000),
      { id: "grok-4.7", label: "Grok 4.7", contextWindow: 500_000 },
    ];
    expect(changedEditableContextWindows(previous, next)).toEqual([
      { id: "self-kimi-2", contextWindow: 2_000_000 },
    ]);
  });

  it("ignores a model that was not already listed", () => {
    expect(changedEditableContextWindows([], [kimi(2_000_000)])).toEqual([]);
  });

  it("pins the open session and rewrites its saved ring", () => {
    const st = storage();
    saveSessionUsageSnapshot(
      "sess-1",
      {
        totalTokens: 1000,
        inputTokens: null,
        outputTokens: null,
        systemTokens: null,
        toolsTokens: null,
        historyTokens: null,
        cachedReadTokens: null,
        costUsdTicks: null,
        contextWindow: 200_000,
        percentage: 12,
        source: "usage",
      },
      st,
    );
    const ids = rememberEditableContextWindow({
      change: { id: "self-kimi-2", contextWindow: 2_000_000 },
      sessions: [{ id: "sess-1", modelId: "self-kimi-2" }],
      openSessionId: "sess-1",
      openModelId: "self-kimi-2",
      storage: st,
    });
    expect(ids).toEqual(["sess-1"]);
    const snap = loadSessionUsageSnapshot("sess-1", st);
    expect(snap?.contextWindow).toBe(2_000_000);
    expect(snap?.percentage).toBeNull();
    expect(
      alignReportedContextWindow("self-kimi-2", "sess-1", 200_000, 12),
    ).toEqual({ contextWindow: 2_000_000, percentage: undefined });
    expect(
      alignReportedContextWindow("self-kimi-2", "sess-1", 2_000_000, 1),
    ).toEqual({ contextWindow: 2_000_000, percentage: 1 });
  });

  it("includes the open chat when its row has no model yet", () => {
    expect(
      sessionIdsForContextWindow(
        [{ id: "other", modelId: "grok-4.7" }],
        "self-kimi-2",
        "draft-live",
        "self-kimi-2",
      ),
    ).toEqual(["draft-live"]);
  });

  it("pins the edited model for a later usage event", () => {
    pinEditableContextWindow("self-kimi-2", 2_000_000, ["sess-1"]);
    expect(alignReportedContextWindow("other", "sess-9", 200_000, 4)).toEqual({
      contextWindow: 200_000,
      percentage: 4,
    });
  });
});
