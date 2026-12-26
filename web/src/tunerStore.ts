import type { TunerReading } from "./api";

/** 25Hz で届くチューナー計測値を AppContent の再描画なしで購読するためのストア */
export interface TunerStore {
  subscribe: (listener: () => void) => () => void;
  getSnapshot: () => TunerReading | null;
  set: (reading: TunerReading | null) => void;
}

export function createTunerStore(initial: TunerReading | null = null): TunerStore {
  let value: TunerReading | null = initial;
  const listeners = new Set<() => void>();
  return {
    subscribe(listener) {
      listeners.add(listener);
      return () => {
        listeners.delete(listener);
      };
    },
    getSnapshot() {
      return value;
    },
    set(next) {
      value = next;
      for (const listener of listeners) listener();
    },
  };
}
