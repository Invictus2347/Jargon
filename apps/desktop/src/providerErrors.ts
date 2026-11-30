/**
 * What each provider failure code means for the user, shared by every place that shows a
 * provider's failure. A code without an entry is shown as itself, so nothing is hidden.
 */
export const PROVIDER_ERROR_TEXT: Readonly<Record<string, string>> = {
  // Also a command-line tool that is not signed in, so it names both remedies.
  authentication:
    "The provider rejected this sign-in or key. Sign in again or replace the key before trying again.",
  invalid_credential:
    "This key is not in a form the provider accepts. Check it and try again.",
  quota_exhausted:
    "The provider reports exhausted quota. Check your API billing and limits.",
  rate_limited:
    "The provider rate limited this request. Retry only when you choose.",
  overloaded:
    "The provider is temporarily overloaded. Retry only when you choose.",
  invalid_request:
    "The provider rejected this request as invalid. Your Original remains available.",
  input_too_large:
    "This request is too large for the provider. Shorten the text or share less context.",
  provider_unavailable:
    "The provider reported a problem on its side. Retry only when you choose.",
  connection_lost:
    "The connection to the provider was lost. Retry only when you choose.",
  timeout: "The provider did not answer in time.",
  cancelled:
    "The request was cancelled locally. Late output cannot replace your review.",
  consent_required:
    "Allow the included text classes before preparing this request.",
  consent_revoked: "Consent changed. Prepare and review a new payload.",
  keychain_locked_or_denied:
    "Keychain access was denied or locked. Unlock or grant access, then retry.",
  keychain_unavailable:
    "Keychain is unavailable. The credential was not stored elsewhere.",
  redirect_rejected:
    "The provider redirected the request. Jargon refused the redirect.",
  preview_mismatch:
    "This preview no longer matches the prepared request. Prepare a new preview.",
  expired_preview: "The preview expired. Prepare and review it again.",
  malformed_response:
    "The provider returned an invalid result. Your Original remains available.",
  response_too_large:
    "The provider's answer was larger than Jargon accepts. Your Original remains available.",
  refused:
    "The provider declined this request. Your Original remains available.",
  truncated_response: "The response was incomplete and cannot be used.",
  model_mismatch: "The responding model did not match the selected profile.",
  incompatible_policy:
    "This route cannot meet your retention or region policy.",
  unavailable_model:
    "The selected model is unavailable. No replacement was selected.",
  routing_changed: "The selected processing route changed. Sending is blocked.",
  disallowed_processor: "The route includes a processor you did not select.",
  route_unverified:
    "The responding processor could not be verified. The result cannot be used.",
  compile:
    "The request or response failed native validation. Check its size and retain Original.",
  disconnected:
    "This provider is disconnected. Local dictation remains available.",
};

/** The text for a provider failure code, or the code itself when there is none. */
export function providerErrorText(code: string): string {
  return Object.prototype.hasOwnProperty.call(PROVIDER_ERROR_TEXT, code)
    ? PROVIDER_ERROR_TEXT[code]
    : code;
}
