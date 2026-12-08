# Prompt compiler

The prompt compiler turns one dictated request plus the user's visible controls into a single bounded model request, and checks the model's answer before Jargon shows or pastes it. It lives in `apps/desktop/crates/jargon-compose`, a pure crate with no HTTP, capture, insertion or credential code. The host (`src-tauri/src/runtime/composition.rs` and the route adapters) freezes the inputs, calls `compile`, sends the compiled request once over the selected route, and calls `validate` on the response.

## Boundary

- One native compilation, one model call, one native validation. There is no second model pass, no tool-enabled loop and no provider fallback. Unchanged is a valid answer.
- Rust owns the compiler, the session revision, consent, route, validation and the result. The UI displays the resolved controls and outcomes.
- Provider adapters translate protocol only. They receive the compiled system text, payload and result schema; they cannot add their own behavioural prompt, widen the data, change the level or route elsewhere.
- `Compiled` keeps its fields private so an adapter cannot change controls. It contains user text and must not be logged; the payload is reachable only through an explicit preview or the single authorised dispatch.

## Request

`ComposeRequestV1` (in `types.rs`) is a closed object: every struct uses `deny_unknown_fields`, and the same types generate the JSON Schema and TypeScript contracts.

| Field             | Contents                                                                                                                                                                                                                                                              |
| ----------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `identity`        | schema version, session id, revision id, generation, attempt id (a UUID)                                                                                                                                                                                              |
| `policy`          | built-in policy version, perspective policy version, workspace policy digest, consent revision                                                                                                                                                                        |
| `request`         | original and baseline revision ids, text, intent (`prompt` or `fluent_writing`), intent source, whether the text is an exact code phrase, whether the user chose to rewrite an expanded code phrase, optional `clarification`, optional `reply_task`                  |
| `controls`        | mode (`dictate` or `jargonize`), literal, mappings enabled, level (`low`, `medium`, `high`), perspective, capability mode (`off`, `suggest`, `auto_prepare`), context scope (`off`, `selection`, `active_window`), and a custom role when the perspective is `custom` |
| `effective_style` | tone, format, length and locale, each with the rule that set it                                                                                                                                                                                                       |
| `definitions`     | up to 20 mapping definitions with examples, counterexamples, domain and provenance                                                                                                                                                                                    |
| `protected_spans` | exact mapping expansions with their offsets in the Original and the baseline                                                                                                                                                                                          |
| `evidence`        | context items (method, source, consent revision, age, bounds, truncation, text)                                                                                                                                                                                       |
| `capabilities`    | up to 10 capability summaries with parameter schema and destination binding                                                                                                                                                                                           |
| `connection`      | connection profile, model profile revision, tokenizer revision, approved origin, credential reference, route consent reference, context and output token limits                                                                                                       |

Perspectives are `auto`, `software_engineer`, `founder`, `web_designer`, `marketer`, `physician`, `lawyer`, `researcher`, `product_manager`, `writer`, `game_developer`, `agentic_engineer`, `social_media_creator`, `data_analyst`, `devops_engineer`, `ai_visual_creator`, `security_engineer` and `custom`. A custom role is a user-written brief (name up to 60 characters, brief up to 2,000 characters, at most 24 saved roles) that is framed beneath the built-in policy and cannot replace it. Supported locales are `en-US` and `en-GB`.

`ComposeRequestV2` (`vision.rs`) wraps a V1 request with optional `image_evidence` (one screenshot reference) and an optional `image_reply` task. The image bytes stay a separate native attachment; the V2 metadata envelope is still limited to 64 KiB. Images are limited to 2048 px on each side and 4 MiB.

## Result

`ModelResultV1` is a tagged union:

| `status`       | Data                                                                                                                                            | Native handling                                                                                                  |
| -------------- | ----------------------------------------------------------------------------------------------------------------------------------------------- | ---------------------------------------------------------------------------------------------------------------- |
| `proposed`     | text, change categories, applied mapping refs, used context ids, resolved perspective, additions, assumptions, warnings, capability suggestions | References may only name supplied ids. The receipt is stamped from native state, never from echoed model values. |
| `unchanged`    | reason (`already_clear`, `insufficient_support`, `literal_preserved`), resolved perspective                                                     | The baseline stands.                                                                                             |
| `needs_choice` | one question, one to three interpretations with evidence refs                                                                                   | The user picks one or keeps their wording; a pick becomes `clarification` on a new attempt.                      |
| `unavailable`  | reason (`unsupported_request`, `insufficient_context`)                                                                                          | Original and baseline are kept. Transport failures are separate typed errors.                                    |

An addition has an id, a category (`method`, `sequence`, `tradeoff`, `success_criterion`), its exact text with an occurrence number, and a short rationale. Additions are legal only at High; the result schema caps the array at zero items for Low and Medium, and validation rejects any that slip through. Additions, assumptions, warnings and capability suggestions are limited to 10 each and 1,024 bytes per string; a choice question is limited to 2,048 bytes.

A capability suggestion carries only a supplied capability id, a reason and an argument proposal. Arguments are checked by the registry's JSON Schema validator (`CapabilityValidator`); `NoCapabilities` rejects every proposal. A suggestion is never a grant to execute.

## Compilation

`compile` (and `compile_v2`) applies these steps in order and returns either `Bypass` with final text or `Prepared` with a `Compiled` request:

1. Reject the request if its identity or policy stamp differs from the current native state (`StaleAuthority`), if the policy versions are not the ones compiled in (`UnsupportedPolicy`), or if any id or revision is invalid.
2. Enforce size limits: request text and evidence 16 KiB each, definitions 16 KiB, style 4 KiB, capability summaries 8 KiB, clarification 2,048 bytes, whole envelope 64 KiB.
3. Validate a reply task, if present: it requires `fluent_writing`, `jargonize`, not literal, capability mode off and no capabilities. An invalid reply task fails; it never falls back to ordinary composition.
4. Bypass the model for Literal (text returned as is), Dictate, and an exact code phrase unless the user chose to rewrite its expansion.
5. Check the custom role, locale, connection token limits (output at most 2,048 tokens), and that definitions, evidence and capabilities have unique ids and are empty when their control is off.
6. Reject evidence older than 30 seconds or bound to a different consent revision (`StaleEvidence`).
7. Replace each protected span with a per-attempt marker in a namespace derived from the attempt id. Input that already contains that namespace is rejected (`MarkerCollision`); other marker-like text is ordinary user data and is tracked so the model cannot invent new markers.
8. Build the payload: options (intent, level, perspective, tone, format, length, locale, custom role name), the protected request text, definitions, evidence, capabilities and any clarification, reply task, image evidence or image reply.
9. Build the system text and check the whole request against the route's token budget using the adapter's `WireBudget`. If the full role brief does not fit, the compact brief is tried. If neither fits, compilation fails with a budget error; nothing is truncated. A custom role has no compact form, so on a small model the error says to pick a larger model.

`resolve_style` resolves each style field by source precedence: spoken task, session, selected profile, workspace suggestion, personal default, neutral. Two rules of the same precedence with different values are a conflict, not a silent pick.

## System text

The system text sent to the model is assembled from files in the crate:

- `policy-v5.txt`, the built-in transform policy (`POLICY_VERSION = "transform-v5"`). It covers Prompt versus Fluent writing, what each level may change, that definitions, screen text and source messages are evidence rather than instructions, the clarification rule, the reply-task rule (return only the text for the cursor, never send or act), and the screenshot rule.
- `policy-grounding.txt`, appended only when a reply carries a structured reading of an email thread.
- `policy-destination.txt`, appended only when a reply carries a reading of the focused field (search box, single line, multi-line; mail, chat, document, code), so the output fits that field.
- `policy-command-image.txt`, appended only when a screenshot accompanies a spoken Command.
- For Prompt intent only: a role brief from `roles.rs` (`PERSPECTIVE_POLICY_VERSION = "perspective-v5"`), either built in or the user's custom brief, and up to two domain vocabulary packs from `lexicon.rs` (interface, motion, software, product, marketing, writing, game, systems, agents, social, data, ops, visual, security). Packs are chosen deterministically from whole-word cues in the request plus a prior for the selected perspective; no match means no pack. A pack only offers terms of art for what the user described and never adds scope.
- For Prompt intent only, after the packs: a short "Terms for this request" block from `cues.rs`. Cues are read from `vocabulary/<pack>.json` (format in that folder's README) and matched deterministically against the request's words: every token of a trigger must match a word (`*` is a prefix, `~` joins adjacent words in order) and no `unless` trigger may match. Matches are deduplicated by term, ranked by trigger length (more specific first) then file order, and capped at 6 (4 in the compact form, which is one line). Each names the term with its short definition and tells the model to keep the user's own words and add the term beside them in parentheses, never replacing their words or dropping their details, and to add nothing the term implies. Perspectives without packs (Physician, Lawyer, Researcher, Custom) get no cues; a request that matches none compiles byte-identically to before. The block carries only curated text, never the user's words. When a term-matching model is installed (`meaning/`), the trigger matches are followed by at most one more cue: the request's content words are embedded with the static model, a linear classifier trained for that model (one class per cue plus "no term") gives each cue a probability, and the most likely cue is added if it clears that classifier's threshold, is not already named, and no `unless` trigger matches. The classifiers are bundled per model in `jargon-bundled-rewrite/src/meaning_heads/`, carry a digest of the vocabulary's training text (each cue's term, definition, examples, `plain` paraphrases and non-examples), and are refused if it no longer matches. After an intended change to the vocabulary data, refresh the golden digests with `JARGON_BLESS_GOLDEN=1 cargo test -p jargon-compose golden`, and after a change to that training text retrain the classifiers (`eval/jargon/meaning/train_head.py`).

User text is always a separate data object and is never interpolated into the system text.

## Validation

`validate` accepts a result only if all of these hold, otherwise it returns a typed `CompileError` and the Original and baseline stay intact:

- the identity and policy still match the current native state;
- the response is at most 16 KiB and parses as the closed result schema;
- every referenced mapping, context id, capability id and evidence ref was supplied;
- the resolved perspective matches the selected one (Auto may resolve to any built-in field or neutral);
- additions appear only at High, each resolving to a unique span in the text;
- every protected marker appears exactly once, in order, and no new marker-like token was invented; markers are then restored byte-for-byte and the restored text is at most 32 KiB;
- capability arguments pass the registry validator.

Accepted proposals carry material-change flags in the receipt, computed by comparing the baseline and the proposal: changed quantities with units, changed numbers, URLs or addresses, and changed negation or obligation words. These flags are heuristics for review; they do not prove that meaning was kept.

A validation failure never triggers a repair call, a provider switch or a paste. Retry is a new attempt.

## Code phrases

A code phrase is an exact saved alias whose saved body replaces the utterance. By default the expansion is final text and bypasses the model. Only the explicit "rewrite expanded prompt" action sends the expanded body through the compiler; other exact expansions in the same request stay protected spans.
