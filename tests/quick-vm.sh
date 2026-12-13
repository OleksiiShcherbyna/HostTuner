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
  if [[ ${2:-} == bench || ${2:-} == show ]] && qemu-img snapshot -l "$dir/disk.qcow2" | awk '$2=="bench"{found=1} END{exit !found}'; then
    boot=(-loadvm bench)
  fi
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
save_snapshot() {
  python3 - "$dir/qmp" "$1" <<'PY'
import json, socket, sys
with socket.socket(socket.AF_UNIX) as sock:
    sock.settimeout(120)
    sock.connect(sys.argv[1])
    stream = sock.makefile('rb')
    json.loads(stream.readline())
    for request in ({"execute":"qmp_capabilities"},
                    {"execute":"human-monitor-command","arguments":{"command-line":"savevm "+sys.argv[2]}}):
        sock.sendall(json.dumps(request).encode()+b'\n')
        while True:
            reply=json.loads(stream.readline())
            if 'event' not in reply:
                break
        if reply.get('return') not in ({}, ''):
            sys.exit(str(reply))
PY
}
ssh_guest() { ssh -i "$dir/key" -p "$port" -o BatchMode=yes -o StrictHostKeyChecking=accept-new -o UserKnownHostsFile="$dir/known_hosts" -o ConnectTimeout=10 twtest@127.0.0.1 "$@"; }
if [[ ! -f $dir/ready ]]; then
  for i in {1..90}; do
    kill -0 "$pid"
    if ssh_guest true 2>/dev/null; then break; fi
    sleep 1
  done
  ssh_guest 'cloud-init status --wait || test $? = 2'
  save_snapshot clean
  touch "$dir/ready"
fi
if [[ ${2:-} == bench ]]; then
  for i in {1..100}; do
    kill -0 "$pid"
    [[ -S $dir/qmp ]] && break
    sleep 0.1
  done
  ssh_guest "sudo date -s @$(date +%s)"
  if [[ ${boot[1]:-} != bench ]]; then
    ssh_guest 'sudo env TW_DISPOSABLE_GUEST=1 bash -s' <tests/bench-setup.sh
    save_snapshot bench
  fi
  ssh_guest 'cat >/tmp/newtw && sudo install /tmp/newtw /usr/local/bin/tw' <target/release/tw
  ssh_guest 'sudo env TW_DISPOSABLE_GUEST=1 bash -s' <tests/bench-guest.sh
  exit 0
fi
if [[ ${2:-} == profiles ]]; then
  source tests/profile-vm.sh
  exit 0
fi
if [[ ${2:-} == show ]]; then
  source tests/show-vm.sh
  exit 0
fi
if [[ ${2:-} == fix ]]; then
  source tests/fix-vm.sh
  exit 0
fi
if [[ ${2:-} == kernel ]]; then
  source tests/kernel-vm.sh
  exit 0
fi
if [[ ${2:-} == release ]]; then
  source tests/release-vm.sh
  exit 0
fi
if [[ ${2:-} == node ]]; then
  source tests/node-vm.sh
  exit 0
fi
if [[ ${2:-} == run ]]; then
  source tests/run-vm.sh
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
echo MEASURE | sudo tw bench --cpu-only >/dev/null
sudo tw plan low-latency | grep 'vm.swappiness: 60 → 10'
id=$(printf 'APPLY\n' | sudo tw apply low-latency | sed -nE 's/.*sudo tw rollback ([0-9-]+).*/\1/p' | tail -1)
test -n "$id"
test "$(sudo sysctl -n vm.swappiness)" = 10
echo MEASURE | sudo tw bench --cpu-only --after >/dev/null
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
