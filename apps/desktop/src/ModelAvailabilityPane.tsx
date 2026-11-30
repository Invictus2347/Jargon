import { useEffect, useState } from "react";
import { useForegroundRefresh } from "./useForegroundRefresh";
import {
  PROVIDER_LABELS,
  activeProvider,
  type ProviderId,
} from "./providers-default";
import { getModelAvailability } from "./ipc";
import { VISION_PROVIDERS } from "./commandSetup";
import { Icon, type IconName } from "./Icons";
import type {
  FeatureState,
  ModelAvailabilitySnapshot,
  ModelFeature,
} from "./generated/contracts";
const labels: Record<ModelFeature, string> = {
  dictation: "Dictation",
  exact_expansion: "Exact phrases",
  text_rewrite: "Rewrite text",
  selected_text_reply: "Reply to selected text",
  screenshot_understanding: "Understand a screenshot",
  synthetic_image_probe: "Image test",
};
const featureBadge: Record<FeatureState, string> = {
  available: "badge positive",
  experimental: "badge caution",
  unavailable: "badge quiet",
};
const featureText: Record<FeatureState, string> = {
  available: "Available",
  experimental: "Experimental",
  unavailable: "Unavailable",
};

function CurrentRow({
  icon,
  label,
  value,
  onChoose,
  chooseLabel,
  badge,
  attention,
}: {
  icon: IconName;
  label: string;
  value: string;
  onChoose?: () => void;
  chooseLabel: string;
  /** Short capability tag beside the value, e.g. "Reads images". */
  badge?: { text: string; positive: boolean };
  /** Marks the row the user was sent here to change. */
  attention?: boolean;
}) {
  const body = (
    <>
      <span className="row-icon">
        <Icon name={icon} />
      </span>
      <span className="row-label">
        <span>{label}</span>
      </span>
      <span className="row-control">
        {badge && (
          <span className={badge.positive ? "badge positive" : "badge quiet"}>
            {badge.text}
          </span>
        )}
        <span className="status-text">{value}</span>
        {onChoose && (
          <span className="row-chevron">
            <Icon name="chevron" size={14} />
          </span>
        )}
      </span>
    </>
  );
  return onChoose ? (
    <button
      type="button"
      className={`row with-icon row-button${attention ? " row-attention" : ""}`}
      aria-label={`${chooseLabel}: ${value}`}
      onClick={onChoose}
    >
      {body}
    </button>
  ) : (
    <div className={`row with-icon${attention ? " row-attention" : ""}`}>
      {body}
    </div>
  );
}

export function ModelAvailabilityPane({
  privacyEpoch,
  refreshKey,
  speechName,
  onChooseSpeech,
  onChooseText,
  onChooseVision,
  highlightVision = 0,
}: {
  privacyEpoch: number;
  refreshKey: string;
  /** Display name of the selected speech model, from the catalog. */
  speechName?: string | null;
  onChooseSpeech: () => void;
  onChooseText: () => void;
  onChooseVision?: () => void;
  /** Bumped when Command stopped for want of a model that reads images. */
  highlightVision?: number;
}) {
  const {
    value: snapshot,
    error,
    pending,
    refresh,
  } = useForegroundRefresh<ModelAvailabilitySnapshot>(
    getModelAvailability,
    JSON.stringify([privacyEpoch, refreshKey]),
  );
  const ready = snapshot && !pending && !error;
  const reading = pending || (!snapshot && !error);
  // The same reading the Providers page uses, so the two never disagree.
  const [provider, setProvider] = useState<ProviderId | null | undefined>(
    undefined,
  );
  useEffect(() => {
    let stale = false;
    void activeProvider().then((id) => {
      if (!stale) setProvider(id);
    });
    return () => {
      stale = true;
    };
  }, [refreshKey, privacyEpoch, snapshot]);
  const value = (text: string) => (reading ? "Checking…" : ready ? text : "—");
  return (
    <>
      <section className="section" aria-label="Model availability">
        <div className="section-heading">
          <h2 id="models-current">Current</h2>
          <button
            type="button"
            className="quiet section-action"
            disabled={pending}
            onClick={refresh}
          >
            <Icon name="refresh" size={13} />
            {pending ? "Checking…" : "Check again"}
          </button>
        </div>
        <div className="group" aria-labelledby="models-current">
          <CurrentRow
            icon="mic"
            label="Speech"
            chooseLabel="Choose speech model"
            value={value(
              speechName ?? snapshot?.speech_model ?? "None installed",
            )}
            onChoose={onChooseSpeech}
          />
          <CurrentRow
            icon={provider === "local" ? "chip" : "cloud"}
            label="Text"
            chooseLabel="Choose text model"
            value={value(
              provider === undefined
                ? "Checking…"
                : provider
                  ? PROVIDER_LABELS[provider]
                  : "Not set",
            )}
            badge={
              ready && provider
                ? snapshot.vision_profile
                  ? { text: "Reads images", positive: true }
                  : { text: "Text only", positive: false }
                : undefined
            }
            attention={highlightVision > 0 && !snapshot?.vision_profile}
            onChoose={onChooseText}
          />
          {snapshot?.vision_profile?.binding.model_id && (
            <CurrentRow
              icon="eye"
              label="Images"
              chooseLabel="Choose image model"
              value={value(snapshot.vision_profile.binding.model_id)}
              badge={{ text: "Reads images", positive: true }}
              onChoose={onChooseVision}
            />
          )}
        </div>
        {error && (
          <p className="footnote" role="alert">
            {error}
          </p>
        )}
      </section>
      {highlightVision > 0 && ready && !snapshot.vision_profile && (
        <section
          className="section"
          aria-label="Models that read images"
          data-testid="vision-models"
        >
          <div className="section-heading">
            <h2 id="models-vision">Models that read images</h2>
          </div>
          <div className="group" aria-labelledby="models-vision">
            {VISION_PROVIDERS.map((entry) => (
              <button
                key={entry.label}
                type="button"
                className="row row-button row-attention"
                aria-label={`Set up ${entry.label}`}
                onClick={onChooseText}
              >
                <span className="row-label">
                  <span>{entry.label}</span>
                  <small>{entry.models}</small>
                </span>
                <span className="row-control">
                  <span className="badge positive">Reads images</span>
                  <span className="row-chevron">
                    <Icon name="chevron" size={14} />
                  </span>
                </span>
              </button>
            ))}
          </div>
          <p className="footnote" role="status">
            Command stopped because your window had no readable text and the
            selected model can’t read images. Connect one of these in Providers
            and select it.
          </p>
        </section>
      )}
      {ready && snapshot.features.length > 0 && (
        <details className="row-disclosure section">
          <summary>
            <span className="row-icon">
              <Icon name="pulse" />
            </span>
            What works now
            <span className="summary-meta" style={{ marginLeft: "auto" }}>
              {
                snapshot.features.filter((f) => f.state !== "unavailable")
                  .length
              }{" "}
              of {snapshot.features.length} features
            </span>
          </summary>
          <ul className="feature-list" role="list">
            {snapshot.features.map((feature) => {
              const notes = [
                ...(feature.capture_allowed && !feature.dispatch_allowed
                  ? ["Captured on this Mac only. Sending is off."]
                  : []),
                ...feature.repair_actions,
                ...feature.warnings,
              ];
              return (
                <li key={feature.feature} className="row">
                  <span className="row-label">
                    <span>{labels[feature.feature]}</span>
                    {notes.map((note) => (
                      <small key={note}>{note}</small>
                    ))}
                  </span>
                  <span className={featureBadge[feature.state]}>
                    {featureText[feature.state]}
                  </span>
                </li>
              );
            })}
          </ul>
        </details>
      )}
    </>
  );
}
