#!/usr/bin/env python3
"""Read-only local diagnostics. No screenshots, model turns or phone actions."""
import argparse
import http.client
import json
from pathlib import Path
import socket
import time

HOST = "127.0.0.1"
CONTROLLER = 18280
SPEECH = 18281
ACTIVE = ("ready", "idle", "done", "acting", "thinking", "responding", "observed", "stopped")


def probe(port, path):
    conn = http.client.HTTPConnection(HOST, port, timeout=2)
    try:
        if port == CONTROLLER:
            conn.request("POST", "/api/" + path, b"{}", {
                "Origin": f"http://{HOST}:{CONTROLLER}",
                "X-VeloTap": "local",
                "Content-Type": "application/json",
            })
        else:
            conn.request("GET", "/")
        reply = conn.getresponse()
        if reply.status == 200:
            return json.loads(reply.read(1024 * 1024))
    except (OSError, ValueError, http.client.HTTPException):
        pass
    finally:
        conn.close()
    return None


def port_busy(port):
    with socket.socket() as sock:
        sock.settimeout(1)
        return sock.connect_ex((HOST, port)) == 0


def field(obj, key):
    return obj.get(key) if isinstance(obj, dict) else None


def phone_files():
    base = Path.home() / ".local/share/iphone-use"
    try:
        config = json.loads((base / "config.json").read_text())
        session = json.loads((base / "session.json").read_text())
        state = json.loads((base / "screen-state.json").read_text())
        if not session.get("session_id") or session.get("url") != f"http://{HOST}:{config['local_port']}":
            return "Session missing or changed. Run iPhone Use READY, then restart TapAcross."
        if state.get("paused") is not False:
            return "Preview paused. Complete authentication on the device before resuming."
        if not (base / "operation.lock").is_file() or not (base / "runtime/forward/screen-stream.mjs").is_file():
            return "Bridge files missing. Check the iPhone Use installation."
    except (OSError, ValueError, TypeError, KeyError, AttributeError):
        return "No complete iPhone Use setup. Optional for Mac use."
    return "Pairing files found. Verify the live connection with iPhone Use READY."


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    options = parser.add_mutually_exclusive_group()
    options.add_argument("--ports-free", action="store_true", help="Fail if either service port is occupied.")
    options.add_argument("--wait", action="store_true", help="Allow for startup after opening the app.")
    args = parser.parse_args()
    if args.ports_free:
        busy = [str(port) for port in (CONTROLLER, SPEECH) if port_busy(port)]
        if busy:
            print("In use: " + ", ".join(busy) + ". Quit the existing app or web console before launching another copy.")
        return int(bool(busy))

    deadline = time.monotonic() + (30 if args.wait else 0)
    while True:
        engine = field(probe(CONTROLLER, "info"), "service") == "sidehand"
        speech = field(probe(SPEECH, ""), "engine") == "sensevoice"
        tools = probe(CONTROLLER, "tools") if engine else []
        names = {field(t, "name") for t in tools} if isinstance(tools, list) else set()
        registry = {"computer", "iphone", "youtube", "browser", "present"} <= names
        phase = field(probe(CONTROLLER, "status"), "phase") if engine else None
        if (engine and speech and registry and phase in ACTIVE) or time.monotonic() >= deadline:
            break
        time.sleep(0.4)
    print("Controller:", "OK" if engine else "missing. Open Sidehand.app.")
    print("Tool registry:", f"{len(names)} tools" if registry else "incomplete")
    print("SenseVoice:", "listening on loopback" if speech else "unavailable. Check scripts/install-speech.sh.")
    print("Planner phase:", phase if phase in ACTIVE + ("loading",) else "unknown")
    print("Phone:", phone_files())
    if phase == "loading":
        print("Planner still loading. Check codex login status and try a typed request.")
    print("Use a typed request to verify the model. Check Accessibility and microphone access separately.")
    return int(not (engine and speech and registry and phase in ACTIVE))


if __name__ == "__main__":
    raise SystemExit(main())
