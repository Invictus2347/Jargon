import { call } from "./ipc";
import type {
  CompositionCommand,
  CompositionView,
  ComposeOptions,
} from "./generated/contracts";
import type {
  LocalConnectionInput,
  LocalEndpointSnapshot,
} from "./compositionTypes";
import type { ConnectionTestResult } from "./connectionTest";
export type { CompositionCommand, CompositionView, ComposeOptions };
export const defaultComposeOptions: ComposeOptions = {
  use_profile_style: true,
  intent: "fluent_writing",
  tone: "preserve",
  format: "preserve",
  length: "preserve",
  locale: "en-US",
};
export function compositionCommand<T>(command: CompositionCommand): Promise<T> {
  return call<CompositionCommand, T>("composition_ipc", command);
}
export function connectLocal(
  input: LocalConnectionInput,
): Promise<LocalEndpointSnapshot> {
  return compositionCommand({
    kind: "connect",
    origin: input.origin,
    model: input.model,
    output_tokens: input.outputTokens,
    consent: input.consent,
    protocol: input.protocol ?? "llama_cpp",
  });
}
export type LocalRuntime = "ollama" | "lm_studio";
interface DiscoveredModel {
  id: string;
}
export interface DiscoveredServer {
  name: string;
  /** The app, when this is Ollama or LM Studio's own address; null for a typed one. */
  runtime: LocalRuntime | null;
  origin: string;
  state: "running" | "stopped" | "not_installed";
  installed: boolean;
  /** Installed, not running, and Jargon has a command to start it. */
  canStart: boolean;
  models: DiscoveredModel[];
  /** A small, fast model to get when the app has none. */
  recommended: string | null;
  /** The exact command that gets it. Jargon never runs it. */
  pullCommand: string | null;
}
interface DiscoveredServers {
  servers: DiscoveredServer[];
}
/** Looks at Ollama and LM Studio's default addresses, or at one typed address. */
export function discoverLocal(origin?: string): Promise<DiscoveredServers> {
  return compositionCommand({ kind: "discover_local", origin: origin ?? null });
}
/** Starts an installed Ollama or LM Studio. Only ever called from a button the user pressed. */
export function startLocalRuntime(runtime: LocalRuntime): Promise<void> {
  return compositionCommand({ kind: "start_local_runtime", runtime });
}
/** One tiny real request to the connected local model; resolves with the timed result. */
export function testLocalConnection(): Promise<ConnectionTestResult> {
  return compositionCommand({ kind: "test_local" });
}
