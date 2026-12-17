#!/usr/bin/env bash
# Pulls the latest source, builds HostTuner on this Mac and puts it in /Applications, replacing
# the old app (also the one that was called Tunewright). One command:
#   packaging/macos/install.sh
set -euo pipefail
cd "$(dirname "$0")/../.."

# The repository moved with the rename; the old address forwards, but the new one is the right one.
git remote set-url origin https://github.com/OleksiiShcherbyna/HostTuner.git 2>/dev/null || true
git pull --ff-only

# Old builds of the server program: the script makes new ones, and a stale file must never be taken.
rm -f dist/HostTuner-*-linux-TUI-* dist/tw-*-linux-musl
packaging/macos/build-app.sh

# The program is closed first, then the old copies go: HostTuner, and Tunewright from before.
osascript -e 'tell application "HostTuner" to quit' >/dev/null 2>&1 || true
pkill -x htc 2>/dev/null || true
pkill -x twc 2>/dev/null || true
rm -rf /Applications/Tunewright.app /Applications/HostTuner.app
cp -R dist/HostTuner.app /Applications/
xattr -dr com.apple.quarantine /Applications/HostTuner.app
version=$(/usr/libexec/PlistBuddy -c 'Print CFBundleShortVersionString' /Applications/HostTuner.app/Contents/Info.plist)
echo "Installed HostTuner $version in /Applications"
open /Applications/HostTuner.app
