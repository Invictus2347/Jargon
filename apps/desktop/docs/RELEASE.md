# Building a release

This describes how a maintainer builds a Jargon disk image, either locally or with the
`Jargon installer candidate` workflow, how to publish it as a GitHub Release and how to produce a
source archive. No workflow publishes a release by itself: publishing is a manual step.

## Signing modes of `bun run bundle`

`scripts/bundle-native.mjs` builds the update helper, then the app with `tauri build`. It accepts
only `--debug` and `--dmg`.

- Without `--dmg`, the app is signed with, in order: `JARGON_SIGNING_IDENTITY` if set; else
  `APPLE_SIGNING_IDENTITY` if set; else the first valid "Apple Development" certificate that
  `security find-identity -v -p codesigning` lists; else ad hoc (`-`), with a warning. An ad-hoc
  signature changes on every build, so macOS drops the Microphone, Accessibility and Keychain grants
  each time.
- With `--dmg`, the identity is `APPLE_SIGNING_IDENTITY` (ad hoc if unset). The helper and app are
  signed with the hardened runtime, and the script builds
  `target/release/bundle/dmg/Jargon_<version>_aarch64.dmg` with `hdiutil` (the app plus an
  Applications link) and signs the disk image.

The bundle identifier is `com.jargon.desktop` and the minimum macOS version is 15.0
(`src-tauri/tauri.conf.json`). The update helper's own identifier is
`com.jargon.desktop.update-helper`.

## Local signed build

Requires a "Developer ID Application" certificate in your login keychain.

```sh
cd apps/desktop
bun install --frozen-lockfile
cargo fetch --locked
APPLE_SIGNING_IDENTITY="Developer ID Application: Your Name (TEAMID)" \
APPLE_ID="you@example.com" APPLE_PASSWORD="app-specific-password" APPLE_TEAM_ID="TEAMID" \
  bun run bundle --dmg
```

`bundle-native.mjs` runs Cargo with `--offline`, so fetch dependencies first. When `APPLE_ID`,
`APPLE_PASSWORD` and `APPLE_TEAM_ID` are set, Tauri notarises and staples the app during the build.
To notarise and staple the disk image, as the workflow does:

```sh
DMG=$(ls target/release/bundle/dmg/Jargon_*_aarch64.dmg)
xcrun notarytool submit "$DMG" --apple-id "$APPLE_ID" --password "$APPLE_PASSWORD" --team-id "$APPLE_TEAM_ID" --wait
xcrun stapler staple "$DMG"
xcrun stapler validate "$DMG"
spctl --assess --type execute --verbose=4 target/release/bundle/macos/Jargon.app
```

Keep identities and passwords in your shell or keychain, never in the repository.

## The installer candidate workflow

`.github/workflows/release-candidate.yml` runs only by manual dispatch, on a tag named
`jargon-vX.Y.Z`, with one input, `expected_sha`: the full 40-character commit the tag must resolve
to. The tag's version must equal `version` in `src-tauri/tauri.conf.json`.

It expects six repository secrets:

| Secret                       | Contents                                                       |
| ---------------------------- | -------------------------------------------------------------- |
| `APPLE_CERTIFICATE`          | Base64 of the Developer ID Application certificate as a `.p12` |
| `APPLE_CERTIFICATE_PASSWORD` | Password of that `.p12`                                        |
| `APPLE_SIGNING_IDENTITY`     | Must start with `Developer ID Application:`                    |
| `APPLE_ID`                   | Apple ID used for notarisation                                 |
| `APPLE_PASSWORD`             | App-specific password for that Apple ID                        |
| `APPLE_TEAM_ID`              | Developer team ID                                              |

Every run first checks the tag and version, then runs `bun run check`, the source-archive and
candidate-manifest tests, and `scripts/inventory-licenses.mjs`, and fails if the regenerated
`licenses/` differs from the committed one. Then:

- With none of the secrets set, it builds an ad-hoc signed disk image marked `development`.
- With some but not all, it fails.
- With all six, it imports the certificate into a temporary keychain, runs `bun run bundle --dmg`,
  checks the bundle identifier, the signatures and team ID of the app, the update helper and the
  disk image, and the hardened runtime flag, notarises the disk image with `notarytool`, requires
  status `Accepted`, staples it, validates the staples on the disk image and the app, and runs a
  Gatekeeper assessment.

In both modes it then mounts the image, copies the app out and verifies it again, and uploads, as a
workflow artifact kept for seven days: the disk image, a source archive from
`scripts/source-release.py`, `licenses/sbom.cdx.json`, `licenses/THIRD-PARTY-NOTICES.txt`, the
notarisation ID and status (signed runs), and `CANDIDATE-MANIFEST.json` from
`scripts/release-candidate.py`, which records the tag, commit, signing mode and the size and SHA-256
of each file.

Workflow artifacts are visible to anyone who can read the repository.

## Publishing a GitHub Release

The website's download button, the README and `install.sh` all fetch two fixed asset names from the
latest release, so every release must carry both:

- `Jargon.dmg`: the disk image.
- `Jargon.dmg.sha256`: one line, the image's SHA-256 followed by two spaces and `Jargon.dmg`
  (the format `shasum -a 256` prints). `install.sh` refuses to install when it does not match.

From `apps/desktop`, on the commit being released, after `bun run check` passes:

```sh
VERSION=$(node -p "require('./src-tauri/tauri.conf.json').version")
bun run bundle --dmg                      # add the Developer ID variables above for a signed build
cp "target/release/bundle/dmg/Jargon_${VERSION}_aarch64.dmg" Jargon.dmg
shasum -a 256 Jargon.dmg > Jargon.dmg.sha256
git tag "jargon-v${VERSION}" && git push origin "jargon-v${VERSION}"
gh release create "jargon-v${VERSION}" Jargon.dmg Jargon.dmg.sha256 --title "Jargon ${VERSION}" --notes-file notes.md
```

Before publishing, mount the image, copy the app out and open it once. Say in the release notes
whether the build is notarised: an ad-hoc build is refused by Gatekeeper on first open until the
user chooses **Open Anyway** in System Settings › Privacy & Security, and macOS treats every ad-hoc
build as a different app, so Microphone, Accessibility and Keychain grants do not carry over to the
next version. A Developer ID build has neither problem.

## Source archive

From `apps/desktop`:

```sh
python3 scripts/source-release.py --ref HEAD --output /tmp/Jargon-source.tar.gz
python3 scripts/test_source_release.py
```

The archive covers the desktop app only; `apps/ios` is not included. It contains only committed,
allowlisted files: root `README.md`, `LICENSE`,
`CONTRIBUTING.md`, `SECURITY.md`, `CODE_OF_CONDUCT.md`, the Markdown under `docs/`, the two
workflows, three brand SVGs, and the source files under `apps/desktop` (excluding build output,
`runs`, `models` and similar). It refuses symbolic links, files over 16 MiB, a few known secret
patterns, PNG or ICNS files outside `public/`, `src-tauri/icons/` and `eval/vision/images/`, and pinned notices whose
hash does not match `licenses/pinned/manifest.json`. Entries have fixed timestamps and owners, so
the same commit produces the same archive. `SOURCE-MANIFEST.json` inside it lists each file's
SHA-256. The secret scan is a pattern check, not a full review.

## Updates

The app contains a signed offline update transaction (`src-tauri/src/update_recovery/`) but no
release key: `production_update_trust()` returns an empty key list and an unadmitted helper, so any
attempt to stage an update is refused as unavailable. The app makes no network update checks. At
startup it still inspects the update journal in its data directory and blocks opening the encrypted
stores if an interrupted transaction needs recovery.
