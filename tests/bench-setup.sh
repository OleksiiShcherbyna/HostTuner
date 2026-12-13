#!/usr/bin/env bash
# Only for a new, disposable VM. Never provision production services here.
set -euo pipefail
[[ ${TW_DISPOSABLE_GUEST:-} == 1 && $EUID == 0 ]]
[[ $(systemd-detect-virt) =~ ^(qemu|kvm)$ ]]
export DEBIAN_FRONTEND=noninteractive NEEDRESTART_MODE=a
apt-get update
apt-get install -y --no-install-recommends sysbench fio rt-tests iperf3 wrk postgresql
cd /tmp
pg_lsclusters
sudo -u postgres psql -v ON_ERROR_STOP=1 -c 'CREATE ROLE root LOGIN' -c 'CREATE DATABASE twbench'
sudo -u postgres pgbench -i -s 1 twbench
sudo -u postgres psql twbench -v ON_ERROR_STOP=1 -c 'GRANT SELECT ON ALL TABLES IN SCHEMA public TO root'
systemd-run --quiet --unit=bench-iperf /usr/bin/iperf3 -s -B 127.0.0.1 --forceflush
cat > /tmp/tw-http.py <<'PY'
from http.server import HTTPServer, BaseHTTPRequestHandler
class Handler(BaseHTTPRequestHandler):
    protocol_version="HTTP/1.1"
    def log_message(self,*args):pass
    def do_GET(self):
        self.send_response(200)
        self.send_header("Content-Length","2")
        self.end_headers()
        self.wfile.write(b'ok')
HTTPServer(("127.0.0.1",18080),Handler).serve_forever()
PY
systemd-run --quiet --unit=bench-web --uid=nobody /usr/bin/python3 /tmp/tw-http.py
sleep 2
systemctl is-active bench-iperf bench-web
sysctl -w vm.swappiness=60
echo SERVICES_READY
