// Loads a pure TypeScript module from src/ for node:test, resolving its
// relative imports of other pure modules. Not for modules that import React or Tauri.
import { readFileSync } from "node:fs";
import { dirname, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { runInNewContext } from "node:vm";
import ts from "typescript";

const src = fileURLToPath(new URL("../src/", import.meta.url));

export function loadTs(file, cache = new Map(), stubs = {}) {
  const path = resolve(src, file);
  if (cache.has(path)) return cache.get(path);
  const compiled = ts.transpileModule(readFileSync(path, "utf8"), {
    compilerOptions: {
      module: ts.ModuleKind.CommonJS,
      target: ts.ScriptTarget.ES2021,
    },
  }).outputText;
  const exports = {};
  cache.set(path, exports);
  const require = (request) => {
    if (request in stubs) return stubs[request];
    if (!request.startsWith("."))
      throw new Error(`unsupported import ${request}`);
    return loadTs(resolve(dirname(path), `${request}.ts`), cache, stubs);
  };
  runInNewContext(compiled, {
    exports,
    require,
    JSON,
    Date,
    Math,
    Number,
    Object,
    Promise,
  });
  return exports;
}
