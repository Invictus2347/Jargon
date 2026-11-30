# Browser preview

Every screen and state of the UI in a plain browser, with no native app and a fake Tauri bridge.
It is dev-only: it exists only under `VITE_PREVIEW=1 vite` and is absent from `bun run build`
(`scripts/preview-isolation.test.mjs` guards the wiring).

```sh
cd apps/desktop
bun run preview:ui                            # http://127.0.0.1:1431/?preview  (index of every state)
bun run preview:shots -- --out /tmp/shots     # PNG of every state (needs Playwright, see below)
```

The preview shows layout and copy. It does not record, transcribe, insert text or reach a provider,
so it is not evidence that any of those work.

## URL scheme

All parameters are optional and can be combined: `?preview&screen=firstrun&step=3&theme=dark`.
`src/preview/scenario.ts` is the source of truth.

| Parameter    | Values                                                                                                                                                                                                                                             |
| ------------ | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `screen`     | `main` (default when `page` or `phase` is given), `firstrun`. With no `screen`, `page`, `phase`, `step` or `overlay`, the index page is shown.                                                                                                     |
| `page`       | `general jargon code-phrases history models setup-health providers advanced about`                                                                                                                                                                 |
| `step`       | `0`-`7` first-run step (implies `screen=firstrun`)                                                                                                                                                                                                 |
| `overlay`    | `starting loading listening limit transcribing rewriting inserted inserted-note copied copied-reason review cancelled error`, optionally prefixed `prompt-` or `command-` to set the session mode; `demo` plays a full dictation; `idle` is hidden |
| `zoom`       | overlay only: pixel-scale the frame, e.g. `2`                                                                                                                                                                                                      |
| `phase`      | dictation state behind the main window: `idle recording transcribing ready failed cancelled`                                                                                                                                                       |
| `entry`      | `plain prompt`: a synthetic native session-entry receipt                                                                                                                                                                                           |
| `theme`      | `light` or `dark` (rewrites `prefers-color-scheme` rules, so it works without changing the OS setting)                                                                                                                                             |
| `mic` / `ax` | `granted denied not_requested unavailable` / `granted off`                                                                                                                                                                                         |
| `models`     | `mixed` (installed, downloading, error, selected; default on the Models page), `ready` (default elsewhere), `none`                                                                                                                                 |
| `providers`  | `mixed all none`                                                                                                                                                                                                                                   |
| `servers`    | `both ollama empty stopped none`: what the "Use a model from Ollama or LM Studio" block finds (`stopped`: installed, not running)                                                                                                                  |
| `history`    | `full empty`                                                                                                                                                                                                                                       |
| `axflow`     | `stale relaunched`: first run, Accessibility requested but not yet trusted                                                                                                                                                                         |
| `rewrite`    | `ready done stall`: first run, a saved rewrite provider / a finished practice rewrite / a rewriter that never answers                                                                                                                              |
| `persona`    | `prompts messages email`: first run, the "I mostly write" choice                                                                                                                                                                                   |
| `rep`        | first-run practice repetition index                                                                                                                                                                                                                |

First-run steps, from `FIRST_RUN_STEPS` in `src/firstRunLogic.ts`: 0 hook, 1 microphone, 2 model,
3 accessibility, 4 modes, 5 rewrite, 6 practice, 7 ready. A deep link writes the saved step
(`jargon.first-run.step`), the same key a relaunch resumes from. Defaults follow the step: the
microphone is granted after step 1, a model is installed after step 2 and Accessibility is granted
after step 3.

In first-run practice, hold Alt+Space in the page to stand in for the Dictation shortcut, or Alt+P
for the Prompt shortcut. Dictation, model download, permission requests and settings saves run
against the fake layer.

## Where things live

- `src/preview/handlers.ts`: one fake handler per native command. Commands without a handler reject
  with "Not available in the browser preview" and are recorded in `window.__previewMissing`.
- `src/preview/fixtures.ts`: fake data. `scenario.ts`: URL parsing. `states.ts`: the state list that
  drives the index page and the screenshot script. `boot.tsx`: seeds first-run storage from the URL.
- `src/preview/driver.ts`: reaches the requested page or first-run step by clicking the real UI (nav
  buttons, the "STEP n OF m" text, and forward buttons `[data-preview-next]`, `.setup-next`,
  `.setup-panel .primary`). A redesigned onboarding should keep that text or put
  `data-preview-next` on its forward button.
- `src/preview/OverlaySurface.tsx`: the recording pill is a native panel in the app
  (`src-tauri/native/shell.m`, 40 pt tall; states from `src-tauri/src/pill.rs`), so the preview
  re-creates it in the DOM at real size. Keep it in step with the native files.

## Screenshots

`scripts/preview-shots.mjs` starts Vite itself unless one is already answering, reads the index, and
writes one 2x PNG per state plus `report.json` (page errors and commands without a handler).
Playwright is not a project dependency; it is loaded from `PLAYWRIGHT_PATH`, the project, or the
global npm root. Options: `--out`, `--only <text>`, `--width` / `--height` (default 1100x760),
`--viewport-only`, `--port` (default 1431), `--url`.

## What cannot be previewed

Real window chrome and vibrancy, the menu bar item and native panel behaviour, macOS permission
dialogs and System Settings, real audio and levels, insertion into other apps, and Keychain.
Contextual panes (selected text, window text, OCR, screenshot, reply, invocation) are shown in
their default "off" state only. The screen-context status is mocked as a command-line rewriter that
has not been approved for screen text, with Screen Recording off.
