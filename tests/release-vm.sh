# Sourced from quick-vm.sh: tests/quick-vm.sh <distro> release
# Verifies the SAME released file (dist/) in a clean guest that has no Rust toolchain.
for i in {1..100}; do
  kill -0 "$pid"
  [[ -S $dir/qmp ]] && break
  sleep 0.1
done
for i in {1..60}; do ssh_guest true 2>/dev/null && break; sleep 1; done
ssh_guest "sudo date -s @$(date +%s) >/dev/null"
version=$(cargo pkgid -p tw | sed 's/.*[#@]//')
name=tw-$version-x86_64-linux-musl
out=artifacts/release; mkdir -p "$out"
ssh_guest 'rm -rf ~/rel && mkdir ~/rel'
ssh_guest "cat >~/rel/$name" <"dist/$name"
ssh_guest 'cat >~/rel/SHA256SUMS' <dist/SHA256SUMS
{
ssh_guest "NAME=$name bash -s" <<'GUEST'
set -uo pipefail
fail() { echo "FAIL: $*"; exit 1; }
cd ~/rel
! command -v cargo >/dev/null && ! command -v rustc >/dev/null || fail "a Rust toolchain is installed in the guest"
echo "guest: $(. /etc/os-release; echo $PRETTY_NAME), kernel $(uname -r), no Rust toolchain"
grep " $NAME\$" SHA256SUMS | sha256sum -c - || fail "checksum"
cp "$NAME" tampered && printf 'x' >>tampered
grep " $NAME\$" SHA256SUMS | sed "s/$NAME/tampered/" >bad.sums
if sha256sum -c bad.sums >/dev/null 2>&1; then fail "a modified file passed the checksum"; fi
echo "PASS checksum accepts the release and rejects a modified copy"
file "$NAME" 2>/dev/null | grep -q static || ldd "$NAME" 2>&1 | grep 'not a dynamic' >/dev/null || fail "binary is not static"
sudo install -m 0755 "$NAME" /usr/local/bin/tw
sudo rm -rf /var/lib/tunewright
tw --version
tw scan >/dev/null || fail scan
tw plan low-latency | grep 'vm.swappiness' >/dev/null || fail plan
sudo tw audit | grep 'SECURITY AUDIT' >/dev/null || fail audit
tw fix list | grep ssh-root-login-off >/dev/null || fail "fix list"
sudo tw kernel check | grep 'KERNEL CHECK' >/dev/null || fail "kernel check"
tw kernel template low-latency | grep CONFIG_PREEMPT >/dev/null || fail "kernel template"
echo "PASS read-only commands"
sudo sysctl -w vm.swappiness=60 >/dev/null
echo MEASURE | sudo tw bench --cpu-only >/dev/null || fail baseline
id=$(printf 'APPLY\n' | sudo tw apply low-latency | sed -nE 's/.*sudo tw rollback ([0-9-]+).*/\1/p' | tail -1)
test -n "$id" || fail "apply"
test "$(sudo sysctl -n vm.swappiness)" = 10 || fail "not applied"
echo MEASURE | sudo tw bench --cpu-only --after >/dev/null || fail after
sudo tw report --format markdown | grep -q . || fail report
sudo tw rollback "$id" >/dev/null || fail rollback
test "$(sudo sysctl -n vm.swappiness)" = 60 || fail "not restored"
test ! -e /etc/sysctl.d/91-tunewright-low-latency.conf || fail "file remains"
sudo rm -rf /var/lib/tunewright
echo "PASS measure, apply, report, rollback with the released binary"
sha256sum /usr/local/bin/tw
GUEST
echo "PASS release"
} 2>&1 | tee "$out/$distro.log"
