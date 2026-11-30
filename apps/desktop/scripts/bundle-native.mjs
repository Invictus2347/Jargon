// Build the real helper first. Bundle-only config keeps clean Cargo checks independent.
import { execFileSync } from "node:child_process";
import {
  copyFileSync,
  mkdirSync,
  chmodSync,
  mkdtempSync,
  readFileSync,
  rmSync,
  symlinkSync,
} from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import { adhocWarning, resolveSigning } from "./signing-identity.mjs";
const options = process.argv.slice(2);
if (
  options.some((arg) => !["--debug", "--dmg"].includes(arg)) ||
  new Set(options).size !== options.length
)
  throw new Error(
    "Only --debug and --dmg are supported; release helper fixture features are never enabled.",
  );
const dmg = options.includes("--dmg");
const appleIdentity = process.env.APPLE_SIGNING_IDENTITY || "";
const identity = appleIdentity || "-";
// A stable local identity keeps macOS Accessibility/Microphone/Keychain grants
// across rebuilds. JARGON_SIGNING_IDENTITY forces one; otherwise the first valid
// "Apple Development" certificate in the keychain is used; ad-hoc ("-") is the
// last resort and is announced loudly.
let findIdentityOutput = "";
if (
  !dmg &&
  !process.env.JARGON_SIGNING_IDENTITY &&
  (!appleIdentity || appleIdentity === "-")
) {
  try {
    findIdentityOutput = execFileSync(
      "security",
      ["find-identity", "-v", "-p", "codesigning"],
      { encoding: "utf8" },
    );
  } catch {
    findIdentityOutput = "";
  }
}
const signing = resolveSigning({
  dmg,
  appleIdentity,
  localIdentity: process.env.JARGON_SIGNING_IDENTITY || "",
  findIdentityOutput,
});
const localIdentity =
  signing.mode === "explicit" || signing.mode === "auto"
    ? signing.identity
    : "";
if (signing.mode === "auto")
  console.log(
    `Signing with ${signing.display} (set JARGON_SIGNING_IDENTITY to choose another).`,
  );
if (signing.mode === "adhoc") console.warn(`\n${adhocWarning()}\n`);
const env = {
  ...process.env,
  TAURI_CONFIG: JSON.stringify({ bundle: { externalBin: [] } }),
};
const metadata = JSON.parse(
  execFileSync(
    "cargo",
    ["metadata", "--offline", "--locked", "--no-deps", "--format-version", "1"],
    { env, encoding: "utf8" },
  ),
);
const target = "aarch64-apple-darwin";
execFileSync(
  "cargo",
  [
    "build",
    "--offline",
    "--locked",
    "-p",
    "jargon-desktop",
    "--bin",
    "jargon-update-helper",
    "--target",
    target,
    "--release",
    "--no-default-features",
  ],
  { env, stdio: "inherit" },
);
mkdirSync("src-tauri/binaries", { recursive: true });
const staged = `src-tauri/binaries/jargon-update-helper-${target}`;
copyFileSync(
  path.join(metadata.target_directory, target, "release/jargon-update-helper"),
  staged,
);
chmodSync(staged, 0o755);
if (dmg && identity !== "-") {
  execFileSync(
    "codesign",
    [
      "--force",
      "--timestamp",
      "--options",
      "runtime",
      "--sign",
      identity,
      staged,
    ],
    {
      stdio: "inherit",
    },
  );
}
execFileSync(
  "bunx",
  [
    "tauri",
    "build",
    ...(options.includes("--debug") ? ["--debug"] : []),
    "--bundles",
    "app",
    "--ci",
    "--config",
    "src-tauri/bundle-helper.conf.json",
    ...(dmg
      ? [
          "--config",
          JSON.stringify({
            bundle: {
              macOS: { signingIdentity: identity, hardenedRuntime: true },
            },
          }),
        ]
      : localIdentity
        ? [
            "--config",
            JSON.stringify({
              bundle: { macOS: { signingIdentity: localIdentity } },
            }),
          ]
        : []),
    "--",
    "--locked",
  ],
  { stdio: "inherit" },
);
if (dmg) {
  const bundle = path.join(metadata.target_directory, "release", "bundle");
  const version = JSON.parse(
    readFileSync("src-tauri/tauri.conf.json", "utf8"),
  ).version;
  const image = path.join(bundle, "dmg", `Jargon_${version}_aarch64.dmg`);
  const staging = mkdtempSync(path.join(tmpdir(), "jargon-dmg-"));
  try {
    mkdirSync(path.dirname(image), { recursive: true });
    execFileSync("ditto", [
      path.join(bundle, "macos", "Jargon.app"),
      path.join(staging, "Jargon.app"),
    ]);
    symlinkSync("/Applications", path.join(staging, "Applications"));
    execFileSync(
      "hdiutil",
      [
        "create",
        "-srcfolder",
        staging,
        "-volname",
        "Jargon",
        "-format",
        "UDZO",
        "-ov",
        image,
      ],
      { stdio: "inherit" },
    );
    if (identity !== "-") {
      execFileSync(
        "codesign",
        ["--force", "--timestamp", "--sign", identity, image],
        { stdio: "inherit" },
      );
    }
  } finally {
    rmSync(staging, { recursive: true, force: true });
  }
}
