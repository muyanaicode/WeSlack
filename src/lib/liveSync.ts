/**
 * Lightweight in-memory cross-view synchronization bus.
 * Isolates subscriber exceptions so one failing view never breaks peers.
 */
export type SyncDomain =
  | "proactive"
  | "tasks"
  | "channels"
  | "memory"
  | "commitments"
  | "materials"
  | "turns";

type SyncListener = (domains: SyncDomain[]) => void;

const listeners = new Set<SyncListener>();

export function emitLiveSync(domains: SyncDomain[]): void {
  const unique = Array.from(new Set(domains));
  if (unique.length === 0) return;

  for (const listener of Array.from(listeners)) {
    try {
      listener(unique);
    } catch (err) {
      console.warn("[liveSync] listener error:", err);
    }
  }
}

export function subscribeLiveSync(listener: SyncListener): () => void {
  listeners.add(listener);
  return () => {
    listeners.delete(listener);
  };
}
