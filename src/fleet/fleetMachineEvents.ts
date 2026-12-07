type RemovedListener = (agentId: string) => void;

const listeners = new Set<RemovedListener>();

export function subscribeFleetMachineRemoved(listener: RemovedListener) {
  listeners.add(listener);
  return () => {
    listeners.delete(listener);
  };
}

export function noteFleetMachineRemoved(agentId: string) {
  for (const listener of listeners) listener(agentId);
}
