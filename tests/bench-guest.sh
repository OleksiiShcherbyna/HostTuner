#!/usr/bin/env bash
# Called only in a disposable QEMU guest with a prepared pgbench database,
# a read-only HTTP endpoint and an iperf3 server, all on loopback.
set -euo pipefail
[[ ${TW_DISPOSABLE_GUEST:-} == 1 && $EUID == 0 ]]
[[ $(systemd-detect-virt) =~ ^(qemu|kvm)$ ]]
cd "$(mktemp -d /var/tmp/tw-bench.XXXXXX)"
echo "logs=$PWD"
sha256sum /usr/local/bin/tw
id=
trap 'if [[ -n $id ]]; then tw rollback "$id"; fi' EXIT
args=(--pgbench-db twbench --wrk-url http://127.0.0.1:18080/ --iperf-peer 127.0.0.1 --fio-scratch)
if echo НЕТ | tw bench "${args[@]}" >declined 2>&1; then exit 1; fi
grep 'Нагрузка не запускалась' declined
echo ЗАМЕР | tw bench "${args[@]}" | tee baseline
if tw report --format json >stale 2>&1; then exit 1; fi
test "$(sysctl -n vm.swappiness)" = 60
printf 'ПРИМЕНИТЬ\n' | tw apply low-latency >plan
id=$(sed -nE 's/.*sudo tw rollback ([0-9-]+).*/\1/p' plan | tail -1)
test -n "$id"
test "$(sysctl -n vm.swappiness)" = 10
echo ЗАМЕР | tw bench --after "${args[@]}" | tee comparison
tw report --format json >report.json
tw report --format markdown >report.md
tw rollback "$id"
id=
test "$(sysctl -n vm.swappiness)" = 60
test ! -e /etc/sysctl.d/91-tunewright-low-latency.conf
echo 'PASS rollback'
python3 - <<'PY'
import json
data=json.load(open('report.json'))
assert data['before']['baseline_id']==data['after']['baseline_id']
assert data['comparison']==open('comparison').read()
assert open('report.md').read().startswith('# Tunewright')
for stage in ['before','after']:
    m=data[stage]
    assert len(m['cpu_runs'])==5
    assert {t['tool'] for t in m['tools']}=={'sysbench CPU','sysbench память','fio','iperf3','cyclictest','pgbench','wrk'}
    for t in m['tools']:
        print(stage,t['tool'],len(t['runs']),t['errors'])
        assert len(t['runs'])==5 and not t['errors']
        assert t['stats']['median']==sorted(r['value'] for r in t['runs'])[2]
        if t['tool']!='iperf3':
            assert all(0<=r['p95_us']<=r['p99_us'] for r in t['runs'])
assert 'НЕ ПОДТВЕРЖДЁН' not in data['comparison']
print('PASS complete series and exports')
PY
