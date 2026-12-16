#!/usr/bin/env bash
# Builds the window for Linux (x86-64) with the two server binaries beside it, as one archive.
#   packaging/linux/build.sh   -> dist/Tunewright-<version>-window-linux-x86_64.tar.gz
# Needs rustup, a C compiler, and on the build machine the development files of
# libxkbcommon, libxkbcommon-x11, libwayland, libfontconfig and libssl.
set -euo pipefail
cd "$(dirname "$0")/../.."
version=$(cargo pkgid -p tw-client | sed 's/.*[#@]//')
# TW_READY=1: the two server binaries are already in dist/.
[ -n "${TW_READY:-}" ] || bash tests/release.sh
rustup toolchain install beta --profile minimal
(cd crates/client-gui && cargo +beta build --release --locked)
name=Tunewright-$version-window-linux-x86_64
stage=$(mktemp -d)
mkdir "$stage/$name"
install -m 0755 "${CARGO_TARGET_DIR:-crates/client-gui/target}/release/twc" "$stage/$name/twc"
install -m 0755 dist/Tunewright-"$version"-server-linux-x86_64 dist/Tunewright-"$version"-server-linux-aarch64 "$stage/$name/"
cat >"$stage/$name/README.txt" <<TXT
Tunewright $version, the window for Linux (x86-64; Ubuntu 24.04, Debian 13 or newer).
Run ./twc from this folder. It needs a graphical desktop with Vulkan and the system ssh.
The two *-server-linux-* files are copied to the servers; keep them beside twc.
TXT
chmod -R go-w "$stage/$name"
tar -C "$stage" -czf "dist/$name.tar.gz" "$name"
rm -rf "$stage"
(cd dist && sha256sum "$name.tar.gz" >"$name.tar.gz.sha256")
echo "dist/$name.tar.gz"
