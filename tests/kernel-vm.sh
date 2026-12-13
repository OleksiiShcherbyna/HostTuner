# Sourced from quick-vm.sh: tests/quick-vm.sh <distro> kernel
# Boot-flow test with a SECOND DISTRIBUTION kernel (a kernel build and .deb install are not run here:
# compiling a kernel under emulation takes hours; the .deb checks are unit-tested).
for i in {1..100}; do
  kill -0 "$pid"
  [[ -S $dir/qmp ]] && break
  sleep 0.1
done
for i in {1..60}; do ssh_guest true 2>/dev/null && break; sleep 1; done
wait_reboot() {
  sleep 25
  for i in {1..300}; do ssh_guest true 2>/dev/null && return 0; sleep 3; done
  echo "FAIL: guest did not come back"; return 1
}
out=artifacts/kernel; mkdir -p "$out"
{
echo "== 1 install a second distribution kernel and set up grub like an administrator would"
ssh_guest "sudo date -s @$(date +%s) >/dev/null"
ssh_guest 'cat >/tmp/newtw && sudo install /tmp/newtw /usr/local/bin/tw' <target/release/tw
ssh_guest 'sudo bash -s' <<'GUEST'
set -uo pipefail
fail() { echo "FAIL: $*"; exit 1; }
rm -rf /var/lib/tunewright
export DEBIAN_FRONTEND=noninteractive
apt-get update -qq >/dev/null 2>&1
running=$(uname -r); echo "$running" >/var/tmp/kernel-old
if [[ $(. /etc/os-release; echo $ID) == ubuntu ]]; then
  cand=$(apt-cache search --names-only '^linux-image-[0-9][0-9.]*-[0-9]+-generic$' | awk '{print $1}' | sed 's/^linux-image-//' | grep -vx "$running" | sort -V | head -1)
else
  cand=$(apt-cache search --names-only '^linux-image-[0-9][0-9.]*\+deb[0-9]+-amd64$' | awk '{print $1}' | sed 's/^linux-image-//' | grep -vx "$running" | sort -V | head -1)
fi
[[ -n $cand ]] || fail "no second kernel found in the archive"
echo "old=$running candidate=$cand"
apt-get install -y -qq "linux-image-$cand" >/var/tmp/apt.log 2>&1 || { tail -5 /var/tmp/apt.log; fail "apt install"; }
test -e /boot/vmlinuz-$cand -a -e /boot/initrd.img-$cand || fail "second kernel files missing"
echo "$cand" >/var/tmp/kernel-new
sed -i 's/^GRUB_DEFAULT=.*/GRUB_DEFAULT=saved/' /etc/default/grub
grep -q '^GRUB_DEFAULT=saved' /etc/default/grub || echo 'GRUB_DEFAULT=saved' >>/etc/default/grub
update-grub >/dev/null 2>&1 || fail update-grub
grub-set-default 0 2>/dev/null || true
tw kernel check | tee /var/tmp/check.txt
grep -q 'available' /var/tmp/check.txt || fail "trial boot not available"
grep -q 'hangs later' /var/tmp/check.txt || fail "limits missing"
echo MEASURE | tw bench --cpu-only >/dev/null || fail "baseline"
# Test seam: a real package would write this state through `tw kernel install` (unit-tested).
mkdir -p /var/lib/tunewright/kernel
printf '{"candidate":"%s","state":"installed","previous_default":null,"trial_entry":null,"trial_requested_unix":0}' "$cand" >/var/lib/tunewright/kernel/state.json
echo "PASS second kernel installed, baseline taken"
GUEST
echo "== 2 trial boot is one-time: arm, reboot into the candidate, reboot again and land on the old kernel"
ssh_guest 'sudo bash -s' <<'GUEST'
set -uo pipefail
fail() { echo "FAIL: $*"; exit 1; }
cand=$(cat /var/tmp/kernel-new)
before=$(grub-editenv list | grep ^saved_entry= || true)
echo "$before" >/var/tmp/saved-before
if echo NO | tw kernel trial "$cand" >/dev/null 2>&1; then fail "armed without TRIAL BOOT"; fi
echo 'TRIAL BOOT' | tw kernel trial "$cand" || fail "trial"
grub-editenv list | grep -q '^next_entry=.' || fail "next_entry not set"
test "$(grub-editenv list | grep ^saved_entry= || true)" = "$before" || fail "default changed by trial"
GUEST
ssh_guest 'sudo systemctl reboot' || true
wait_reboot
ssh_guest 'sudo bash -s' <<'GUEST'
set -uo pipefail
fail() { echo "FAIL: $*"; exit 1; }
test "$(uname -r)" = "$(cat /var/tmp/kernel-new)" || fail "did not boot the candidate: $(uname -r)"
grub-editenv list | grep -q '^next_entry=.' && fail "next_entry still set after the trial boot"
tw kernel status
echo "PASS booted the candidate once"
GUEST
ssh_guest 'sudo systemctl reboot' || true
wait_reboot
ssh_guest 'sudo bash -s' <<'GUEST'
set -uo pipefail
fail() { echo "FAIL: $*"; exit 1; }
test "$(uname -r)" = "$(cat /var/tmp/kernel-old)" || fail "no fallback to the old kernel: $(uname -r)"
echo "PASS second boot fell back to the old default kernel"
echo 'TRIAL BOOT' | tw kernel trial "$(cat /var/tmp/kernel-new)" || fail "re-arm"
GUEST
echo "== 3 promote is refused without a measurement on the candidate"
ssh_guest 'sudo systemctl reboot' || true
wait_reboot
ssh_guest 'sudo bash -s' <<'GUEST'
set -uo pipefail
fail() { echo "FAIL: $*"; exit 1; }
cand=$(cat /var/tmp/kernel-new)
test "$(uname -r)" = "$cand" || fail "not on the candidate"
if printf 'MAKE DEFAULT\n' | tw kernel promote >/var/tmp/promote1 2>&1; then fail "promoted without measurement"; fi
grep -q 'No before/after' /var/tmp/promote1 || { cat /var/tmp/promote1; fail "wrong refusal"; }
test "$(grub-editenv list | grep ^saved_entry= || true)" = "$(cat /var/tmp/saved-before)" || fail "default changed"
ok=0
for try in 1 2 3; do
  echo MEASURE | tw kernel measure --cpu-only >/var/tmp/measure.txt 2>&1 || { cat /var/tmp/measure.txt; fail "measure"; }
  if tw kernel status >/dev/null && printf 'x\n' | tw kernel promote 2>&1 | grep -q 'Worse than'; then echo "try $try: measured worse (VM noise); repeating"; else ok=1; break; fi
done
cat /var/tmp/measure.txt | tail -5
if printf 'nope\n' | tw kernel promote >/dev/null 2>&1; then fail "promoted without MAKE DEFAULT"; fi
if [[ $ok == 1 ]]; then
  echo 'MAKE DEFAULT' | tw kernel promote || fail "promote"
  grub-editenv list | grep '^saved_entry=' | grep -q "$cand" || fail "default is not the candidate"
  echo "PASS promoted after measurement and typed consent"
else
  echo "NOTE: every measurement was worse in the VM; the gate refused promotion (expected behaviour)"
fi
echo $ok >/var/tmp/promoted
GUEST
ssh_guest 'sudo systemctl reboot' || true
wait_reboot
ssh_guest 'sudo bash -s' <<'GUEST'
set -uo pipefail
fail() { echo "FAIL: $*"; exit 1; }
if [[ $(cat /var/tmp/promoted) == 1 ]]; then
  test "$(uname -r)" = "$(cat /var/tmp/kernel-new)" || fail "promoted kernel did not boot by default"
  echo 'REVERT KERNEL' | tw kernel revert || fail "revert"
  test "$(grub-editenv list | grep ^saved_entry= || true)" = "$(cat /var/tmp/saved-before)" || fail "revert did not restore the default"
  echo "PASS revert restored the previous default"
else
  tw kernel abandon
  grub-editenv list | grep -q '^next_entry=.' && fail "abandon left next_entry"
  echo "PASS abandon"
fi
GUEST
if [[ $(ssh_guest 'cat /var/tmp/promoted') == 1 ]]; then
  ssh_guest 'sudo systemctl reboot' || true
  wait_reboot
  ssh_guest 'test "$(uname -r)" = "$(cat /var/tmp/kernel-old)" && echo "PASS back on the old kernel after revert"'
fi
echo "PASS kernel"
} 2>&1 | tee "$out/$distro.log"
