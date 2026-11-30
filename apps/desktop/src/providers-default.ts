import { invoke } from "@tauri-apps/api/core";
import { call } from "./ipc";
import { compositionCommand, connectLocal } from "./compositionIpc";
import type { LocalEndpointSnapshot } from "./compositionTypes";
import { anyCliReady, cliReady, type CliStatus } from "./cliProviders";
import { CLAUDE_LABEL, planRestore } from "./providerPolicy";

export type ProviderId =
  | "local"
  | "chatgpt"
  | "claude"
  | "openai"
  | "anthropic"
  | "openrouter";

export const PROVIDER_LABELS: Record<ProviderId, string> = {
  local: "Local model",
  chatgpt: "ChatGPT",
  claude: CLAUDE_LABEL,
  openai: "OpenAI",
  anthropic: "Anthropic",
  openrouter: "OpenRouter",
};

/**
 * Native route numbers, in the order the host reports them. 6 and up are the
 * command-line tools: all of them are the one "Your own CLI" provider here;
 * `activeCli` says which.
 */
const ROUTES: ProviderId[] = [
  "local",
  "local",
  "openai",
  "openrouter",
  "anthropic",
  "chatgpt",
];
const CLI_ROUTES_FROM = 6;

/**
 * The provider that rewrites right now, as the native host reports it. Every
 * screen that names the active rewriter reads this, so none can disagree.
 */
export async function activeProvider(): Promise<ProviderId | null> {
  try {
    const route = await invoke<number>("local_cli_ipc", { action: "route" });
    return (route >= CLI_ROUTES_FROM ? "claude" : ROUTES[route]) ?? null;
  } catch {
    return null;
  }
}

/** Which command-line tool is the rewriter now, by its native id, or null. */
export async function activeCli(): Promise<string | null> {
  try {
    return await invoke<string | null>("local_cli_ipc", { action: "active" });
  } catch {
    return null;
  }
}

const CLI_KEY = "jargon.defaultCli";
export function savedCli(): string | null {
  try {
    return window.localStorage.getItem(CLI_KEY);
  } catch {
    return null;
  }
}

/** Makes one command-line tool the rewriter and remembers the choice. */
export async function selectCli(id: string): Promise<void> {
  await invoke("local_cli_ipc", { action: "select", provider: id });
  try {
    window.localStorage.setItem(CLI_KEY, id);
  } catch {
    /* storage unavailable: the choice just will not persist */
  }
}

const KEY = "jargon.defaultRewriteProvider";

export function savedDefault(): ProviderId | null {
  try {
    const value = window.localStorage.getItem(KEY);
    return value && value in PROVIDER_LABELS ? (value as ProviderId) : null;
  } catch {
    return null;
  }
}
export function saveDefault(id: ProviderId | null) {
  try {
    if (id) window.localStorage.setItem(KEY, id);
    else window.localStorage.removeItem(KEY);
  } catch {
    /* storage unavailable: the choice just will not persist */
  }
}

interface BundledStatus {
  snapshot: {
    selectedModelId: string | null;
    models: { id: string; installed: boolean; verified: boolean }[];
  };
}
interface KeyedStatus {
  snapshot: { credentialStored?: boolean } | null;
  profileAvailable: boolean;
}

/** Providers that are usable right now: connected, detected and signed in, or installed. */
export async function readyProviders(): Promise<Record<ProviderId, boolean>> {
  const attempt = async <T>(run: () => Promise<T>): Promise<T | null> => {
    try {
      return await run();
    } catch {
      return null;
    }
  };
  const [bundled, chatgpt, clis, openai, anthropic, router, server] =
    await Promise.all([
      attempt(() =>
        call<object, BundledStatus>("bundled_ipc", { kind: "status" }),
      ),
      // Presence only: reading the saved tokens could raise a Keychain prompt.
      attempt(() =>
        invoke<{ saved: boolean; needsReauth: boolean }>("chatgpt_ipc", {
          action: "saved",
        }),
      ),
      attempt(() => invoke<CliStatus[]>("local_cli_ipc", { action: "status" })),
      attempt(() =>
        call<object, KeyedStatus>("direct_ipc", { kind: "status" }),
      ),
      attempt(() =>
        call<object, KeyedStatus>("anthropic_ipc", { kind: "status" }),
      ),
      attempt(() =>
        call<object, KeyedStatus>("router_ipc", { kind: "status" }),
      ),
      attempt(() =>
        compositionCommand<LocalEndpointSnapshot>({ kind: "connection" }),
      ),
    ]);
  const keyed = (status: KeyedStatus | null) =>
    !!status?.profileAvailable && !!status.snapshot?.credentialStored;
  // Claude Code needs only to run; its sign-in method (plan, API key or a
  // provider) is the user's and is not ours to restrict. Any other detected
  // tool counts unless it says it is signed out.
  return {
    // A downloaded model, or a connected Ollama / LM Studio / llama.cpp server.
    local:
      !!bundled?.snapshot.models.some(
        (model) => model.installed && model.verified,
      ) || !!server?.probe,
    // A sign-in the provider ended is not a usable route until it is renewed.
    // "saved" says an item exists (without reading its tokens) and that this run
    // has not found it damaged; whether it grants plan use is checked when it is
    // used, so a sign-in that lacks it fails there with its own reason.
    chatgpt: chatgpt?.saved === true && chatgpt.needsReauth !== true,
    claude: anyCliReady(clis),
    openai: keyed(openai),
    anthropic: keyed(anthropic),
    openrouter: keyed(router),
  };
}

async function localServerConnected(): Promise<boolean> {
  try {
    const snapshot = await compositionCommand<LocalEndpointSnapshot>({
      kind: "connection",
    });
    return !!snapshot.probe;
  } catch {
    return false;
  }
}

/**
 * Reconnects the Ollama / LM Studio model picked earlier. The profile and its
 * consent were saved when it was picked; this only re-checks the server.
 */
async function reconnectSavedServer(): Promise<boolean> {
  try {
    const { profile } = await compositionCommand<LocalEndpointSnapshot>({
      kind: "connection",
    });
    if (!profile || profile.protocol !== "openai") return false;
    await connectLocal({
      origin: profile.origin,
      model: profile.model,
      outputTokens: profile.outputTokens,
      consent: true,
      protocol: "openai",
    });
    return true;
  } catch {
    return false;
  }
}

const CHOOSE_CHATGPT_MODEL =
  "Choose a ChatGPT model in the ChatGPT settings first.";

/** Activates one provider as the rewrite route through its own selection command. */
export async function selectProvider(id: ProviderId): Promise<void> {
  switch (id) {
    case "claude": {
      // The row stands for every detected command-line tool: take the one the
      // person chose last if it is still usable, else the first usable one.
      const found = await invoke<CliStatus[]>("local_cli_ipc", {
        action: "status",
      });
      const saved = savedCli();
      const pick =
        found.find((item) => item.id === saved && cliReady(item)) ??
        found.find(cliReady);
      if (!pick) throw new Error("No command-line AI tool is ready.");
      await selectCli(pick.id);
      return;
    }
    case "chatgpt": {
      // Only a model the person chose; none is picked for them here.
      const { selectedModel: model } = await invoke<{
        selectedModel: string | null;
      }>("chatgpt_ipc", { action: "status" });
      if (!model) throw new Error(CHOOSE_CHATGPT_MODEL);
      await invoke("chatgpt_ipc", { action: "select", model });
      return;
    }
    case "openai":
      await call<object, void>("direct_ipc", { kind: "select" });
      return;
    case "anthropic":
      await call<object, void>("anthropic_ipc", { kind: "select" });
      return;
    case "openrouter":
      await call<object, void>("router_ipc", { kind: "select" });
      return;
    case "local": {
      // A server that is connected already is the local rewriter.
      if (await localServerConnected()) return;
      const state = await call<object, BundledStatus>("bundled_ipc", {
        kind: "status",
      });
      const id =
        state.snapshot.selectedModelId ??
        state.snapshot.models.find((m) => m.installed && m.verified)?.id;
      if (!id) {
        if (await reconnectSavedServer()) return;
        throw new Error("Install a local model first.");
      }
      await call<object, void>("bundled_ipc", { kind: "select", id });
      return;
    }
  }
}

/**
 * Re-applies the saved default once at launch; silent if it is no longer ready.
 * ChatGPT is left alone: the native host restores it, with its model, before
 * the window opens, and selecting it again would read the Keychain and fetch
 * the catalog for nothing.
 */
export async function restoreDefault(
  stored: ProviderId | null = savedDefault(),
): Promise<void> {
  if (!stored) return;
  try {
    const ready = await readyProviders();
    const plan = planRestore(stored, ready);
    if (plan.action === "select" && plan.id !== "chatgpt")
      await selectProvider(plan.id as ProviderId);
    else if (stored === "local") await reconnectSavedServer();
  } catch {
    /* leave the session on its current route */
  }
}
