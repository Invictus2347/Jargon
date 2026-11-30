/**
 * Ends every operation started under the current value of `counter`, or only
 * when it still equals `expected`. Effect cleanups call this to cancel whatever
 * started last, so it reads the live value on purpose.
 */
export function supersede(counter: { current: number }, expected?: number) {
  if (expected === undefined || counter.current === expected)
    counter.current += 1;
}
