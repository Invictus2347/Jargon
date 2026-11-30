// React bootstrap adapted from Handy ba10ce1 (MIT). No upstream startup effects.
import React from "react";
import ReactDOM from "react-dom/client";
import App from "./App";
import { ErrorBoundary } from "./ErrorBoundary";
import "./styles.css";
import { installInAppDictation } from "./inAppDictation";
const mount = () => {
  installInAppDictation();
  ReactDOM.createRoot(document.getElementById("root")!).render(
    <React.StrictMode>
      <ErrorBoundary>
        <App />
      </ErrorBoundary>
    </React.StrictMode>,
  );
};
// Dev-only browser preview (see docs/PREVIEW.md). The flag is a build-time
// constant that is always false outside `VITE_PREVIEW=1 vite`, so this import
// and the whole src/preview tree are removed from production bundles.
if (__JARGON_PREVIEW__) {
  void import("./preview/boot").then(({ bootPreview }) => bootPreview(mount));
} else {
  mount();
}
