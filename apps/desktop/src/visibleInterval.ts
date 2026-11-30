/** Timer functions and the document the poller watches; injectable for tests. */
interface PollEnv {
  doc: Pick<
    Document,
    "visibilityState" | "addEventListener" | "removeEventListener"
  >;
  setInterval: (handler: () => void, ms: number) => unknown;
  clearInterval: (handle: unknown) => void;
}

function browserEnv(): PollEnv {
  return {
    doc: document,
    setInterval: (handler, ms) => window.setInterval(handler, ms),
    clearInterval: (handle) => window.clearInterval(handle as number),
  };
}

/**
 * `setInterval` for native-status backstop polls. Jargon is a menu-bar app:
 * closing the window only hides it, so an ordinary interval kept calling into
 * Rust (several IPC round trips a second, plus a React render each) for as long
 * as the app ran. This one stops its timer while the page is hidden and, on
 * return, refreshes once straight away before resuming. Event listeners keep
 * delivering while hidden, so nothing is missed; the first tick repairs gaps.
 * Returns the cancel function.
 */
export function setVisibleInterval(
  handler: () => void,
  ms: number,
  env: PollEnv = browserEnv(),
): () => void {
  let handle: unknown;
  let running = false;
  const start = () => {
    if (running) return;
    running = true;
    handle = env.setInterval(handler, ms);
  };
  const stop = () => {
    if (!running) return;
    running = false;
    env.clearInterval(handle);
  };
  const onVisibility = () => {
    if (env.doc.visibilityState === "hidden") {
      stop();
    } else if (!running) {
      start();
      handler();
    }
  };
  if (env.doc.visibilityState !== "hidden") start();
  env.doc.addEventListener("visibilitychange", onVisibility);
  return () => {
    stop();
    env.doc.removeEventListener("visibilitychange", onVisibility);
  };
}
