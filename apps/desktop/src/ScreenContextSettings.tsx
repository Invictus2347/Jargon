import { useEffect, useRef } from "react";
import type { SetupPermissions } from "./FirstRun";
import { Icon } from "./Icons";
import type { Preferences } from "./generated/contracts";
import {
  VISION_PROVIDERS,
  commandSetup,
  commandSetupLabel,
  describeRewriter,
  visionSummary,
} from "./commandSetup";

type Kind = "accessibility" | "screen_recording";

/** One plain sentence about where captured text goes, from the native status. */
function sharingNote(context: SetupPermissions["context"] | undefined): string {
  const rewriter = describeRewriter(context);
  switch (context?.text_sharing) {
    case "local":
      return "Your text model runs on this Mac, so captured text stays here";
    case "granted":
      return `Captured text is sent to ${rewriter} when you use Command`;
    case "ask":
      return `Nothing is sent to ${rewriter} until you turn this on`;
    case "provider":
      return `Off. Turn on “Selected text and screen text” for ${context?.provider ?? "this provider"} in Providers`;
    default:
      return "Connect a text model in Providers first";
  }
}

/**
 * Settings for Command's screen access. Presents the native snapshot only:
 * permissions, which provider and model would see the screen and whether that
 * model reads images, and where captured text goes. Capture itself is always
 * started by the Command key or the menu. The Command key itself is set once,
 * under Shortcuts.
 */
export function ScreenContextSettings({
  preferences,
  permissions,
  disabled,
  onSave,
  onRequest,
  onProviders,
  openRequest = 0,
}: {
  preferences: Preferences | null;
  permissions: SetupPermissions | null;
  disabled: boolean;
  onSave: (patch: Partial<Preferences>) => void;
  onRequest: (kind: Kind) => void;
  /** Keys, sign-ins and per-provider sharing live on the Providers page. */
  onProviders: () => void;
  /** Bumped by the caller to open this section (e.g. from an error's fix). */
  openRequest?: number;
}) {
  const section = useRef<HTMLDetailsElement>(null);
  useEffect(() => {
    const el = section.current;
    if (openRequest > 0 && el) {
      el.open = true;
      // The caller may have just switched to this page; wait for layout.
      const still = window.matchMedia?.(
        "(prefers-reduced-motion: reduce)",
      ).matches;
      window.requestAnimationFrame(() =>
        el.scrollIntoView?.({
          block: "start",
          behavior: still ? "auto" : "smooth",
        }),
      );
    }
  }, [openRequest]);
  const reviewFirst = preferences?.command_review_before_insert ?? false;
  const context = permissions?.context;
  const on = preferences?.contextual_capture_enabled ?? false;
  const source = preferences?.contextual_source ?? "readable_text";
  const images = context?.images ?? false;
  const sharing = context?.text_sharing ?? null;
  // Only subscription and command-line text models are approved here; API
  // providers have their own "Also share" setting and local ones need none.
  const approvedHere =
    !!context?.route_key &&
    preferences?.context_share_route === context.route_key;
  const approvable = sharing === "ask" || approvedHere;
  const who = describeRewriter(context);
  const vision = visionSummary(context);
  // A ChatGPT sign-in is approved once for both screen text and the window screenshot.
  const approvalCoversImages =
    images && context?.provider === "ChatGPT sign-in";
  const setup = commandSetup({
    captureOn: on,
    source,
    context,
    accessibility: !!permissions?.accessibility,
    screenRecording: !!permissions?.screen_recording,
  });
  const screenshotNote =
    vision.state !== "yes"
      ? vision.text
      : !context?.image_sharing
        ? approvalCoversImages
          ? `${vision.text}. Turn on sharing with ${context?.provider} below to send it`
          : `${vision.text}. Turn on “Screenshots of your focused window” for ${context?.provider ?? "this provider"} in Providers to send it`
        : permissions?.screen_recording
          ? vision.text
          : `${vision.text}. Allow Screen Recording below`;
  return (
    <details
      ref={section}
      className="row-disclosure section"
      aria-labelledby="screen-context-heading"
    >
      <summary>
        <span className="row-icon">
          <Icon name="eye" />
        </span>
        <span id="screen-context-heading">Command: screen access</span>
        <span className="summary-meta" style={{ marginLeft: "auto" }}>
          {commandSetupLabel(setup)}
        </span>
      </summary>
      <div className="group-body">
        <div className="row">
          <span className="row-label">
            <span>Command setup</span>
            <small role="status">
              {setup.ready
                ? "Ready. Use the Command key (set under Shortcuts)"
                : `${setup.todo.length === 1 ? "One step left" : `${setup.todo.length} steps left`}: ${setup.todo.join(", then ")}`}
            </small>
          </span>
        </div>
        <label className="row">
          <span className="row-label">
            <span>Let Command read the screen</span>
            <small>
              Only when you press the Command key (set under Shortcuts) or pick
              it from the menu. Never password fields or password managers
            </small>
          </span>
          <input
            type="checkbox"
            checked={on}
            disabled={disabled}
            onChange={(e) =>
              onSave({
                contextual_capture_enabled: e.target.checked,
                context_enabled: e.target.checked,
              })
            }
          />
        </label>
        <div className="row" data-testid="command-model">
          <span className="row-label">
            <span>Model that sees the screen</span>
            <small role="status">
              {context?.rewriter
                ? `${who}. ${
                    vision.state === "yes"
                      ? "Reads images"
                      : vision.state === "unknown"
                        ? "Hasn’t said whether it reads images (counts as text-only)"
                        : "Text-only"
                  }`
                : vision.text}
            </small>
          </span>
          <span className="row-control">
            {context?.rewriter && (
              <span
                className={
                  vision.state === "yes" ? "badge positive" : "badge quiet"
                }
              >
                {vision.state === "yes" ? "Vision" : "Text only"}
              </span>
            )}
            <button type="button" onClick={onProviders}>
              Providers
            </button>
          </span>
        </div>
        <label className="row">
          <span className="row-label">
            <span>What to read</span>
            <small>
              {source === "readable_text"
                ? "The text you selected, or the text in the window you’re in. A model that reads images also gets a screenshot of that window, so apps with little readable text still work"
                : screenshotNote}
            </small>
          </span>
          <select
            aria-label="Context source"
            value={source}
            disabled={disabled}
            onChange={(e) =>
              onSave({
                contextual_source: e.target.value as
                  | "readable_text"
                  | "screenshot",
              })
            }
          >
            <option value="readable_text">Text and window</option>
            {(images || source === "screenshot") && (
              <option value="screenshot">Screenshot, reviewed</option>
            )}
          </select>
        </label>
        <label className="row">
          <span className="row-label">
            <span>Review before inserting</span>
            <small>
              {source === "screenshot"
                ? "Screenshot results always wait in Jargon for you to approve the image and copy the result"
                : reviewFirst
                  ? "Command results wait in Jargon for you to review and copy"
                  : "Command pastes its result where your cursor is. Nothing is ever sent or submitted"}
            </small>
          </span>
          <input
            type="checkbox"
            checked={reviewFirst}
            disabled={disabled}
            onChange={(e) =>
              onSave({ command_review_before_insert: e.target.checked })
            }
          />
        </label>
        {context?.rewriter && vision.state !== "yes" && (
          <div className="row" data-testid="vision-providers">
            <span className="row-label">
              <span>Providers that read images</span>
              <small>
                With one of these, Command also works in apps with little or no
                readable text (Word, Electron apps, canvases, video sites):{" "}
                {VISION_PROVIDERS.map(
                  (provider) => `${provider.label} (${provider.models})`,
                ).join("; ")}
              </small>
            </span>
            <span className="row-control">
              <button type="button" onClick={onProviders}>
                Providers
              </button>
            </span>
          </div>
        )}
        {approvable ? (
          <label className="row">
            <span className="row-label">
              <span>
                Share screen text
                {approvalCoversImages ? " and screenshots" : ""} with{" "}
                {context?.provider ?? who}
              </span>
              <small>
                {approvedHere
                  ? `${approvalCoversImages ? "Captured text and a screenshot of your window are" : "Captured text is"} sent to ${who} when you use Command`
                  : sharingNote(context)}
              </small>
            </span>
            <input
              type="checkbox"
              checked={approvedHere}
              disabled={disabled}
              onChange={(e) =>
                onSave({
                  context_share_route: e.target.checked
                    ? (context?.route_key ?? null)
                    : null,
                })
              }
            />
          </label>
        ) : (
          <div className="row">
            <span className="row-label">
              <span>Where screen text goes</span>
              <small>{sharingNote(context)}</small>
            </span>
            <span className="row-control">
              {(sharing === "provider" || sharing === null) && (
                <button type="button" onClick={onProviders}>
                  Providers
                </button>
              )}
            </span>
          </div>
        )}
        <div className="row">
          <span className="row-label">
            <span>Accessibility</span>
            <small>
              {permissions?.accessibility
                ? "Allowed. Jargon can read selected and window text"
                : "Needed to read selected text and window text"}
            </small>
          </span>
          <span className="row-control">
            {!permissions?.accessibility && (
              <button
                type="button"
                disabled={disabled}
                onClick={() => onRequest("accessibility")}
              >
                Allow
              </button>
            )}
          </span>
        </div>
        <div className="row">
          <span className="row-label">
            <span>Screen Recording</span>
            <small>
              {permissions?.screen_recording
                ? "Allowed. Jargon can take a screenshot of the window you’re in"
                : "Needed for the window screenshot. Without it Command still uses text, but cannot work in apps that share none. If you’ve allowed it and this still says off, quit and reopen Jargon"}
            </small>
          </span>
          <span className="row-control">
            {!permissions?.screen_recording && (
              <button
                type="button"
                disabled={disabled}
                onClick={() => onRequest("screen_recording")}
              >
                Allow
              </button>
            )}
          </span>
        </div>
      </div>
    </details>
  );
}
