// Dev-only entry for the browser preview (VITE_PREVIEW=1 vite). Never bundled
// into production: src/main.tsx only imports this behind __JARGON_PREVIEW__.
import ReactDOM from "react-dom/client";
import { IndexPage } from "./Index";
import { OverlayPage } from "./Overlay";
import { driveToState } from "./driver";
import { scenario } from "./scenario";

/** Force the colour scheme by rewriting prefers-color-scheme media rules. */
function applyTheme(theme: "light" | "dark") {
  const root = document.documentElement;
  root.dataset.theme = theme;
  root.style.colorScheme = theme;
  const patch = () => {
    for (const sheet of Array.from(document.styleSheets)) {
      let rules: CSSRuleList;
      try {
        rules = sheet.cssRules;
      } catch {
        continue;
      }
      const walk = (list: CSSRuleList) => {
        for (const rule of Array.from(list)) {
          if (rule instanceof CSSMediaRule) {
            const text = rule.media.mediaText;
            if (/prefers-color-scheme:\s*dark/.test(text))
              rule.media.mediaText = theme === "dark" ? "all" : "not all";
            else if (/prefers-color-scheme:\s*light/.test(text))
              rule.media.mediaText = theme === "light" ? "all" : "not all";
          }
          if ("cssRules" in rule) walk((rule as CSSGroupingRule).cssRules);
        }
      };
      walk(rules);
    }
  };
  patch();
  new MutationObserver(patch).observe(document.head, {
    childList: true,
    subtree: true,
  });
  window.setTimeout(patch, 300);
}

export function bootPreview(mountApp: () => void) {
  document.title = `Jargon preview · ${scenario.screen}`;
  if (scenario.theme) applyTheme(scenario.theme);
  const root = document.getElementById("root")!;
  if (scenario.screen === "index") {
    ReactDOM.createRoot(root).render(<IndexPage />);
    return;
  }
  if (scenario.screen === "overlay") {
    ReactDOM.createRoot(root).render(<OverlayPage />);
    return;
  }
  // Lets styles.css draw stand-in traffic lights over the overlay title bar.
  document.documentElement.dataset.preview = "window";
  try {
    if (scenario.screen === "firstrun") {
      localStorage.removeItem("jargon.first-run.v1");
      // The first run resumes from its saved step, so a deep link is just that.
      localStorage.setItem("jargon.first-run.step", String(scenario.step));
    } else localStorage.setItem("jargon.first-run.v1", "complete");
    localStorage.removeItem("jargon.first-run.accessibility");
    if (scenario.axflow !== "none")
      localStorage.setItem(
        "jargon.first-run.accessibility",
        JSON.stringify({
          requestedAt: Date.now() - 60_000,
          relaunched: scenario.axflow === "relaunched",
        }),
      );
    const query = new URLSearchParams(window.location.search);
    const persona = query.get("persona");
    const rep = query.get("rep");
    if (rep) localStorage.setItem("jargon.first-run.rep", rep);
    else localStorage.removeItem("jargon.first-run.rep");
    if (persona) localStorage.setItem("jargon.first-run.persona", persona);
    else localStorage.removeItem("jargon.first-run.persona");
    if (scenario.rewrite === "done")
      localStorage.setItem(
        "jargon.first-run.stat",
        JSON.stringify({
          reps: 3,
          fillers: 7,
          words: 31,
          saved: 24,
          best: {
            said: "um so the login page breaks with Google sign-in, can you like find out why and add a test",
            wrote:
              "Fix Google sign-in on the login page.\n1. Reproduce the failure.\n2. Find the root cause.\n3. Add a regression test.",
          },
        }),
      );
    else localStorage.removeItem("jargon.first-run.stat");
    // Practice deep links keep the connected rewriter, the path real users take.
    if (
      scenario.rewrite !== "none" ||
      (scenario.screen === "firstrun" &&
        scenario.step >= 6 &&
        scenario.providers !== "none")
    )
      localStorage.setItem("jargon.defaultRewriteProvider", "claude");
    else localStorage.removeItem("jargon.defaultRewriteProvider");
  } catch {
    /* storage unavailable: the app falls back to its own defaults */
  }
  mountApp();
  void driveToState(scenario);
}
