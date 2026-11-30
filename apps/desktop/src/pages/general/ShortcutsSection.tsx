import { ModeSummary } from "../../ModeSummary";
import { ShortcutRecorder } from "../../ShortcutRecorder";
import { AUTO_PROMPT, modeShortcuts } from "../../modes";
import { shortcutProblems } from "../../readiness";
import type { AppState } from "../../useAppState";
export function ShortcutsSection({ app }: { app: AppState }) {
  const {
    settings,
    shell,
    busy,
    active,
    commandStatus,
    openCommandSetup,
    savePreferences,
  } = app;
  return (
    <section className="section" aria-labelledby="shortcut-heading">
      <h2 className="section-label" id="shortcut-heading">
        Shortcuts
      </h2>
      <ModeSummary
        className="group"
        compact
        showPillNote={false}
        inactive={{
          dictation: !!shell && !shell.shortcut_registered,
          prompt:
            !!settings?.preferences.prompt_shortcut &&
            !!shell &&
            !shell.prompt_shortcut_registered,
          command:
            !!settings?.preferences.contextual_shortcut &&
            !!shell &&
            !shell.contextual_shortcut_registered,
        }}
        commandSetup={{
          ready: commandStatus.ready,
          onOpen: openCommandSetup,
        }}
        shortcuts={modeShortcuts(
          settings?.preferences ?? null,
          shell?.shortcut,
        )}
        renderKey={(mode) => {
          const shortcutDisabled = busy || active || !settings?.persistent;
          if (mode.id === "dictation")
            return (
              <ShortcutRecorder
                id="shortcut-dictation"
                label="Dictation shortcut"
                value={settings?.preferences.dictation_shortcut ?? null}
                disabled={shortcutDisabled}
                onChange={async (next) => {
                  if (next)
                    await savePreferences({
                      dictation_shortcut: next,
                    });
                }}
              />
            );
          const field =
            mode.id === "prompt" ? "prompt_shortcut" : "contextual_shortcut";
          return (
            <ShortcutRecorder
              id={`shortcut-${mode.id}`}
              label={`${mode.name} shortcut`}
              clearable
              value={settings?.preferences[field] ?? null}
              disabled={shortcutDisabled}
              onChange={async (next) => {
                await savePreferences({ [field]: next });
              }}
            />
          );
        }}
      />
      <div className="group">
        <div className="row">
          <span className="row-label">
            <span>Extra Dictation key</span>
            <small>
              Optional second key that pastes exactly what you said.
            </small>
          </span>
          <div className="row-control">
            <ShortcutRecorder
              id="shortcut-extra-dictation"
              label="Extra Dictation key"
              clearable
              value={settings?.preferences.plain_shortcut ?? null}
              disabled={busy || active || !settings?.persistent}
              onChange={async (next) => {
                await savePreferences({ plain_shortcut: next });
              }}
            />
          </div>
        </div>
        <div className="row">
          <span className="row-label">
            <span>{AUTO_PROMPT.name}</span>
            <small>{AUTO_PROMPT.howTo}</small>
            <details className="inline-more">
              <summary>More</summary>
              <p>{AUTO_PROMPT.blurb}</p>
            </details>
          </span>
        </div>
        {shortcutProblems(shell).map((problem) => (
          <p role="alert" className="footnote" key={problem}>
            {problem}
          </p>
        ))}
        <label className="row">
          <span className="row-label">
            <span>Hold or press</span>
            <small>Applies to all three keys.</small>
          </span>
          <select
            value={settings?.preferences.shortcut_behavior ?? "hold"}
            disabled={busy || active}
            onChange={(e) =>
              void savePreferences({
                shortcut_behavior: e.target.value as "hold" | "toggle",
              })
            }
          >
            <option value="hold">Hold to talk</option>
            <option value="toggle">Press to start and stop</option>
          </select>
        </label>
        <div className="row">
          <span className="row-label">
            <span>Cancel recording</span>
          </span>
          <kbd>Esc</kbd>
        </div>
        <label className="row">
          <span className="row-label">
            <span>Let other apps start Dictation</span>
            <small>
              Lets links like jargon://dictation/toggle start a recording. Off
              by default.
            </small>
          </span>
          <input
            type="checkbox"
            checked={settings?.preferences.external_trigger ?? false}
            disabled={busy || active || !settings?.persistent}
            onChange={(e) =>
              void savePreferences({
                external_trigger: e.target.checked,
              })
            }
          />
        </label>
      </div>
      <p className="footnote">
        Audio stays in memory and is discarded after each recording. The
        recording pill always shows. The defaults avoid ⌥Space and ⌃⌥, which
        other apps and VoiceOver use.
      </p>
      {!shell?.shortcut_registered && !shell?.shortcut_error && (
        <p className="footnote" role="status">
          Starting menu controls…
        </p>
      )}
      {(shell?.cancel_shortcut_error || shell?.panel_error) && (
        <p className="footnote" role="alert">
          {shell.cancel_shortcut_error || shell.panel_error}
        </p>
      )}
    </section>
  );
}
