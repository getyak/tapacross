"""Replay on a physical iPhone. Only open trials start and return to Clock.
Other operations require the specified foreground bundle and leave it in place.
The phrase controls the phone. --op and --expect only validate the result."""
import argparse
import concurrent.futures
import http.client
import io
import json
import pathlib
import subprocess
import tempfile
import threading
import time
import wave
from PIL import Image, ImageChops, ImageStat
from bench import api, audio, ORIGIN

CLOCK = "com.apple.mobiletimer"
now = time.monotonic


def post(path, data=b"", **headers):
    conn = http.client.HTTPConnection("127.0.0.1", 18280, timeout=10)
    try:
        conn.request("POST", "/api/" + path, data, {
            "Origin": ORIGIN, "X-VeloTap": "local", "Content-Type": "text/plain", **headers})
        res = conn.getresponse()
        body = res.read()
        if res.status == 423:
            raise RuntimeError("Device preview paused")
        return body, res.getheader("x-frame")
    finally:
        conn.close()


def observe(stop, end):
    seq, baseline = "0", None
    while not stop.is_set():
        data, key = post("frame", **{"x-after-frame": seq})
        received = now()
        if key is None:
            continue
        seq = key
        with Image.open(io.BytesIO(data)) as frame:
            frame.draft("L", (48, 96))
            sample = frame.convert("L").resize((48, 96)).crop((4, 10, 44, 86))
        if received <= end:
            baseline = sample
        elif baseline is not None:
            delta = ImageStat.Stat(ImageChops.difference(sample, baseline)).mean[0]
            if delta > 10:
                return round((received - end) * 1000)
    return None


def measure(reply, operation, target, expect, foreground, offset, elapsed, changed):
    """Normalize agent-relative timings to the last voiced frame."""
    issues = []
    events = reply.get("events") or []
    event = events[0] if len(events) == 1 else {}
    if event.get("tool") != "iphone" or event.get("op") != operation:
        issues.append("expected a single matching iPhone event")
    if foreground != target or (event.get("bundle") != target
                                and not (operation == "show" and not event.get("bundle"))):
        issues.append("unexpected or missing bundle")
    if expect and expect not in (event.get("target") or ""):
        issues.append("target mismatch")
    if event.get("verified") is not True or reply.get("verified") is not True:
        issues.append("unverified result")
    if event.get("noop"):
        issues.append("already selected")
    if operation == "show" and reply.get("mirror") is not True:
        issues.append("missing preview request")
    if reply.get("error"):
        issues.append(reply["error"])

    def add(base, value):
        return None if base is None or value is None else base + value

    ready = add(offset, reply.get("ready_ms"))
    first = add(ready, event.get("first_ms"))
    result = add(ready, event.get("result_ms"))
    dispatch = event.get("dispatch_ms")
    ack = add(first, dispatch if dispatch is not None else event.get("ack_ms"))
    if result is None or first is None or first > result:
        issues.append("missing or inconsistent tool timings")
    if operation == "open" and ack is None:
        issues.append("missing activation acknowledgment")
    return dict(transcript=reply.get("command"), model=reply.get("model"),
                op=event.get("op"), bundle=event.get("bundle"), foreground=foreground,
                target=event.get("target"), asr=reply.get("asr_ms"), router=reply.get("route_ms"),
                ready=ready, first=first, sent=add(first, event.get("sent_ms")), ack=ack,
                seen=add(first, event.get("first_seen_ms")), visible=add(first, event.get("visible_ms")),
                changed=changed, result=result, elapsed=elapsed,
                verified=None if issues else elapsed, ok=not issues, issues=issues)


def run(folder, events, target, operation="open", expect=None):
    required = CLOCK if operation == "open" else target
    if api("context").get("bundle") != required:
        raise RuntimeError(f"Expected {required} in the foreground before replay")
    jobs = {}
    stop = threading.Event()
    with concurrent.futures.ThreadPoolExecutor() as pool:
        start = now()
        end = start + next(t for t, op, _ in events if op == "last") / 1000
        # Raw frame deltas are useful only for launches from a static baseline.
        frame = pool.submit(observe, stop, end) if operation == "open" else None
        try:
            for tick, op, key in events:
                if op == "last":
                    continue
                time.sleep(max(0, start + tick / 1000 - now()))
                if op == "warm":
                    pool.submit(post, "warm")
                elif op == "prepare":
                    jobs[key] = (now(), pool.submit(api, "prepare/" + key, (folder / key).read_bytes()))
                else:
                    ack = json.loads(post("end/" + key, op.encode())[0])
                    if not ack.get("accepted"):
                        raise RuntimeError("Gate rejected the request. Inspect before retrying.")
                    if op == "confirm":
                        prepared, result = jobs[key]
                        reply = result.result()
                        elapsed = round(1000 * (now() - end))
                        offset = round(1000 * (prepared - end))
        finally:
            stop.set()
        changed = frame.result() if frame else None
    row = measure(reply, operation, target, expect, api("context").get("bundle"),
                  offset, elapsed, changed)
    row["cancelled"] = len(jobs) - 1
    if any(not job.result().get("error") for _, job in jobs.values() if job != result):
        row["issues"].append("provisional request was not cancelled")
        row.update(ok=False, verified=None)
    print(json.dumps(row, ensure_ascii=False), flush=True)
    return row


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("phrase")
    parser.add_argument("bundle")
    parser.add_argument("--op", choices=("open", "tabs", "tab", "swipe", "current", "show"),
                        default="open", help="expected iPhone event (default: open)")
    parser.add_argument("--expect", help="required substring of the event target")
    parser.add_argument("--runs", type=int, default=1)
    args = parser.parse_args()
    if args.runs < 1:
        parser.error("--runs must be positive")
    with tempfile.TemporaryDirectory() as tmp:
        root = pathlib.Path(tmp)
        with wave.open(io.BytesIO(audio(root, args.phrase))) as wav:
            (root / "input.pcm").write_bytes(wav.readframes(wav.getnframes()))
        helper = root / "gate"
        subprocess.run(["swiftc", "native/Audio.swift", "tests/VoiceReplay.swift", "-o", helper], check=True)
        output = subprocess.check_output([helper, root], text=True)
        events = [(int(t), op, key) for t, op, key in map(str.split, output.splitlines())]
        if sum(op == "confirm" for _, op, _ in events) != 1:
            raise SystemExit("Expected exactly one speech turn")
        print([(t, op) for t, op, _ in events], flush=True)
        for _ in range(args.runs):
            row = run(root, events, args.bundle, args.op, args.expect)
            if not row["ok"]:
                raise SystemExit("Incomplete evidence. Inspect before another trial.")
            if args.op != "open":
                continue
            restore = json.loads(post("tool", json.dumps({
                "name": "iphone", "args": {"op": "open", "app": CLOCK}
            }).encode(), **{"Content-Type": "application/json"})[0])
            if not restore.get("verified") or restore.get("bundle") != CLOCK:
                raise SystemExit("Clock restoration unconfirmed")


if __name__ == "__main__":
    main()
