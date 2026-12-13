# Sourced from quick-vm.sh: tests/quick-vm.sh <distro> run
for i in {1..100}; do
  kill -0 "$pid"
  [[ -S $dir/qmp ]] && break
  sleep 0.1
done
for i in {1..60}; do ssh_guest true 2>/dev/null && break; sleep 1; done
ssh_guest "sudo date -s @$(date +%s) >/dev/null"
ssh_guest 'cat >/tmp/newtw && sudo install /tmp/newtw /usr/local/bin/tw' <target/release/tw
ssh_guest 'bash -s' <<'GUEST'
set -uo pipefail
fail() { echo "FAIL: $*"; exit 1; }
sw() { sudo sysctl -n vm.swappiness; }
sudo sysctl -w vm.swappiness=60 >/dev/null

echo "== without root: refused, nothing changes"
if tw run --profile low-latency --cpu-only </dev/null >/tmp/noroot.log 2>&1; then fail "run succeeded without root"; fi
grep -q sudo /tmp/noroot.log || fail "no sudo hint"

echo "== declining the measurement: no load starts"
printf 'no\n' | sudo tw run --profile low-latency --cpu-only >/tmp/decline1.log 2>&1 && fail "refusal was treated as success"
grep -q 'Step 3 of 9' /tmp/decline1.log || fail "no measurement step"
test ! -e /var/lib/tunewright/benchmarks/baseline.json || fail "baseline created without consent"
test "$(sw)" = 60 || fail "swappiness changed"

echo "== declining consent: no changes"
printf 'MEASURE\nno\n' | sudo tw run --profile low-latency --cpu-only >/tmp/decline2.log 2>&1 && fail "refusal was treated as success"
grep -q 'Step 5 of 9' /tmp/decline2.log || fail "no consent step"
grep -q 'What the words mean' /tmp/decline2.log || fail "no glossary shown"
test "$(sw)" = 60 || fail "swappiness changed without consent"
test ! -e /etc/sysctl.d/91-tunewright-low-latency.conf || fail "file created without consent"

echo "== full path with rollback"
printf 'MEASURE\nAPPLY\nMEASURE\nROLLBACK\n' | sudo tw run --profile low-latency --cpu-only >/tmp/full.log 2>&1 || { cat /tmp/full.log; fail "full path failed"; }
for n in 1 2 3 4 5 6 7 8 9; do grep -q "Step $n of 9" /tmp/full.log || fail "no step $n"; done
grep -q 'BASELINE' /tmp/full.log || fail "no baseline chart"
grep -q 'BEFORE / AFTER' /tmp/full.log || fail "no before/after chart"
grep -q 'SERVER OPTIMIZATION ANALYSIS' /tmp/full.log || fail "no analysis text"
grep -q 'Recommendation:' /tmp/full.log || fail "no recommendation"
grep -q 'Not verified: this server is virtual' /tmp/full.log || fail "no VM caveat"
grep -q 'was cancelled. The previous values were restored' /tmp/full.log || fail "no rollback confirmation"
test "$(sw)" = 60 || fail "swappiness did not return"
test ! -e /etc/sysctl.d/91-tunewright-low-latency.conf || fail "settings file remained"

echo "== full path: keep, then manual rollback"
printf 'MEASURE\nAPPLY\nMEASURE\nKEEP\n' | sudo tw run --profile low-latency --cpu-only >/tmp/keep.log 2>&1 || { cat /tmp/keep.log; fail "KEEP path failed"; }
test "$(sw)" = 10 || fail "setting did not stay"
id=$(sed -nE 's/.*sudo tw rollback ([0-9-]+).*/\1/p' /tmp/keep.log | tail -1)
test -n "$id" || fail "no transaction ID"
sudo tw rollback "$id" >/dev/null || fail "manual rollback failed"
test "$(sw)" = 60 || fail "manual rollback did not restore the value"

echo "== diagnostics only and the file-server alias"
sudo tw run --profile common --cpu-only </dev/null | grep -q 'no changes will be made' || fail "common changes the system"
printf 'MEASURE\n' | sudo tw run --profile file-server --cpu-only >/tmp/files.log 2>&1
grep -q 'File' /tmp/files.log || grep -q 'files' /tmp/files.log || fail "file-server alias did not work"
test "$(sw)" = 60 || fail "file-server changed swappiness"
echo 'PASS tw run'
GUEST
ssh_guest 'cat >/tmp/tui-flow.py' <tests/tui-flow.py
ssh_guest 'set -e; sudo sysctl -w vm.swappiness=60 >/dev/null; sudo rm -rf /var/lib/tunewright/benchmarks; sudo python3 /tmp/tui-flow.py; id=$(sudo tw rollback latest | grep -oE "[0-9]{6,}[0-9-]*" | head -1); test "$(sudo sysctl -n vm.swappiness)" = 60; test ! -e /etc/sysctl.d/91-tunewright-low-latency.conf; echo PASS tui rollback'
