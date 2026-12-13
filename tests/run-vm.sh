# Подключается из quick-vm.sh: tests/quick-vm.sh <distro> run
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

echo "== без root: отказ, ничего не меняется"
if tw run --profile low-latency --cpu-only </dev/null >/tmp/noroot.log 2>&1; then fail "без root запуск прошёл"; fi
grep -q sudo /tmp/noroot.log || fail "нет подсказки про sudo"

echo "== отказ от замера: нагрузка не запускается"
printf 'нет\n' | sudo tw run --profile low-latency --cpu-only >/tmp/decline1.log 2>&1 && fail "отказ принят как успех"
grep -q 'Шаг 3 из 9' /tmp/decline1.log || fail "нет шага замера"
test ! -e /var/lib/tunewright/benchmarks/baseline.json || fail "базовый замер создан без согласия"
test "$(sw)" = 60 || fail "swappiness изменился"

echo "== отказ на согласии: изменений нет"
printf 'ЗАМЕР\nнет\n' | sudo tw run --profile low-latency --cpu-only >/tmp/decline2.log 2>&1 && fail "отказ принят как успех"
grep -q 'Шаг 5 из 9' /tmp/decline2.log || fail "нет шага согласия"
grep -q 'Что значат слова' /tmp/decline2.log || fail "нет объяснения терминов"
test "$(sw)" = 60 || fail "swappiness изменился без согласия"
test ! -e /etc/sysctl.d/91-tunewright-low-latency.conf || fail "файл создан без согласия"

echo "== полный путь с откатом"
printf 'ЗАМЕР\nПРИМЕНИТЬ\nЗАМЕР\nОТКАТИТЬ\n' | sudo tw run --profile low-latency --cpu-only >/tmp/full.log 2>&1 || { cat /tmp/full.log; fail "полный путь завершился ошибкой"; }
for n in 1 2 3 4 5 6 7 8 9; do grep -q "Шаг $n из 9" /tmp/full.log || fail "нет шага $n"; done
grep -q 'отменена. Прежние значения восстановлены' /tmp/full.log || fail "нет подтверждения отката"
test "$(sw)" = 60 || fail "swappiness не вернулся"
test ! -e /etc/sysctl.d/91-tunewright-low-latency.conf || fail "файл настроек остался"

echo "== полный путь: оставить, затем ручной откат"
printf 'ЗАМЕР\nПРИМЕНИТЬ\nЗАМЕР\nОСТАВИТЬ\n' | sudo tw run --profile low-latency --cpu-only >/tmp/keep.log 2>&1 || { cat /tmp/keep.log; fail "путь с ОСТАВИТЬ упал"; }
test "$(sw)" = 10 || fail "настройка не осталась"
id=$(sed -nE 's/.*sudo tw rollback ([0-9-]+).*/\1/p' /tmp/keep.log | tail -1)
test -n "$id" || fail "нет номера транзакции"
sudo tw rollback "$id" >/dev/null || fail "ручной откат не удался"
test "$(sw)" = 60 || fail "ручной откат не вернул значение"

echo "== только диагностика и псевдоним file-server"
sudo tw run --profile common --cpu-only </dev/null | grep -q 'изменений не будет' || fail "common меняет систему"
printf 'ЗАМЕР\n' | sudo tw run --profile file-server --cpu-only >/tmp/files.log 2>&1
grep -q 'Файл' /tmp/files.log || grep -q 'files' /tmp/files.log || fail "псевдоним file-server не сработал"
test "$(sw)" = 60 || fail "file-server изменил swappiness"
echo 'PASS tw run'
GUEST
ssh_guest 'cat >/tmp/tui-flow.py' <tests/tui-flow.py
ssh_guest 'set -e; sudo sysctl -w vm.swappiness=60 >/dev/null; sudo rm -rf /var/lib/tunewright/benchmarks; sudo python3 /tmp/tui-flow.py; id=$(sudo tw rollback latest | grep -oE "[0-9]{6,}[0-9-]*" | head -1); test "$(sudo sysctl -n vm.swappiness)" = 60; test ! -e /etc/sysctl.d/91-tunewright-low-latency.conf; echo PASS tui rollback'
