#!/usr/bin/env bash
# Pictures of the window, taken in a container: every tab of a server that is the container itself.
#   packaging/screens/run.sh [tab ...]     -> target/screens/shots/<tab>.png
# Needs Docker and a built target/x86_64-unknown-linux-musl/release/ht.
set -euo pipefail
cd "$(dirname "$0")/../.."
ht=target/x86_64-unknown-linux-musl/release/ht
[ -x "$ht" ] || { echo "Build ht for musl first."; exit 1; }
docker build -q -t tunewright-screens packaging/screens >/dev/null
mkdir -p target/screens/build target/screens/cargo target/screens/shots
docker run --rm --cpus 4 --memory 8g \
  -v "$PWD":/src:ro \
  -v "$PWD/target/screens/build":/build \
  -v "$PWD/target/screens/cargo":/opt/cargo/registry \
  -v "$PWD/target/screens/shots":/shots \
  -e WAIT="${WAIT:-12}" tunewright-screens bash /src/packaging/screens/shoot.sh "$@"
