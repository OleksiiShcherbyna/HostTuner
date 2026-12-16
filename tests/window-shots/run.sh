#!/usr/bin/env bash
# Pictures of the window, taken with no screen: a throwaway "server" and a throwaway desktop in
# two containers on a network of their own. Nothing of the machine that runs this is in them
# except its kernel version, CPU model and load.
#   packaging/linux/build.sh && tests/window-shots/run.sh   -> docs/screenshots/window-*.png
set -euo pipefail
cd "$(dirname "$0")/../.."
here=tests/window-shots
version=$(cargo pkgid -p tw-client | sed 's/.*[#@]//')
work=$(mktemp -d)
net=tw-shots
cleanup() {
  docker rm -f tw-shot-srv tw-shot-gui >/dev/null 2>&1 || true
  docker network rm "$net" >/dev/null 2>&1 || true
  rm -rf "$work"
}
trap cleanup EXIT
docker build -q -t tw-shot-server -f "$here/Dockerfile.server" "$here"
docker build -q -t tw-shot-desktop -f "$here/Dockerfile.desktop" "$here"
ssh-keygen -q -t ed25519 -N '' -f "$work/id"
mkdir "$work/app" "$work/out" "$work/cfg"
tar -xzf "dist/Tunewright-$version-window-linux-x86_64.tar.gz" -C "$work/app" --strip-components=1
cp "$here/shots.sh" "$work/app/"
cat >"$work/cfg/servers.json" <<JSON
[{"name":"demo","host":"demo-server","port":22,"user":"demo","auth":"key","key_path":"/home/shot/.ssh/id","group":""}]
JSON
# The containers read these as another user.
chmod 755 "$work" "$work/app"
chmod 644 "$work/id" "$work/id.pub"
chmod 777 "$work/out" "$work/cfg"
docker network create "$net" >/dev/null
docker run -d --name tw-shot-srv --hostname demo-server --network "$net" --network-alias demo-server \
  --cpus 2 -v "$work:/keys:ro" tw-shot-server >/dev/null
docker run --name tw-shot-gui --network "$net" --cpus 3 --shm-size 512m \
  -v "$work/app:/app:ro" -v "$work/out:/out" -v "$work/cfg:/cfg" -v "$work/id:/id:ro" \
  tw-shot-desktop bash /app/shots.sh
mkdir -p docs/screenshots
cp "$work"/out/*.png docs/screenshots/
ls docs/screenshots/window-*.png
