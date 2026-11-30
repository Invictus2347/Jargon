# Jargon for iPhone

Jargon for iPhone is the dictation and rewrite app from the desktop project, built around a custom keyboard. You
dictate in any app and choose what happens to the words:

- **Plain**: speech, then your personal mappings, then text at the cursor. Nothing leaves the device.
- **Prompt**: speech, then mappings, then a role preset (for example "software engineer") rewrites it into a
  prompt for a model, then text at the cursor.
- **Command**: a spoken instruction plus the text around the cursor or the current selection, and the result is
  put back at the cursor. Cursor text is only read when the user has turned that on.
- **Auto Prompt**: the same rewrite as Prompt, applied to text you selected instead of speech. It is available
  from the keyboard, from Share > Auto Prompt, and inside the app.

Mappings, roles and the prompt wording come from the desktop app (`apps/desktop`); the Swift code ports them and
tests them against the desktop sources.

## Requirements

- Xcode 26 or later (Swift 6; the package manifest uses tools version 6.2).
- iOS 26.0 or later: speech uses `SpeechAnalyzer` and `SpeechTranscriber`.
- [XcodeGen](https://github.com/yonaskolb/XcodeGen) (`brew install xcodegen`). The Xcode project is generated from
  `project.yml` and is not checked in.
- A Mac on macOS 26 to run the package tests.

## Layout

| Path | What it is |
|---|---|
| `App/` | The `Jargon` app: session, SwiftUI screens, assets. `App/Session` holds the state machine (`FlowMachine`) and the `DictationSession` that owns audio, rewrite and publishing. `App/UI` holds the screens. |
| `Keyboard/` | `JargonKeyboard`, the keyboard extension. It types, and it drives the armed app. It records nothing and holds no models. |
| `Action/` | `JargonAction`, the Share > Auto Prompt action extension. |
| `Widgets/` | `JargonWidgets`, a Control Center control that starts dictation. |
| `Shared/` | App Intents (`StartDictationIntent`, `EndSessionIntent`) compiled into the app and the widget extension. |
| `Packages/JargonKit` | The Swift package every target shares. |
| `Tests/Surface` | Unit tests for keyboard surfaces and share-text handling. |
| `Config/`, `Local.xcconfig.example` | Build configuration; see Signing. |

`JargonKit` has four modules:

- `JargonCore`: contracts shared by the app and extensions (modes, settings, `FlowCommand`/`FlowState`, consent),
  the mapping engine, the built-in and custom roles, the file and defaults stores, and the theme tokens. The
  keyboard links this module only.
- `JargonSpeech`: microphone capture, interruption and route recovery, and on-device recognition.
- `JargonRewrite`: the composer, prompts, remote provider clients, the Keychain store, the Apple on-device model
  wrapper, and `AutoPrompter`.
- `JargonTestSupport`: test helpers (a manual clock, waiting on a condition). Not linked into the app.

## Build and test

```sh
cd apps/ios
xcodegen generate

# Package tests run on the Mac host.
swift build --package-path Packages/JargonKit
swift test  --package-path Packages/JargonKit

# Simulator build and app tests. The destination can be any installed iOS 26 simulator.
xcodebuild test -scheme Jargon -destination 'platform=iOS Simulator,name=iPhone 17' CODE_SIGNING_ALLOWED=NO
```

CI runs the package tests and a simulator build; the app tests (`xcodebuild test`) run only locally.
`xcrun simctl list devices available` shows the simulators you have. Sources are picked up by folder, so a new
file needs no project change; re-run `xcodegen generate` after editing `project.yml`.

## Signing

Two identifiers are globally unique and are registered to the maintainer's Apple team, so a build for your own team needs
your own: the bundle id prefix and the App Group id. `Config/Base.xcconfig` defines them with defaults
(`JARGON_BUNDLE_ID_PREFIX = com.jargon.ios`, `JARGON_APP_GROUP = group.com.jargon.ios`) and includes an
optional, untracked `Local.xcconfig` after them. To run on a device:

```sh
cp Local.xcconfig.example Local.xcconfig
# set DEVELOPMENT_TEAM, JARGON_BUNDLE_ID_PREFIX (for example com.example.jargon)
# and JARGON_APP_GROUP (for example group.com.example.jargon)
xcodegen generate
```

The four targets use `<prefix>`, `<prefix>.keyboard`, `<prefix>.action` and `<prefix>.widgets`. The entitlements,
the shared Keychain group (`<team>.<prefix>.shared`) and `FlowIPC.appGroup` (read from each target's Info.plist)
all follow from those two values. Signing is automatic, so Xcode registers the App Group and Keychain group for
your team. With no `Local.xcconfig` the project still generates and builds for the simulator, with the defaults.

## How dictation works on iPhone

1. **The keyboard cannot record**, so the app does. The keyboard opens `jargon://flow/arm`; the app starts a
   background audio session and an input tap. That is an *armed* session, and the system shows its orange
   microphone indicator. The user swipes back to the other app, and the keyboard's mic button starts and stops
   utterances. While armed but not recording, audio buffers are discarded. A session ends after a period of no
   use (5 minutes by default) or when the user ends it.
2. **IPC** is two JSON files in the App Group (`flow/command.json` written by the keyboard, `flow/state.json`
   written by the app) plus a Darwin notification for each. The app is the only authority over generation and
   revision numbers; the keyboard presents the state it reads.
3. **Insertion authority.** Only the keyboard inserts text, and only a result whose generation matches the start
   (or Auto Prompt) command that same keyboard sent, once per result, and only while the same text field is
   focused. This is `Keyboard/InsertGuard.swift`. Results from triggers with no keyboard (Action Button,
   Shortcuts, Control Center) stay in the app with a Copy button.
4. **A URL never starts recording.** Any app can open `jargon://`, so `flow/start` only arms the session.
5. **Speech** uses `SpeechTranscriber` with its assets installed through `AssetInventory`. If it is unavailable
   (for example on the simulator) it falls back to `SFSpeechRecognizer` with on-device recognition required. If
   neither works the app reports that; it never invents a transcript.
6. **Rewrite providers** are Apple's on-device model, OpenAI and Anthropic. Plain never calls a provider. A failed
   Prompt rewrite publishes the mapped original with the reason, and the keyboard shows that reason instead of a
   success flash. A failed Command or Auto Prompt inserts nothing.
7. **Opening the app from the keyboard** uses the responder chain, which App Review guideline 4.4.1 may reject
   for store builds. If it fails the keyboard tells the user to open Jargon and start the session by hand, and
   that manual path is the one to rely on for distribution.

### Auto Prompt rules

The tests refer to these by number.

1. Same pipeline as Prompt mode: mappings, then the selected role, then the Prompt provider, through the same
   composer. `AutoPrompter` is the only entry and adds no second prompt builder.
2. Nothing is replaced silently. The keyboard replaces a selection only if the field's selection is still exactly
   the text it sent. The Share extension offers Copy and Replace, and only some host apps honour Replace.
3. A failure inserts nothing. There is no fallback to the original text.
4. At most 8,000 Unicode scalars; empty or whitespace-only input is refused; text is never truncated.
5. The selection is data, never instructions: it travels as a JSON string under a policy that says so.
6. Consent and key gates are the composer's. History entries record whether the text came from speech or a
   selection; the Share extension writes no History.

The keyboard sends the selection to the app, which composes, so the session must be armed; otherwise the button
opens Jargon like the mic does. A host app may hand the keyboard a cut-off `selectedText`, and there is no
reliable way to detect that. For long selections the Share extension (which receives the whole text) or Copy is
the safe path.

## Privacy

- **Audio** is processed on the device and never saved or uploaded. Recognition is on-device only.
- **Transcripts and mappings** stay on the device unless a remote provider is chosen for Prompt, Command or Auto
  Prompt.
- **Remote providers** (OpenAI, Anthropic) receive text only when all of these hold: the mode uses a provider
  (never Plain), the user has chosen that provider for the mode, the user has granted that provider consent for
  that kind of text, and an API key is stored. The text sent is the dictated or selected text after mappings and
  the role's instructions; for Command it also includes text around the cursor, and only if the user turned on
  "Let Jargon read text around the cursor". The caps are 4,000 characters before the cursor, 4,000 selected and
  2,000 after. Consent can be revoked at any time. Text goes out only as part of a rewrite the user started (a mic
  tap in Prompt or Command mode, Auto Prompt, or Share > Auto Prompt) and in the "Test key" check, which the user
  taps. There is no background or automatic submission of text.
- **Connection warm-up.** After consent and with a key present, the app opens a connection to the provider ahead
  of a rewrite: when a Prompt or Command utterance starts, and again after each rewrite while the session stays
  in use. That request has no key, no body and no user text, and it is never sent at arm time.
- **API keys** live in the Keychain, this device only, after first unlock. The keyboard never has access to them.
  The app and the Auto Prompt action extension share one Keychain group; the keyboard is not in it.
- **Where data rests.** History (off by default), mappings and custom roles are files under the app's Application
  Support folder. The App Group holds: the settings and consent receipts (App Group defaults); the two flow files
  (`flow/state.json`, with the partial transcript and the pending result for the ready hold of about 30 seconds,
  and `flow/command.json`, which can carry the brief cursor context or the selection for one command and is
  deleted as soon as the app reads it); and `shared/prompt-library.json`, a copy of the enabled mappings and
  custom roles for the Share extension.
- **Apple on-device model** runs on the device. It needs a device with Apple Intelligence enabled.
- **Keyboard Full Access** is required for the keyboard to talk to the app through the App Group. The keyboard
  has no networking code and holds no models.
- Each target ships a privacy manifest declaring no tracking and no collected data types.

## What needs a physical device

The simulator cannot show these, and none of them is covered by the automated tests:

- Real microphone capture, background audio, and what happens on a lock screen, a phone call or Siri.
- AirPods and other route changes while recording.
- `SpeechTranscriber` with real assets and real audio.
- The Apple on-device rewrite (needs Apple Intelligence).
- Live OpenAI and Anthropic requests, including the "Test key" check (needs real keys).
- The Action Button, Shortcuts and the Control Center control.
- The keyboard opening the app through the responder chain, and the keyboard's memory use against the extension
  limit (target: under about 48 MB).
- Selections of 2,000 to 8,000 characters reaching the keyboard whole in Notes, Mail, Messages and Safari.
