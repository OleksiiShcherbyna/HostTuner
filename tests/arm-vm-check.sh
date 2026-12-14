#!/usr/bin/env bash
# End-to-end check that runs INSIDE a disposable Ubuntu 24.04 or Debian 13 VM, for example on an
# Apple Silicon Mac. It changes vm.swappiness and rolls it back. Never run it on a real server.
#   sudo TW_DISPOSABLE_GUEST=1 ./arm-vm-check.sh /path/to/tw
set -uo pipefail

tw=${1:-}
[ "${TW_DISPOSABLE_GUEST:-}" = 1 ] || { echo "Refusing: set TW_DISPOSABLE_GUEST=1 (throwaway VM only)"; exit 1; }
[ "$EUID" = 0 ] || { echo "Run with sudo"; exit 1; }
[ -x "$tw" ] || { echo "Usage: $0 /path/to/tw"; exit 1; }
virt=$(systemd-detect-virt) || { echo "Refusing: this is not a virtual machine"; exit 1; }
tw=$(readlink -f "$tw")

work=$(mktemp -d)
cd "$work" || exit 1
log=$work/check.log
passed=0 failed=0
check() { # check "name" command...
  local name=$1
  shift
  if "$@" >>"$log" 2>&1; then
    echo "PASS $name"
    passed=$((passed + 1))
  else
    echo "FAIL $name"
    failed=$((failed + 1))
  fi
}
swappiness() { [ "$(sysctl -n vm.swappiness)" = "$1" ]; }
json() { "$@" | python3 -c 'import json,sys; json.load(sys.stdin)'; }

echo "Guest: $(. /etc/os-release && echo "$PRETTY_NAME"), $(uname -m), $virt" | tee -a "$log"

echo "== read-only commands"
check "version" "$tw" --version
check "scan" "$tw" scan
check "scan --json" json "$tw" scan --json
check "audit" "$tw" audit
check "audit --json" json "$tw" audit --json
check "diagnose" "$tw" diagnose --seconds 5
check "diagnose --json" json "$tw" diagnose --seconds 2 --json
check "latency" "$tw" latency
check "plan --dry-run" "$tw" plan low-latency --dry-run
check "node" "$tw" node
check "full report, HTML" "$tw" report --full -o "$work/report.html"

echo "== apply and roll back"
before=$(sysctl -n vm.swappiness)
sysctl -qw vm.swappiness=60
apply() { printf 'APPLY\n' | "$tw" apply low-latency; }
baseline() { echo MEASURE | "$tw" bench --cpu-only; }
after() { echo MEASURE | "$tw" bench --cpu-only --after; }
check "nothing changes without consent" bash -c "echo no | '$tw' apply low-latency; [ \$(sysctl -n vm.swappiness) = 60 ]"
check "baseline measurement" baseline
check "apply" apply
check "swappiness is 10" swappiness 10
check "measurement after" after
check "comparison report" "$tw" report
check "rollback" "$tw" rollback latest
check "swappiness is 60 again" swappiness 60

echo "== undo one setting"
check "apply again" bash -c "echo MEASURE | '$tw' bench --cpu-only && printf 'APPLY\n' | '$tw' apply low-latency"
check "rollback --only" "$tw" rollback latest --only vm.swappiness
check "that setting is restored" swappiness 60
# The other settings of the transaction, if there were any, go back too.
"$tw" rollback latest >>"$log" 2>&1
sysctl -qw vm.swappiness="$before"

echo
echo "$passed passed, $failed failed. Log and report: $work"
[ "$failed" = 0 ]
