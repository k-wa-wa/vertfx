import { useRef, useSyncExternalStore } from "react";
import type { Status } from "./api";

/**
 * 10Hz で届く計測値（status）を React のルート state から切り離して配信するストア。
 * 必要な要素だけが useStatusSelector で自分の描画に効く値が変わったときだけ再描画する。
 */
export interface StatusStore {
  get: () => Status | null;
  set: (next: Status | null) => void;
  subscribe: (listener: () => void) => () => void;
}

export function createStatusStore(initial: Status | null = null): StatusStore {
  let current = initial;
  const listeners = new Set<() => void>();
  return {
    get: () => current,
    set: (next) => {
      current = next;
      for (const listener of listeners) listener();
    },
    subscribe: (listener) => {
      listeners.add(listener);
      return () => {
        listeners.delete(listener);
      };
    },
  };
}

const NOOP_SUBSCRIBE = () => () => {};

/**
 * store（またはテスト・Storybook 用の fallback status）から必要な値だけを取り出し、
 * isEqual が真の間は再描画を起こさない。
 */
export function useStatusSelector<T>(
  store: StatusStore | undefined,
  fallback: Status | null,
  select: (status: Status | null) => T,
  isEqual: (a: T, b: T) => boolean = Object.is,
): T {
  const cacheRef = useRef<{ has: boolean; value: T }>({
    has: false,
    value: undefined as unknown as T,
  });

  const subscribe = store ? store.subscribe : NOOP_SUBSCRIBE;
  const getSnapshot = () => {
    const next = select(store ? store.get() : fallback);
    if (cacheRef.current.has && isEqual(cacheRef.current.value, next)) {
      return cacheRef.current.value;
    }
    cacheRef.current = { has: true, value: next };
    return next;
  };

  return useSyncExternalStore(subscribe, getSnapshot, getSnapshot);
}
