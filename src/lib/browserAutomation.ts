import { messages, type MessageKey } from "@/i18n";
import type { BrowserAutomationEvent, BrowserGrantMode } from "./api/browserAutomation";
import type { BrowserSitePolicy } from "./api/settings";

// Persist only a policy ceiling. A future chat always needs its own grant.
export function rememberBrowserSite(
  policy: BrowserSitePolicy | undefined,
  pattern: string,
  mode: BrowserGrantMode,
): BrowserSitePolicy {
  if (policy?.scope !== "all" || policy.sites.some((rule) => rule.pattern === pattern)) {
    throw new Error("ORIGIN_DENIED");
  }
  // Full trust can only be granted by the user for a live chat/tab binding.
  const access = mode === "read" ? "read" : "interact";
  return { ...policy, sites: [...policy.sites, { pattern, access }] };
}

export type AutomationEventDecision = {
  accept: boolean;
  gap: boolean;
  nextSeq: number;
};

/** Drop stale generations and already-seen sequence numbers. */
export function reduceAutomationEvent(
  lastSeq: number,
  generation: number,
  event: Pick<BrowserAutomationEvent, "generation" | "seq">,
): AutomationEventDecision {
  if (event.generation !== generation) {
    return { accept: false, gap: false, nextSeq: lastSeq };
  }
  if (event.seq <= lastSeq) {
    return { accept: false, gap: false, nextSeq: lastSeq };
  }
  return {
    accept: true,
    gap: lastSeq > 0 && event.seq > lastSeq + 1,
    nextSeq: event.seq,
  };
}

export function browserErrorKey(code: string | null | undefined): MessageKey {
  // IPC failures can be arbitrary native text rather than a browser error code.
  const key = `side.browser.automation.err.${code?.trim() ?? ""}`;
  return Object.prototype.hasOwnProperty.call(messages.en, key)
    ? key as MessageKey
    : "side.browser.automation.err.BRIDGE_UNAVAILABLE";
}
