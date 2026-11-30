// What the Providers > Local block says about each Ollama / LM Studio state.
// Pure, so the wording for the no-server, stopped and no-model cases is tested.
import type { DiscoveredServer } from "./compositionIpc";

/** What to say for an installed server that is not answering. */
export function stoppedNote(
  server: Pick<DiscoveredServer, "name" | "canStart">,
): string {
  return server.canStart
    ? `${server.name} is installed but not running.`
    : `${server.name} is installed but not running. Open it and start its server.`;
}

/** The label on the button that starts an installed app. */
export function startLabel(
  server: Pick<DiscoveredServer, "name">,
  starting: boolean,
): string {
  return starting ? "Starting…" : `Start ${server.name}`;
}

/** What a running server with nothing pulled says; the command to fix it sits beside it. */
export function noModelsNote(server: Pick<DiscoveredServer, "name">): string {
  return `${server.name} is running but has no models yet.`;
}

/** The line under the block once a look has finished. */
export function lookedNote(servers: DiscoveredServer[]): string {
  if (!servers.some((s) => s.state !== "not_installed"))
    return "No server answered. Open Ollama or LM Studio and check again.";
  const missing = servers
    .filter((s) => s.state === "not_installed")
    .map((s) => s.name);
  return `Your text goes to the server you pick, on this Mac only.${
    missing.length ? ` Not installed: ${missing.join(", ")}.` : ""
  }`;
}
