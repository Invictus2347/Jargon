import type { IconName } from "../Icons";
export type Page =
  | "General"
  | "Jargon"
  | "Code phrases"
  | "History"
  | "Models"
  | "Setup health"
  | "Providers"
  | "Advanced"
  | "About";
export const navGroups: Page[][] = [
  ["General", "Jargon", "Code phrases"],
  ["History", "Models"],
  ["Setup health", "Providers", "Advanced"],
];
export const navIcons: Record<Page, IconName> = {
  General: "general",
  Jargon: "jargon",
  "Code phrases": "phrases",
  History: "history",
  Models: "models",
  "Setup health": "health",
  Providers: "providers",
  Advanced: "advanced",
  About: "about",
};
/** The words a page goes by in the sidebar, toolbar and heading. "Jargon" is
 *  the stored page id; people look for Prompt roles and their library. */
const pageTitles: Partial<Record<Page, string>> = {
  Jargon: "Roles & library",
};
export const pageTitle = (page: Page) => pageTitles[page] ?? page;
export const phaseLabels: Record<string, string> = {
  idle: "Idle",
  requesting_permission: "Waiting for microphone access…",
  loading_model: "Loading your local speech model…",
  arming: "Preparing your microphone…",
  recording: "Listening",
  transcribing: "Transcribing on your Mac…",
  ready: "Your words are ready",
  cancelled: "Cancelled · audio discarded",
  failed: "Recording failed",
};
