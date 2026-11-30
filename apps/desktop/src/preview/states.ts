// Single source of truth for every previewable state: used by the index page
// and by scripts/preview-shots.mjs (which reads it through states.json.ts).
import { FIRST_RUN_STEPS, OVERLAY_STATES, PAGES } from "./scenario";
interface PreviewState {
  group: string;
  name: string;
  query: string;
}
const s = (group: string, name: string, query: string): PreviewState => ({
  group,
  name,
  query: `?preview&${query}`,
});
export function allStates(): PreviewState[] {
  const out: PreviewState[] = [];
  for (const page of PAGES)
    out.push(s("Main window", page, `screen=main&page=${page}`));
  for (const page of PAGES)
    out.push(
      s("Main window, dark", page, `screen=main&page=${page}&theme=dark`),
    );
  for (let step = 0; step < FIRST_RUN_STEPS; step++)
    out.push(s("First run", `step ${step}`, `screen=firstrun&step=${step}`));
  for (const step of [0, 2, 4, 6, 7])
    out.push(
      s(
        "First run, dark",
        `step ${step}`,
        `screen=firstrun&step=${step}&theme=dark`,
      ),
    );
  out.push(
    s(
      "First run states",
      "accessibility: relaunch offered",
      "screen=firstrun&step=3&axflow=stale",
    ),
    s(
      "First run states",
      "accessibility: still off after relaunch",
      "screen=firstrun&step=3&axflow=relaunched",
    ),
    s(
      "First run states",
      "rewrite: no CLIs detected",
      "screen=firstrun&step=5&providers=none",
    ),
    s(
      "First run states",
      "microphone: granted",
      "screen=firstrun&step=1&mic=granted",
    ),
    s(
      "First run states",
      "practice: rep 2 (Dictation key)",
      "screen=firstrun&step=6&rep=1&rewrite=ready",
    ),
    s(
      "First run states",
      "closer: after the lesson",
      "screen=firstrun&step=7&rewrite=done",
    ),
    s(
      "First run states",
      "hook: persona picked",
      "screen=firstrun&step=0&persona=email",
    ),
    s(
      "First run states",
      "practice: listening",
      "screen=firstrun&step=6&phase=recording",
    ),
    s(
      "First run states",
      "practice: Prompt key transcript landed",
      "screen=firstrun&step=6&phase=ready&rewrite=ready&entry=prompt",
    ),
    s(
      "First run states",
      "practice: prompt rep recorded without the Prompt key",
      "screen=firstrun&step=6&phase=ready&rewrite=ready",
    ),
    s(
      "First run states",
      "practice: Dictation key transcript landed",
      "screen=firstrun&step=6&rep=1&phase=ready&rewrite=ready",
    ),
    s(
      "First run states",
      "practice: rewrite done",
      "screen=firstrun&step=6&phase=ready&rewrite=done&entry=prompt",
    ),
    s(
      "First run states",
      "practice: no rewriter yet",
      "screen=firstrun&step=6&phase=ready&providers=none",
    ),
  );
  for (const overlay of OVERLAY_STATES)
    out.push(s("Recording overlay", overlay, `overlay=${overlay}&zoom=2`));
  for (const overlay of OVERLAY_STATES)
    out.push(
      s(
        "Recording overlay, dark",
        overlay,
        `overlay=${overlay}&zoom=2&theme=dark`,
      ),
    );
  for (const phase of [
    "idle",
    "recording",
    "transcribing",
    "ready",
    "failed",
    "cancelled",
  ])
    out.push(
      s(
        "Dictation phase (General)",
        phase,
        `screen=main&page=general&phase=${phase}`,
      ),
    );
  for (const mic of ["granted", "denied", "not_requested", "unavailable"])
    out.push(
      s(
        "Permissions (Setup health)",
        `mic ${mic}`,
        `screen=main&page=setup-health&mic=${mic}&ax=off`,
      ),
    );
  out.push(
    s(
      "Permissions (Setup health)",
      "mic granted, accessibility granted",
      "screen=main&page=setup-health&mic=granted&ax=granted",
    ),
  );
  out.push(
    s(
      "Permissions (first run)",
      "microphone denied",
      "screen=firstrun&step=1&mic=denied",
    ),
  );
  out.push(
    s(
      "Permissions (first run)",
      "accessibility not granted",
      "screen=firstrun&step=3&ax=off",
    ),
  );
  for (const models of ["mixed", "ready", "none"])
    out.push(
      s("Speech models", models, `screen=main&page=models&models=${models}`),
    );
  for (const providers of ["mixed", "all", "none"])
    out.push(
      s(
        "Providers",
        providers,
        `screen=main&page=providers&providers=${providers}`,
      ),
    );
  out.push(s("History", "empty", "screen=main&page=history&history=empty"));
  return out;
}
