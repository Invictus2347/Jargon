import { useRef } from "react";

/**
 * A ref that always holds this render's `value`, for effects that run on
 * other triggers but must read the newest value when they do.
 */
export function useLatest<T>(value: T) {
  const ref = useRef(value);
  ref.current = value;
  return ref;
}
