#!/usr/bin/env bash
# Builds static release binaries into dist/ with one SHA256SUMS file. Publishes nothing.
#   x86_64-unknown-linux-musl   -> Ubuntu/Debian on Intel/AMD, and Multipass on an Intel Mac
#   aarch64-unknown-linux-musl  -> Ubuntu/Debian on ARM, and Multipass on an Apple Silicon Mac
# The binaries run INSIDE Linux; there is no macOS binary because HostTuner tunes Linux servers.
set -euo pipefail
cd "$(dirname "$0")/.."
version=$(cargo pkgid -p ht | sed 's/.*[#@]//')
mkdir -p dist
# htc refuses binaries in a directory that others can write to.
chmod go-w dist
rm -f dist/SHA256SUMS
for target in x86_64-unknown-linux-musl aarch64-unknown-linux-musl; do
  arch=${target%%-*}
  rustup target add "$target" >/dev/null 2>&1 || true
  RUSTFLAGS="${RUSTFLAGS:-} -C linker=rust-lld" cargo build --release --locked -p ht --target "$target"
  name=HostTuner-$version-linux-TUI-$arch
  install -m 0755 "target/$target/release/ht" "dist/$name"
  file "dist/$name" | grep -q 'static' || { echo "not static: $name"; exit 1; }
  echo "dist/$name"
done
(cd dist && sha256sum HostTuner-"$version"-linux-TUI-* >SHA256SUMS && sha256sum -c SHA256SUMS)
