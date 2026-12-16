#!/usr/bin/env bash
# Builds Tunewright.app on a Mac: the window (GPUI) plus the two Linux binaries it copies to servers.
# Needs rustup (https://rustup.rs) and Xcode with its command line tools (Metal compiler).
# The script installs the Rust beta toolchain the window needs, next to your own.
#   packaging/macos/build-app.sh            -> dist/Tunewright.app
#   DIST=/path/to/linux-binaries ...        -> use ready Tunewright-*-server-linux-* files
set -euo pipefail
cd "$(dirname "$0")/../.."
[ "$(uname -s)" = Darwin ] || { echo "Run this on a Mac."; exit 1; }
command -v rustup >/dev/null || { echo "Install Rust first: https://rustup.rs  (then open a new Terminal window)"; exit 1; }
command -v cc >/dev/null || { echo "Install Xcode command line tools first: xcode-select --install"; exit 1; }

version=$(cargo pkgid -p tw-client | sed 's/.*[#@]//')
dist=${DIST:-dist}
app=dist/Tunewright.app
mkdir -p "$dist" dist
# twc refuses binaries that other users can change.
chmod go-w "$dist"

for target in x86_64-unknown-linux-musl aarch64-unknown-linux-musl; do
  arch=${target%%-*}
  # Ready files of your own (DIST=...) are used as they are. Otherwise tw is built again every
  # time: the version number does not change between builds, so an old file in dist/ would be
  # taken for the new one and the servers would get a tw without the latest commands.
  if [ -n "${DIST:-}" ] && ls "$dist"/Tunewright-*-server-linux-"$arch" >/dev/null 2>&1; then
    continue
  fi
  echo "Building tw for Linux $arch"
  rustup target add "$target"
  RUSTFLAGS="${RUSTFLAGS:-} -C linker=rust-lld" cargo build --release --locked -p tw --target "$target"
  rm -f "$dist"/Tunewright-*-server-linux-"$arch"
  cp "${CARGO_TARGET_DIR:-target}/$target/release/tw" "$dist/Tunewright-$version-server-linux-$arch"
done

# The window is its own Cargo workspace: GPUI needs a newer Rust than the server tools.
rustup toolchain install beta --profile minimal
(cd crates/client-gui && cargo +beta build --release --locked)
gui_target=${CARGO_TARGET_DIR:-crates/client-gui/target}

rm -rf "$app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
cp "$gui_target/release/twc" "$app/Contents/MacOS/twc"
for arch in x86_64 aarch64; do
  # Exactly one file per architecture: the newest.
  cp "$(ls -t "$dist"/Tunewright-*-server-linux-"$arch" | head -n 1)" "$app/Contents/Resources/"
done

chmod -R go-w "$app"

chmod +x "$app/Contents/MacOS/twc"

# The icon: one 1024 px picture, scaled to every size macOS asks for.
icon=packaging/macos/icon/icon-1024.png
iconset=$(mktemp -d)/Tunewright.iconset
mkdir -p "$iconset"
for size in 16 32 128 256 512; do
  sips -z "$size" "$size" "$icon" --out "$iconset/icon_${size}x${size}.png" >/dev/null
  sips -z $((size * 2)) $((size * 2)) "$icon" --out "$iconset/icon_${size}x${size}@2x.png" >/dev/null
done
iconutil -c icns "$iconset" -o "$app/Contents/Resources/Tunewright.icns"

cat >"$app/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleName</key><string>Tunewright</string>
  <key>CFBundleIdentifier</key><string>io.github.tunewright.client</string>
  <key>CFBundleExecutable</key><string>twc</string>
  <key>CFBundleIconFile</key><string>Tunewright</string>
  <key>NSHighResolutionCapable</key><true/>
  <key>LSMinimumSystemVersion</key><string>13.0</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>$version</string>
  <key>CFBundleVersion</key><string>$version</string>
  <key>NSLocalNetworkUsageDescription</key><string>Tunewright connects over SSH to the servers you add, including those in your local network.</string>
</dict>
</plist>
PLIST

# Apple Silicon runs only signed code; a local ad-hoc signature is enough for your own Mac.
codesign --force --deep --sign - "$app"
echo "Ready: $app"
