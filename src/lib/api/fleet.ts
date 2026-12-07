/** Fleet leader: queue, roster, and listen control. */

import { invoke } from "./host";

export type FleetMachine = {
  agentId: string;
  online: boolean;
  local: boolean;
  /** Last peer address seen for a remote worker. Empty for this machine. */
  address?: string;
};

export type FleetStatus = {
  enabled: boolean;
  savedBind: string;
  listening: boolean;
  listenError?: string | null;
  tokenLast4: string;
  machines: FleetMachine[];
};

export type FleetTask = {
  id: string;
  agentId: string;
  cwd: string;
  preview: string;
  status: string;
  error?: string | null;
  failureReason?: string | null;
  createdAtMs: number;
  finishedAtMs?: number | null;
  sessionId: string;
  retryOf?: string | null;
  unreachable: boolean;
  model?: string;
};

export type FleetStep = {
  kind: string;
  text: string;
  toolCallId?: string | null;
  toolName?: string | null;
  title?: string | null;
  status?: string | null;
};

export type FleetTrace = {
  id: string;
  agentId: string;
  cwd: string;
  prompt: string;
  status: string;
  error?: string | null;
  failureReason?: string | null;
  sessionId: string;
  unreachable: boolean;
  model?: string;
  steps: FleetStep[];
};

export type FleetModel = {
  id: string;
  name: string;
};

export type FleetModels = {
  models: FleetModel[];
  currentModelId: string;
};

export type FleetListenApply = {
  listening: boolean;
  bind: string;
  error?: string | null;
  connectionCli?: string | null;
};

export function fleetStatus() {
  return invoke<FleetStatus>("fleet_status");
}

export function fleetTasks() {
  return invoke<FleetTask[]>("fleet_tasks");
}

export function fleetTaskTrace(id: string) {
  return invoke<FleetTrace>("fleet_task_trace", { id });
}

export function fleetDispatch(
  agentId: string,
  cwd: string,
  prompt: string,
  model: string,
) {
  return invoke<FleetTask>("fleet_dispatch", { agentId, cwd, prompt, model });
}

export function fleetModels() {
  return invoke<FleetModels>("fleet_models");
}

export function fleetCancel(id: string) {
  return invoke<void>("fleet_cancel", { id });
}

export type FleetConversation = {
  id: string;
  agentId: string;
  cwd: string;
  model: string;
  remoteSessionId: string;
  sessionStale: boolean;
  title: string;
  status: string;
  createdAtMs: number;
  updatedAtMs: number;
};

export type FleetTranscriptEntry = {
  turnId: string;
  role: string;
  text?: string;
  step?: FleetStep | null;
  failureReason?: string | null;
};

export type FleetConversationTrace = {
  id: string;
  agentId: string;
  cwd: string;
  model: string;
  remoteSessionId: string;
  sessionStale: boolean;
  title: string;
  status: string;
  online: boolean;
  waiting: boolean;
  entries: FleetTranscriptEntry[];
  liveSteps: FleetStep[];
};

export function fleetConversations() {
  return invoke<FleetConversation[]>("fleet_conversations");
}

export function fleetConversationOpen(agentId: string, cwd?: string) {
  return invoke<FleetConversation>("fleet_conversation_open", {
    agentId,
    cwd: cwd ?? null,
  });
}

export function fleetConversationCreate(agentId: string, cwd: string) {
  return invoke<FleetConversation>("fleet_conversation_create", { agentId, cwd });
}

export function fleetConversationSend(id: string, prompt: string, model: string) {
  return invoke<FleetConversation>("fleet_conversation_send", { id, prompt, model });
}

export function fleetConversationTrace(id: string) {
  return invoke<FleetConversationTrace>("fleet_conversation_trace", { id });
}

export function fleetMachineRemove(agentId: string) {
  return invoke<void>("fleet_machine_remove", { agentId });
}

export function fleetWorkerModels(agentId: string) {
  return invoke<FleetModels>("fleet_worker_models", { agentId });
}

export function fleetListenApply(
  enabled: boolean,
  bind: string,
  token: string,
  sampleAgentId?: string,
) {
  return invoke<FleetListenApply>("fleet_listen_apply", {
    enabled,
    bind,
    token,
    sampleAgentId: sampleAgentId ?? null,
  });
}
