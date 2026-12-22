// Keep only transient counters per session. Never add argument fragments to the journal.
type Progress = { bytes: number; started: number; expires: ReturnType<typeof setTimeout> };
const active = new Map<string, Progress>();
const listeners = new Set<() => void>();

function notify() {
  for (const listener of listeners) listener();
}

export function clearToolArguments(id?: string | null) {
  if (!id) return;
  const entry = active.get(id);
  if (!entry) return;
  clearTimeout(entry.expires);
  active.delete(id);
  notify();
}

export function addToolArguments(id: string, bytes: number) {
  if (!id || !Number.isSafeInteger(bytes) || bytes <= 0) return;
  const prev = active.get(id);
  if (prev) clearTimeout(prev.expires);
  active.set(id, {
    bytes: (prev?.bytes ?? 0) + bytes,
    started: prev?.started ?? Date.now(),
    expires: setTimeout(() => clearToolArguments(id), 15_000),
  });
  if (!prev) notify();
}

export function subscribeToolArguments(listener: () => void) {
  listeners.add(listener);
  return () => { listeners.delete(listener); };
}

export function toolArgumentBytes(id: string) {
  return active.get(id)?.bytes ?? 0;
}

export function toolArgumentStart(id: string) {
  return active.get(id)?.started ?? null;
}
