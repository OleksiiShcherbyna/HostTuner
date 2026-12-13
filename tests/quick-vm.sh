#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
distro=${1:-ubuntu-24.04}
case "$distro" in
  ubuntu-24.04) url=https://cloud-images.ubuntu.com/noble/current; image=noble-server-cloudimg-amd64.img; sum=sha256sum ;;
  debian-13) url=https://cloud.debian.org/images/cloud/trixie/latest; image=debian-13-generic-amd64.qcow2; sum=sha512sum ;;
  *) exit 2 ;;
esac
cargo build --locked --release -p tw
umask 077
cache=${XDG_CACHE_HOME:-$HOME/.cache}/tw-vm
dir=$cache/$distro
mkdir -p "$dir"
exec 9>"$dir/lock"
flock -n 9 || exit 1
port=2231
if [[ $distro == debian-13 ]]; then port=2232; fi
port=${TW_E2E_SSH_PORT:-$port}
if [[ ! -f $cache/$image ]]; then
  curl -fsSL "$url/${sum^^}S" -o "$cache/${sum^^}S"
  curl -fsSL "$url/$image" -o "$cache/$image.part"
  mv "$cache/$image.part" "$cache/$image"
fi
boot=()
if [[ ! -f $dir/ready ]]; then
  hash=$(awk -v f="$image" '$2 == f || $2 == "*" f {print $1; exit}' "$cache/${sum^^}S")
  printf '%s  %s\n' "$hash" "$cache/$image" | "$sum" -c -
  [[ -f $dir/key ]] || ssh-keygen -q -t ed25519 -N '' -f "$dir/key"
  cat > "$dir/user-data" <<DATA
#cloud-config
users:
  - name: twtest
    shell: /bin/bash
    sudo: ALL=(ALL) NOPASSWD:ALL
    ssh_authorized_keys: [$(cat "$dir/key.pub")]
ssh_pwauth: false
DATA
  printf 'instance-id: tw-quick-%s\n' "$distro" > "$dir/meta-data"
  cloud-localds "$dir/seed.iso" "$dir/user-data" "$dir/meta-data"
  qemu-img create -f qcow2 -F qcow2 -b "$cache/$image" "$dir/disk.qcow2" 8G
  rm -f "$dir/known_hosts"
else
  boot=(-loadvm clean)
fi
accel=tcg
[[ -r /dev/kvm && -w /dev/kvm ]] && accel=kvm
echo "$distro $accel ${boot[*]}"
qemu-system-x86_64 -machine "accel=$accel" -cpu max -m 1536 -smp 2 \
  -drive "file=$dir/disk.qcow2,if=virtio,format=qcow2" \
  -drive "file=$dir/seed.iso,if=virtio,format=raw,readonly=on" \
  -netdev "user,id=n,hostfwd=tcp:127.0.0.1:$port-:22" -device virtio-net-pci,netdev=n \
  -display none -monitor none -qmp "unix:$dir/qmp,server=on,wait=off" \
  -serial "file:$dir/serial.log" "${boot[@]}" &
pid=$!
trap 'kill "$pid" 2>/dev/null || true; wait "$pid" || true' EXIT
ssh_guest() { ssh -i "$dir/key" -p "$port" -o BatchMode=yes -o StrictHostKeyChecking=accept-new -o UserKnownHostsFile="$dir/known_hosts" -o ConnectTimeout=10 twtest@127.0.0.1 "$@"; }
if [[ ! -f $dir/ready ]]; then
  for i in {1..90}; do
    kill -0 "$pid"
    if ssh_guest true 2>/dev/null; then break; fi
    sleep 1
  done
  ssh_guest 'cloud-init status --wait || test $? = 2'
  python3 - "$dir/qmp" <<'PY'
import json, socket, sys
with socket.socket(socket.AF_UNIX) as sock:
    sock.settimeout(120)
    sock.connect(sys.argv[1])
    stream = sock.makefile('rb')
    json.loads(stream.readline())
    for request in ({"execute":"qmp_capabilities"},
                    {"execute":"human-monitor-command","arguments":{"command-line":"savevm clean"}}):
        sock.sendall(json.dumps(request).encode()+b'\n')
        while True:
            reply=json.loads(stream.readline())
            if 'event' not in reply:
                break
        if reply.get('return') not in ({}, ''):
            sys.exit(str(reply))
PY
  touch "$dir/ready"
fi
if [[ ${2:-} == profiles ]]; then
  source tests/profile-vm.sh
  exit 0
fi
# Use one SSH connection for both the new executable and the smoke test.
guest_test=$(cat <<'GUEST'
set -eo pipefail
test ! -e /usr/local/bin/tw
cat > /tmp/tw
sudo install /tmp/tw /usr/local/bin/tw
sudo sysctl -w vm.swappiness=60
sudo tw scan >/dev/null
sudo tw bench >/dev/null
sudo tw plan low-latency | grep 'vm.swappiness: 60 → 10'
id=$(printf 'ПРИМЕНИТЬ\n' | sudo tw apply low-latency | sed -nE 's/.*sudo tw rollback ([0-9-]+).*/\1/p' | tail -1)
test -n "$id"
test "$(sudo sysctl -n vm.swappiness)" = 10
sudo tw bench --after >/dev/null
sudo tw rollback "$id"
test "$(sudo sysctl -n vm.swappiness)" = 60
test ! -e /etc/sysctl.d/91-tunewright-low-latency.conf
echo 'PASS scan, bench, plan, apply, rollback'
GUEST
)
for i in {1..100}; do
  kill -0 "$pid"
  [[ -S $dir/qmp ]] && break
  sleep 0.1
done
ssh_guest "$guest_test" <target/release/tw
