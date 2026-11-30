// Dev-only stand-in for @tauri-apps/api/event (see docs/PREVIEW.md).
import { bus } from "./bus";
type UnlistenFn = () => void;
export type Event<T> = { event: string; id: number; payload: T };
export function listen<T>(
  name: string,
  handler: (event: Event<T>) => void,
): Promise<UnlistenFn> {
  return Promise.resolve(
    bus.on(name, (payload) =>
      handler({ event: name, id: 0, payload: payload as T }),
    ),
  );
}
export async function once<T>(
  name: string,
  handler: (event: Event<T>) => void,
): Promise<UnlistenFn> {
  const stop = await listen<T>(name, (event) => {
    stop();
    handler(event);
  });
  return stop;
}
export function emit(name: string, payload?: unknown): Promise<void> {
  bus.emit(name, payload);
  return Promise.resolve();
}
