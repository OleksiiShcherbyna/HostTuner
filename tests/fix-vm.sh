# Sourced from quick-vm.sh: tests/quick-vm.sh <distro> fix
# Security fixes on a disposable guest: sshd drop-ins, consent words, key-login evidence,
# a real systemd rollback timer, foreign-file and ordering conflicts.
for i in {1..100}; do
  kill -0 "$pid"
  [[ -S $dir/qmp ]] && break
  sleep 0.1
done
for i in {1..60}; do ssh_guest true 2>/dev/null && break; sleep 1; done
ssh_guest "sudo date -s @$(date +%s) >/dev/null"
ssh_guest 'cat >/tmp/newtw && sudo install /tmp/newtw /usr/local/bin/tw' <target/release/tw
out=artifacts/fix; mkdir -p "$out"
{
echo "== 1 prepare: weak settings, refusal without key-login evidence"
ssh_guest 'sudo bash -s' <<'GUEST'
set -uo pipefail
fail() { echo "FAIL: $*"; exit 1; }
rm -rf /var/lib/tunewright /etc/ssh/sshd_config.d/00-tunewright-* /etc/ssh/sshd_config.d/00-aaa.conf
printf 'PermitRootLogin yes\nPasswordAuthentication yes\nKbdInteractiveAuthentication yes\n' >/etc/ssh/sshd_config.d/10-test.conf
systemctl reload ssh 2>/dev/null || systemctl reload sshd
sshd -T | grep -E '^(permitrootlogin|passwordauthentication|kbdinteractiveauthentication) '
tw audit | grep -E 'ssh-root-login-off|ssh-password-off' || fail "audit does not offer the fixes"
tw fix preview ssh-password-off | grep -q 'Conditions: met' || fail "preview should be met (key login exists)"
test ! -e /etc/ssh/sshd_config.d/00-tunewright-ssh-password-off.conf || fail "preview wrote a file"
# Remove every key-login line from the journal, then the password fix must be refused.
journalctl --rotate; journalctl --vacuum-time=1s >/dev/null 2>&1; sleep 2
if printf 'APPLY\nKEY LOGIN OK\n' | tw fix apply ssh-password-off >/tmp/refused 2>&1; then fail "applied without key-login evidence"; fi
grep -q 'no successful key login' /tmp/refused || { cat /tmp/refused; fail "wrong refusal text"; }
test ! -e /etc/ssh/sshd_config.d/00-tunewright-ssh-password-off.conf || fail "file written despite refusal"
echo "PASS refusal without key login evidence"
GUEST
echo "== 2 wrong words, conflicts, foreign file"
ssh_guest 'sudo bash -s' <<'GUEST'
set -uo pipefail
fail() { echo "FAIL: $*"; exit 1; }
if echo NO | tw fix apply ssh-root-login-off >/dev/null 2>&1; then fail "applied without APPLY"; fi
if printf 'APPLY\nnope\n' | tw fix apply ssh-password-off >/dev/null 2>&1; then fail "applied without KEY LOGIN OK"; fi
test ! -e /etc/ssh/sshd_config.d/00-tunewright-ssh-root-login-off.conf || fail "file after wrong word"
# An earlier drop-in wins: the fix cannot take effect, so it must be undone.
echo 'PermitRootLogin yes' >/etc/ssh/sshd_config.d/00-aaa.conf
if echo APPLY | tw fix apply ssh-root-login-off >/tmp/conflict 2>&1; then fail "conflict not detected"; fi
grep -q 'earlier setting wins' /tmp/conflict || { cat /tmp/conflict; fail "conflict text"; }
test ! -e /etc/ssh/sshd_config.d/00-tunewright-ssh-root-login-off.conf || fail "conflicting fix not undone"
rm /etc/ssh/sshd_config.d/00-aaa.conf
# A foreign file at our path is never touched.
echo 'PermitRootLogin yes' >/etc/ssh/sshd_config.d/00-tunewright-ssh-root-login-off.conf
if echo APPLY | tw fix apply ssh-root-login-off >/dev/null 2>&1; then fail "foreign file overwritten"; fi
grep -qx 'PermitRootLogin yes' /etc/ssh/sshd_config.d/00-tunewright-ssh-root-login-off.conf || fail "foreign file changed"
rm /etc/ssh/sshd_config.d/00-tunewright-ssh-root-login-off.conf
echo "PASS wrong words, ordering conflict, foreign file"
GUEST
echo "== 3 apply two fixes, confirm one, let the timer undo the other"
ssh_guest 'sudo bash -s' <<'GUEST'
set -uo pipefail
fail() { echo "FAIL: $*"; exit 1; }
a=$(echo APPLY | tw fix apply ssh-root-login-off | sed -nE 's/.*tw fix confirm ([0-9-]+).*/\1/p' | tail -1)
test -n "$a" || fail "no id for root fix"
b=$(printf 'APPLY\nKEY LOGIN OK\n' | tw fix apply ssh-password-off | sed -nE 's/.*tw fix confirm ([0-9-]+).*/\1/p' | tail -1)
test -n "$b" || fail "no id for password fix"
echo "$a" >/tmp/fix-a; echo "$b" >/tmp/fix-b
sshd -T | grep -E '^(permitrootlogin|passwordauthentication|kbdinteractiveauthentication) '
test "$(sshd -T | awk '$1=="permitrootlogin"{print $2}')" = no || fail "root login not off"
test "$(sshd -T | awk '$1=="passwordauthentication"{print $2}')" = no || fail "password login not off"
test "$(sshd -T | awk '$1=="kbdinteractiveauthentication"{print $2}')" = no || fail "keyboard-interactive not off"
systemctl is-active tunewright-fix-$a.timer tunewright-fix-$b.timer
if echo 'wrong' | tw fix confirm "$b" >/dev/null 2>&1; then fail "confirmed without ACCESS OK"; fi
echo "PASS applied; timers armed; effective settings verified"
GUEST
echo "== 4 NEW login with the key still works, then confirm the password fix"
ssh_guest 'echo new-session-key-login-ok'
ssh_guest 'sudo bash -s' <<'GUEST'
set -uo pipefail
fail() { echo "FAIL: $*"; exit 1; }
b=$(cat /tmp/fix-b)
echo 'ACCESS OK' | tw fix confirm "$b" || fail "confirm"
! systemctl is-active --quiet tunewright-fix-$b.timer || fail "timer still active after confirm"
echo "PASS confirm from a new session"
GUEST
echo "== 5 wait for the unconfirmed root fix to be undone by the timer (about 5 minutes)"
ssh_guest 'sudo bash -s' <<'GUEST'
set -uo pipefail
fail() { echo "FAIL: $*"; exit 1; }
a=$(cat /tmp/fix-a); b=$(cat /tmp/fix-b)
for i in $(seq 1 90); do
  [[ $(sshd -T | awk '$1=="permitrootlogin"{print $2}') != no ]] && break
  sleep 5
done
test "$(sshd -T | awk '$1=="permitrootlogin"{print $2}')" = yes || fail "timer did not undo the root fix"
test ! -e /etc/ssh/sshd_config.d/00-tunewright-ssh-root-login-off.conf || fail "file remains"
for i in $(seq 1 20); do grep -q rolled_back /var/lib/tunewright/fixes/$a.json && break; sleep 1; done
grep -q rolled_back /var/lib/tunewright/fixes/$a.json || fail "journal state"
test "$(sshd -T | awk '$1=="passwordauthentication"{print $2}')" = no || fail "confirmed fix was undone too"
if echo 'ACCESS OK' | tw fix confirm "$a" >/dev/null 2>&1; then fail "late confirm accepted"; fi
! systemctl list-unit-files | grep -q "tunewright-fix-$a" || fail "timer units not cleaned"
echo "PASS timer undid only the unconfirmed fix"
tw fix rollback "$b" || fail "manual rollback"
test "$(sshd -T | awk '$1=="passwordauthentication"{print $2}')" = yes || fail "manual rollback did not restore"
test ! -e /etc/ssh/sshd_config.d/00-tunewright-ssh-password-off.conf || fail "file remains after rollback"
rm -f /etc/ssh/sshd_config.d/10-test.conf; systemctl reload ssh 2>/dev/null || systemctl reload sshd
echo "PASS manual rollback restores the original"
GUEST
ssh_guest 'echo final-key-login-ok'
echo "PASS fix"
} 2>&1 | tee "$out/$distro.log"
