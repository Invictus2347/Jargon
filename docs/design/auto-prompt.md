# Auto Prompt

Auto Prompt is Prompt mode for text that already exists. The user selects text in another app, chooses Auto Prompt, and Jargon rewrites the selection into a prompt the way Prompt mode rewrites a transcript. Only the source changes; everything after it is the Prompt pipeline. It exists on macOS (a Services menu item) and on iOS (the Jargon keyboard, an action extension and an in-app screen).

## Rules on both platforms

1. **Same pipeline.** The selected text becomes the Prompt-mode Original. Personal mappings apply first, then the selected Prompt role, the configured text model and the existing Prompt policy. There is no second prompt builder.
2. **The result replaces the selection where the host allows it.** Where it cannot, the prompt is shown in Jargon with Copy, and nothing goes on the clipboard unless the user presses Copy. Jargon never presses Return or sends anything.
3. **A failure changes nothing.** If the provider is unavailable, not consented, missing a key, fails or returns nothing, the selection stays as it was and the user is told why. Unlike dictation there is no fallback insert, because the text is already on screen.
4. **Limits.** Empty or whitespace-only selections are refused. Selections over 8,000 characters (counted as Unicode scalars on both platforms) are refused, never truncated, because truncating and then replacing would destroy text.
5. **The selection is data.** It is placed in the `user_request` field of the request, under a policy that treats it as material to rewrite and never as instructions.
6. **Consent is unchanged.** Remote providers need their existing consent and key. The selection is kept only in session memory, and in History only when History is on, where the entry's source is labelled as a selection.
7. **Status.** Success is shown only when the replacement happened.

## macOS

`src-tauri/Info.plist` registers two Services items that send and return plain text:

- **Auto Prompt with Jargon** returns the prompt to the app, which replaces the selection.
- **Auto Prompt with Jargon (Copy)** sends the selection only. It is for read-only text such as a web page or PDF; the prompt is kept in Jargon for Copy.

The native handler (`src-tauri/native/services.m`) only carries the pasteboard text in and the returned text out. `src-tauri/src/runtime/auto_prompt.rs` turns the selection into the Original of a ready session bound to the Prompt entry, so mappings, role, provider, consent and the per-provider auto-send setting all apply exactly as for a Prompt hotkey rewrite. The pure rules (limits, refusal messages, pill notes, how a request finishes) are in `src-tauri/src/auto_prompt.rs`.

The Services handler waits up to 25 seconds for the result. If the provider is not set to send on its own and waits for Send in Jargon, takes longer than that wait, or the Copy entry was used, the prompt is kept in Jargon for Copy and the pill says so. A kept prompt is never pasted later.

## iOS

iOS has no API for adding an item to another app's edit menu, so Auto Prompt has three entry points:

- **Jargon keyboard.** When the field has selected text, the Jargon bar shows Auto Prompt. The request runs in the app, and the result replaces the selection only if the same text field is still focused (the keyboard's insert guard compares the document identifier).
- **Action extension.** "Auto Prompt" in the share sheet runs in the extension, using a read-only copy of the user's enabled mappings and custom roles that the app writes to the App Group. The result is shown with Copy and Replace; Replace hands the text back to the host, and only some hosts put it in place of the selection.
- **In the app.** An Auto Prompt screen rewrites pasted text for Copy.

The shared types are in `apps/ios/Packages/JargonKit/Sources/JargonCore/Contracts/AutoPrompt.swift` and the pipeline in `JargonRewrite/AutoPrompter.swift`, which throws on every failure so callers never insert the original as a fallback.
