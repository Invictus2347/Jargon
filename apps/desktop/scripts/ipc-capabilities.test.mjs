import assert from "node:assert/strict";
import { readFileSync, readdirSync } from "node:fs";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import test from "node:test";
import ts from "typescript";

const root = fileURLToPath(new URL("../", import.meta.url));
function sourceFiles(directory) {
  return readdirSync(directory, { withFileTypes: true }).flatMap((entry) => {
    const path = join(directory, entry.name);
    return entry.isDirectory()
      ? sourceFiles(path)
      : /\.tsx?$/.test(path)
        ? [path]
        : [];
  });
}
// src/ipc.ts holds the one reviewed invoke with a variable name: `call`, whose
// callers must name their command literally, like direct invoke callers.
const ipcModule = join(root, "src/ipc.ts");
function invokedCommands(text, path) {
  const source = ts.createSourceFile(path, text, ts.ScriptTarget.Latest, true);
  const direct = new Set(path === ipcModule ? ["call"] : []);
  const namespaces = new Set();
  for (const statement of source.statements) {
    if (
      !ts.isImportDeclaration(statement) ||
      !ts.isStringLiteral(statement.moduleSpecifier)
    )
      continue;
    const bindings = statement.importClause?.namedBindings;
    if (/^\.{1,2}\/(\.\.\/)*ipc$/.test(statement.moduleSpecifier.text)) {
      if (bindings && ts.isNamespaceImport(bindings))
        namespaces.add(bindings.name.text);
      if (bindings && ts.isNamedImports(bindings))
        for (const binding of bindings.elements)
          if ((binding.propertyName ?? binding.name).text === "call")
            direct.add(binding.name.text);
      continue;
    }
    if (statement.moduleSpecifier.text !== "@tauri-apps/api/core") continue;
    if (bindings && ts.isNamespaceImport(bindings))
      namespaces.add(bindings.name.text);
    if (bindings && ts.isNamedImports(bindings)) {
      for (const binding of bindings.elements) {
        if ((binding.propertyName ?? binding.name).text === "invoke")
          direct.add(binding.name.text);
      }
    }
  }
  const sender = (name) => name === "invoke" || name === "call";
  function isInvoke(node) {
    if (ts.isIdentifier(node))
      return (
        direct.has(node.text) &&
        !(ts.isFunctionDeclaration(node.parent) && node.parent.name === node)
      );
    if (ts.isPropertyAccessExpression(node)) {
      return (
        ts.isIdentifier(node.expression) &&
        namespaces.has(node.expression.text) &&
        sender(node.name.text)
      );
    }
    if (ts.isElementAccessExpression(node)) {
      return (
        ts.isIdentifier(node.expression) &&
        namespaces.has(node.expression.text) &&
        ts.isStringLiteral(node.argumentExpression) &&
        sender(node.argumentExpression.text)
      );
    }
    return false;
  }
  const commands = new Set();
  function visit(node) {
    // Import aliases and namespace access are supported; passing invoke around
    // would hide consumers from this static guard and needs an explicit extension.
    if (ts.isImportDeclaration(node)) return;
    if (ts.isIdentifier(node) && namespaces.has(node.text)) {
      const access = node.parent;
      assert.ok(
        (ts.isPropertyAccessExpression(access) ||
          ts.isElementAccessExpression(access)) &&
          access.expression === node,
        `Unreviewed indirect native namespace in ${path}`,
      );
      if (ts.isElementAccessExpression(access))
        assert.ok(
          ts.isStringLiteral(access.argumentExpression),
          `Unreviewed dynamic native namespace in ${path}`,
        );
    }
    if (isInvoke(node)) {
      assert.ok(
        ts.isCallExpression(node.parent) && node.parent.expression === node,
        `Unreviewed indirect native invocation in ${path}`,
      );
      const argument = node.parent.arguments[0];
      const generic =
        path === ipcModule &&
        argument &&
        ts.isIdentifier(argument) &&
        argument.text === "name";
      if (generic) return;
      assert.ok(
        argument && ts.isStringLiteral(argument),
        `Unreviewed dynamic native command in ${path}`,
      );
      commands.add(argument.text);
    }
    ts.forEachChild(node, visit);
  }
  visit(source);
  return commands;
}
function rendererCommands() {
  const commands = new Set();
  for (const path of sourceFiles(join(root, "src"))) {
    for (const command of invokedCommands(readFileSync(path, "utf8"), path))
      commands.add(command);
  }
  return commands;
}
function allowedCommands(capability, permissionTexts) {
  assert.ok(
    capability.windows.includes("main"),
    "Capability is detached from the main window",
  );
  const allowed = new Set();
  for (const text of permissionTexts) {
    for (const block of text.split("[[permission]]").slice(1)) {
      const id = block.match(/identifier\s*=\s*"([^"]+)"/)?.[1];
      if (!capability.permissions.includes(id)) continue;
      const array = block.match(/commands\.allow\s*=\s*(\[[\s\S]*?\])/s)?.[1];
      if (array) for (const command of JSON.parse(array)) allowed.add(command);
    }
  }
  return allowed;
}
function rustWithoutComments(text) {
  return text.replace(
    /"(?:\\.|[^"\\])*"|\/\/[^\n]*|\/\*[\s\S]*?\*\//g,
    (part) => (part.startsWith("/") ? " " : part),
  );
}
function handlerCommands(text) {
  const matches = [
    ...rustWithoutComments(text).matchAll(
      /\.invoke_handler\s*\(\s*tauri::generate_handler!\s*\[([^\]]*)\]\s*\)/g,
    ),
  ];
  assert.equal(
    matches.length,
    1,
    "Expected one reviewed native generate_handler registration",
  );
  const commands = new Set();
  for (const path of matches[0][1]
    .split(",")
    .map((part) => part.trim())
    .filter(Boolean)) {
    assert.match(
      path,
      /^(?:[A-Za-z_]\w*::)*[A-Za-z_]\w*$/,
      "Unreviewed native handler syntax",
    );
    commands.add(path.split("::").at(-1));
  }
  return commands;
}
function manifestCommands(text) {
  const matches = [
    ...rustWithoutComments(text).matchAll(
      /AppManifest::new\s*\(\s*\)\s*\.commands\s*\(\s*&\[([^\]]*)\]\s*\)/g,
    ),
  ];
  assert.equal(
    matches.length,
    1,
    "Expected one reviewed AppManifest command declaration",
  );
  const commands = new Set();
  for (const entry of matches[0][1]
    .split(",")
    .map((part) => part.trim())
    .filter(Boolean)) {
    assert.match(
      entry,
      /^"[A-Za-z_]\w*"$/,
      "Unreviewed AppManifest command syntax",
    );
    commands.add(JSON.parse(entry));
  }
  return commands;
}
function validate(commands, allowed, handlers, manifest) {
  for (const command of commands) {
    for (const [label, registered] of [
      ["main-window permission allowlist", allowed],
      ["native generate_handler", handlers],
      ["build AppManifest", manifest],
    ]) {
      assert.ok(
        registered.has(command),
        `Renderer command ${command} is absent from the ${label}`,
      );
    }
  }
}
const capability = JSON.parse(
  readFileSync(join(root, "src-tauri/capabilities/main-window.json"), "utf8"),
);
const permissionTexts = readdirSync(join(root, "src-tauri/permissions"))
  .filter((name) => name.endsWith(".toml"))
  .map((name) =>
    readFileSync(join(root, "src-tauri/permissions", name), "utf8"),
  );
const main = readFileSync(join(root, "src-tauri/src/app_setup.rs"), "utf8");
const build = readFileSync(join(root, "src-tauri/build.rs"), "utf8");

test("production renderer commands reach main-window permissions, native handlers and build declarations", () => {
  const commands = rendererCommands();
  assert.ok(commands.has("selection_ipc"));
  assert.ok(commands.has("capability_registry_ipc"));
  validate(
    commands,
    allowedCommands(capability, permissionTexts),
    handlerCommands(main),
    manifestCommands(build),
  );
});
test("every command the main window allows or the build declares has a native handler", () => {
  const handlers = handlerCommands(main);
  for (const [label, commands] of [
    [
      "main-window permission allowlist",
      allowedCommands(capability, permissionTexts),
    ],
    ["build AppManifest", manifestCommands(build)],
  ]) {
    for (const command of commands)
      assert.ok(
        handlers.has(command),
        `${command} is in the ${label} but has no native generate_handler entry`,
      );
  }
});
test("import aliases and namespace invokes cannot bypass command discovery", () => {
  const commands = invokedCommands(
    `import { invoke as native } from "@tauri-apps/api/core";
    import * as core from "@tauri-apps/api/core";
    native("alias_ipc"); core.invoke("namespace_ipc"); core["invoke"]("indexed_ipc");`,
    "fixture.ts",
  );
  assert.deepEqual([...commands].sort(), [
    "alias_ipc",
    "indexed_ipc",
    "namespace_ipc",
  ]);
  for (const invocation of [
    "native(command)",
    "const hidden = native",
    "core.invoke(command)",
    "const hidden = core.invoke",
    "const hidden = core",
    "core[command](payload)",
  ]) {
    assert.throws(
      () =>
        invokedCommands(
          `import { invoke as native } from "@tauri-apps/api/core"; import * as core from "@tauri-apps/api/core"; ${invocation}`,
          "fixture.ts",
        ),
      /Unreviewed (dynamic|indirect) native/,
    );
  }
});
test("calls through the generic IPC helper are discovered and must name their command", () => {
  const commands = invokedCommands(
    `import { call as send } from "../ipc"; send("helper_ipc", {});`,
    "fixture.ts",
  );
  assert.deepEqual([...commands], ["helper_ipc"]);
  for (const invocation of ["send(command, {})", "const hidden = send"])
    assert.throws(
      () =>
        invokedCommands(
          `import { call as send } from "./ipc"; ${invocation}`,
          "fixture.ts",
        ),
      /Unreviewed (dynamic|indirect) native/,
    );
});
test("missing allowlist, handler or build declarations fail independently", () => {
  const commands = rendererCommands();
  const allowed = allowedCommands(capability, permissionTexts);
  const handlers = handlerCommands(main);
  const manifest = manifestCommands(build);
  const removedAllow = permissionTexts.map((text) =>
    text.replace(/"selection_ipc",?/, ""),
  );
  assert.throws(
    () =>
      validate(
        commands,
        allowedCommands(capability, removedAllow),
        handlers,
        manifest,
      ),
    /selection_ipc.*permission allowlist/,
  );
  const removedHandler = main.replace(
    /runtime::selection::selection_ipc,?/,
    "",
  );
  assert.throws(
    () =>
      validate(commands, allowed, handlerCommands(removedHandler), manifest),
    /selection_ipc.*generate_handler/,
  );
  const removedManifest = build.replace(/"selection_ipc",?/, "");
  assert.throws(
    () =>
      validate(commands, allowed, handlers, manifestCommands(removedManifest)),
    /selection_ipc.*AppManifest/,
  );
});
test("detached permissions and commented native registrations cannot grant access", () => {
  assert.throws(
    () =>
      allowedCommands({ ...capability, windows: ["other"] }, permissionTexts),
    /detached/,
  );
  assert.throws(
    () =>
      validate(
        rendererCommands(),
        allowedCommands({ ...capability, permissions: [] }, permissionTexts),
        handlerCommands(main),
        manifestCommands(build),
      ),
    /permission allowlist/,
  );
  assert.throws(
    () =>
      handlerCommands(
        "// .invoke_handler(tauri::generate_handler![selection_ipc])",
      ),
    /registration/,
  );
  assert.throws(
    () =>
      manifestCommands('/* AppManifest::new().commands(&["selection_ipc"]) */'),
    /declaration/,
  );
});
