#!/usr/bin/env bash
# Sourced by quick-vm.sh with a disposable guest and a pinned SSH key.
set -euo pipefail
declare -F ssh_guest >/dev/null || exit 2
# The restored snapshot may not answer SSH immediately.
for i in {1..100}; do
  kill -0 "$pid"
  [[ -S $dir/qmp ]] && break
  sleep 0.1
done
for i in {1..60}; do ssh_guest true 2>/dev/null && break; sleep 1; done
# A restored snapshot may be many minutes behind the host. Align guest time before the watchdog starts.
ssh_guest "sudo date -s @$(date +%s)"
ssh_guest 'set -e; cat >/tmp/tw; sudo install /tmp/tw /usr/local/bin/tw' <target/release/tw
ssh_guest 'sudo bash -se' <<'PRE'
set -o pipefail
test "$(systemd-detect-virt)" = qemu || test "$(systemd-detect-virt)" = kvm
mkdir -p /var/lib/tw-test
cd /var/lib/tw-test
cat /proc/sys/kernel/random/boot_id | tee boot
sysctl -w net.core.somaxconn=128 vm.swappiness=60
echo MEASURE | tw bench --cpu-only >/dev/null
# Keep one listener full without accepting connections. Only loopback is used.
cat >pressure.py <<'PY'
import socket,time
s=socket.socket()
s.bind(('127.0.0.1',18443))
s.listen(65535)
clients=[]
while True:
    c=socket.socket()
    c.setblocking(False)
    c.connect_ex(('127.0.0.1',18443))
    clients.append(c)
    if len(clients)>320:
        clients.pop(150).close()
    time.sleep(.004)
PY
systemd-run --quiet --unit=tw-pressure /usr/bin/python3 "$PWD/pressure.py"
sleep 3
printf 'APPLY\n' | tw apply web | tee apply
sed -nE 's/.*sudo tw confirm ([0-9-]+).*/\1/p' apply | tail -1 >id
test -s id
tw confirm "$(cat id)"
systemctl stop tw-pressure
test "$(sysctl -n net.core.somaxconn)" = 4096
cat /etc/sysctl.d/90-tunewright-web-listen-backlog.conf
sync
PRE
ssh_guest 'sudo systemctl reboot' || true
for i in {1..100}; do
  if ssh_guest 'test "$(cat /proc/sys/kernel/random/boot_id)" != "$(cat /var/lib/tw-test/boot)" && systemctl is-active --quiet systemd-sysctl.service' 2>/dev/null; then break; fi
  sleep 3
done
ssh_guest 'sudo bash -se' <<'POST'
cd /var/lib/tw-test
cat /proc/sys/kernel/random/boot_id
test "$(cat /proc/sys/kernel/random/boot_id)" != "$(cat boot)"
id=$(cat id)
test "$(sysctl -n net.core.somaxconn)" = 4096
test ! -e "/etc/systemd/system/tunewright-rollback-$id.timer"
grep '"state": "confirmed"' "/var/lib/tunewright/transactions/$id.json"
tw rollback "$id"
test "$(sysctl -n net.core.somaxconn)" = 128
test ! -e /etc/sysctl.d/90-tunewright-web-listen-backlog.conf
echo 'PASS confirm + reboot + rollback'
POST
fault=$(mktemp)
gcc -shared -fPIC -O2 -o "$fault" tests/fail-scheduler.c -ldl
ssh_guest 'cat > /tmp/fault.so' <"$fault"
rm -f "$fault"
sed 's/reboot_required = false/reboot_required = true/' profiles/low-latency.toml |
    ssh_guest 'sudo mkdir -p /etc/tunewright/profiles && sudo tee /etc/tunewright/profiles/reboot-test.toml >/dev/null'
ssh_guest 'sudo bash -se' <<'CHECK'
set -o pipefail
cd /var/lib/tw-test
sysctl -w vm.swappiness=60
echo MEASURE | tw bench --cpu-only >/dev/null
file=/etc/sysctl.d/91-tunewright-low-latency.conf
other=/etc/sysctl.d/98-other.conf
test ! -e "$file" && test ! -e "$other" || exit 1
echo '-vm/swappiness = 40' >"$other"
sha256sum "$other" >other.sha
tw plan low-latency >conflict
grep '98-other.conf' conflict
printf 'APPLY\n' | tw apply low-latency >partial
test "$(sysctl -n vm.swappiness)" = 60
test ! -e "$file"
sha256sum -c other.sha
tw rollback latest
rm "$other"
echo 'PASS foreign sysctl'
# Stand-in for an active TuneD unit, without installing a tuning daemon.
systemd-run --quiet --unit=tuned.service --collect /usr/bin/sleep 120
tw plan low-latency >tuned
grep 'TuneD' tuned
grep 'Apply (0)' tuned
systemctl stop tuned.service
echo 'PASS TuneD unit detection'
if printf 'APPLY\n' | tw apply reboot-test >declined 2>&1; then exit 1; fi
grep 'No separate consent' declined
test "$(sysctl -n vm.swappiness)" = 60
test ! -e "$file"
printf 'APPLY\nWITH REBOOT\n' | tw apply reboot-test >accepted
test "$(sysctl -n vm.swappiness)" = 10
tw rollback latest
echo 'PASS separate consent'
snapshot(){ cat /proc/sys/vm/swappiness /sys/block/vd*/queue/scheduler; }
snapshot >before
if printf 'APPLY\n' | LD_PRELOAD=/tmp/fault.so tw apply low-latency >fault 2>&1; then exit 1; fi
grep -F 'The original state was restored' fault
grep 'queue/scheduler' fault
snapshot >after
cmp before after
test ! -e "$file"
cat before after
echo 'PASS mid-package rollback'
CHECK
