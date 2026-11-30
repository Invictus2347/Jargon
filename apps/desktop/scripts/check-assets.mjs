import { readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import path from "node:path";
export function checkAssets(
  root = path.resolve(fileURLToPath(new URL("..", import.meta.url))),
) {
  for (const name of ["app-icon.svg", "monogram.svg"]) {
    let actual;
    try {
      actual = readFileSync(path.join(root, "public/brand", name));
    } catch {
      throw new Error(
        `Required canonical Forest asset missing: ${name}. Restore it from brand/forest before building.`,
      );
    }
    const expected = readFileSync(
      path.resolve(root, "../../brand/forest", name),
    );
    if (!actual.equals(expected))
      throw new Error(
        `Canonical Forest asset drift: ${name}. Restore the approved asset.`,
      );
  }
}
if (process.argv[1] === fileURLToPath(import.meta.url)) {
  checkAssets();
  console.log("PASS: required assets match canonical Forest sources.");
}
