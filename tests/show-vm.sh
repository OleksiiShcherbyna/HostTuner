# Sourced from quick-vm.sh: tests/quick-vm.sh <distro> show
# Runs `tw run` and the TUI for real inside a disposable guest (bench snapshot: sysbench, cyclictest, iperf3)
# and copies the output back to artifacts/show/.
for i in {1..100}; do kill -0 "$pid"; [[ -S $dir/qmp ]] && break; sleep 0.1; done
for i in {1..60}; do ssh_guest true 2>/dev/null && break; sleep 1; done
ssh_guest "sudo date -s @$(date +%s) >/dev/null"
ssh_guest 'cat >/tmp/newtw && sudo install /tmp/newtw /usr/local/bin/tw' <target/release/tw
ssh_guest 'cat >/tmp/tui-record.py' <tests/tui-record.py
out=artifacts/show; mkdir -p "$out"
ssh_guest 'set -e; sudo sysctl -w vm.swappiness=60 >/dev/null; sudo rm -rf /var/lib/tunewright; printf "MEASURE\nAPPLY\nMEASURE\nKEEP\n" | sudo tw run --profile low-latency --iperf-peer 127.0.0.1 >/tmp/show-run.log 2>&1 || { cat /tmp/show-run.log; exit 1; }; id=$(sed -nE "s/.*sudo tw rollback ([0-9-]+).*/\1/p" /tmp/show-run.log | tail -1); sudo tw rollback "$id" >/dev/null; sudo rm -rf /var/lib/tunewright; test "$(sudo sysctl -n vm.swappiness)" = 60; echo run-ok'
ssh_guest 'cat /tmp/show-run.log' >"$out/$distro-run.txt"
ssh_guest 'sudo python3 /tmp/tui-record.py'
ssh_guest 'cat /tmp/tui.raw' >"$out/$distro-tui.raw"
ssh_guest 'cat /tmp/tui.marks' >"$out/$distro-tui.marks"
