#!/bin/sh
# Installs the latest Jargon release for macOS.
#
#   curl -fsSL https://raw.githubusercontent.com/Invictus2347/Jargon/main/install.sh | sh
#
# It downloads Jargon.dmg and its SHA-256 from the latest GitHub release, checks
# the hash and the code signature, copies Jargon.app into /Applications (or
# ~/Applications when /Applications is not writable) and opens it. It installs
# nothing else, changes no settings and never asks for sudo.
#
#   JARGON_VERSION=jargon-v0.1.1   install that release instead of the latest
#   JARGON_INSTALL_DIR=/some/dir   install into that folder
#   JARGON_NO_OPEN=1               do not open Jargon afterwards

set -eu

REPO="Invictus2347/Jargon"
VERSION="${JARGON_VERSION:-}"

say() { printf '%s\n' "$*"; }
fail() { printf 'jargon install: %s\n' "$*" >&2; exit 1; }

[ "$(uname -s)" = "Darwin" ] || fail "Jargon runs on macOS only."
[ "$(uname -m)" = "arm64" ] || fail "Jargon needs an Apple Silicon Mac (this one reports $(uname -m))."
major="$(sw_vers -productVersion | cut -d. -f1)"
[ "$major" -ge 15 ] || fail "Jargon needs macOS 15 or later (this Mac has $(sw_vers -productVersion))."
for tool in curl shasum hdiutil ditto codesign; do
  command -v "$tool" >/dev/null 2>&1 || fail "missing required tool: $tool"
done

if [ -n "$VERSION" ]; then
  base="https://github.com/$REPO/releases/download/$VERSION"
else
  base="https://github.com/$REPO/releases/latest/download"
fi

if [ -n "${JARGON_INSTALL_DIR:-}" ]; then
  dest="$JARGON_INSTALL_DIR"
elif [ -w /Applications ]; then
  dest="/Applications"
else
  dest="$HOME/Applications"
fi
mkdir -p "$dest"
[ -w "$dest" ] || fail "cannot write to $dest; set JARGON_INSTALL_DIR to a folder you own."

work="$(mktemp -d "${TMPDIR:-/tmp}/jargon-install.XXXXXX")"
mount="$work/mount"
cleanup() {
  [ -d "$mount" ] && hdiutil detach "$mount" -quiet >/dev/null 2>&1 || true
  rm -rf "$work"
}
trap cleanup EXIT INT TERM

say "Downloading Jargon from $base"
curl -fL --proto '=https' --tlsv1.2 --retry 3 --progress-bar -o "$work/Jargon.dmg" "$base/Jargon.dmg" \
  || fail "download failed."
curl -fsSL --proto '=https' --tlsv1.2 --retry 3 -o "$work/Jargon.dmg.sha256" "$base/Jargon.dmg.sha256" \
  || fail "could not download the checksum."

want="$(cut -d' ' -f1 < "$work/Jargon.dmg.sha256")"
have="$(shasum -a 256 "$work/Jargon.dmg" | cut -d' ' -f1)"
[ -n "$want" ] && [ "$want" = "$have" ] || fail "checksum mismatch: expected $want, got $have."
say "Checksum OK ($have)"

mkdir "$mount"
hdiutil attach "$work/Jargon.dmg" -nobrowse -readonly -noautoopen -mountpoint "$mount" -quiet \
  || fail "could not open the disk image."
[ -d "$mount/Jargon.app" ] || fail "the disk image does not contain Jargon.app."
codesign --verify --deep --strict "$mount/Jargon.app" || fail "the app's code signature is not valid."

# Replace a running copy only after it has quit, so nothing is half-written.
if pgrep -x jargon-desktop >/dev/null 2>&1; then
  say "Quitting the running Jargon"
  osascript -e 'tell application id "com.jargon.desktop" to quit' >/dev/null 2>&1 || true
  i=0
  while pgrep -x jargon-desktop >/dev/null 2>&1; do
    i=$((i + 1))
    [ "$i" -le 20 ] || fail "Jargon is still running. Quit it from the menu bar and run this again."
    sleep 0.5
  done
fi

say "Installing to $dest/Jargon.app"
rm -rf "$work/Jargon.app"
ditto "$mount/Jargon.app" "$work/Jargon.app"
rm -rf "$dest/Jargon.app"
mv "$work/Jargon.app" "$dest/Jargon.app" 2>/dev/null || ditto "$work/Jargon.app" "$dest/Jargon.app"
codesign --verify --deep --strict "$dest/Jargon.app" || fail "the installed app failed its signature check."

version="$(/usr/libexec/PlistBuddy -c 'Print CFBundleShortVersionString' "$dest/Jargon.app/Contents/Info.plist" 2>/dev/null || echo unknown)"
say "Installed Jargon $version."
say "On first run Jargon asks for the Microphone, downloads a speech model, then asks for Accessibility."

if [ -z "${JARGON_NO_OPEN:-}" ]; then
  open "$dest/Jargon.app" || true
fi
