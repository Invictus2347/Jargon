// Pure wording and rules for using a ChatGPT plan. No React or Tauri imports.
//
// Source: https://developers.openai.com/siwc/ui-ux-guidelines.
// What it asks of an app that uses ChatGPT plan usage:
//  - "Use 'Continue with ChatGPT' for any action that starts the sign-in flow."
//  - A first-sign-in-only modal, suggested title "You’re using your ChatGPT
//    plan", body "Eligible usage in this app uses your ChatGPT plan. Manage
//    usage in your ChatGPT settings.", action "Got it".
//  - While requests use the plan, "Using ChatGPT plan" near the composer or
//    model selector, with a "Manage usage" link to the usage settings below.
//  - Offering the plan in settings: example heading "Use your ChatGPT plan".
// Only the eligible-plans rule (an app's own pricing page) is stated as "must";
// Jargon has no paid plans, so it does not apply. The rest is guidance we follow.
//
// Eligibility: https://developers.openai.com/siwc/quickstart says "ChatGPT plan
// usage is available to all open-source partners and selected private clients."
// and lists "Apps approved for ChatGPT plan usage". No OpenAI page opened says
// how an MIT app becomes an "open-source partner" or approved, and Jargon's
// status is unconfirmed, so every sentence that mentions the plan is
// conditional on approval or sits beside the approval note.
//
// Usage limits: "Make 'Manage usage' the primary action" on a usage-limit error
// (same guidelines page); the error itself is documented at
// https://developers.openai.com/siwc/token-sharing-open-source/models-and-inference
// as `response.failed` with `subscription_sharing_usage_limit_exceeded`.

import { sendingRule } from "./providerPanel";

export const MANAGE_USAGE_URL = "https://chatgpt.com/settings/usage";
export const SIGN_IN_LABEL = "Continue with ChatGPT";
export const OFFER_HEADING = "Use your ChatGPT plan";
export const OFFER_BODY =
  "If OpenAI has approved Jargon, eligible rewrites use your ChatGPT plan or credits balance. Jargon has no charges of its own.";
export const INDICATOR_TEXT = "Using ChatGPT plan";
export const MANAGE_USAGE_LABEL = "Manage usage";
export const NOTICE_TITLE = "You\u2019re using your ChatGPT plan";
export const NOTICE_BODY =
  "Eligible usage in this app uses your ChatGPT plan. Manage usage in your ChatGPT settings.";
export const NOTICE_ACTION = "Got it";
export const APPROVAL_NOTE =
  "OpenAI offers plan use to approved apps and Jargon\u2019s approval is not confirmed, so sign-in may finish without it.";
export const CONNECTED_NOTE = `Signing in lets Jargon use your ChatGPT plan, not an API key. ${sendingRule("ChatGPT")}`;
export const PREVIEW_NOTE =
  "Once connected, Prompt and Command send your words to ChatGPT. Dictation sends nothing.";
/** The provider ended the sign-in (revoked, or no longer renewable): one action, one place. */
export const REAUTH_LABEL = "Sign in again";
export const REAUTH_STATUS = "Your ChatGPT sign-in ended";
export const REAUTH_BODY =
  "ChatGPT access was revoked or has expired, so Prompt and Command cannot use your plan. Sign in again; your model choice is kept.";
/** A sign-in is saved but cannot be read: it can be replaced or removed, never left stuck. */
export const UNREADABLE_STATUS =
  "Your saved ChatGPT sign-in can\u2019t be read";
export const REMOVE_SIGN_IN_LABEL = "Remove saved sign-in";
export const LOCKED_STATUS = "Keychain is locked";
export const LOCKED_HINT =
  "Jargon can\u2019t read your saved ChatGPT sign-in while Keychain is locked. Unlock your login keychain (or allow Jargon access), then try again. Your sign-in is kept.";
export const TRY_AGAIN_LABEL = "Try again";
export const CHOOSE_MODEL_HINT =
  "Choose a model, then use it for Prompt and Command.";
const LIMIT_TITLE = "Usage limit reached";
const LIMIT_BODY =
  "Review your plan or this app\u2019s limit in ChatGPT settings.";

/**
 * The usage-limit state for a failed request. A plan usage limit reaches the
 * rewrite as a `rate_limited` failure (native: `USAGE_LIMIT` in
 * src-tauri/src/chatgpt/inference.rs), and only on the ChatGPT route.
 */
export function usageLimitNotice(
  route: string | null,
  code: string | undefined,
): { title: string; body: string; actionLabel: string; url: string } | null {
  if (route !== "chatgpt" || code !== "rate_limited") return null;
  return {
    title: LIMIT_TITLE,
    body: LIMIT_BODY,
    actionLabel: MANAGE_USAGE_LABEL,
    url: MANAGE_USAGE_URL,
  };
}

const NOTICE_SEEN_KEY = "jargon.chatgpt.planNoticeSeen";

type Store = Pick<Storage, "getItem" | "setItem">;

export function noticeSeen(store: Store | null): boolean {
  try {
    return store?.getItem(NOTICE_SEEN_KEY) === "1";
  } catch {
    return true; // storage unavailable: never nag
  }
}
export function markNoticeSeen(store: Store | null) {
  try {
    store?.setItem(NOTICE_SEEN_KEY, "1");
  } catch {
    /* the notice may show again; harmless */
  }
}

interface PlanStatus {
  phase: "disconnected" | "signing_in" | "connected";
  planUsage: boolean;
  selected: boolean;
  /** Native: the provider ended this sign-in. Absent in older hosts. */
  needsReauth?: boolean;
}

/**
 * The saved sign-in exists but the provider ended it. Network trouble or a server error
 * never sets this: only a refusal that signing in again would fix.
 */
export function needsSignInAgain(status: PlanStatus | null): boolean {
  return status?.phase === "connected" && status.needsReauth === true;
}

/** The modal shows once, the first time a sign-in has plan usage granted. */
export function showFirstSignInNotice(
  status: PlanStatus | null,
  seen: boolean,
): boolean {
  return (
    !seen &&
    status?.phase === "connected" &&
    status.planUsage === true &&
    !needsSignInAgain(status)
  );
}

/** The indicator shows only while requests actually use the plan. */
export function showIndicator(status: PlanStatus | null): boolean {
  return (
    status?.phase === "connected" &&
    status.planUsage === true &&
    status.selected === true &&
    !needsSignInAgain(status)
  );
}

/** The approval caveat shows until a sign-in has proven plan access. */
export function showApprovalNote(status: PlanStatus | null): boolean {
  return !(status?.phase === "connected" && status.planUsage === true);
}
