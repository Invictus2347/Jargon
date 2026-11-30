import { Component } from "react";
import type { ErrorInfo, ReactNode } from "react";
import "./ErrorBoundary.css";

interface Props {
  children: ReactNode;
  /** "app" replaces the whole window; "page" keeps the sidebar usable. */
  scope?: "app" | "page";
}

/** Catches render errors so a bug in one screen never leaves a blank window. */
export class ErrorBoundary extends Component<Props, { failed: boolean }> {
  override state = { failed: false };
  static getDerivedStateFromError() {
    return { failed: true };
  }
  override componentDidCatch(error: Error, info: ErrorInfo) {
    console.error("Jargon UI error", error, info.componentStack);
  }
  override render() {
    if (!this.state.failed) return this.props.children;
    return (
      <div
        className={`recovery ${this.props.scope === "page" ? "in-page" : ""}`}
        role="alert"
      >
        {this.props.scope !== "page" && (
          <div className="recovery-drag" data-tauri-drag-region />
        )}
        <div className="recovery-card">
          <img src="/brand/monogram.svg" alt="" width="40" height="40" />
          <h2>Something slipped.</h2>
          <p>
            Your saved settings and text are safe. Reload to pick up where you
            left off.
          </p>
          <button
            type="button"
            className="primary large"
            onClick={() => window.location.reload()}
          >
            Reload
          </button>
        </div>
      </div>
    );
  }
}
