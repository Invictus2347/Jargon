type Handler = (payload: unknown) => void;
const handlers = new Map<string, Set<Handler>>();
export const bus = {
  on(name: string, handler: Handler) {
    let set = handlers.get(name);
    if (!set) handlers.set(name, (set = new Set()));
    set.add(handler);
    return () => void set.delete(handler);
  },
  emit(name: string, payload?: unknown) {
    handlers.get(name)?.forEach((handler) => handler(payload));
  },
};
