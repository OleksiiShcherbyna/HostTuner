#!/usr/bin/env bash
# Runs inside the container made by run.sh.
set -euo pipefail
cp -a /src/Cargo.toml /src/Cargo.lock /tmp/ 2>/dev/null || true
mkdir -p /work && cd /src && tar -c --exclude=./target --exclude=./crates/client-gui/target --exclude=./.git --exclude=./.claude . | tar -x -C /work
cd /work/crates/client-gui
CARGO_TARGET_DIR=/build nice cargo build -q -j4 --features shots

# A server to look at: this container, reached over its own ssh.
mkdir -p /run/sshd /root/.ssh /cfg /bin-dir
ssh-keygen -q -A
ssh-keygen -q -t ed25519 -N '' -f /root/.ssh/id_ed25519
cp /root/.ssh/id_ed25519.pub /root/.ssh/authorized_keys
/usr/sbin/sshd
cp /src/target/x86_64-unknown-linux-musl/release/ht /bin-dir/HostTuner-0.0.0-linux-TUI-x86_64
chmod -R go-w /bin-dir
# Three names for the same machine, two of them in a group, so that the side panel has something to show.
server() { printf '{"name":"%s","host":"127.0.0.1","port":null,"user":"root","auth":"key","key_path":"/root/.ssh/id_ed25519","group":"%s","remember":false}' "$1" "$2"; }
printf '[%s,%s,%s]' "$(server production-web devops)" "$(server production-db devops)" "$(server backup '')" >/cfg/servers.json

Xvfb :9 -screen 0 1440x900x24 >/dev/null 2>&1 &
export DISPLAY=:9 TWC_CONFIG_DIR=/cfg TWC_NO_UPDATE=1 XDG_RUNTIME_DIR=/tmp LANG=en_US.UTF-8
sleep 1
tabs=("$@")
[ ${#tabs[@]} -gt 0 ] || tabs=(overview updates security disk services terminal alerts processes)
for tab in "${tabs[@]}"; do
  TWC_SHOW=$tab /build/debug/htc --bin-dir /bin-dir >"/shots/$tab.log" 2>&1 &
  pid=$!
  sleep "${WAIT:-12}"
  import -window root "/shots/$tab.png" || true
  kill "$pid" 2>/dev/null || echo "$tab: the window had already closed"
  wait "$pid" 2>/dev/null || true
  echo "shot $tab"
done
