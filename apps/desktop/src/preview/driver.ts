// Moves the real, unmodified UI to the requested state by clicking it the way
// a person would. Adapts to markup through generic selectors only.
import type { Scenario } from "./scenario";
const wait = (ms: number) => new Promise((r) => window.setTimeout(r, ms));
const slug = (text: string) =>
  text
    .toLowerCase()
    .replace(/[^a-z0-9]+/g, "-")
    .replace(/^-|-$/g, "");
async function until<T>(
  read: () => T | null | undefined | false,
  ms = 8000,
): Promise<T | null> {
  const end = performance.now() + ms;
  while (performance.now() < end) {
    const value = read();
    if (value) return value;
    await wait(60);
  }
  return null;
}
async function openPage(page: string) {
  const target = await until(() =>
    Array.from(
      document.querySelectorAll<HTMLElement>(
        "nav button, aside button, nav a, [role=tab]",
      ),
    ).find((el) => {
      // Pages whose sidebar words differ from their id carry data-page.
      if (el.dataset.page === page) return true;
      const s = slug(el.textContent ?? "");
      return s === page || s.endsWith(`-${page}`) || s.startsWith(`${page}-`);
    }),
  );
  target?.click();
}
const currentStep = () => {
  const m = /STEP\s+(\d+)\s+OF\s+\d+/i.exec(document.body.innerText);
  return m ? { index: Number(m[1]) - 1 } : null;
};
async function openStep(step: number) {
  for (let guard = 0; guard < 24; guard++) {
    const now = await until(currentStep, 4000);
    if (!now || now.index >= step) return;
    const forward =
      document.querySelector<HTMLButtonElement>(
        "[data-preview-next]:not(:disabled)",
      ) ??
      document.querySelector<HTMLButtonElement>(".setup-next:not(:disabled)") ??
      document.querySelector<HTMLButtonElement>(
        ".setup-panel .primary:not(:disabled)",
      );
    forward?.click();
    await wait(220);
  }
}
export async function driveToState(scenario: Scenario) {
  if (scenario.screen === "firstrun") await openStep(scenario.step);
  else if (scenario.page !== "general") await openPage(scenario.page);
  document.documentElement.dataset.previewReady = "true";
}
