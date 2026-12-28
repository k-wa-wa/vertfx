import { useRef, useSyncExternalStore } from "react";
import type { Status } from "./api";
import type { StatusStore } from "./statusSelectors";

export { createStatusStore, type StatusStore } from "./statusSelectors";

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
