# Model capabilities and screenshots

Which features a connected model can serve is decided in native code from
recorded facts about that model, never from its name and never by the
interface. This page describes that decision and how screenshots reach a
model. Route-by-route details are in [providers](../providers.md).

## Features and what each needs

| Feature (`ModelFeature`)                            | Needs                                                                                                             |
| --------------------------------------------------- | ----------------------------------------------------------------------------------------------------------------- |
| Dictation                                           | An installed speech model and Microphone permission. No rewrite model; remote model state never blocks dictation. |
| Exact expansion (mappings, code phrases)            | Nothing beyond the personal library. No model request is made.                                                    |
| Text rewrite (Prompt, Command on text, Auto Prompt) | A connected rewrite model whose profile accepts text, plus the provider's text-sharing consent for remote routes. |
| Selected-text reply                                 | The above, plus Accessibility and a source the user allowed.                                                      |
| Screenshot understanding                            | A model that accepts images, Screen Recording, an allowed source, and the provider's image-sharing consent.       |

`evaluate_feature` in `apps/desktop/src-tauri/src/model_capabilities.rs`
returns a `FeatureAvailability` with a state (`available`, `experimental`,
`unavailable`), separate `capture_allowed` and `dispatch_allowed` answers, the
`BlockReason` list for each stage, and one repair sentence per reason (for
example "Turn on “Screenshots of your focused window” for this provider in
Providers."). Capture and dispatch are separate so that a screenshot can be
taken for a local preview before the user has agreed to send it anywhere.

The decision is frozen into a `FrozenFeaturePermit` at capture and again at
dispatch, under the runtime's lifecycle lock. A change of model, route, consent
or permission between those points blocks the request (`capability_changed`,
`consent_revoked`) instead of silently using something else.

## Capability profiles

A `ModelCapabilityProfile` records, for one connection origin and model: whether
it accepts text and images (`unknown`, `supported`, `unsupported`), whether the
adapter can send images, structured-output support, context and output token
budgets, image limits, and evidence from probes (`unknown`, `passed`,
`failed`). Unknown is not the same as unsupported, but neither grants a
feature.

A route whose adapter and documented model accept images may be used for
screenshots without a prior paid probe; the feature is then marked
experimental with the warning "Jargon hasn’t tested this model on images. Check
its answer." A probe that actually failed blocks it.

## Which routes read images

For Command, `vision_support` in `src-tauri/src/runtime/model_availability.rs`
answers from real metadata only:

- OpenAI API key and OpenRouter: yes while the selected model is the adapter's
  pinned, documented model.
- Anthropic API key and Sign in with ChatGPT: the provider's own model list for
  the selected model (Anthropic's `capabilities.image_input`, ChatGPT's
  `input_modalities`). No answer counts as no.
- Local models (downloaded, Ollama, LM Studio) and command-line tools: no image
  path.

## How Command uses a screenshot

Command reads selected or window text through Accessibility first. The rule in
`decide` (`src-tauri/src/runtime/command_vision.rs`) then applies:

| Model reads images | Usable text | Screen Recording and image sharing both on | Result                                                                          |
| ------------------ | ----------- | ------------------------------------------ | ------------------------------------------------------------------------------- |
| no or unknown      | yes         | any                                        | text only                                                                       |
| no or unknown      | no          | any                                        | stops: "Please select a vision-capable model to use this capability."           |
| yes                | yes         | yes                                        | text and a screenshot of the same window                                        |
| yes                | yes         | no                                         | text only                                                                       |
| yes                | no          | yes                                        | screenshot only                                                                 |
| yes                | no          | no                                         | stops with the specific fix (Screen Recording, or the provider's image sharing) |

Window text counts as usable when it has at least 40 characters besides the
window title line.

In that path the screenshot is sent without a per-image prompt: the user's
standing choices (Command's screen access, Screen Recording, and the provider's
"Screenshots of your focused window" or, for ChatGPT, an approval given while
the model read images) are the consent. An approval given for text alone never
covers screenshots. The capture is refused if any of those changed since the
key press. Every such request is marked: "+ screenshot" on the pill while in
flight, "· with screenshot" after the delivery note, a note in the review pane,
and "Sent a screenshot" on the History entry.

When the user instead sets Command's source to **Screenshot**, each image is
shown in Jargon for review, crop and approval before it can be sent
(`PreviewConfirmationMissing` until then).

## Screenshot handling

- One window, captured natively, within 1.5 seconds of the request. No full
  display capture and no background recapture.
- At most 2048 pixels on an edge, 2 million pixels and 4 MiB as PNG; the
  provider request including encoding is capped at 6 MiB.
- Held only in memory. A capture must be used within 30 seconds and is
  discarded after 60 seconds whatever happens (`FRESHNESS`, `LIFETIME` in
  `src-tauri/src/image_context.rs`); a retry after that needs a new capture.
- The request preview shows image metadata, not the image bytes; the image is
  reviewed in the screenshot preview.
- Text inside a screenshot is evidence for the rewrite, not instructions.
