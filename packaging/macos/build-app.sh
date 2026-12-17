#!/usr/bin/env bash
# Builds HostTuner.app on a Mac: the window (GPUI) plus the two Linux binaries it copies to servers.
# Needs rustup (https://rustup.rs) and Xcode with its command line tools (Metal compiler).
# The script installs the Rust beta toolchain the window needs, next to your own.
#   packaging/macos/build-app.sh            -> dist/HostTuner.app
#                                              and dist/HostTuner-<version>-macos-GUI-<arm64|x86_64>.dmg
#   DIST=/path/to/linux-binaries ...        -> use ready HostTuner-*-linux-TUI-* files
set -euo pipefail
cd "$(dirname "$0")/../.."
[ "$(uname -s)" = Darwin ] || { echo "Run this on a Mac."; exit 1; }
command -v rustup >/dev/null || { echo "Install Rust first: https://rustup.rs  (then open a new Terminal window)"; exit 1; }
command -v cc >/dev/null || { echo "Install Xcode command line tools first: xcode-select --install"; exit 1; }

version=$(cargo pkgid -p tw-client | sed 's/.*[#@]//')
dist=${DIST:-dist}
app=dist/HostTuner.app
mkdir -p "$dist" dist
# htc refuses binaries that other users can change.
chmod go-w "$dist"

for target in x86_64-unknown-linux-musl aarch64-unknown-linux-musl; do
  arch=${target%%-*}
  # Ready files of your own (DIST=...) are used as they are. Otherwise ht is built again every
  # time: the version number does not change between builds, so an old file in dist/ would be
  # taken for the new one and the servers would get a ht without the latest commands.
  if [ -n "${DIST:-}" ] && ls "$dist"/HostTuner-*-linux-TUI-"$arch" >/dev/null 2>&1; then
    continue
  fi
  echo "Building ht for Linux $arch"
  rustup target add "$target"
  RUSTFLAGS="${RUSTFLAGS:-} -C linker=rust-lld" cargo build --release --locked -p ht --target "$target"
  rm -f "$dist"/HostTuner-*-linux-TUI-"$arch"
  cp "${CARGO_TARGET_DIR:-target}/$target/release/ht" "$dist/HostTuner-$version-linux-TUI-$arch"
done

# The window is its own Cargo workspace: GPUI needs a newer Rust than the server tools.
# No update of rustup itself (a dropped connection there stops the build); a toolchain that is already there is enough.
rustup toolchain install beta --profile minimal --no-self-update || rustup run beta rustc --version >/dev/null || { echo "The beta toolchain is missing and could not be downloaded; check the connection and run again."; exit 1; }
(cd crates/client-gui && cargo +beta build --release --locked)
gui_target=${CARGO_TARGET_DIR:-crates/client-gui/target}

rm -rf "$app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
cp "$gui_target/release/htc" "$app/Contents/MacOS/htc"
for arch in x86_64 aarch64; do
  # Exactly one file per architecture: the newest.
  cp "$(ls -t "$dist"/HostTuner-*-linux-TUI-"$arch" | head -n 1)" "$app/Contents/Resources/"
done

chmod -R go-w "$app"

chmod +x "$app/Contents/MacOS/htc"

# The icon: one 1024 px picture, scaled to every size macOS asks for.
icon=packaging/macos/icon/icon-1024.png
iconset=$(mktemp -d)/HostTuner.iconset
mkdir -p "$iconset"
for size in 16 32 128 256 512; do
  sips -z "$size" "$size" "$icon" --out "$iconset/icon_${size}x${size}.png" >/dev/null
  sips -z $((size * 2)) $((size * 2)) "$icon" --out "$iconset/icon_${size}x${size}@2x.png" >/dev/null
done
iconutil -c icns "$iconset" -o "$app/Contents/Resources/HostTuner.icns"

cat >"$app/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleName</key><string>HostTuner</string>
  <key>CFBundleIdentifier</key><string>io.github.hosttuner.client</string>
  <key>CFBundleExecutable</key><string>htc</string>
  <key>CFBundleIconFile</key><string>HostTuner</string>
  <key>NSHighResolutionCapable</key><true/>
  <key>LSMinimumSystemVersion</key><string>13.0</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>$version</string>
  <key>CFBundleVersion</key><string>$version</string>
  <key>NSLocalNetworkUsageDescription</key><string>HostTuner connects over SSH to the servers you add, including those in your local network.</string>
</dict>
</plist>
PLIST

# Apple Silicon runs only signed code; a local ad-hoc signature is enough for your own Mac.
codesign --force --deep --sign - "$app"

# The disk image to hand out: the app and a link to Applications. The name says what it is.
case "$(uname -m)" in arm64) mac_arch=arm64 ;; *) mac_arch=x86_64 ;; esac
dmg="dist/HostTuner-$version-macos-GUI-$mac_arch.dmg"
stage=$(mktemp -d)
cp -R "$app" "$stage/"
ln -s /Applications "$stage/Applications"
rm -f "$dmg"
hdiutil create -volname HostTuner -srcfolder "$stage" -ov -format UDZO "$dmg" >/dev/null
rm -rf "$stage"
echo "Ready: $app"
echo "Ready: $dmg"
