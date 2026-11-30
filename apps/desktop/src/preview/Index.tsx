import { allStates } from "./states";
export function IndexPage() {
  const groups = new Map<string, ReturnType<typeof allStates>>();
  for (const state of allStates())
    groups.set(state.group, [...(groups.get(state.group) ?? []), state]);
  return (
    <div
      style={{
        maxWidth: 880,
        margin: "32px auto",
        padding: "0 20px",
        fontFamily: "-apple-system, system-ui, sans-serif",
        lineHeight: 1.5,
      }}
    >
      <h1 style={{ fontSize: 22 }}>Jargon browser preview</h1>
      <p>
        Fake native layer, no app needed. Every link is a deep link; combine
        params freely (see docs/PREVIEW.md):{" "}
        <code>
          screen, page, step, overlay, phase, theme, mic, ax, models, providers,
          history, zoom
        </code>
        . Use your browser pane at the size of the real window (about 1100 by
        760).
      </p>
      {[...groups].map(([group, states]) => (
        <section key={group} style={{ marginTop: 20 }}>
          <h2
            style={{
              fontSize: 14,
              textTransform: "uppercase",
              letterSpacing: ".06em",
              opacity: 0.7,
            }}
          >
            {group}
          </h2>
          <div style={{ display: "flex", flexWrap: "wrap", gap: 8 }}>
            {states.map((state) => (
              <a
                key={state.query}
                href={state.query}
                style={{
                  padding: "4px 10px",
                  border: "1px solid currentColor",
                  borderRadius: 6,
                  textDecoration: "none",
                  fontSize: 13,
                }}
              >
                {state.name}
              </a>
            ))}
          </div>
        </section>
      ))}
    </div>
  );
}
