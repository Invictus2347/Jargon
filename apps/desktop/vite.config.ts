// Adapted from Handy ba10ce1, MIT; see licenses/Handy-MIT.txt.
import { defineConfig } from "vite";
import react from "@vitejs/plugin-react";
import { fileURLToPath } from "node:url";
const mock = (name: string) =>
  fileURLToPath(new URL(`./src/preview/tauri-${name}.ts`, import.meta.url));
export default defineConfig(({ command }) => {
  // Browser preview harness: dev server only, opt-in. Never part of a build.
  const preview = command === "serve" && process.env.VITE_PREVIEW === "1";
  return {
    plugins: [react()],
    clearScreen: false,
    define: { __JARGON_PREVIEW__: JSON.stringify(preview) },
    resolve: preview
      ? {
          alias: [
            { find: /^@tauri-apps\/api\/core$/, replacement: mock("core") },
            { find: /^@tauri-apps\/api\/event$/, replacement: mock("event") },
          ],
        }
      : {},
    server: {
      host: "127.0.0.1",
      port: Number(process.env.VITE_PREVIEW_PORT) || 1420,
      strictPort: true,
      watch: { ignored: ["**/src-tauri/**"] },
    },
    build: { target: "safari15" },
  };
});
