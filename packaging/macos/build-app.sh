#!/usr/bin/env bash
# Builds Tunewright.app on a Mac: the client plus the two Linux binaries it copies to servers.
#   packaging/macos/build-app.sh            -> dist/Tunewright.app
#   DIST=/path/to/linux-binaries ...        -> use ready tw-*-linux-musl files
set -euo pipefail
cd "$(dirname "$0")/../.."
[ "$(uname -s)" = Darwin ] || { echo "Run this on a Mac."; exit 1; }
command -v cargo >/dev/null || { echo "Install Rust first: https://rustup.rs"; exit 1; }

version=$(cargo pkgid -p tw-client | sed 's/.*[#@]//')
dist=${DIST:-dist}
app=dist/Tunewright.app
mkdir -p "$dist" dist
# twc refuses binaries that other users can change.
chmod go-w "$dist"

for target in x86_64-unknown-linux-musl aarch64-unknown-linux-musl; do
  arch=${target%%-*}
  if ! ls "$dist"/tw-*-"$arch"-linux-musl >/dev/null 2>&1; then
    echo "Building tw for Linux $arch"
    rustup target add "$target"
    RUSTFLAGS="${RUSTFLAGS:-} -C linker=rust-lld" cargo build --release --locked -p tw --target "$target"
    cp "${CARGO_TARGET_DIR:-target}/$target/release/tw" "$dist/tw-$version-$arch-linux-musl"
  fi
done

cargo build --release --locked -p tw-client

rm -rf "$app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
cp "${CARGO_TARGET_DIR:-target}/release/twc" "$app/Contents/MacOS/twc"
for arch in x86_64 aarch64; do
  # Exactly one file per architecture: the newest.
  cp "$(ls -t "$dist"/tw-*-"$arch"-linux-musl | head -n 1)" "$app/Contents/Resources/"
done

chmod -R go-w "$app"

# The launcher ends at once, so that clicking the app again opens a new page.
cat >"$app/Contents/MacOS/Tunewright" <<'LAUNCHER'
#!/bin/sh
"$(dirname "$0")/twc" >/dev/null 2>&1 &
LAUNCHER
chmod +x "$app/Contents/MacOS/Tunewright" "$app/Contents/MacOS/twc"

cat >"$app/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleName</key><string>Tunewright</string>
  <key>CFBundleIdentifier</key><string>io.github.tunewright.client</string>
  <key>CFBundleExecutable</key><string>Tunewright</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>$version</string>
  <key>CFBundleVersion</key><string>$version</string>
  <key>LSUIElement</key><true/>
</dict>
</plist>
PLIST

# Apple Silicon runs only signed code; a local ad-hoc signature is enough for your own Mac.
codesign --force --sign - "$app/Contents/MacOS/twc"
echo "Ready: $app"
