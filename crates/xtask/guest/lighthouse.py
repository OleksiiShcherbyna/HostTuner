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
