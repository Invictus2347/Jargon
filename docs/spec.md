# Jargon product specification

This document describes what the macOS app does today, feature by feature. It is written from the
code in `apps/desktop`; where a feature has more detail elsewhere, the section links to it. The iOS
app is summarised at the end and documented in [apps/ios/README.md](../apps/ios/README.md).

Related documents:

- [architecture.md](architecture.md): how the app is put together.
- [providers.md](providers.md): every rewrite route, what it needs and what it sends.
- [privacy.md](privacy.md): what is stored, where, for how long, and what leaves the Mac.
- [design/](design/): the detailed contracts behind individual features.

## Principles

- Speech recognition always runs on the Mac. Audio is never sent anywhere.
- Plain dictation needs no account, no provider and no network once a speech model is installed.
- Rewriting is optional. It uses a text model the user chooses: one running on the Mac, the user's
  own API key, the user's ChatGPT sign-in, or a command-line AI tool the user installed.
- The Rust process owns every decision that matters: the recording session, permissions, consent,
  screen capture, provider requests and pasting. The interface shows native state and never
  simulates a result.
- The Original transcript is never modified. Every change (phrase swaps, cleanup, rewriting, user
  edits) produces a new revision beside it.
- Jargon pastes text. It never presses Enter, sends or submits anything in another app.

## Modes

There are three ways to talk to Jargon, each with its own global shortcut and pill colour.

| Mode      | Default shortcut    | Pill bars | What happens                                                          |
| --------- | ------------------- | --------- | --------------------------------------------------------------------- |
| Dictation | Control+Shift+Space | white     | Pastes what you said, after your phrase swaps.                        |
| Prompt    | Control+Shift+P     | blue      | A text model rewrites the request into a prompt, then it is pasted.   |
| Command   | Control+Shift+C     | orange    | A text model acts on what is selected or on screen; result is pasted. |

A fourth entry, Auto Prompt, runs the Prompt rewrite on text already selected in another app,
through the macOS Services menu (see [Auto Prompt](#auto-prompt)).

An optional "Extra Dictation key" (unset by default) can be added; it also pastes exactly what was
said. Prompt and Command need a connected text model. Command also needs screen access to be
turned on (see [Command](#command)).

Defaults deliberately avoid Option+Space, Control+Option and Control+Option+Space, which other
apps, VoiceOver and input-source switching use, and avoid Command combinations.

## Shortcuts

### Hold or press

One setting, "Hold or press", applies to all three mode keys:

- **Hold to talk** (default): recording runs while the keys are held and finishes on release.
- **Press to start and stop**: the first press starts, the next press finishes.

Escape cancels a recording. The cancel key is registered only while a session is active, so Escape
is not taken from other apps the rest of the time. Cancelling discards the audio.

### What can be a shortcut

The shortcut recorder accepts:

1. A modifier plus any key, including fn (Globe), punctuation, Escape, Delete, Home/End,
   Page Up/Down, F1 to F20 and keypad keys.
2. Modifiers alone, at least two held together with no other key, including fn, Caps Lock, and
   left- or right-specific modifiers (for example Right Command + Right Option).
3. Two ordinary keys pressed together (for example J+K), never combined with modifiers.

A single bare key or a single modifier is not accepted, because it would fire while typing. Keys are
stored as physical keys, so shortcuts keep working with other keyboard layouts; labels follow the
current layout.

Shortcuts that macOS's Carbon hotkey API can express are registered with it. The rest (modifier-only
chords, fn, Caps Lock, side-specific modifiers, two-key pairs) are watched by a native key tap,
which macOS allows only with Accessibility permission. Without it, those shortcuts show as not
active with the reason and the fix.

Rules the key tap keeps:

- Typing is never swallowed. Modifier events always pass, and a key passes unless it completes a
  shortcut.
- For a two-key pair, the first key is held back for at most 50 ms, and only while nothing else is
  down. Any next event, or the end of that window, replays it first, in order. Only the second key
  going down inside the window turns both into the shortcut.
- A non-modifier key pressed right after a modifier chord completes means the user was typing a
  shortcut such as Option+Command+C; the chord is abandoned.

System clashes are warned about, never refused. The recorder names the clash (for example
Command+Space opens Spotlight, Control+Space switches input source, Command+Q quits the app),
warns that fn on its own may also open emoji or dictation, that Caps Lock still toggles capitals,
and that common English letter pairs (such as T+H) may start a two-key shortcut during fast typing.
All mode, extra and cancel shortcuts must be different from each other.

Detail: [design/any-key-shortcuts.md](design/any-key-shortcuts.md).

### Other ways to start

- The menu bar icon: Start dictation, Stop dictation, Cancel, Review draft, Copy last transcript,
  Open Settings and Review, and Quit Jargon, plus the context items described under
  [Context sources](#context-sources).
- The Start dictation button on the General page.
- `jargon://dictation/toggle`, `jargon://dictation/start` and `jargon://dictation/stop`, when
  "Let other apps start Dictation" is on (off by default). The URL selects a verb and nothing
  else: it cannot choose the target app, provider, mode or text. Matching is exact and
  case-sensitive; anything else (queries, extra path segments, other verbs) is ignored. Verbs that
  arrive within 400 ms of the previous accepted one are ignored. A URL that launches Jargon is
  dropped rather than queued.

These entries follow the saved preferences, which by default produce plain dictation.

## Recording and speech

- Audio is captured natively (CPAL) from the selected microphone ("System default" unless the user
  picks one under General > Microphone). No web audio API is used.
- A recording stops automatically at 120 seconds and is transcribed.
- Recognition runs in a separate worker process launched from the app binary. The model is loaded
  when needed and kept warm; after sleep or lock it is unloaded and reloaded on wake.
- Recognition output is not trimmed, corrected or rewritten. It becomes the **Original**.
- "Say it exactly" on the General page skips phrase swaps for the next recording.
- If no speech is recognised the session ends with "No speech recognized."

### Speech models

Models are downloaded separately; none ships with the app. The catalog is compiled into the app and
pinned by size and SHA-256:

| Model               | Engine               | Download | Notes                            |
| ------------------- | -------------------- | -------- | -------------------------------- |
| Parakeet V3 INT8    | ONNX (transcribe-rs) | 479 MB   | Recommended. "Fast and accurate" |
| Whisper Small       | whisper.cpp, F16     | 488 MB   | "Light and quick"                |
| Whisper Medium      | whisper.cpp, Q4_1    | 492 MB   | "Balanced"                       |
| Whisper Large Turbo | whisper.cpp, F16     | 1.62 GB  | "High accuracy"                  |
| Whisper Large       | whisper.cpp, Q5_0    | 1.08 GB  | "Most accurate"                  |

- Downloads come from this repository's `models-v1` GitHub release; redirects are followed only to
  hosts on an allowlist.
- An interrupted download resumes with an HTTP Range request from the partial file kept in the
  model folder's staging area. A server that answers with the whole file restarts it. The finished
  file must match its pinned SHA-256 or it is deleted. Partial files older than seven days, or for a
  model already installed, are removed at startup.
- Installation checks free space, verifies every file, and activates the model with an atomic
  rename. A finished download or import is then selected and loaded so dictation uses it at once;
  another installed model is chosen with **Use**.
- A model file can also be imported from disk, but only the exact pinned artifact is accepted.
- Selection and loading re-verify every file. A damaged selection leaves Jargon without a selected
  model and says so; model files are kept.
- Models cannot be changed while a recording is active.
- Whisper uses the CPU backend. Language and translation controls are not exposed.
- "Custom spellings" (Models page) gives Whisper models hints for names and terms; Parakeet does not
  support them.

## The recording pill

A small non-activating panel shows the session state wherever the user is working. It never takes
focus. Its bar colour shows the mode (white Dictation, blue Prompt, orange Command) and turns green
once text is pasted.

States: starting (permission, model load or microphone start), listening, transcribing, rewriting,
and a short final flash:

- **Inserted**, sometimes with a caveat such as "rewrite skipped", "check changes", "not
  connected", "sharing is off", "usage limit reached", "sign in again", "provider unavailable" or
  "too slow, sent as is".
- **Copied**, with the reason: "secure field", "focus changed", "no text field", "multi-line in
  terminal".
- **Copied, action needed**: "press ⌘V" (the paste was posted but nothing read it) or "allow
  Accessibility to paste".
- **Waiting for Send** in Jargon, **Review** in Jargon, **Cancelled**, or an error.

While a request carrying a window screenshot is in flight the pill shows "+ screenshot", and the
delivery flash adds "· with screenshot".

Once dictation is no longer active, the pill hides itself within 4 seconds without user action.
Ordinary flashes last at most 1.5 seconds.

## Delivery

After recognition (and after rewriting, if any), Jargon delivers the text to the app that was in
front when the shortcut was pressed.

1. If the text is empty, nothing is delivered.
2. If a secure text field is focused, or macOS Secure Event Input is on, the text is copied to the
   clipboard instead ("secure field").
3. If a different app is now in front, the text is copied ("focus changed").
4. If Jargon does not have Accessibility permission, the text is copied and the pill asks the user
   to allow Accessibility. The first such refusal in a launch brings Jargon's window forward with
   the fix.
5. If the target is a terminal and the text contains a line break, it is copied, because a pasted
   newline can run a command.
6. Otherwise Jargon pastes: it places the text on the clipboard, posts Command+V, and restores the
   previous clipboard.

The text is published as a pasteboard promise, so Jargon learns whether the target actually read
it. If nothing read it, the text stays on the clipboard and the pill says "press ⌘V"; Jargon never
claims a paste it cannot confirm. If the user copies something else meanwhile, Jargon leaves the
clipboard alone.

A Command result is pasted only into a focused element that takes text; otherwise it is copied
("no text field"). When Jargon itself was in front at the shortcut, plain dictation goes into the
focused Jargon field, or is copied; a rewrite stays in Jargon for review.

The most recent transcript can be copied from the menu bar ("Copy last transcript") for 15 minutes.

## Original, revisions and editing

Each session has an immutable Original and a current draft. Phrase swaps, spacing cleanup,
rewrites, restored history and manual edits each create a new revision with a label ("From a code
phrase", "Restored from history", "From Auto Prompt (selected text)", "Unsaved edits"). A result
that arrives for an older revision or a cancelled session is discarded.

On the General page a ready draft offers:

- Copy and insertion controls ("Use focused field for draft" from the menu bar chooses the target).
- **Add context**: selected text, focused window text, a reply, local OCR, a screenshot (see
  [Context sources](#context-sources)).
- **More tools**: spacing cleanup (a preview that removes repeated spaces only; every word and
  punctuation mark stays), "Remember a correction" (turns an edit into a saved phrase), and skill
  preparation for destinations.
- **Save to history** and **Save original**, when History is on.

## Personal phrases and code phrases

The library (Settings > Roles & library) holds up to 2,000 entries, stored as immutable versions in
the encrypted vault. Each entry is one of:

- **Phrase** ("Replaced with text"): when a trigger is said, the saved text is swapped in. Swaps are
  deterministic and happen on the Mac before any rewrite. "Swap in my phrases" (on by default)
  turns them on or off; "Say it exactly" skips them for one recording.
- **Definition** ("Just a definition"): background for rewriting, never typed out. It reaches a
  remote provider only if the user allowed "Your phrases" for that provider.
- **Code phrase**: a trigger that must be the whole utterance, said exactly. The saved text is
  pasted in its place, as written, and never rewritten. Nothing runs.

Entries can carry a topic; phrases tagged with a topic are also used when that topic is chosen
under "Topic". Entries keep
earlier versions, can be restored, and have "Should match" / "Should not match" examples and a
"Try a sentence" tester. Revoked entries never apply.

### Import and export

The library can be exported as a Jargon JSON file or a spreadsheet (CSV), either names and text only
or everything including examples. Import accepts files up to 5 MB and 5,000 rows, shows a preview
of every row with errors and conflicts, and adds rows only after the user confirms; imported rows
can be added turned off. Imported content is never evaluated or run.

Detail: [apps/desktop/crates/jargon-mappings/README.md](../apps/desktop/crates/jargon-mappings/README.md).

## Rewriting

### Settings that shape a rewrite

Under Settings > Roles & library:

- **Enhancement**: Low (default), Medium or High.
- **Prompt role**: who the Prompt key writes as. Built-in roles: General prompt engineer (default),
  Software engineer, Founder, Designer, Marketer, Physician / doctor, Lawyer, Researcher / academic,
  Product manager, Writer, Game developer, AI / agentic engineer, Social media & AI content creator,
  Data analyst / scientist, DevOps / SRE, AI image & video creator, Security engineer. Up to 24
  custom roles (name up to 60 characters, brief up to 2,000).
- **Command and rewrites are for**: People (default) or AI prompts.
- **Tone** (Keep mine, Neutral, Warm, Direct, Formal), **Format** (Keep mine, Paragraphs, Bullets,
  Numbered) and **Length** (Keep mine, Concise, Expanded). All default to Keep mine.
- **Spelling**: US or UK English.
- **Writing profiles**: named presets of these settings per topic. Profile text never becomes model
  policy.

The prompt Jargon sends is compiled natively from fixed policy text, these settings and the session
content, and every model response is validated against a schema before it can be used. Detail:
[design/prompt-compiler.md](design/prompt-compiler.md).

### Term matching

Prompt rewrites name terms of art from Jargon's bundled vocabulary when the request uses one of a
term's trigger words. **Term matching** (Models page) adds an optional model that also recognizes
the idea when the request describes it in other words. It is off by default.

- Two models, both from Minish Lab and MIT-licensed: **Small** (`potion-base-8M`, about 31 MB
  download, about 8 MB in memory) and **Large** (`potion-base-32M`, about 131 MB download, about
  32 MB in memory). Both are lookup tables that run on any Mac without a GPU; classifying a
  request takes well under a millisecond.
- A model downloads only when the user clicks Download; the files are pinned by revision, size
  and SHA-256 and stored with their license text. Download then turns that model on.
- The user can switch between downloaded models, turn term matching off, or delete a download.
  The choice is saved with the other preferences and the model is loaded again at launch, off the
  main thread.
- The row shows Downloading (with progress), Loading, In use, or the reason it failed (damaged
  files, a model that would not load, no download). A failure is never hidden: term matching is
  then off and the row says why.
- How it decides: the request's content words become one vector, and a classifier trained for
  that model on each term's examples, definition and plain paraphrases (against requests that
  should get no term) adds the single most likely term when its probability is at least 0.5
  (Small) or 0.4 (Large). Trigger matches come first; an `unless` trigger still vetoes. On
  held-back synthetic paraphrases that avoid every trigger word, Small adds the right term to
  about 9% and a wrong one to about 3%; Large adds the right term to about 13% and a wrong one to
  about 5%. Both added a term to about 1% of requests that needed none. It is a modest aid, not
  a replacement for the trigger words.
- Once loaded it applies to every route (on-device, local server, API keys, OpenRouter, signed-in
  and command-line tools), because it only chooses which terms the compiled request names. The
  request text never leaves the Mac for this.

### The hotkey rewrite flow (Prompt and Command)

1. The transcript is ready; phrase swaps have been applied.
2. If the transcript came from a code phrase or "Say it exactly", it is delivered as is.
3. Otherwise the request is compiled and sent to the selected text model.
   - Models on the Mac are called directly.
   - For a remote provider, the request waits for **Send** in Jargon unless the user has turned on
     automatic sending for that provider. Automatic sending is off for every provider by default.
     The Send panel shows what will be sent and offers "Always send hotkey rewrites to … without
     asking", which can be turned off again in Providers.
4. A Prompt rewrite that does not arrive within 45 seconds, or fails, is abandoned and the spoken
   text is delivered as dictated, with a pill note saying why.
5. A Command never falls back to pasting the spoken instruction. If the model returns nothing
   usable (no text, the instruction echoed back, or a result that rests on assumptions), the result
   stays in Jargon for review and the pill says so.
6. A result flagged for review is still delivered, with "check changes" on the pill.

One text model serves both Prompt and Command. Connecting a cloud provider while no other model
is chosen makes it the model for both, and the Providers page says so.

## Command

Command uses what is on screen as context for a spoken instruction ("reply to this", "make this
shorter") and pastes the result at the cursor of the app that was in front.

Before recording, in this order, Command requires:

1. "Let Command read the screen" turned on (Settings > General > Use what's on screen; off by
   default).
2. A connected text model.
3. Accessibility permission (to read selected and window text), or Screen Recording permission if
   the screenshot source is chosen.
4. For a remote text model, approval to share screen text with that model. For an API-key route this
   is the provider's "Selected text and screen text" setting in Providers; for other routes it is an
   approval of that exact route on the General page. A route on the Mac needs none. Approval never
   carries over to a different route.

Each failing check stops the Command before anything is captured and says how to fix it.

**What to read** has two choices:

- **Text and window** (default): the selected text, or, if nothing is selected, the text of the
  focused window, each read through Accessibility with a 750 ms limit. Window text that is shorter
  than 40 characters after its title line counts as no usable text.
- **Screenshot, reviewed**: a screenshot of the focused window that the user reviews and approves
  in Jargon before it is sent. Results from this source always wait in Jargon.

**Screenshots alongside text.** When the selected model reads images, Command also attaches a
screenshot of the focused window to the text it read, so apps with little readable text still work.
It is sent without a per-image prompt once Screen Recording, Command's screen access and that
provider's screenshot sharing are all on, and every such request is marked. The rule is in
[privacy.md](privacy.md#command-and-screenshots) and the decision table in
[design/model-capabilities-and-vision.md](design/model-capabilities-and-vision.md). If the
screenshot cannot be taken, the Command continues with text.

When there is no usable text: a model that reads images gets the screenshot alone, provided Screen
Recording and that provider's screenshot sharing are on (otherwise Command stops and names the one
to turn on); a text-only model stops with "Please select a vision-capable model to use this
capability." Image capability is never
guessed: it comes from the provider's model list or the adapter's pinned model, and unknown counts
as text-only. Models on the Mac and command-line tools are text-only.

**Review before inserting** (off by default) keeps every Command result in Jargon for review and
Copy instead of pasting it.

Detail: [design/contextual-reply.md](design/contextual-reply.md),
[design/model-capabilities-and-vision.md](design/model-capabilities-and-vision.md).

## Auto Prompt

Auto Prompt runs the Prompt rewrite on text already selected in another app. It is a macOS Services
item: select text, right-click, Services > **Auto Prompt with Jargon**.

- The selection is the Original. Phrase swaps, the Prompt role and the text model apply, under that
  provider's existing consent and automatic-sending setting.
- Empty selections and selections over 8,000 characters are refused, never truncated. Nothing is
  changed.
- The result replaces the selection through the Services reply. Jargon answers within 25 seconds
  (macOS gives up at 30).
- If the provider is waiting for Send, the rewrite takes longer than that, or the text is read-only,
  the prompt is kept in Jargon for Copy. It is never pasted later and is placed on the clipboard only
  when the user presses Copy. **Auto Prompt with Jargon (Copy)** is the entry for read-only text such
  as web pages and PDFs.
- A failure changes nothing in the other app.

Detail: [design/auto-prompt.md](design/auto-prompt.md).

## Context sources

Besides Command, a ready draft can take context explicitly, from the General page ("Add context")
or the menu bar. Each source is captured only when the user asks, is bound to the session, expires
if it becomes stale, and is shown before composing. Context is used only for rewrites, never in
plain dictation or "Say it exactly".

- **Selected text** ("Include selected text as context"): the current selection, through
  Accessibility, bounded in size. It is evidence for the draft; it does not allow replacing the
  source.
- **Focused visible text** ("Include focused visible text as context"): the visible text of the
  focused window, bounded, with omissions shown.
- **Reply** ("Draft reply from selected text"): drafts a reply to a selected message.
- **Local OCR** ("Read focused window with local OCR"): recognises the focused window's text on the
  Mac with Apple's Vision framework. Sending the recognised text is a separate decision.
- **Screenshot** ("Use focused window screenshot"): one window, captured with ScreenCaptureKit,
  reviewed and approved per image for that connection. Offered only for a model that reads images.

Detail: [design/contextual-reply.md](design/contextual-reply.md).

## Providers

Text models are chosen in Settings > Providers and Settings > Models:

- **On this Mac**: downloaded GGUF models run with a pinned llama.cpp build (Qwen3 4B, Qwen2.5
  1.5B, Granite 4.0 Micro, Phi-4 Mini, Mistral 7B, Qwen2.5 7B), or a model from a running Ollama or
  LM Studio server on the loopback address. Nothing leaves the Mac.
- **API keys**: OpenAI, Anthropic, OpenRouter. Keys are kept in the macOS Keychain.
- **Sign in with ChatGPT**: uses the user's ChatGPT plan.
- **Your own CLI**: a command-line AI tool the user installed and signed in to: Claude Code, Codex,
  Grok, Antigravity, Gemini CLI, Cursor CLI, OpenCode, GitHub Copilot CLI, Qwen Code or Kimi Code.
  The Providers page shows for each tool whether its tools are turned off, read-only or only asked
  not to run, and whether it keeps no transcript or may keep one. A tool's own error or usage-limit
  text is shown when a request fails, including after a hotkey rewrite. First run offers one tile
  for whichever tools are installed.

Remote providers receive only what the user allowed, per data class: "Your text", "Your writing
style settings", "Your phrases", "Selected text and screen text", "Screenshots of your focused
window", "Names of your connected apps". A failed request is not retried automatically.

Detail: [providers.md](providers.md), [design/cli-providers.md](design/cli-providers.md).

## Destinations and skills

Settings > Roles & library > Destinations lists apps and projects and the skills and commands Jargon
may mention when preparing a prompt for them. Entries are added by hand, from a file, or by reading
the names and descriptions of a Codex project's skills. Jargon can prepare a prompt that names a
skill; the user copies or inserts it.

An optional, experimental Codex skill destination can run one reviewed skill in a separate, isolated
Codex profile that the user signs into on their own. Jargon never copies an existing login. Each
run is a separate, one-time approval showing the exact skill file, request and model. Copy and
Insert never run a skill.

## History

History is off by default ("History is off. Yours to turn on.").

- When on, a draft or its Original is saved only when the user presses **Save to history** or
  **Save original**.
- Saved text is kept in a separate encrypted store for 1 day, 7 days (default) or 30 days, and is
  removed when it expires. Shortening the period also removes older text.
- An entry can be copied, exported to a file, or restored as a new draft for review. Restoring runs
  nothing and inserts nothing.
- "Delete all saved text" removes everything; "Turn off history" also deletes everything saved.
  Jargon keeps no backups of saved text. Exported files are outside Jargon's retention.

## First run

The first-run flow has eight steps, resumable after a relaunch:

1. Introduction.
2. **Microphone**: "Allow microphone" triggers the macOS prompt; audio stays on the Mac.
3. **Speech model**: downloads the recommended model ("Downloads once. Then it works offline.").
4. **Accessibility**: "Allow Accessibility" so Jargon can type into apps. If macOS still reports
   Jargon as untrusted (common after a rebuild), the step offers a relaunch and explains removing
   and re-adding Jargon in System Settings.
5. **Modes**: "Three ways to talk", with the shortcuts.
6. **Rewrite provider**: optionally connect a text model, with its consent choices.
7. **Practice**: try dictation on a practice field.
8. **Ready**.

## Settings

The Settings window has these pages:

- **General**: start dictation, the current draft and its tools, Shortcuts, "Use what's on screen"
  (Command setup), Microphone, "Swap in my phrases", and Open at login.
- **Roles & library**: rewrite settings and Prompt roles, the phrase library, Topic, Writing
  profiles, Destinations, Import and export.
- **Code phrases**: create, test and review code phrases.
- **History**: saved text and retention.
- **Models**: speech models, models on the Mac for rewriting, Ollama and LM Studio, Term
  matching, and Custom spellings.
- **Setup health**: the state of Microphone, Speech model, Dictation shortcut, Accessibility, Text
  model, Prompt and Command shortcuts, Command screen access and Screen Recording, each with its
  fix; "Run setup again".
- **Providers**: connect and configure rewrite routes and their consent.
- **Advanced**: settings Backup / Restore / Reset preferences, Diagnostics, Practice, and Reload
  the window.
- **About**: version and acknowledgements.

Preferences are stored in the encrypted vault. If it cannot be opened, the app says so and offers
Reopen; settings that need storage are disabled until then.

## Permissions

Jargon asks for each macOS permission only for the feature that needs it.

| Permission       | Needed for                                                                       | Requested from                                                  |
| ---------------- | -------------------------------------------------------------------------------- | --------------------------------------------------------------- |
| Microphone       | Recording                                                                        | First run, or the first recording (macOS prompt)                |
| Accessibility    | Pasting (posting Command+V), reading selected and window text, key-tap shortcuts | First run, Setup health, or the fix shown after a refused paste |
| Screen Recording | Command screenshots and the Screenshot source                                    | Settings > General > Use what's on screen                       |

Without Accessibility, dictation still works and the text is copied instead of pasted. Without
Screen Recording, Command still works from text. A pending microphone prompt times out after
120 seconds and the recording does not start.

## Sleep, lock and quit

On system sleep, screen lock, a switch to another user session, quitting, or closing the main
window, Jargon purges in-flight work: it cancels recording, recognition and provider requests,
clears the session's transcript, drafts, captured context, screenshots, OCR results, prepared
requests, pending pastes and the last-transcript copy, suspends the History store, unloads the
speech model, and clears diagnostics events. A display configuration change does the same but keeps
the microphone device. Shortcuts resume on wake or unlock and the speech model is loaded again in
the background.

## Diagnostics

Settings > Advanced > Diagnostics, on by default, keeps local operational events: stage, outcome code, timing and
version numbers, each with a random request ID. It never records text, audio, images, window
titles, URLs, keys or target fingerprints. Events are kept for up to seven days and 10 MiB, can be
turned off or cleared, and are never uploaded. Export shows the exact JSON first and writes it only
to a file the user chooses.

## Settings backup and updates

- **Backup / Restore**: the encrypted settings store can be backed up to and restored from a file.
  The backup stays encrypted with the store's key, which is kept in this Mac's Keychain.
- **Reset preferences** returns every preference to its default after a confirmation.
- **Updates**: the app contains a signed, offline update path (install from a chosen file, with a
  backup checkpoint and a way back to the previous version). It never checks the network or installs
  on its own. Builds from this repository have no release signing key configured, so the path is
  unavailable and the Updates section is hidden.

## Open at login

"Open at login" registers a login item. If macOS needs approval, the row says to approve Jargon in
System Settings > General > Login Items.

## iOS

`apps/ios` is a separate Swift app built around a custom keyboard, for iOS 26 or later. It offers
Plain, Prompt, Command and Auto Prompt with on-device speech recognition, and ports the desktop's
phrase mappings, roles and prompt wording. See [apps/ios/README.md](../apps/ios/README.md).
