// The Settings "Test connection" button. The native host makes one tiny real
// request with the stored key and the model rewrites will use, and returns the
// provider's actual answer. The key never reaches this file; nothing here can
// turn a failure into a success, and an unreadable reply is a failure.
import { invoke } from "@tauri-apps/api/core";
import { call } from "./ipc";
import { latencyNote } from "./cliProviders";

type ConnectionRoute = "direct_ipc" | "anthropic_ipc" | "router_ipc";

/** What the native host reports for one test (serialized `ConnectionTest`). */
export interface ConnectionTestResult {
  ok: boolean;
  provider: string;
  model: string;
  reportedModel: string | null;
  latencyMs: number;
  httpStatus: number | null;
  message: string;
}

/** One request, only when asked: the host refuses it unless a key is loaded. */
export function testConnection(
  route: ConnectionRoute,
): Promise<ConnectionTestResult> {
  const test = { kind: "test_connection" } as const;
  switch (route) {
    case "direct_ipc":
      return call<typeof test, ConnectionTestResult>("direct_ipc", test);
    case "anthropic_ipc":
      return call<typeof test, ConnectionTestResult>("anthropic_ipc", test);
    case "router_ipc":
      return call<typeof test, ConnectionTestResult>("router_ipc", test);
  }
}

export interface ConnectionTestView {
  tone: "ok" | "error";
  text: string;
}

function isResult(value: unknown): value is ConnectionTestResult {
  if (typeof value !== "object" || value === null) return false;
  const v = value as Record<string, unknown>;
  return (
    typeof v.ok === "boolean" &&
    typeof v.message === "string" &&
    typeof v.model === "string"
  );
}

/**
 * The line shown under the button. Success needs a result that says `ok: true`
 * and names the model and a latency; anything else, including a malformed
 * reply, reads as a failure.
 */
export function describeConnectionTest(value: unknown): ConnectionTestView {
  if (!isResult(value)) {
    return {
      tone: "error",
      text: "The test returned something Jargon could not read.",
    };
  }
  if (value.ok && typeof value.latencyMs === "number") {
    return { tone: "ok", text: value.message };
  }
  return { tone: "error", text: value.message || "The test failed." };
}

/** Failures that never reached the provider (no key loaded, Keychain denied). */
export function describeConnectionTestFailure(failure: unknown): string {
  const text = String(failure instanceof Error ? failure.message : failure);
  return text.length > 0 ? text : "The test could not be sent.";
}

/**
 * ChatGPT sign-in: the native host makes one tiny request through the same path
 * a hotkey rewrite takes and returns ChatGPT's answer or its real error text.
 */
export function testChatgptConnection(): Promise<ConnectionTestResult> {
  return invoke<ConnectionTestResult>("chatgpt_ipc", { action: "test" });
}

/** What the local CLI test reports (`local_cli_ipc` action `test`). */
interface CliTestReply {
  ok: boolean;
  reply?: string;
  millis?: number;
  error?: string;
  /** A warm process answered, so the process start was skipped. */
  warm?: boolean;
}

/**
 * Puts the CLI's test into the same shape as the others so one line of UI shows
 * all of them. Success needs `ok: true` and a duration; an unreadable reply or
 * a missing error text is still a failure.
 */
export function cliTestResult(
  raw: unknown,
  label: string,
): ConnectionTestResult {
  const r =
    typeof raw === "object" && raw !== null
      ? (raw as Partial<CliTestReply>)
      : null;
  if (r && r.ok === true && typeof r.millis === "number") {
    return {
      ok: true,
      provider: label,
      model: "installed CLI",
      reportedModel: null,
      latencyMs: r.millis,
      httpStatus: null,
      message: `${label} answered in ${(r.millis / 1000).toFixed(1)} s${r.warm ? " (warm)" : ""}${latencyNote(r.millis)}.`,
    };
  }
  return {
    ok: false,
    provider: label,
    model: "installed CLI",
    reportedModel: null,
    latencyMs: typeof r?.millis === "number" ? r.millis : 0,
    httpStatus: null,
    message:
      (r && typeof r.error === "string" && r.error) ||
      "The test returned something Jargon could not read.",
  };
}

/** Runs the user's installed CLI once. Opt-in route; never part of a hotkey. */
export async function testCliConnection(
  label: string,
  provider = "claude",
): Promise<ConnectionTestResult> {
  const raw = await invoke<unknown>("local_cli_ipc", {
    action: "test",
    provider,
  });
  return cliTestResult(raw, label);
}
