import { Icon } from "../../Icons";
import type { AppState } from "../../useAppState";
export function InputSection({ app }: { app: AppState }) {
  const {
    settings,
    busy,
    active,
    input,
    inputs,
    inputInventory,
    savePreferences,
  } = app;
  return (
    <section className="section" aria-labelledby="sound-heading">
      <h2 className="section-label" id="sound-heading">
        Input
      </h2>
      <div className="group">
        <div className="row">
          <label className="row-label" htmlFor="microphone">
            <span>Microphone</span>
          </label>
          <div className="row-control">
            <button
              type="button"
              className="quiet icon-only"
              title="Refresh microphones"
              aria-label="Refresh microphones"
              disabled={active || busy || inputInventory.pending}
              onClick={inputInventory.refresh}
            >
              <Icon name="refresh" size={14} />
            </button>
            <select
              id="microphone"
              value={input}
              disabled={active || busy}
              onChange={(e) =>
                void savePreferences({
                  input_device_id: e.target.value || null,
                })
              }
            >
              <option value="">System default</option>
              {input && !inputs.some((d) => d.id === input) && (
                <option value={input} disabled>
                  Unavailable. Choose another.
                </option>
              )}
              {inputs.map((d) => (
                <option key={d.id} value={d.id} title={d.id}>
                  {d.name}
                  {d.isDefault ? " (default)" : ""}
                </option>
              ))}
            </select>
          </div>
        </div>
        <label className="row">
          <span className="row-label">
            <span>Swap in my phrases</span>
            <small>Your saved phrases expand as you speak</small>
          </span>
          <input
            type="checkbox"
            checked={settings?.preferences.mappings_enabled ?? true}
            disabled={active || busy || !settings?.persistent}
            onChange={(e) =>
              void savePreferences({
                mappings_enabled: e.target.checked,
              })
            }
          />
        </label>
      </div>
      {inputInventory.error && (
        <p className="footnote" role="alert">
          Couldn’t refresh microphones. {inputInventory.error}
        </p>
      )}
    </section>
  );
}
