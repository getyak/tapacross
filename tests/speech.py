"""Targeted offline model checks, no microphone access or live commands."""
import http.client
import io
import json
import os
import subprocess
import sys
import tempfile
import threading
import wave
from pathlib import Path
from unittest.mock import patch

import numpy as np

sys.path.insert(0,str(Path(__file__).resolve().parents[1]/'scripts'))
import sensevoice
from sensevoice import transcribe

assert sensevoice.engine is None
with patch.object(sensevoice, "memory_available", return_value=False):
    assert not sensevoice.warm_if_idle()
    assert sensevoice.engine is None

with patch.dict(os.environ, SIDEHAND_PRELOAD_ASR="0"):
    assert sensevoice.preload_if_selected() is None
    assert sensevoice.engine is None
with patch.dict(os.environ, SIDEHAND_PRELOAD_ASR="1"), patch.object(sensevoice, "load_model") as load:
    worker = sensevoice.preload_if_selected()
    assert sensevoice.recognizer() is load.return_value
    worker.join()
    load.assert_called_once_with()
sensevoice.engine = None

# 32 ms of extra silence used to change the decoded application name.
signal=np.array([.0009,.2,-.6,.1]+[0.0]*1024,dtype=np.float32)
for blocks in range(7):
    padded = np.pad(signal,(512*blocks,0))
    assert np.array_equal(sensevoice.align_onset(padded,.6),np.pad(signal,(512,0)))

def recognize(x):
    data=io.BytesIO()
    with wave.open(data,'wb') as out:
        out.setparams((1,2,16000,0,'NONE',''))
        out.writeframes(np.round(x*32767).astype('<i2').tobytes())
    return transcribe(data.getvalue())

with tempfile.TemporaryDirectory() as folder:
    path=str(Path(folder)/'sample.aiff')
    subprocess.run(['say','-v','Tingting','-r','178','-o',path,'帮我读一下当前页面，告诉我这个安装包有没有签名'],check=True)
    raw=subprocess.check_output(['ffmpeg','-v','error','-i',path,'-f','s16le','-ac','1','-ar','16000','-'])
    sample=np.frombuffer(raw,dtype='<i2').astype(float)
    sample/=max(abs(sample))
    normal=recognize(sample*.9)
    assert sensevoice.engine is not None
    assert '页面' in normal and '签名' in normal
    assert recognize(sample*.008)==normal
    assert not recognize(np.zeros(20000))
    assert not recognize(np.random.default_rng(10).standard_normal(20000)*.01)
    assert not recognize(.05*np.sin(2*np.pi*440*np.arange(20000)/16000))
    print('Speech OK • quiet and normal transcripts agree, silence, hum and steady noise ignored')

# Bind only a temporary loopback port. An idle hint must neither expose a
# synthetic transcript nor block behind another inference or run twice.
def warm(**headers):
    conn = http.client.HTTPConnection("127.0.0.1", server.server_port, timeout=3)
    try:
        conn.request("POST", "/warm", headers=headers)
        response = conn.getresponse()
        return response.status, json.loads(response.read())
    finally:
        conn.close()

with sensevoice.ThreadingHTTPServer(("127.0.0.1", 0), sensevoice.Handler) as server:
    worker = threading.Thread(target=server.serve_forever, daemon=True)
    worker.start()
    try:
        sensevoice.last_decode = float("-inf")
        with patch.object(sensevoice, "memory_available", return_value=False):
            assert warm() == (200, {"warmed": False})
        with patch.object(sensevoice, "memory_available", return_value=True):
            with sensevoice.mutex:
                assert warm() == (200, {"warmed": False})
            assert warm(Origin="https://example.invalid") == (400, {})
            assert warm() == (200, {"warmed": True})
            assert warm() == (200, {"warmed": False})
            assert recognize(sample*.9) == normal
            assert warm() == (200, {"warmed": False})
    finally:
        server.shutdown()
        worker.join()
print("ASR warm-up OK • busy, stale, duplicate and untrusted hints handled")
