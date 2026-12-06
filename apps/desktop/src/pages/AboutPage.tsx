export function AboutPage() {
  return (
    <section className="about">
      <img src="/brand/app-icon.svg" alt="Jargon" width="88" height="88" />
      <h2>jargon</h2>
      <p>Make yourself clear.</p>
      <span className="badge quiet">Version 0.1.1</span>
      <details className="about-credits">
        <summary>Acknowledgements</summary>
        <p className="about-note">
          Built with Tauri, CPAL and transcribe-rs.
          <br />
          Handy © 2025 CJ Pais · MIT
        </p>
      </details>
    </section>
  );
}
