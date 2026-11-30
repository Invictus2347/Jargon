import { Icon } from "../Icons";
import { ComposeControls } from "../CompositionPane";
import { MappingLibrary } from "../MappingLibrary";
import { ProfileSettings } from "../ProfileSettings";
import { CapabilityRegistryPane } from "../CapabilityRegistryPane";
import { LibraryPortability } from "../LibraryPortability";
import {
  saveMapping,
  deleteMapping,
  restoreMapping,
  mappingHistory,
  previewMapping,
  pickImport,
  applyImport,
  exportLibrary,
  dismissImport,
} from "../ipc";
import type { AppState } from "../useAppState";
/** Roles & library: Prompt roles, the phrase library and what shapes rewriting. */
export function JargonPage({ app }: { app: AppState }) {
  const {
    settings,
    profileReply,
    setProfileReply,
    roleInUse,
    busy,
    active,
    editing,
    savePreferences,
    privacyEpoch,
    library,
    setLibrary,
    libraryError,
  } = app;
  return (
    <>
      <ComposeControls
        preferences={settings?.preferences ?? null}
        profiles={profileReply?.snapshot.versions ?? []}
        busy={busy || active}
        roleNote={
          roleInUse?.profileName
            ? `Set by profile ${roleInUse.profileName}: ${roleInUse.label}. This changes your default, not the profile.`
            : null
        }
        onSave={savePreferences}
      />
      <MappingLibrary
        key={privacyEpoch}
        library={library}
        busy={busy || active}
        error={libraryError}
        onSave={async (write) => {
          setLibrary(await saveMapping(write));
        }}
        onDelete={async (write) => {
          setLibrary(await deleteMapping(write));
        }}
        onRestore={async (write) => {
          setLibrary(await restoreMapping(write));
        }}
        onHistory={mappingHistory}
        onPreview={previewMapping}
      />
      <section className="section" aria-labelledby="jargon-more">
        <h2 className="section-label" id="jargon-more">
          More
        </h2>
        <div className="group">
          <label className="row">
            <span className="row-label">
              <span>Topic</span>
              <small>Also use phrases tagged with it</small>
            </span>
            <select
              disabled={busy || active || !settings?.persistent}
              value={settings?.preferences.mapping_domain ?? ""}
              onChange={(e) =>
                void savePreferences({
                  mapping_domain: e.target.value || null,
                })
              }
            >
              <option value="">Any</option>
              {[
                ...new Set(
                  library?.entries.flatMap((e) =>
                    e.draft.domain ? [e.draft.domain] : [],
                  ) ?? [],
                ),
              ]
                .sort()
                .map((domain) => (
                  <option key={domain}>{domain}</option>
                ))}
            </select>
          </label>
        </div>
        <details className="row-disclosure">
          <summary>
            <span className="row-icon">
              <Icon name="book" />
            </span>
            Writing profiles
            <span className="summary-meta" style={{ marginLeft: "auto" }}>
              Style by area
            </span>
          </summary>
          <div className="disclosure-body">
            <ProfileSettings
              selectedDomain={settings?.preferences.mapping_domain ?? null}
              onSelectDomain={async (domain) => {
                await savePreferences({ mapping_domain: domain }, true);
              }}
              key={`profiles-${privacyEpoch}`}
              busy={busy || active}
              privacyEpoch={privacyEpoch}
              customRoles={settings?.preferences.custom_roles ?? []}
              onReply={setProfileReply}
              legacyRules={settings?.preferences.style_rules ?? []}
              onDisableLegacy={async (ids) => {
                if (!settings) throw new Error("Settings are unavailable.");
                if (settings)
                  await savePreferences(
                    {
                      style_rules: settings.preferences.style_rules.map(
                        (rule) =>
                          ids.includes(rule.id)
                            ? { ...rule, enabled: false }
                            : rule,
                      ),
                    },
                    true,
                  );
              }}
            />
          </div>
        </details>
        <details className="row-disclosure">
          <summary>
            <span className="row-icon">
              <Icon name="globe" />
            </span>
            Destinations
            <span className="summary-meta" style={{ marginLeft: "auto" }}>
              Apps and projects
            </span>
          </summary>
          <div className="disclosure-body">
            <CapabilityRegistryPane
              key={`registry-${privacyEpoch}`}
              visible
              privacyEpoch={privacyEpoch}
            />
          </div>
        </details>
        <details className="row-disclosure">
          <summary>
            <span className="row-icon">
              <Icon name="archive" />
            </span>
            Import and export
            <span className="summary-meta" style={{ marginLeft: "auto" }}>
              Share your library
            </span>
          </summary>
          <div className="disclosure-body">
            <LibraryPortability
              key={`portability-${privacyEpoch}`}
              library={library}
              busy={busy || active || editing}
              onPick={pickImport}
              onApply={async (token, choices) => {
                setLibrary(await applyImport(token, choices));
              }}
              onExport={exportLibrary}
              onDismiss={dismissImport}
            />
          </div>
        </details>
      </section>
    </>
  );
}
