import type { SpeechState } from "./dictation-ipc";

export type SetupPermissions = {
  microphone: "granted" | "denied" | "not_requested" | "unavailable";
  accessibility: boolean;
  /** The latest dictation was copied instead of typed for lack of Accessibility. */
  paste_refused: boolean;
  screen_recording: boolean;
  context: ContextStatus;
};

/** Native reading of where captured screen content would go. */
type ContextStatus = {
  /** Model name of the selected rewriter, or null when none is connected. */
  rewriter: string | null;
  /** Where it runs, as the Providers page names it ("OpenAI API", "ChatGPT sign-in"). */
  provider: string | null;
  /** Whether that model reads images, from the provider's own metadata. */
  vision: "yes" | "no" | "unknown" | null;
  /** Opaque key saved as `context_share_route` to approve this exact rewriter. */
  route_key: string | null;
  text_sharing: "local" | "granted" | "ask" | "provider" | null;
  /** The selected rewriter accepts images. */
  images: boolean;
  /** The provider's own image sharing is on. */
  image_sharing: boolean;
};

export function recommendedSpeech(speech: SpeechState | null) {
  return (
    speech?.catalog.find((entry) => /parakeet/i.test(entry.name)) ??
    speech?.catalog[0]
  );
}
