"""Opt-in physical-device replay. Starts in Clock, launches one app per trial,
and returns to Clock on success. No screen frames are written to disk."""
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


def run(folder, events, target):
    if api("context").get("bundle") != CLOCK:
        raise RuntimeError("Start in Clock with a stationary screen")
    jobs = {}
    stop = threading.Event()
    with concurrent.futures.ThreadPoolExecutor() as pool:
        start = now()
        end = start + next(t for t, op, _ in events if op == "last") / 1000
        frame = pool.submit(observe, stop, end)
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
                    assert ack["accepted"], ack
                    if op == "confirm":
                        prepared, result = jobs[key]
                        reply = result.result()
                        elapsed = round(1000 * (now() - end))
                        offset = round(1000 * (prepared - end))
        finally:
            stop.set()
        changed = frame.result()
    event, = reply.get("events", [{}])
    assert event.get("verified") and event.get("bundle") == target, reply
    assert api("context").get("bundle") == target, "Wrong foreground"
    assert event.get("dispatch_ms") is not None, reply
    assert all(job.result().get("error") for _, job in jobs.values() if job != result)
    ready = offset + reply["ready_ms"]
    row = dict(transcript=reply["command"], model=reply["model"], cancelled=len(jobs)-1,
               asr=reply["asr_ms"], router=reply["route_ms"], ready=ready,
               ack=ready+event["dispatch_ms"], seen=ready+event["first_seen_ms"],
               changed=changed, verified=elapsed)
    print(json.dumps(row, ensure_ascii=False), flush=True)
    return row


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("phrase")
    parser.add_argument("bundle")
    parser.add_argument("--runs", type=int, default=1)
    args = parser.parse_args()
    with tempfile.TemporaryDirectory() as tmp:
        root = pathlib.Path(tmp)
        with wave.open(io.BytesIO(audio(root, args.phrase))) as wav:
            (root / "input.pcm").write_bytes(wav.readframes(wav.getnframes()))
        helper = root / "gate"
        subprocess.run(["swiftc", "native/Audio.swift", "tests/VoiceReplay.swift", "-o", helper], check=True)
        output = subprocess.check_output([helper, root], text=True)
        events = [(int(t), op, key) for t, op, key in map(str.split, output.splitlines())]
        assert sum(op == "confirm" for _, op, _ in events) == 1, events
        print([(t, op) for t, op, _ in events], flush=True)
        for _ in range(args.runs):
            run(root, events, args.bundle)
            restore = json.loads(post("tool", json.dumps({
                "name": "iphone", "args": {"op": "open", "app": CLOCK}
            }).encode(), **{"Content-Type": "application/json"})[0])
            assert restore.get("verified") and restore.get("bundle") == CLOCK, restore


if __name__ == "__main__":
    main()
