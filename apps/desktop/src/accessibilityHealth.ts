// What Setup health says when macOS does not trust Jargon for Accessibility.
// Pure: the page feeds it what it knows and renders the answer.

/** The bundle identifier macOS keys the Accessibility grant to. */
const BUNDLE_ID = "com.jargon.desktop";
/** Clears a grant macOS is holding for an older, differently signed copy. */
export const ACCESSIBILITY_RESET_COMMAND = `tccutil reset Accessibility ${BUNDLE_ID}`;
/** Shown with every failing Accessibility state: macOS cannot tell us when a
 *  grant is stale, so the fix is always on screen next to Allow Accessibility. */
export const ACCESSIBILITY_RESET_STEPS =
  "Quit and reopen Jargon, then click Allow Accessibility again.";

/** Time macOS gets to apply a grant after the user was sent to System Settings. */
export const STALE_AFTER_MS = 8000;

const EVER_KEY = "jargon.accessibility.was-trusted";
type Store = Pick<Storage, "getItem" | "setItem">;

/** Remember that this install has had the grant; later builds can then tell a
 *  permission macOS dropped from one that was never given. */
export function rememberTrusted(store: Store | null) {
  try {
    store?.setItem(EVER_KEY, "1");
  } catch {
    /* Only a hint. */
  }
}
export function wasTrusted(store: Store | null): boolean {
  try {
    return store?.getItem(EVER_KEY) === "1";
  } catch {
    return false;
  }
}

/** Typing into the focused app is the product: without the grant, Jargon is not
 *  ready, exactly as without a microphone. Unknown (not loaded yet) is not blocked. */
export function typingBlocked(
  permissions: { accessibility: boolean } | null,
): boolean {
  return !!permissions && !permissions.accessibility;
}

/**
 * - "none": trusted, nothing to fix.
 * - "allow": never granted as far as Jargon knows. One button asks macOS.
 * - "stale": the user has (or says they have) Jargon switched on, yet macOS still
 *   refuses. That is a grant held for an older copy of the app (a rebuilt or
 *   re-signed build). macOS will not say so, so these are the three signs:
 *   Jargon was trusted before on this Mac, the user tells us it is on, or they
 *   were sent to System Settings a while ago and nothing changed. The remedy is
 *   to remove the entry and add it again.
 */
export function accessibilityRemedy(input: {
  trusted: boolean;
  everTrusted: boolean;
  saysItIsOn: boolean;
  askedAt: number | null;
  now: number;
}): "none" | "allow" | "stale" {
  if (input.trusted) return "none";
  if (input.everTrusted || input.saysItIsOn) return "stale";
  return input.askedAt !== null && input.now - input.askedAt >= STALE_AFTER_MS
    ? "stale"
    : "allow";
}
