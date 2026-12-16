"""Exercise the release CLI against an isolated device and router. No live phone."""
import http.server
import json
import pathlib
import socketserver
import subprocess
import tempfile
import threading
import time

TARGET = "com.apple.mobiletimer"
OLD = "com.example.previous"


class Stub(http.server.BaseHTTPRequestHandler):
    def log_message(self, *args):
        pass

    def reply(self, obj):
        data = json.dumps(obj).encode()
        self.send_response(200)
        self.send_header("Content-Length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)

    def do_GET(self):
        if self.path == "/wda/locked":
            return self.reply({"value": False})
        assert self.path.endswith("/wda/apps/list")
        sent = self.server.sent
        apps = [OLD] if not sent else [TARGET, OLD] if time.monotonic() - sent < self.server.delay else [TARGET]
        self.reply({"value": [{"bundleId": app} for app in apps]})

    def do_POST(self):
        data = json.loads(self.rfile.read(int(self.headers["content-length"])))
        if self.path == "/completion":
            return self.reply({"content": "A", "truncated": False,
                               "completion_probabilities": [{"logprob": 0}]})
        assert self.path.endswith("/wda/apps/activate") and data["bundleId"] == TARGET
        self.server.calls += 1
        self.server.sent = time.monotonic()
        if not self.server.drop:
            self.reply({"value": None})


with tempfile.TemporaryDirectory(dir="/tmp") as tmp:
    root = pathlib.Path(tmp)
    phone = root / ".local/share/iphone-use"
    phone.mkdir(parents=True)
    (phone / "operation.lock").touch()
    sock = str(root / "test.sock")
    with http.server.HTTPServer(("127.0.0.1", 0), Stub) as wda, socketserver.UnixStreamServer(sock, Stub) as router:
        port = wda.server_port
        for name, value in {
            "config": {"local_port": port},
            "session": {"url": f"http://127.0.0.1:{port}", "session_id": "test"},
            "screen-state": {"paused": False},
        }.items():
            (phone / f"{name}.json").write_text(json.dumps(value))
        for server in (router, wda):
            threading.Thread(target=server.serve_forever, daemon=True).start()
        for delay, drop in [(3.25, False), (0.1, True)]:
            wda.delay, wda.drop, wda.sent, wda.calls = delay, drop, None, 0
            out = subprocess.check_output(["target/release/velotap", "Open Clock"], env={
                "HOME": tmp, "PATH": tmp, "VELOTAP_PROFILE": "profiles/clock.json",
                "SIDEHAND_LIVE_SOCKET": sock,
            }, timeout=15)
            result = json.loads(out)
            event, = result["events"]
            assert result["verified"] and event["bundle"] == TARGET, result
            assert result["total_ms"] >= delay * 1000 and wda.calls == 1
            assert (event["dispatch_ms"] is None) == drop
            print("PASS", delay, "seconds, lost ack:", drop, "launch requests:", wda.calls)
        wda.shutdown()
        router.shutdown()
