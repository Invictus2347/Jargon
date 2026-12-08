import { Icon } from "../Icons";
import { ModelAvailabilityPane } from "../ModelAvailabilityPane";
import { SpeechModels } from "../SpeechModels";
import { BundledPane } from "../BundledPane";
import { LocalServerPane } from "../LocalServerPane";
import { MeaningPane } from "../MeaningPane";
import { RecognitionPane } from "../RecognitionPane";
import { phaseLabels } from "./navigation";
import { visibleModelName } from "../modelLabel";
import type { AppState } from "../useAppState";
export function ModelsPage({ app }: { app: AppState }) {
  const {
    privacyEpoch,
    settings,
    speech,
    go,
    highlightVision,
    active,
    modelBusy,
    snapshot,
    busy,
    act,
    progress,
    model,
  } = app;
  return (
    <>
      <ModelAvailabilityPane
        key={`availability-${privacyEpoch}`}
        privacyEpoch={privacyEpoch}
        refreshKey={`${settings?.revision}:${speech?.status.selectedModelId}`}
        speechName={
          speech
            ? visibleModelName(
                speech.catalog.find(
                  (m) => m.id === speech.status.selectedModelId,
                )?.name ?? "None selected",
              )
            : null
        }
        onChooseSpeech={() =>
          document.getElementById("speech-models")?.scrollIntoView({
            behavior: window.matchMedia("(prefers-reduced-motion: reduce)")
              .matches
              ? "auto"
              : "smooth",
          })
        }
        onChooseText={() => go("Providers")}
        onChooseVision={() => go("Providers")}
        highlightVision={highlightVision}
      />
      {active && !modelBusy && (
        <section className="section models-dictating">
          <div className="group">
            <div className="row">
              <span className="row-label" role="status">
                <span>
                  {snapshot
                    ? phaseLabels[snapshot.phase]
                    : "Dictation is active"}
                </span>
                <small>The speech model is in use.</small>
              </span>
              <span className="row-control">
                <button className="quiet" onClick={() => go("General")}>
                  Return to dictation
                </button>
                <button
                  disabled={busy}
                  onClick={() =>
                    snapshot?.session &&
                    void act({
                      kind: "cancel",
                      session: snapshot.session,
                    })
                  }
                >
                  Cancel dictation
                </button>
              </span>
            </div>
          </div>
        </section>
      )}
      <section
        className="section"
        id="speech-models"
        aria-labelledby="speech-models-heading"
      >
        <h2 className="section-label" id="speech-models-heading">
          Speech models
        </h2>
        {speech?.status.selectionError && (
          <div role="alert" className="error">
            The saved model selection needs attention. Select an installed model
            again. Your model files have been preserved.
          </div>
        )}
        <SpeechModels
          speech={speech}
          progress={progress}
          busy={modelBusy}
          locked={active || !!snapshot?.retry_available}
          onCommand={(kind, id) => model(kind, id)}
        />
      </section>
      <section
        className="section"
        id="rewrite-models"
        aria-labelledby="rewrite-models-heading"
      >
        <h2 className="section-label" id="rewrite-models-heading">
          Rewriting
        </h2>
        <BundledPane busy={active} privacyNote={false} />
        <LocalServerPane busy={active} />
        <p className="footnote">
          Speech and rewriting models run on this Mac. Your audio and text never
          leave it.
        </p>
      </section>
      <section
        className="section"
        id="meaning-models"
        aria-labelledby="meaning-models-heading"
      >
        <h2 className="section-label" id="meaning-models-heading">
          Term matching
        </h2>
        <MeaningPane busy={active} />
      </section>
      <details className="row-disclosure section recognition-disclosure">
        <summary>
          <span className="row-icon">
            <Icon name="book" />
          </span>
          Custom spellings
          <span className="summary-meta" style={{ marginLeft: "auto" }}>
            Hints for names and terms
          </span>
        </summary>
        <div className="disclosure-body">
          <RecognitionPane
            key={`recognition-${privacyEpoch}`}
            speech={speech}
            busy={busy || modelBusy}
            active={active}
            privacyEpoch={privacyEpoch}
          />
        </div>
      </details>
    </>
  );
}
