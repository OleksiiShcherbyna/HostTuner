#!/usr/bin/env bash
# Builds the static release binary and its checksum into dist/. Publishes nothing.
set -euo pipefail
cd "$(dirname "$0")/.."
version=$(cargo pkgid -p tw | sed 's/.*[#@]//')
cargo build --release --locked -p tw --target x86_64-unknown-linux-musl
mkdir -p dist
name=tw-$version-x86_64-linux-musl
install -m 0755 target/x86_64-unknown-linux-musl/release/tw "dist/$name"
file "dist/$name" | grep -q 'static-pie linked\|statically linked'
! ldd "dist/$name" >/dev/null 2>&1
(cd dist && sha256sum "$name" >SHA256SUMS && sha256sum -c SHA256SUMS)
echo "dist/$name"
