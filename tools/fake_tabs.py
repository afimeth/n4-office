#!/usr/bin/env python3
"""test-only tabs source for n4-office (port 7795): n4test-* terminals + browser cells on my own Xvnc. Logs every call."""
import json, sys
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from urllib.parse import parse_qs, urlparse
tabs = [{"id": "t-n4test-a", "kind": "terminal", "name": "n4test-a", "cell": None},
        {"id": "t-n4test-b", "kind": "terminal", "name": "n4test-b", "cell": None},
        {"id": "b-test89", "kind": "browser", "name": None, "cell": 89}]
n = [0]
class H(BaseHTTPRequestHandler):
    def log_message(self, *a): pass
    def ok(self, body):
        b = json.dumps(body).encode(); self.send_response(200); self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(b))); self.end_headers(); self.wfile.write(b)
    def q(self): return {k: v[0] for k, v in parse_qs(urlparse(self.path).query).items()}
    def do_GET(self): self.ok({"tabs": tabs})
    def do_POST(self):
        k = self.q().get("kind"); n[0] += 1
        t = {"id": f"t-n4test-p{n[0]}", "kind": "terminal", "name": f"n4test-p{n[0]}", "cell": None} if k == "terminal" else {"id": f"b-p{n[0]}", "kind": "browser", "name": None, "cell": 88}
        tabs.append(t); print("POST", k, t["id"], flush=True); self.ok(t)
    def do_PUT(self): print("PUT", self.q(), flush=True); self.ok({"ok": True})
    def do_DELETE(self):
        i = self.q().get("id"); tabs[:] = [t for t in tabs if t["id"] != i]; print("DELETE", i, flush=True); self.ok({"ok": True})
ThreadingHTTPServer(("127.0.0.1", 7795), H).serve_forever()
