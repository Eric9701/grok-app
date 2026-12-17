import { invoke, listen } from "./host";

export type BrowserGrantMode = "read" | "interact" | "trusted" | "trustedPopups" | "trustedWindows" | "trustedAll";

export type BrowserAutomationMode =
  | "manual"
  | "readOnly"
  | "interactive"
  | "trusted"
  | "paused"
  | "confirming";

export type BrowserReadiness = {
  enabled: boolean;
  platformOk: boolean;
  nodeOk: boolean;
  reasonKey: string;
};

export type BrowserApproval = {
  approvalId: string;
  enterText?: string;
  terminal?: boolean;
  viewId: string;
  generation: number;
  origin: string;
  role: string;
  name: string;
};

export type BrowserAutomationState = {
  eligibleOrigin?: string | null;
  canRememberSite: boolean;
  enabled: boolean;
  platformOk: boolean;
  mode: BrowserAutomationMode;
  bound: boolean;
  viewId?: string | null;
  generation: number;
  seq: number;
  sessionTitle?: string | null;
  origin?: string | null;
  expiresAtMs?: number | null;
  canPause: boolean;
  canResume: boolean;
  canTakeover: boolean;
  canGrantRead: boolean;
  canGrantInteract: boolean;
  approval?: BrowserApproval | null;
};

export type BrowserAttachResult = {
  ignored: boolean;
  viewId: string;
  generation: number;
  clientSeq: number;
};

export type BrowserAutomationEvent = {
  viewId: string;
  generation: number;
  seq: number;
  actionId?: string | null;
  phase: string;
  summaryKey: string;
  elapsedMs: number;
  errorCode?: string | null;
};

export type BrowserWindowRow = {
  tabId: string;
  windowId: string;
  generation: number;
  origin: string | null;
  mode: BrowserAutomationMode;
  active: boolean;
};

export function browserAutomationWindows(root: string, tabId?: string, op?: "focus" | "close" | "revoke") {
  return invoke<BrowserWindowRow[]>("browser_automation_windows", {root, tabId, op});
}

export function browserAutomationReadiness() {
  return invoke<BrowserReadiness>("browser_automation_readiness");
}

export function browserAutomationAttach(tabId: string, clientSeq: number) {
  return invoke<BrowserAttachResult>("browser_automation_attach", { tabId, clientSeq });
}

export function browserAutomationDetach(viewId: string, generation: number) {
  return invoke<void>("browser_automation_detach", { viewId, generation });
}

export function browserAutomationVisibility(viewId: string, generation: number, visible: boolean) {
  return invoke<BrowserAutomationState>("browser_automation_visibility", {
    viewId,
    generation,
    visible,
  });
}

export function browserAutomationState(tabId: string) {
  return invoke<BrowserAutomationState>("browser_automation_state", { tabId });
}

export function browserAutomationGrant(opts: {
  tabId: string;
  sessionId: string;
  mode: BrowserGrantMode | "inheritPopup";
  expectedOrigin: string;
}) {
  return invoke<unknown>("browser_automation_grant", opts);
}

export function browserAutomationControl(
  viewId: string,
  generation: number,
  op: "pause" | "resumeReadOnly" | "takeover" | "revoke",
) {
  return invoke<BrowserAutomationState>("browser_automation_control", { viewId, generation, op });
}

export function browserAutomationDecide(approvalId: string, allow: boolean) {
  return invoke<void>("browser_automation_decide", { approvalId, allow });
}

export function listenBrowserAutomation(handler: (event: BrowserAutomationEvent) => void) {
  return listen<BrowserAutomationEvent>("browser-automation:event", handler);
}
