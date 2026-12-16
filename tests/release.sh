#!/usr/bin/env bash
# Builds static release binaries into dist/ with one SHA256SUMS file. Publishes nothing.
#   x86_64-unknown-linux-musl   -> Ubuntu/Debian on Intel/AMD, and Multipass on an Intel Mac
#   aarch64-unknown-linux-musl  -> Ubuntu/Debian on ARM, and Multipass on an Apple Silicon Mac
# The binaries run INSIDE Linux; there is no macOS binary because Tunewright tunes Linux servers.
set -euo pipefail
cd "$(dirname "$0")/.."
version=$(cargo pkgid -p tw | sed 's/.*[#@]//')
mkdir -p dist
# twc refuses binaries in a directory that others can write to.
chmod go-w dist
rm -f dist/SHA256SUMS
for target in x86_64-unknown-linux-musl aarch64-unknown-linux-musl; do
  arch=${target%%-*}
  rustup target add "$target" >/dev/null 2>&1 || true
  RUSTFLAGS="${RUSTFLAGS:-} -C linker=rust-lld" cargo build --release --locked -p tw --target "$target"
  name=Tunewright-$version-server-linux-$arch
  install -m 0755 "target/$target/release/tw" "dist/$name"
  file "dist/$name" | grep -q 'static' || { echo "not static: $name"; exit 1; }
  echo "dist/$name"
done
(cd dist && sha256sum Tunewright-"$version"-server-linux-* >SHA256SUMS && sha256sum -c SHA256SUMS)
