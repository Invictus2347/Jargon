# Shortcuts on any keys

Jargon's three entry shortcuts (Dictation, Prompt and Command; defaults Control+Shift+Space, Control+Shift+P and Control+Shift+C) can be recorded on almost any combination of keys on a Mac keyboard, with either hold-to-talk (the default) or press-to-toggle behaviour. This document describes the shortcut model, how keys are matched without disturbing typing, and how missing permission is reported.

## What can be a shortcut

- A modifier plus any key, including fn/Globe, punctuation, Escape, Delete, Home/End, Page Up/Down, F1 to F20 and the keypad.
- Two modifiers held together, including fn/Globe, Caps Lock, and left- or right-specific modifiers (for example Right Command + Right Option).
- Two ordinary keys pressed together (for example J+K).

A single key or a single modifier is never a shortcut, because it would fire while typing (`keys.rs`, `src/shortcut.ts`).

## Physical keys

A stored accelerator ("Control+Shift+Space", "RightAlt+RightSuper", "Fn+J", "J+K") parses into a `Combo` in `src-tauri/src/keys.rs`: which modifier families must be held, on which side, and which ordinary keys by macOS virtual key code. Matching uses physical keys, so non-US layouts work; labels are rendered for the current layout by `src-tauri/src/shortcut_label.rs` and `src/shortcut.ts`. Accelerators stored before this model existed parse unchanged.

## Two matching paths

Combos Carbon can express (generic modifiers plus one key it knows) stay Carbon global hotkeys. Everything else is matched by a native key event tap (`src-tauri/native/shell.m`) that feeds each event to a pure Rust state machine and applies its verdict. The state machines make no OS calls and are unit tested:

- `chord.rs` handles modifier-only chords. The chord is pressed when the held modifiers become exactly the shortcut and released when they stop matching. If a non-modifier key goes down within 150 ms of the press (`TYPED_WINDOW`), the user was typing a shortcut such as Option+Command+C, and the press is cancelled. Extra modifiers disarm the chord until every modifier is released.
- `keytap.rs` decides, for every event the tap sees, whether it passes, is swallowed, or is briefly held. Modifier events always pass. A key passes untouched unless it completes a shortcut. For a two-key chord, the first key is held only while nothing else is down and for at most 50 ms (`PAIR_WINDOW`); any following event, or the window ending, replays it first and in order, so typing is never lost. Holding was chosen over passing the key through and deleting it afterwards, because a synthetic Delete is wrong wherever the key is not text (vim, games, web app shortcuts, terminals). Lost events are reconciled against the hardware state after 200 ms of quiet.

The tap observes key codes and flags only. Keystrokes are not logged, stored or sent.

## Permission

macOS shows Jargon these key events only with Accessibility allowed. Without it, a tap-matched shortcut is reported as not active, with the reason and where to fix it (`shell/bindings.rs`); it is never shown as working. Carbon shortcuts do not need this permission.

## System shortcuts

Shortcuts the system already uses are warned about, never refused (`shortcutWarnings` in `src/shortcut.ts`): for example ⌘Q, ⌘Space, ⌃Space, screenshot keys and Mission Control keys. Shortcuts that include fn get a note that fn alone may also show emoji, start dictation or switch input source; Caps Lock shortcuts get a note that Caps Lock still toggles capitals; two-key chords get a note about the 50 ms window, and a further note when the two letters are commonly typed one after the other.
