/** Structural equality for plain JSON-shaped native snapshots. */
export function sameValue(a: unknown, b: unknown): boolean {
  if (Object.is(a, b)) return true;
  if (
    typeof a !== "object" ||
    typeof b !== "object" ||
    a === null ||
    b === null
  )
    return false;
  if (Array.isArray(a) !== Array.isArray(b)) return false;
  if (Array.isArray(a) && Array.isArray(b)) {
    if (a.length !== b.length) return false;
    for (let i = 0; i < a.length; i++) if (!sameValue(a[i], b[i])) return false;
    return true;
  }
  const left = a as Record<string, unknown>;
  const right = b as Record<string, unknown>;
  const keys = Object.keys(left);
  if (keys.length !== Object.keys(right).length) return false;
  for (const key of keys) {
    if (!Object.prototype.hasOwnProperty.call(right, key)) return false;
    if (!sameValue(left[key], right[key])) return false;
  }
  return true;
}

/**
 * A `setState` updater that keeps the previous object when the native snapshot
 * did not change. Background polls re-read the same state every second or so;
 * without this each read replaced the object and re-rendered the whole window.
 */
export function keepIfSame<T>(next: T): (previous: T | null) => T {
  return (previous) =>
    previous !== null && sameValue(previous, next) ? previous : next;
}
