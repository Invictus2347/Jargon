// The recording pill must stay visible while dictating: stacked above the Dock
// and the menu bar, with the whole capsule on a display. This compiles the real
// native panel code into a probe and asks AppKit what it actually configured,
// because AppKit setters can silently override one another.
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));

test(
  "native recording pill is stacked above the Dock and menu bar, fully on a display",
  { skip: process.platform !== "darwin" && "the native pill is macOS only" },
  () => {
    const out = mkdtempSync(join(tmpdir(), "jargon-pill-probe-"));
    try {
      const binary = join(out, "probe");
      execFileSync("clang", [
        "-fobjc-arc",
        "-w",
        ...[
          "AppKit",
          "ApplicationServices",
          "CoreGraphics",
          "ServiceManagement",
          "QuartzCore",
          "Carbon",
          "Symbols",
        ].flatMap((framework) => ["-framework", framework]),
        join(here, "fixtures/pill-window-probe.m"),
        "-o",
        binary,
      ]);
      const probe = JSON.parse(execFileSync(binary, { encoding: "utf8" }));
      assert.equal(probe.created, true);
      assert.ok(
        probe.level > probe.dockLevel,
        `pill window level ${probe.level} must be above the Dock (${probe.dockLevel})`,
      );
      assert.ok(
        probe.level > probe.menuBarLevel,
        `pill window level ${probe.level} must be above the menu bar (${probe.menuBarLevel})`,
      );
      if (probe.screens > 0)
        assert.equal(
          probe.pillOnScreen,
          true,
          "the whole capsule must be on a display",
        );
    } finally {
      rmSync(out, { recursive: true, force: true });
    }
  },
);
