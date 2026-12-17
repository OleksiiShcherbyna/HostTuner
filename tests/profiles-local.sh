#!/usr/bin/env bash
# The `profiles` scenario of crates/xtask/src/scenarios.rs, run INSIDE a disposable guest where
# `cargo xtask vm` cannot drive a reboot (the test would end with the machine). Same commands
# and checks, split at the reboot:
#   sudo TW_DISPOSABLE_GUEST=1 tests/profiles-local.sh before   # ends by rebooting the guest
#   sudo TW_DISPOSABLE_GUEST=1 tests/profiles-local.sh after    # after logging in again
# Run from the repository root with target/release/ht built. Never on a real server.
set -uo pipefail
[ "${TW_DISPOSABLE_GUEST:-}" = 1 ] || { echo "Refusing: set TW_DISPOSABLE_GUEST=1 (throwaway VM only)"; exit 1; }
[ "$EUID" = 0 ] || { echo "Run with sudo"; exit 1; }
case "$(systemd-detect-virt)" in qemu | kvm) ;; *) echo "this test runs only in a disposable QEMU guest"; exit 1 ;; esac
repo=$(pwd)
[ -x "$repo/target/release/ht" ] || { echo "Run from the repository root after cargo build --release"; exit 1; }
log=$repo/artifacts/profiles-local/$(. /etc/os-release && echo "$ID-$VERSION_ID").log
mkdir -p "$(dirname "$log")"
exec > >(tee -a "$log") 2>&1

# Each check runs in a fresh root shell with pipefail, like Vm::sudo.
sh_() { bash -c "set -uo pipefail
$1"; }
need() { # need "what" script
  local out
  if out=$(sh_ "$2" 2>&1); then return 0; fi
  echo "FAIL: $1: $out"
  exit 1
}
need_fail() {
  local out
  if out=$(sh_ "$2" 2>&1); then
    echo "FAIL: $1 should have been refused, but it succeeded: $out"
    exit 1
  fi
}
need_has() { # need_has "what" needle script
  local out
  out=$(sh_ "$3" 2>&1)
  grep -qF -- "$2" <<<"$out" || { echo "FAIL: $1: expected \`$2\` in: $out"; exit 1; }
}
swappiness_is() { [ "$(sysctl -n vm.swappiness)" = "$1" ] || { echo "FAIL: $2"; exit 1; }; }
file=/etc/sysctl.d/91-tunewright-low-latency.conf

before() {
  install -m 0755 "$repo/target/release/ht" /usr/local/bin/ht
  echo "== 1 listen backlog: apply with a full queue, confirm, survive a reboot, roll back"
  need "start the full-queue listener" "rm -rf /var/lib/tunewright /var/lib/tw-test; mkdir -p /var/lib/tw-test; cd /var/lib/tw-test; cat /proc/sys/kernel/random/boot_id >boot; sysctl -w net.core.somaxconn=128 vm.swappiness=60 >/dev/null; echo MEASURE | ht bench --cpu-only >/dev/null; cat >pressure.py <<'PY'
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
systemd-run --quiet --unit=tw-pressure /usr/bin/python3 /var/lib/tw-test/pressure.py; sleep 3"
  local out id
  out=$(sh_ "cd /var/lib/tw-test; printf 'APPLY\n' | ht apply web" 2>&1) || { echo "FAIL: apply web: $out"; exit 1; }
  id=$(grep -o 'sudo ht confirm [0-9-]*[0-9]' <<<"$out" | tail -1 | awk '{print $4}')
  [ -n "$id" ] || { echo "FAIL: no ID after \`sudo ht confirm\` in: $out"; exit 1; }
  echo "$id" >/var/lib/tw-test/id
  need "confirm" "ht confirm $id; systemctl stop tw-pressure"
  need "value and file after apply" "test \"\$(sysctl -n net.core.somaxconn)\" = 4096 && cat /etc/sysctl.d/90-tunewright-web-listen-backlog.conf; sync"
  echo "transaction $id applied and confirmed; rebooting. Afterwards run: sudo TW_DISPOSABLE_GUEST=1 $0 after"
  systemctl reboot
}

after() {
  local id
  id=$(cat /var/lib/tw-test/id) || { echo "FAIL: run \`$0 before\` first"; exit 1; }
  need "the guest really rebooted" "for i in \$(seq 1 60); do systemctl is-active --quiet systemd-sysctl.service && break; sleep 2; done; test \"\$(cat /proc/sys/kernel/random/boot_id)\" != \"\$(cat /var/lib/tw-test/boot)\""
  need "setting survived the reboot, timer gone, state confirmed" "echo \"somaxconn=\$(sysctl -n net.core.somaxconn)\"; ls /etc/systemd/system/ | grep tunewright; grep '\"state\"' /var/lib/tunewright/transactions/$id.json; systemctl status systemd-sysctl.service --no-pager | tail -5; test \"\$(sysctl -n net.core.somaxconn)\" = 4096 && test ! -e /etc/systemd/system/tunewright-rollback-$id.timer && grep -q '\"state\": \"confirmed\"' /var/lib/tunewright/transactions/$id.json"
  need "rollback after the reboot" "ht rollback $id; test \"\$(sysctl -n net.core.somaxconn)\" = 128 && test ! -e /etc/sysctl.d/90-tunewright-web-listen-backlog.conf"
  echo "PASS confirm, reboot and rollback"

  gcc -shared -fPIC -O2 -o /tmp/fault.so "$repo/tests/fail-scheduler.c" -ldl || { echo "FAIL: could not build tests/fail-scheduler.c"; exit 1; }
  mkdir -p /etc/tunewright/profiles
  sed 's/reboot_required = false/reboot_required = true/g' "$repo/profiles/low-latency.toml" >/etc/tunewright/profiles/reboot-test.toml

  echo "== 2 a foreign sysctl file wins: the plan reports it and nothing is applied"
  need "fresh baseline" "cd /var/lib/tw-test; sysctl -w vm.swappiness=60 >/dev/null; echo MEASURE | ht bench --cpu-only >/dev/null"
  need "foreign file" "test ! -e $file && test ! -e /etc/sysctl.d/98-other.conf && echo '-vm/swappiness = 40' >/etc/sysctl.d/98-other.conf && sha256sum /etc/sysctl.d/98-other.conf >/var/lib/tw-test/other.sha"
  need_has "conflict named in the plan" "98-other.conf" "ht plan low-latency"
  sh_ "printf 'APPLY\n' | ht apply low-latency" >/dev/null 2>&1
  swappiness_is 60 "swappiness changed despite the foreign file"
  need "own file absent, foreign file untouched" "test ! -e $file && sha256sum -c /var/lib/tw-test/other.sha >/dev/null; rm -f /etc/sysctl.d/98-other.conf"
  echo "PASS foreign sysctl file respected"

  echo "== 3 an active TuneD unit stops all changes"
  need "stand-in unit" "systemd-run --quiet --unit=tuned.service --collect /usr/bin/sleep 120"
  need_has "TuneD named" "TuneD" "ht plan low-latency"
  need_has "nothing to apply" "Apply (0)" "ht plan low-latency"
  need "stop the stand-in" "systemctl stop tuned.service"
  echo "PASS TuneD unit detection"

  echo "== 4 a profile that needs a reboot requires separate consent"
  need_fail "apply without the reboot word" "printf 'APPLY\n' | ht apply reboot-test"
  need_has "refusal text" "No separate consent" "printf 'APPLY\n' | ht apply reboot-test"
  swappiness_is 60 "changed without reboot consent"
  need "no file without reboot consent" "test ! -e $file"
  need "apply with both words" "printf 'APPLY\nWITH REBOOT\n' | ht apply reboot-test >/dev/null"
  swappiness_is 10 "not applied with consent"
  need "rollback" "ht rollback latest"
  echo "PASS separate consent for reboot settings"

  echo "== 5 a failure in the middle of a package restores the original state"
  # The x86 guest has only vd* disks; this one also has sd*, so both are compared.
  # Step 2 applies the disk schedulers: put them back to `none`, or there is no write to fail.
  need "schedulers reset" "for f in /sys/block/[sv]d*/queue/scheduler; do echo none >\$f || exit 1; done"
  need "mid-package failure is fully undone" "snap(){ cat /proc/sys/vm/swappiness /sys/block/[sv]d*/queue/scheduler; }; snap >/tmp/before; printf 'APPLY\n' | LD_PRELOAD=/tmp/fault.so ht apply low-latency >/tmp/fault 2>&1 && exit 1; grep -qF 'The original state was restored' /tmp/fault && grep -q 'queue/scheduler' /tmp/fault && snap >/tmp/after && cmp /tmp/before /tmp/after && test ! -e $file"
  echo "PASS mid-package rollback"
  need "cleanup" "rm -f /etc/tunewright/profiles/reboot-test.toml /tmp/fault.so"
  echo "PASS profiles"
}

case "${1:-}" in
before) before ;;
after) after ;;
*) echo "Usage: $0 before|after"; exit 1 ;;
esac
