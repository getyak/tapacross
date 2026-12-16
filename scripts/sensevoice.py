"""One offline SenseVoice session, private to this computer. No request logs."""
import io
import json
import os
import sys
import wave
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from threading import Lock
from pathlib import Path

import numpy as np
import sherpa_onnx

ROOT = Path.home() / ".cache" / "sidehand"
engine = sherpa_onnx.OfflineRecognizer.from_sense_voice(
    model=str(ROOT/"model.int8.onnx"), tokens=str(ROOT/"tokens.txt"),
    num_threads=3, provider="cpu", language="zh", use_itn=False,
)

mutex=Lock()

def decode(samples):
    stream=engine.create_stream()
    stream.accept_waveform(16000,samples)
    with mutex:
        engine.decode_stream(stream)
    return stream.result.text.strip()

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
    samples *= min(32.,.9/peak)
    text=decode(np.pad(samples,(800,1600)))
    if text:
        return text
    # Only failed decodes pay for a second pass. Keep the full span including
    # internal pauses and add a wider quiet tail for endpoint-sensitive words.
    start=max(0,(voiced[0]-6)*320)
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
        size=int(self.headers.get("Content-Length",0))
        if self.path!="/inference" or self.headers.get_content_type()!="audio/wav" or not 44<=size<=512000 or self.headers.get("Origin"):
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
    decode(np.zeros(16000,dtype=np.float32))
    if "--test" not in sys.argv:
        ThreadingHTTPServer(("127.0.0.1",int(os.getenv("SIDEHAND_SPEECH_PORT","18281"))),Handler).serve_forever()
