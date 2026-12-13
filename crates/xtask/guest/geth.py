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
