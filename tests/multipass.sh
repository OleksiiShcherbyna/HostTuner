#!/usr/bin/env bash
# Run on a Mac (or Linux) that has Multipass installed. Tests the released binary in a throw-away
# Ubuntu 24.04 VM; it never touches the host. Usage: tests/multipass.sh [apply]
#   without "apply": checksum + read-only commands only.
#   with "apply":    also measure, apply low-latency, report and roll back INSIDE the VM.
set -euo pipefail
cd "$(dirname "$0")/.."
command -v multipass >/dev/null || { echo "install Multipass first: https://multipass.run"; exit 2; }
case "$(uname -m)" in arm64|aarch64) arch=aarch64 ;; *) arch=x86_64 ;; esac
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
name=Tunewright-$version-server-linux-$arch
[[ -f dist/$name && -f dist/SHA256SUMS ]] || { echo "dist/$name is missing; run tests/release.sh on a Linux machine first"; exit 2; }
vm=tw-test-$$
trap 'multipass delete --purge "$vm" >/dev/null 2>&1 || true' EXIT
multipass launch 24.04 --name "$vm" --cpus 2 --memory 2G --disk 8G
multipass transfer "dist/$name" "$vm:/home/ubuntu/$name"
multipass transfer dist/SHA256SUMS "$vm:/home/ubuntu/SHA256SUMS"
multipass exec "$vm" -- bash -s -- "$name" "${1:-}" <<'GUEST'
set -euo pipefail
name=$1; mode=$2
cd ~
grep " $name\$" SHA256SUMS | sha256sum -c -
sudo install -m 0755 "$name" /usr/local/bin/tw
tw --version
tw scan | head -12
tw plan low-latency >/dev/null
sudo tw audit | head -12
tw fix list
sudo tw kernel check | head -12
echo "PASS read-only commands"
if [[ $mode == apply ]]; then
  sudo sysctl -w vm.swappiness=60 >/dev/null
  echo MEASURE | sudo tw bench --cpu-only
  id=$(printf 'APPLY\n' | sudo tw apply low-latency | sed -nE 's/.*sudo tw rollback ([0-9-]+).*/\1/p' | tail -1)
  test "$(sudo sysctl -n vm.swappiness)" = 10
  echo MEASURE | sudo tw bench --cpu-only --after
  sudo tw report --format markdown | head -20
  sudo tw rollback "$id"
  test "$(sudo sysctl -n vm.swappiness)" = 60
  echo "PASS apply and rollback"
fi
GUEST
echo "OK. The VM $vm is deleted on exit."
