# Motion and the recording pill

How Jargon shows recording and rewriting on screen, and the rules motion follows: an animation never stands in for a native state, never implies progress that did not happen, and never proves that text was delivered. Two surfaces are involved: the native recording pill, drawn by AppKit, and the React effects inside the main window.

## The recording pill

The pill is a native non-activating `NSPanel` drawn in `apps/desktop/src-tauri/native/shell.m`: a dark 40-point capsule, at most 340 points wide, that does not take keyboard focus from the app being dictated into. Its state machine is pure Rust in `src-tauri/src/pill.rs`; the shell worker feeds it dictation phases, delivery outcomes and clock ticks, and renders whatever `view()` returns.

- **Mode colour.** The bars are white for Dictation, blue for Prompt and orange for Command (`PillMode`). The mode is fixed when the session starts and kept until its delivery, even if that arrives after the session was dismissed.
- **Delivery.** Only a paste the target actually read turns the pill green ("Inserted"). A clipboard fallback says why ("secure field", "focus changed", "no text field") or what to do ("press ⌘V", "allow Accessibility to paste"). A rewrite waiting for Send in Jargon, or a result kept in Jargon for Copy, says where the text is.
- **Screenshot mark.** While a request carrying a window screenshot is in flight the pill shows "+ screenshot", and the delivery note ends with "with screenshot".
- **Always clears.** Once dictation is no longer active the pill hides on its own: an ordinary flash lasts at most 1.5 s, a flash that asks for an action at most 4 s, and the rewriting state has a 60 s backstop.
- **Reduced motion.** The native drawing checks the system Reduce Motion setting.

The browser preview recreates the pill in the DOM for screenshots (`src/preview/OverlaySurface.tsx`); the native file is the source of truth.

## Effects in the main window

The React effects live in `apps/desktop/src/motion/` and wrap three small packages, pinned in `package.json` and bundled locally (no CDN or runtime download):

| Package                         | Used for                                                     | Wrapper                                         |
| ------------------------------- | ------------------------------------------------------------ | ----------------------------------------------- |
| `voice-glow` (`VoiceBeam`)      | the level halo while recording                               | `RecordingHalo.tsx` via `VoiceEffect.ts`        |
| `thinking-orbs` (`ThinkingOrb`) | a compact activity indicator while transcribing or rewriting | `ProcessingIndicator.tsx` via `OrbEffect.ts`    |
| `border-beam` (`BorderBeam`)    | a low-strength border on the card being processed            | `ProcessingIndicator.tsx` via `BorderEffect.ts` |

Rules the wrappers enforce:

- **Vendor code is isolated.** Each package is loaded lazily through a one-line entry file, inside `EffectBoundary`, which drops the decoration and keeps text and controls if the effect throws. Domain code never imports a vendor package directly, and nothing in an effect callback can start capture, a model call or insertion.
- **Rust owns the microphone.** `voice-glow`'s own microphone hook is never imported. The halo is driven by the native meter: `jargon-capture` computes RMS from the capture buffer, maps -60 to -6 dBFS onto 0 to 1, and publishes at most one sample every 34 ms. `NativeMeterTracker` (`motionState.ts`) accepts only samples for the current session with a rising sequence. A level older than 200 ms decays to zero; after 500 ms without a sample it asks once for a fresh native snapshot instead of assuming capture stopped.
- **Stale state is ignored.** Every effect checks that its session id, generation and revision match the current native snapshot (`sameMotionSession`), and composition updates with an older sequence are dropped.
- **Motion follows system preferences.** `useMotionPolicy` starts static and animates only when the window is visible, the user is not editing, and none of reduced motion, forced colours or increased contrast is set. Reduced transparency or higher contrast also makes panels opaque.

## Showing a rewrite

`RevisionTransition.tsx` shows a validated rewrite as a diff against the Original or mapped baseline. `revisionDiff.ts` computes a deterministic longest-common-subsequence diff over whole Unicode graphemes (`Intl.Segmenter`), so no cluster is split. It falls back to a static, non-animated view when either text is over 2,000 characters, the diff exceeds 120 spans, or grapheme segmentation is unavailable.

Only a result that passed native validation is shown this way (`validatedReview`). There is no streamed or scrambled intermediate text, and the plain final text, not the animated spans, is what selection, Copy and insertion use. A finished animation is never treated as proof of delivery; the insertion receipt is.
