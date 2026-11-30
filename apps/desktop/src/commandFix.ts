type CommandFixAction =
  | "screen_settings"
  | "providers"
  | "vision_models"
  | "accessibility"
  | "screen_recording";

/**
 * The one button that fixes a Command (Use what's on screen) session error,
 * chosen from the native error code. Codes without a fix get no button.
 * Keys and sign-ins live under Providers; the Models page shows which
 * model is in use and whether it reads images.
 */
export function commandFix(
  code: string | undefined | null,
): { label: string; action: CommandFixAction } | null {
  switch (code) {
    case "context_setup":
      return { label: "Turn on screen reading", action: "screen_settings" };
    case "context_model":
      return { label: "Choose a model", action: "providers" };
    case "context_vision":
      return { label: "Choose a vision model", action: "vision_models" };
    case "context_accessibility":
      return { label: "Allow Accessibility", action: "accessibility" };
    case "context_screen_recording":
      return { label: "Allow Screen Recording", action: "screen_recording" };
    case "context_consent":
      return { label: "Review sharing", action: "screen_settings" };
    case "context_provider_consent":
      return { label: "Open Providers", action: "providers" };
    default:
      return null;
  }
}
