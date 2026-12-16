"""One offline SenseVoice session, private to this computer. No request logs."""
import ctypes
import io
import json
import os
import sys
import time
import wave
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from threading import Lock, Thread
from pathlib import Path

import numpy as np
import sherpa_onnx

ROOT = Path.home() / ".cache" / "sidehand"
# The HTTP listener can stay ready without mapping the model in cloud mode.
engine = None

def recognizer():
    global engine
    with mutex:
        if engine is None:
            engine = load_model()
        return engine

def load_model():
    return sherpa_onnx.OfflineRecognizer.from_sense_voice(
        model=str(ROOT/"model.int8.onnx"), tokens=str(ROOT/"tokens.txt"),
        num_threads=3, provider="cpu", language=os.environ.get("SIDEHAND_ASR_LANGUAGE","auto"), use_itn=False,
    )

mutex = Lock()
last_decode = float("-inf")
# Voice onset and UI hints can coincide. Never queue maintenance work behind speech.
WARM_IDLE_SECONDS = 4.0

def _run_locked(stream):
    global last_decode
    engine.decode_stream(stream)
    last_decode = time.monotonic()

def decode(samples):
    stream=recognizer().create_stream()
    stream.accept_waveform(16000,samples)
    with mutex:
        _run_locked(stream)
    return stream.result.text.strip()

def memory_available():
    # A speculative page-in can block a real decode for seconds under swap
    # pressure. Only warm on Darwin's normal pressure signal. Missing telemetry
    # disables the hint, never the actual transcription.
    if sys.platform != "darwin":
        return False
    try:
        level = ctypes.c_int()
        size = ctypes.c_size_t(ctypes.sizeof(level))
        rc = ctypes.CDLL(None).sysctlbyname(
            b"kern.memorystatus_vm_pressure_level", ctypes.byref(level),
            ctypes.byref(size), None, 0
        )
        return rc == 0 and level.value == 1
    except (AttributeError, OSError):
        return False

def warm_if_idle():
    """Touch the same model pages while the user is still speaking."""
    global engine
    if not memory_available() or not mutex.acquire(blocking=False):
        return False
    try:
        if time.monotonic() - last_decode < WARM_IDLE_SECONDS:
            return False
        if engine is None:
            engine = load_model()
        stream = engine.create_stream()
        stream.accept_waveform(16000, np.zeros(3200, dtype=np.float32))
        _run_locked(stream)
        return True
    finally:
        mutex.release()

def preload_if_selected():
    # A selected local recognizer is needed even under memory pressure.
    # Avoid synthetic decoding and share first load with any arriving request.
    if os.getenv("SIDEHAND_PRELOAD_ASR") == "1":
        worker = Thread(target=recognizer, name="sensevoice-load", daemon=True)
        worker.start()
        return worker
    return None

def align_onset(samples, peak):
    """Align unvoiced capture frames without trimming low-level speech."""
    frame = 512
    limit = min(20 / 32768, peak * .003)
    start = 0
    while start + frame <= len(samples):
        if np.max(np.abs(samples[start:start+frame])) > limit:
            break
        start += frame
    # The streaming gate may include a different number of silent blocks
    # depending on its adaptive noise estimate. Keep the model input stable.
    return np.pad(samples[start:], (frame, 0))

def transcribe(data):
    with wave.open(io.BytesIO(data), "rb") as wav:
        if (wav.getnchannels(),wav.getsampwidth(),wav.getframerate()) != (1,2,16000):
            raise ValueError("expected mono PCM16 at 16k")
        count=wav.getnframes()
        if not 1600 <= count <= 256000:
            raise ValueError("bad duration")
        pcm=wav.readframes(count)
        if len(pcm)!=count*2:
            raise ValueError("truncated")
    samples=np.frombuffer(pcm,dtype="<i2").astype(np.float32)/32768
    peak=float(np.max(np.abs(samples)))
    if peak < .0015:
        return ""
    # Measure variation over active frames before amplifying a quiet mic.
    # Steady hum and broadband noise can otherwise decode as single words.
    blocks=samples[:len(samples)//320*320].reshape(-1,320)
    rms=np.sqrt(np.mean(blocks*blocks,axis=1))
    voiced=np.flatnonzero(rms>max(.0002,float(rms.max())*.12))
    if len(voiced)<3:
        return ""
    low,high=np.percentile(rms[voiced],[10,90])
    if high < 1.16*low:
        return ""
    samples = align_onset(samples, peak)
    samples *= min(32.,.9/peak)
    text=decode(np.pad(samples,(800,1600)))
    if text:
        return text
    # Only failed decodes pay for a second pass. Keep the full span including
    # internal pauses and add a wider quiet tail for endpoint-sensitive words.
    start=max(0,(voiced[0]-6)*320 + len(samples) - count)
    end=min(len(samples),(voiced[-1]+8)*320)
    return decode(np.pad(samples[start:end],(1600,4800)))

class Handler(BaseHTTPRequestHandler):
    protocol_version="HTTP/1.1"
    def log_message(self,*_args):
        pass
    def reply(self,code,obj):
        body=json.dumps(obj,ensure_ascii=False).encode()
        self.send_response(code)
        self.send_header("Content-Type","application/json")
        self.send_header("Content-Length",str(len(body)))
        self.send_header("Cache-Control","no-store")
        self.send_header("X-Sidehand-Engine","sensevoice")
        self.end_headers()
        try:
            self.wfile.write(body)
        except (BrokenPipeError,ConnectionResetError):
            self.close_connection=True
    def do_GET(self):
        self.reply(200,{"engine":"sensevoice"})
    def do_POST(self):
        try:
            size = int(self.headers.get("Content-Length", 0))
        except ValueError:
            size = -1
        if self.headers.get("Transfer-Encoding") or "Origin" in self.headers:
            self.close_connection = True
            self.reply(400, {})
            return
        if self.path == "/warm" and size == 0:
            try:
                self.reply(200, {"warmed": warm_if_idle()})
            except RuntimeError:
                self.reply(503, {})
            return
        if self.path!="/inference" or self.headers.get_content_type()!="audio/wav" or not 44<=size<=512000:
            self.close_connection=True
            self.reply(400,{})
            return
        try:
            text=transcribe(self.rfile.read(size))
        except (ValueError,RuntimeError,EOFError,wave.Error):
            self.reply(422,{})
            return
        self.reply(200,{"text":text})

if __name__=="__main__":
    if "--test" in sys.argv:
        decode(np.zeros(16000,dtype=np.float32))
    else:
        with ThreadingHTTPServer(("127.0.0.1",int(os.getenv("SIDEHAND_SPEECH_PORT","18281"))), Handler) as server:
            preload_if_selected()
            server.serve_forever()
