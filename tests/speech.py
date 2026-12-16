"""Targeted offline model checks, no microphone access or live commands."""
import io
import subprocess
import sys
import tempfile
import wave
from pathlib import Path

import numpy as np

sys.path.insert(0,str(Path(__file__).resolve().parents[1]/'scripts'))
from sensevoice import transcribe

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
    assert '页面' in normal and '签名' in normal
    assert recognize(sample*.008)==normal
    assert not recognize(np.zeros(20000))
    assert not recognize(np.random.default_rng(10).standard_normal(20000)*.01)
    assert not recognize(.05*np.sin(2*np.pi*440*np.arange(20000)/16000))
    print('Speech OK • quiet and normal transcripts agree, silence, hum and steady noise ignored')
