# Sourced from quick-vm.sh: tests/quick-vm.sh <distro> node
# Mock Ethereum clients run inside the disposable guest. No real keys, no real network.
for i in {1..100}; do
  kill -0 "$pid"
  [[ -S $dir/qmp ]] && break
  sleep 0.1
done
for i in {1..60}; do ssh_guest true 2>/dev/null && break; sleep 1; done
ssh_guest "sudo date -s @$(date +%s) >/dev/null"
gcc -shared -fPIC -O1 -o "$dir/trace-open.so" tests/trace-open.c -ldl
ssh_guest 'cat >/tmp/newtw && sudo install /tmp/newtw /usr/local/bin/tw' <target/release/tw
ssh_guest 'cat >/tmp/trace-open.so' <"$dir/trace-open.so"
ssh_guest 'sudo bash -s' <<'GUEST'
set -uo pipefail
fail() { echo "FAIL: $*"; exit 1; }
rm -rf /opt/tw-mock /var/lib/eth /var/lib/tunewright
mkdir -p /opt/tw-mock/bin /var/lib/eth/geth/keystore /var/lib/eth/lh/validators
echo CANARY-PRIVATE-KEY >/var/lib/eth/geth/keystore/UTC--canary
echo CANARY-PRIVATE-KEY >/var/lib/eth/lh/validators/voting-keystore.json
cat >/opt/tw-mock/bin/geth <<'PY'
#!/usr/bin/python3
import json, http.server
class H(http.server.BaseHTTPRequestHandler):
    def do_POST(self):
        body = json.loads(self.rfile.read(int(self.headers.get('Content-Length', 0))))
        m = body['method']
        r = {'eth_syncing': {'currentBlock': '0x64', 'highestBlock': '0x66'}, 'net_peerCount': '0xc', 'eth_blockNumber': '0x64'}.get(m)
        out = json.dumps({'jsonrpc': '2.0', 'id': 1, 'result': r}).encode()
        self.send_response(200); self.send_header('Content-Length', str(len(out))); self.end_headers(); self.wfile.write(out)
    def log_message(self, *a): pass
http.server.ThreadingHTTPServer(('127.0.0.1', 8545), H).serve_forever()
PY
cat >/opt/tw-mock/bin/lighthouse <<'PY'
#!/usr/bin/python3
import json, http.server
class H(http.server.BaseHTTPRequestHandler):
    def do_GET(self):
        d = {'/eth/v1/node/syncing': {'data': {'head_slot': '5000', 'sync_distance': '4', 'is_syncing': True}},
             '/eth/v1/node/peer_count': {'data': {'connected': '31'}}}.get(self.path, {})
        out = json.dumps(d).encode()
        self.send_response(200); self.send_header('Content-Length', str(len(out))); self.end_headers(); self.wfile.write(out)
    def log_message(self, *a): pass
http.server.ThreadingHTTPServer(('127.0.0.1', 5052), H).serve_forever()
PY
chmod +x /opt/tw-mock/bin/*
start_mocks() {
  pkill -f /opt/tw-mock/bin/ 2>/dev/null; sleep 1
  setsid /opt/tw-mock/bin/geth "$@" --datadir /var/lib/eth/geth --http --http.port 8545 --password=hunter2 >/dev/null 2>&1 &
  setsid /opt/tw-mock/bin/lighthouse bn --network sepolia --datadir=/var/lib/eth/lh --http --http-port 5052 --validators-dir /var/lib/eth/lh/validators >/dev/null 2>&1 &
  for i in $(seq 30); do ss -ltn | grep -q 127.0.0.1:8545 && ss -ltn | grep -q 127.0.0.1:5052 && return; sleep 1; done
  fail "mock clients did not start"
}
start_mocks --sepolia

echo "== read-only node check finds clients, never touches key paths"
rm -f /tmp/trace.log
TW_TRACE_FILE=/tmp/trace.log LD_PRELOAD=/tmp/trace-open.so tw node --network testnet >/tmp/node.log 2>&1 || { cat /tmp/node.log; fail "tw node failed"; }
grep -q 'geth (execution)' /tmp/node.log || fail "geth not detected"
grep -q 'lighthouse (consensus)' /tmp/node.log || fail "lighthouse not detected"
grep -q '\[live\] geth.*peers 12.*lag 2 blocks' /tmp/node.log || fail "no live execution state"
grep -q '\[live\] lighthouse.*sync distance 4.*peers 31' /tmp/node.log || fail "no live consensus state"
for needle in hunter2 CANARY keystore /validators; do
  if grep -qi -- "$needle" /tmp/node.log; then fail "report leaks $needle"; fi
done
test -s /tmp/trace.log || fail "tracer recorded nothing, so the test proves nothing"
grep -q '/proc/mounts' /tmp/trace.log || fail "tracer did not see expected reads"
if grep -qiE 'keystore|validators|jwt|password|nodekey|wallet|secret' /tmp/trace.log; then
  grep -iE 'keystore|validators|jwt|password|nodekey|wallet|secret' /tmp/trace.log | head
  fail "tw touched a secret path"
fi

echo "== network gate: unknown network is refused when testnet is declared"
start_mocks   # no --sepolia flag, so the network is not stated
if printf 'MEASURE\n' | tw run --profile ethereum-node --cpu-only >/tmp/gate1.log 2>&1; then fail "unknown network was accepted"; fi
grep -q 'you declared testnet' /tmp/gate1.log || { cat /tmp/gate1.log; fail "no testnet mismatch message"; }
test ! -e /var/lib/tunewright/benchmarks/baseline.json || fail "baseline was created before the gate"

echo "== mainnet needs the typed phrase"
if printf 'MEASURE\nno\n' | tw run --profile ethereum-node --cpu-only --network mainnet >/tmp/gate2.log 2>&1; then fail "mainnet accepted without phrase"; fi
grep -q 'WARNING: MAINNET' /tmp/gate2.log || fail "no strong mainnet warning"
grep -q 'Mainnet was not confirmed' /tmp/gate2.log || fail "no mainnet refusal"
test ! -e /var/lib/tunewright/benchmarks/baseline.json || fail "baseline was created without mainnet consent"

echo "== testnet path: evidence is required, VM has none"
start_mocks --sepolia
printf 'MEASURE\n' | tw run --profile ethereum-node --cpu-only >/tmp/plan.log 2>&1
grep -q 'Required evidence is missing: bare-metal' /tmp/plan.log || { cat /tmp/plan.log; fail "governor was not gated by bare-metal evidence"; }
grep -q 'Required evidence is missing: swap-pressure' /tmp/plan.log || fail "swappiness was not gated by swap evidence"
grep -q 'There are no suitable changes' /tmp/plan.log || fail "plan should be empty in this VM"
test "$(sysctl -n vm.swappiness)" = 60 || fail "swappiness changed without evidence"
rm -rf /var/lib/tunewright

echo "== node metrics before and after"
printf 'MEASURE\n' | tw bench --node-rpc-port 8545 --node-beacon-port 5052 >/tmp/b1.log 2>&1 || { cat /tmp/b1.log; fail "baseline node bench failed"; }
grep -q 'node RPC latency: 5 runs' /tmp/b1.log || { cat /tmp/b1.log; fail "no RPC latency series"; }
grep -q 'node sync lag: 5 runs' /tmp/b1.log || fail "no sync lag series"
printf 'MEASURE\n' | tw bench --after --node-rpc-port 8545 --node-beacon-port 5052 >/tmp/b2.log 2>&1 || { cat /tmp/b2.log; fail "after node bench failed"; }
grep -q 'node RPC latency: before \[5 runs' /tmp/b2.log || { cat /tmp/b2.log; fail "no before/after RPC row"; }
grep -q 'Latency p95' /tmp/b2.log || fail "no p95/p99 for RPC latency"
tw report --format json >/tmp/r.json || fail "json export failed"
python3 - <<'PYV'
import json
d = json.load(open('/tmp/r.json'))
assert 'node RPC latency' in d['verdicts'] and 'node RPC latency p99' in d['verdicts'], d['verdicts']
assert 'node sync lag' in d['verdicts'], d['verdicts']
print('verdicts', {k: v for k, v in d['verdicts'].items() if k.startswith('node')})
PYV
echo "== closed API port is an error, never a success"
pkill -f /opt/tw-mock/bin/geth; sleep 1
printf 'MEASURE\n' | tw bench --after --node-rpc-port 8545 >/tmp/b3.log 2>&1
grep -qE 'RESULT NOT CONFIRMED|unconfirmed' /tmp/b3.log || { cat /tmp/b3.log; fail "dead RPC was not reported as unconfirmed"; }
pkill -f /opt/tw-mock/bin/
echo 'PASS node'
GUEST
