#!/usr/bin/env bash
set -Eeuo pipefail

DISTRO=${1:?usage: tests/e2e-qemu.sh ubuntu-24.04|debian-13}
case "$DISTRO" in ubuntu-24.04|debian-13) ;; *) exit 2 ;; esac
ROOT=$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)
ARTIFACT_DIR=${TW_E2E_ARTIFACT_DIR:-"$ROOT/artifacts"}
mkdir -p "$ARTIFACT_DIR"
LOG="$ARTIFACT_DIR/tunewright-$DISTRO-qemu.log"
TMP=$(mktemp -d "${TMPDIR:-/tmp}/tw-qemu-${DISTRO}.XXXXXX")
PORT=${TW_E2E_SSH_PORT:-2229}
PIDFILE="$TMP/qemu.pid"
RESULTS="$TMP/results.tsv"
touch "$RESULTS"
exec > >(tee -a "$LOG") 2>&1

cleanup() {
  if [[ -f "$PIDFILE" ]]; then qpid=$(cat "$PIDFILE"); kill "$qpid" 2>/dev/null || true; fi
  echo "--- QEMU result table: $DISTRO ---"
  column -t -s $'\t' "$RESULTS" 2>/dev/null || cat "$RESULTS"
  rm -rf "$TMP"
}
trap cleanup EXIT
record() { printf '%s\t%s\n' "$1" "$2" | tee -a "$RESULTS"; }
fail() { record "$1" FAIL; exit 1; }

for tool in qemu-system-x86_64 qemu-img cloud-localds ssh ssh-keygen scp curl gcc; do command -v "$tool" >/dev/null || { echo "missing $tool"; exit 2; }; done
if [[ "$DISTRO" == ubuntu-24.04 ]]; then
  BASE_URL=https://cloud-images.ubuntu.com/noble/current
  IMAGE=noble-server-cloudimg-amd64.img
  SUMS=SHA256SUMS
  SUM_CMD=sha256sum
else
  BASE_URL=https://cloud.debian.org/images/cloud/trixie/latest
  IMAGE=debian-13-generic-amd64.qcow2
  SUMS=SHA512SUMS
  SUM_CMD=sha512sum
fi
curl -fsSL "$BASE_URL/$SUMS" -o "$TMP/SUMS"
curl -fL --retry 3 "$BASE_URL/$IMAGE" -o "$TMP/base.qcow2"
hash=$(awk -v f="$IMAGE" '$2 == f || $2 == "*" f {print $1}' "$TMP/SUMS" | head -n1)
[[ -n "$hash" ]] || { echo "No official checksum for $IMAGE"; exit 2; }
printf '%s  %s\n' "$hash" "$TMP/base.qcow2" | "$SUM_CMD" -c -
qemu-img resize "$TMP/base.qcow2" 8G
cp "$TMP/base.qcow2" "$TMP/disk.qcow2"

ssh-keygen -q -t ed25519 -N '' -f "$TMP/key"
pubkey=$(cat "$TMP/key.pub")
cat > "$TMP/user-data" <<EOF
#cloud-config
users:
  - default
  - name: twtest
    groups: [sudo]
    shell: /bin/bash
    sudo: ALL=(ALL) NOPASSWD:ALL
    ssh_authorized_keys: [$pubkey]
ssh_pwauth: false
EOF
printf 'instance-id: tunewright-%s\nlocal-hostname: tw-e2e\n' "$DISTRO" > "$TMP/meta-data"
cloud-localds "$TMP/seed.iso" "$TMP/user-data" "$TMP/meta-data"
ACCEL=tcg
[[ -c /dev/kvm && -r /dev/kvm && -w /dev/kvm ]] && ACCEL=kvm
echo "[INFO] booting $DISTRO with QEMU accel=$ACCEL"
qemu-system-x86_64 -machine "accel=$ACCEL" -cpu max -m 2048 -smp 2 \
  -drive "file=$TMP/disk.qcow2,if=virtio,format=qcow2" \
  -drive "file=$TMP/seed.iso,if=virtio,media=cdrom,readonly=on" \
  -netdev "user,id=net0,hostfwd=tcp:127.0.0.1:$PORT-:22" -device virtio-net-pci,netdev=net0 \
  -display none -monitor none -serial "file:$TMP/serial.log" -daemonize -pidfile "$PIDFILE"
SSH=(ssh -i "$TMP/key" -p "$PORT" -o BatchMode=yes -o StrictHostKeyChecking=no -o UserKnownHostsFile="$TMP/known_hosts" -o ConnectTimeout=3)
SCP=(scp -i "$TMP/key" -P "$PORT" -o StrictHostKeyChecking=no -o UserKnownHostsFile="$TMP/known_hosts")
ssh_vm() { "${SSH[@]}" twtest@127.0.0.1 "$@"; }
ready=0
for _ in $(seq 1 180); do if ssh_vm true >/dev/null 2>&1; then ready=1; break; fi; sleep 2; done
[[ $ready == 1 ]] || { cat "$TMP/serial.log"; echo 'SSH boot timeout'; exit 1; }

"${SCP[@]}" "$ROOT/target/release/tw" twtest@127.0.0.1:/tmp/tw
ssh_vm 'sudo install -o root -g root -m 0755 /tmp/tw /usr/local/bin/tw; sudo mkdir -p /usr/local/lib/tw-e2e'
cat > "$TMP/hold.py" <<'PY'
import socket,time
s=socket.socket(); s.setsockopt(socket.SOL_SOCKET,socket.SO_REUSEADDR,1); s.bind(("127.0.0.1",18443)); s.listen(65535)
while True: time.sleep(60)
PY
cat > "$TMP/pressure.py" <<'PY'
import socket,threading,time
keep=[]; lock=threading.Lock()
def run():
 while True:
  s=socket.socket(); s.settimeout(.08)
  try:
   s.connect(("127.0.0.1",18443))
   with lock:
    keep.append(s)
    if len(keep)>512: keep.pop(0).close()
  except OSError: s.close()
  time.sleep(.002)
for _ in range(48): threading.Thread(target=run,daemon=True).start()
while True: time.sleep(60)
PY
cat > "$TMP/kill-apply.sh" <<'SH'
#!/usr/bin/env bash
set -euo pipefail
rm -f /tmp/tw-sysctl-write-blocked
printf 'ПРИМЕНИТЬ\n' >/tmp/tw-confirm
LD_PRELOAD=/usr/local/lib/tw-e2e/hold-sysctl-write.so /usr/local/bin/tw apply web </tmp/tw-confirm >/tmp/tw-apply.log 2>&1 & p=$!
end=$((SECONDS+45))
while (( SECONDS < end )) && [[ ! -e /tmp/tw-sysctl-write-blocked ]]; do
  kill -0 "$p" 2>/dev/null || break
  sleep .01
done
[[ -e /tmp/tw-sysctl-write-blocked ]] || { cat /tmp/tw-apply.log; exit 1; }
for f in /var/lib/tunewright/transactions/*.json; do
  [[ -e "$f" ]] || continue
  state=$(python3 -c 'import json,sys; print(json.load(open(sys.argv[1])).get("state",""))' "$f")
  [[ "$state" == prepared ]] || continue
  id=$(basename "$f" .json)
  systemctl is-active --quiet "tunewright-rollback-$id.timer"
  [[ "$(sysctl -n net.core.somaxconn)" == 128 ]]
  [[ -e /etc/sysctl.d/90-tunewright-web-listen-backlog.conf ]]
  kill -9 "$p" 2>/dev/null || true
  echo "KILLED_TW id=$id at sysctl write; durable journal and active timer verified"
  exit 0
done
cat /tmp/tw-apply.log
exit 1
SH
chmod +x "$TMP/kill-apply.sh"
cat > "$TMP/snapshot-v02.py" <<'PY'
import glob,json,os
result={"swappiness":open("/proc/sys/vm/swappiness").read().strip(),"governors":{},"schedulers":{}}
for path in sorted(glob.glob("/sys/devices/system/cpu/cpu[0-9]*/cpufreq/scaling_governor")):
    cpu=path.split("/")[-3]
    result["governors"][cpu]=open(path).read().strip()
for path in sorted(glob.glob("/sys/block/*/queue/scheduler")):
    active=None
    for word in open(path).read().split():
        if word.startswith("[") and word.endswith("]"):
            active=word[1:-1]
    result["schedulers"][path.split("/")[3]]=active
print(json.dumps(result,sort_keys=True))
PY
cat > "$TMP/hold-sysctl-write.c" <<'C'
#define _GNU_SOURCE
#include <dlfcn.h>
#include <fcntl.h>
#include <limits.h>
#include <stdio.h>
#include <string.h>
#include <unistd.h>

ssize_t write(int fd, const void *buf, size_t count) {
  static ssize_t (*real_write)(int, const void *, size_t);
  if (!real_write) real_write = dlsym(RTLD_NEXT, "write");
  char procfd[64], target[PATH_MAX];
  snprintf(procfd, sizeof(procfd), "/proc/self/fd/%d", fd);
  ssize_t n = readlink(procfd, target, sizeof(target) - 1);
  if (n > 0) {
    target[n] = '\0';
    if (strcmp(target, "/proc/sys/net/core/somaxconn") == 0) {
      int marker = open("/tmp/tw-sysctl-write-blocked", O_CREAT | O_WRONLY, 0644);
      if (marker >= 0) close(marker);
      for (;;) pause();
    }
  }
  return real_write(fd, buf, count);
}
C
gcc -shared -fPIC -O2 -o "$TMP/hold-sysctl-write.so" "$TMP/hold-sysctl-write.c" -ldl
"${SCP[@]}" "$TMP/hold.py" "$TMP/pressure.py" "$TMP/kill-apply.sh" "$TMP/hold-sysctl-write.so" "$TMP/snapshot-v02.py" twtest@127.0.0.1:/tmp/
ssh_vm 'sudo install -o root -g root -m 0644 /tmp/hold.py /usr/local/lib/tw-e2e/hold.py; sudo install -o root -g root -m 0644 /tmp/pressure.py /usr/local/lib/tw-e2e/pressure.py; sudo install -o root -g root -m 0755 /tmp/kill-apply.sh /usr/local/sbin/tw-e2e-kill-apply'
ssh_vm 'sudo install -o root -g root -m 0644 /tmp/hold-sysctl-write.so /usr/local/lib/tw-e2e/hold-sysctl-write.so; sudo install -o root -g root -m 0755 /tmp/snapshot-v02.py /usr/local/sbin/tw-e2e-snapshot-v02'
# Install optional benchmark tools only in the disposable guest and provide an explicit local iperf3 peer.
ssh_vm 'sudo apt-get update && sudo env DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends fio sysbench iperf3 rt-tests && sudo systemd-run --quiet --unit=tw-e2e-iperf --collect /usr/bin/iperf3 -s -p 5201'
ssh_vm 'sudo sysctl -w net.core.somaxconn=128 vm.swappiness=60; test ! -e /etc/sysctl.d/90-tunewright-web-listen-backlog.conf; sudo tw bench --iperf-peer 127.0.0.1 --fio-scratch'

stop_pressure() { ssh_vm 'sudo systemctl stop tw-e2e-pressure.service tw-e2e-hold.service >/dev/null 2>&1 || true'; sleep 1; }
start_pressure() {
  ssh_vm 'sudo sysctl -w net.core.somaxconn=128 >/dev/null; sudo rm -f /etc/sysctl.d/90-tunewright-web-listen-backlog.conf; sudo systemd-run --quiet --unit=tw-e2e-hold --collect /usr/bin/python3 /usr/local/lib/tw-e2e/hold.py; sudo systemd-run --quiet --unit=tw-e2e-pressure --collect /usr/bin/python3 /usr/local/lib/tw-e2e/pressure.py'
  sleep 2
}
assert_original() {
  local id=${1:-none}
  ssh_vm "test \"\$(sudo sysctl -n net.core.somaxconn)\" = 128 && test ! -e /etc/sysctl.d/90-tunewright-web-listen-backlog.conf && test ! -e /etc/systemd/system/tunewright-rollback-$id.timer && test ! -e /etc/systemd/system/tunewright-rollback-$id.service && test \"\$(sudo python3 -c 'import json; print(json.load(open(\"/var/lib/tunewright/transactions/$id.json\"))[\"state\"])')\" = rolled_back"
}
prepare() {
  stop_pressure; start_pressure
  plan=$(ssh_vm 'sudo tw plan web')
  printf '%s\n' "$plan" | tee -a "$LOG"
  grep -q 'net.core.somaxconn: 128 → 4096' <<<"$plan" && grep -Eq 'process=python3 pid=[0-9]+' <<<"$plan"
}
do_apply() {
  output=$(ssh_vm "printf 'ПРИМЕНИТЬ\\n' | sudo /usr/local/bin/tw apply web") || { printf '%s\n' "$output"; return 1; }
  printf '%s\n' "$output" | tee -a "$LOG" >&2
  printf '%s\n' "$output" | sed -nE 's/.*sudo tw confirm ([0-9-]+).*/\1/p' | tail -n1
}

# Rollback failure-injection scenarios are separate from the focused network
# diagnostics. CI normally runs both; the manual diagnostic workflow can skip
# these to avoid spending most of its time in unrelated 2-minute watchdog waits.
if [[ "${TW_E2E_IPERF_ONLY:-0}" != 1 ]]; then
# Scenario 1: apply + confirm, inspect applied state, rollback to exact baseline.
prepare || fail apply-confirm
id=$(do_apply) || fail apply-confirm
[[ -n "$id" ]] || fail apply-confirm
ssh_vm "sudo tw confirm $id; test \"\$(sudo sysctl -n net.core.somaxconn)\" = 4096; test \"\$(sudo cat /etc/sysctl.d/90-tunewright-web-listen-backlog.conf)\" = 'net.core.somaxconn = 4096'; sudo tw rollback $id"
assert_original "$id" || fail apply-confirm
record apply-confirm PASS

# Scenario 2: apply + explicit rollback.
prepare || fail apply-rollback
id=$(do_apply) || fail apply-rollback
ssh_vm "sudo tw rollback $id"
assert_original "$id" || fail apply-rollback
record apply-rollback PASS

# Scenario 3: actual QEMU reboot before confirm; persistent timer must restore original state.
prepare || fail reboot-before-confirm
id=$(do_apply) || fail reboot-before-confirm
ssh_vm 'sudo systemctl reboot' >/dev/null 2>&1 || true
sleep 12
ready=0
for _ in $(seq 1 90); do if ssh_vm true >/dev/null 2>&1; then ready=1; break; fi; sleep 2; done
[[ $ready == 1 ]] || fail reboot-before-confirm
sleep 130
assert_original "$id" || fail reboot-before-confirm
record reboot-before-confirm PASS

# Scenario 4: drop the SSH client after apply returns, never confirm, wait for systemd rollback.
prepare || fail ssh-loss
ssh -i "$TMP/key" -p "$PORT" -o BatchMode=yes -o StrictHostKeyChecking=no -o UserKnownHostsFile="$TMP/known_hosts" \
  twtest@127.0.0.1 "printf 'ПРИМЕНИТЬ\\n' | sudo /usr/local/bin/tw apply web; sleep 600" >"$TMP/ssh-loss.log" 2>&1 &
ssh_pid=$!
for _ in $(seq 1 90); do grep -q 'sudo tw confirm ' "$TMP/ssh-loss.log" && break; sleep 1; done
cat "$TMP/ssh-loss.log" | tee -a "$LOG"
id=$(sed -nE 's/.*sudo tw confirm ([0-9-]+).*/\1/p' "$TMP/ssh-loss.log" | tail -n1)
[[ -n "$id" ]] || { kill -9 "$ssh_pid" 2>/dev/null || true; fail ssh-loss; }
kill -9 "$ssh_pid" 2>/dev/null || true; wait "$ssh_pid" 2>/dev/null || true
sleep 130
assert_original "$id" || fail ssh-loss
record ssh-loss PASS

# Scenario 5: SIGKILL tw after its durable prepare record and timer are present.
prepare || fail kill-during-apply
kill_output=$(ssh_vm 'sudo /usr/local/sbin/tw-e2e-kill-apply') || { printf '%s\n' "$kill_output"; fail kill-during-apply; }
printf '%s\n' "$kill_output" | tee -a "$LOG"
id=$(sed -nE 's/.*KILLED_TW id=([0-9-]+).*/\1/p' <<<"$kill_output" | tail -n1)
[[ -n "$id" ]] || fail kill-during-apply
sleep 130
assert_original "$id" || fail kill-during-apply
record kill-during-apply PASS

stop_pressure
fi
stop_pressure

# v0.2 low-latency sysctl/sysfs application and exact rollback.
DIAG_HOST="$ARTIFACT_DIR/iperf-diagnostics/$DISTRO"
mkdir -p "$DIAG_HOST"
ssh_vm 'sudo systemd-run --quiet --unit=tw-e2e-iperf --collect /usr/bin/iperf3 -s -p 5201; sleep 1; sudo systemctl is-active --quiet tw-e2e-iperf.service; sudo mkdir -p /var/tmp/tw-iperf-diagnostics; sudo sysctl -w vm.swappiness=60 >/dev/null; sudo python3 /usr/local/sbin/tw-e2e-snapshot-v02 >/tmp/tw-v02-before.json; sudo tw bench --iperf-peer 127.0.0.1 --fio-scratch'

run_iperf_repeats() {
  local phase=$1
  ssh_vm "sudo bash -s -- '$phase'" <<'REMOTE'
set -u
phase=$1
dir=/var/tmp/tw-iperf-diagnostics
sysctl -a >"$dir/sysctl-$phase-before.txt" 2>"$dir/sysctl-$phase-before.stderr"
for n in 1 2 3 4 5; do
  set +e
  timeout --signal=TERM --kill-after=1s 8s /usr/bin/iperf3 -c 127.0.0.1 -p 5201 -t 5 -P 1 -J >"$dir/$phase-client-$n.json" 2>"$dir/$phase-client-$n.stderr"
  status=$?
  set -e
  printf '%s\n' "$status" >"$dir/$phase-client-$n.exit"
  printf '%s run %s exit=%s\n' "$phase" "$n" "$status"
done
sysctl -a >"$dir/sysctl-$phase-after.txt" 2>"$dir/sysctl-$phase-after.stderr"
journalctl -k -b --no-pager >"$dir/kernel-journal-$phase.txt" 2>&1 || true
journalctl -b --no-pager >"$dir/journal-$phase.txt" 2>&1 || true
journalctl -u tw-e2e-iperf.service --no-pager >"$dir/iperf-server-journal-$phase.txt" 2>&1 || true
python3 - "$dir" "$phase" <<'PY'
import glob,json,os,sys
directory,phase=sys.argv[1:]
rows=[]
for path in sorted(glob.glob(f"{directory}/{phase}-client-*.exit")):
    code=int(open(path).read())
    jpath=path[:-5]+".json"
    mbps=None
    try:
        data=json.load(open(jpath))
        mbps=data["end"]["sum_received"]["bits_per_second"]/1_000_000
    except Exception:
        pass
    rows.append((os.path.basename(path),code,mbps))
print("repeat-summary",phase,rows)
print("timeouts",sum(code in (124,137) for _,code,_ in rows),"of",len(rows),"failures",sum(code != 0 or rate is None for _,code,rate in rows))
PY
REMOTE
  ssh_vm "sudo tar -C /var/tmp -czf /tmp/tw-iperf-$phase.tgz tw-iperf-diagnostics; sudo chmod 0644 /tmp/tw-iperf-$phase.tgz"
  "${SCP[@]}" "twtest@127.0.0.1:/tmp/tw-iperf-$phase.tgz" "$DIAG_HOST/"
}

run_iperf_repeats before-settings
plan=$(ssh_vm 'sudo tw plan low-latency')
printf '%s\n' "$plan" | tee -a "$LOG"
grep -q 'vm.swappiness: 60 → 10' <<<"$plan" || fail low-latency-plan
id=$(ssh_vm "printf 'ПРИМЕНИТЬ\\n' | sudo /usr/local/bin/tw apply low-latency" | sed -nE 's/.*sudo tw rollback ([0-9-]+).*/\1/p' | tail -n1)
[[ -n "$id" ]] || fail low-latency-apply
echo "low-latency transaction: $id"
run_iperf_repeats after-settings
after_output=$(ssh_vm 'sudo tw bench --after --iperf-peer 127.0.0.1 --fio-scratch')
printf '%s\n' "$after_output" | tee -a "$LOG"
grep -q 'vm.swappiness: 60 → 10' <<<"$after_output" || fail low-latency-after-bench
bench_iperf_failed=0
if grep -Eq 'iperf3:.*(ошибка|код )' <<<"$after_output"; then
  bench_iperf_failed=1
  grep -q 'РЕЗУЛЬТАТ НЕ ПОДТВЕРЖДЁН' <<<"$after_output" || fail failed-iperf-not-marked-unconfirmed
  grep -q 'sudo tw rollback latest' <<<"$after_output" || fail failed-iperf-no-rollback-guidance
fi
failed_iperf=$(ssh_vm 'sudo python3 - <<'\''PY'\''
import glob,json,os
bad=[]
for p in glob.glob("/var/tmp/tw-iperf-diagnostics/after-settings-client-*.exit"):
 code=int(open(p).read()); j=p[:-5]+".json"
 try: json.load(open(j))["end"]["sum_received"]["bits_per_second"]
 except Exception: bad.append(os.path.basename(p))
 if code != 0 and os.path.basename(p) not in bad: bad.append(os.path.basename(p))
print(" ".join(bad))
PY')
if [[ -n "$failed_iperf" || "$bench_iperf_failed" == 1 || "${TW_E2E_ISOLATE_ALL_SETTINGS:-0}" == 1 ]]; then
  if [[ -n "$failed_iperf" || "$bench_iperf_failed" == 1 ]]; then
  echo "iperf3 failure reproduced after applying profile; testing each active setting disabled individually: $failed_iperf" | tee -a "$LOG"
  else
    echo "Five-run batches were clean; explicitly requested per-setting isolation will still run to compare each control." | tee -a "$LOG"
  fi
  ssh_vm "sudo cat /var/lib/tunewright/transactions/$id.json" >"$DIAG_HOST/transaction-$DISTRO.json"
  mapfile -t applied_settings < <(python3 - "$DIAG_HOST/transaction-$DISTRO.json" <<'PY'
import json,sys
transaction=json.load(open(sys.argv[1]))
for entry in transaction["entries"]:
    print(f"{entry['key']}\t{entry['old_runtime']}")
PY
)
  printf 'transaction settings tested individually:\n%s\n' "${applied_settings[*]}" | tee -a "$LOG"
  for entry in "${applied_settings[@]}"; do
    IFS=$'\t' read -r key old_value <<<"$entry"
    [[ -n "$key" ]] || continue
    case "$key" in
      vm.*|net.*) path="/proc/sys/${key//.//}"; current=$(ssh_vm "sudo cat '$path'");;
      cpu:cpu[0-9]*) cpu=${key#cpu:}; path="/sys/devices/system/cpu/$cpu/cpufreq/scaling_governor"; current=$(ssh_vm "sudo cat '$path'");;
      block:*) device=${key#block:}; path="/sys/block/$device/queue/scheduler"; current=$(ssh_vm "sudo cat '$path' | sed -n 's/.*\\[\\([^]]*\\)\\].*/\\1/p'");;
      *) continue;;
    esac
    ssh_vm "printf '%s\\n' '$old_value' | sudo tee '$path' >/dev/null"
    echo "isolation disabled $key: $current -> $old_value" | tee -a "$LOG"
    run_iperf_repeats "isolate-${key//[:.]/-}"
    ssh_vm "printf '%s\\n' '$current' | sudo tee '$path' >/dev/null"
  done
fi
ssh_vm 'sudo sh -c "sysctl -a > /var/tmp/tw-iperf-diagnostics/sysctl-after-settings-final.txt 2>/var/tmp/tw-iperf-diagnostics/sysctl-after-settings-final.stderr; journalctl -k -b --no-pager > /var/tmp/tw-iperf-diagnostics/kernel-journal-final.txt 2>&1; journalctl -b --no-pager > /var/tmp/tw-iperf-diagnostics/journal-final.txt 2>&1"'
ssh_vm "sudo tar -C /var/tmp -czf /tmp/tw-iperf-diagnostics-final.tgz tw-iperf-diagnostics; sudo chmod 0644 /tmp/tw-iperf-diagnostics-final.tgz"
"${SCP[@]}" twtest@127.0.0.1:/tmp/tw-iperf-diagnostics-final.tgz "$DIAG_HOST/"
grep -Eq 'cyclictest: до \[максимальная задержка: [0-9]+ мкс \([1-9][0-9]* циклов\)\], после \[максимальная задержка: [0-9]+ мкс \([1-9][0-9]* циклов\)\]' <<<"$after_output" || fail cyclictest-measurement
if ! ssh_vm "set -e; test \"\$(sudo sysctl -n vm.swappiness)\" = 10; test \"\$(sudo cat /etc/sysctl.d/91-tunewright-low-latency.conf)\" = 'vm.swappiness = 10'; sudo tw rollback $id; sudo python3 /usr/local/sbin/tw-e2e-snapshot-v02 >/tmp/tw-v02-after.json; cmp -s /tmp/tw-v02-before.json /tmp/tw-v02-after.json; test ! -e /etc/sysctl.d/91-tunewright-low-latency.conf"; then
  ssh_vm "sudo python3 -c 'import json; t=json.load(open(\"/var/lib/tunewright/transactions/$id.json\")); print(json.dumps(t,indent=2))'; sudo find /sys/block -maxdepth 3 -path '*/queue/scheduler' -print -exec cat {} \\;"
  fail low-latency-apply-rollback
fi
record low-latency-apply-rollback PASS

echo "ALL QEMU VM SCENARIOS PASSED: $DISTRO"
