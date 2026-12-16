"""Offline Mandarin fixture. Transcribes test data only, never dispatches a command."""
import argparse
import concurrent.futures
import hashlib
import json
import math
import pathlib
import subprocess
import time

PHRASES = [
    "打开秒表", "世界时钟", "打开闹钟", "打开计时器", "停止", "不要打开秒表",
    "帮我在手机上打开秒表", "在电脑上打开计算器", "手机现在在哪", "电脑当前应用",
    "电脑打开计算器，同时手机打开秒表", "手机往下翻一页", "手机回到桌面", "今天天气怎么样"
]
VOICES = [("Tingting",165), ("Eddy (Chinese (China mainland))",198)]

def generate(job):
    directory, i, j = job
    voice,rate=VOICES[i]
    stem=directory/f"v{i}-{j}"
    wav=stem.with_suffix(".wav")
    if not wav.exists():
        audio=stem.with_suffix(".aiff")
        subprocess.run(["say","-v",voice,"-r",str(rate),"-o",audio,PHRASES[j]],check=True)
        subprocess.run(["ffmpeg","-y","-loglevel","error","-i",audio,"-ar","16000","-ac","1","-af","apad=pad_dur=0.12",wav],check=True)
    return wav

def clean(text):
    return "".join(c for c in text if c.isalnum()).translate(str.maketrans("開錶鐘時腦計鬧機幫電頁現幾氣","开表钟时脑计闹机帮电页现几气"))

def run():
    p=argparse.ArgumentParser()
    p.add_argument("fixtures",type=pathlib.Path)
    p.add_argument("--port",default=18281,type=int)
    p.add_argument("--engine",choices=["whisper","sensevoice"],required=True)
    p.add_argument("--extended",action="store_true",help="Use a separate fixtures directory for the second set")
    args=p.parse_args()
    if args.extended:
        VOICES[:]=[("Tingting",208),("Flo (Chinese (China mainland))",165)]
        PHRASES[:]=["手机底栏有什么", "在手机上打开时钟", "手机点底栏的世界时钟", "电脑打开访达",
                    "现在在哪", "切换到计时器", "电脑打开浏览器", "别打开闹钟", "手机上一个",
                    "电脑下一个标签页", "电脑往下翻一页", "麻烦帮我打开计算器", "电脑隐藏计算器", "我只是想看一下"]
    args.fixtures.mkdir(exist_ok=True,parents=True)
    jobs=[(args.fixtures,i,j) for i in range(len(VOICES)) for j in range(len(PHRASES))]
    with concurrent.futures.ThreadPoolExecutor(3) as pool:
        files=list(pool.map(generate,jobs))
    latencies=[]
    exact=0
    for (_,i,j),wav in zip(jobs,files):
        t=time.monotonic()
        command=["curl","--noproxy","*","--max-time","20","-fsS"]
        if args.engine=="whisper":command+=["-F",f"file=@{wav}","-F","temperature=0","-F","response_format=json"]
        else:command+=["-H","Content-Type: audio/wav","--data-binary","@"+str(wav)]
        command+=[f"http://127.0.0.1:{args.port}/inference"]
        reply=subprocess.run(command,stdout=subprocess.PIPE)
        ms=round(1000*(time.monotonic()-t))
        text=json.loads(reply.stdout)["text"].strip() if reply.returncode==0 else ""
        ok=clean(text)==clean(PHRASES[j])
        latencies.append(ms)
        exact+=int(ok)
        print(json.dumps(dict(engine=args.engine,voice=i,phrase=PHRASES[j],text=text,exact=ok,ms=ms,sha256=hashlib.sha256(wav.read_bytes()).hexdigest()),ensure_ascii=False),flush=True)
    print(json.dumps(dict(n=len(jobs),exact=exact,p50=sorted(latencies)[math.ceil(len(jobs)*.5)-1],p95=sorted(latencies)[math.ceil(len(jobs)*.95)-1])))

if __name__=='__main__':
    run()
