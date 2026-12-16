"""A real, opt-in Clock navigation benchmark. Requires a running default server."""
import concurrent.futures
import http.client
import json
import math
import pathlib
import subprocess
import tempfile
import time

ORIGIN = "http://127.0.0.1:18280"
commands = {"打开秒表":"秒表","打开计时器":"计时器","打开闹钟":"闹钟","世界时钟":"世界时钟"}

def api(path, data=None):
    audio=isinstance(data,bytes)
    headers={"Origin":ORIGIN,"X-VeloTap":"local","Content-Type":"audio/wav" if audio else "application/json"}
    conn=http.client.HTTPConnection("127.0.0.1",18280,timeout=15)
    try:
        conn.request("POST","/api/"+path,data if audio else json.dumps({"text":data}).encode(),headers)
        response=conn.getresponse()
        return json.loads(response.read())
    finally:
        conn.close()

def audio(root,text):
    wav=root/(text+'.wav')
    subprocess.run(["say","-v","Tingting","-r","165","-o",str(root/"sample.aiff"),text],check=True)
    subprocess.run(["ffmpeg","-v","error","-y","-i",str(root/"sample.aiff"),"-ac","1","-ar","16000","-af","apad=pad_dur=0.08",str(wav)],check=True)
    return wav.read_bytes()

def main():
    assert api("info")["name"]=="时钟"
    with tempfile.TemporaryDirectory() as temp:
        clips={s:audio(pathlib.Path(temp),s) for s in [*commands,"停止","今天天气怎么样"]}
        if not api("text","世界时钟").get("verified"):raise SystemExit("Open Clock manually")
        for mode in ("text","voice"):
            results=[]
            for text,target in list(commands.items())*3:
                r=api(mode,clips[text] if mode=="voice" else text)
                ok=r.get("target")==target and r.get("verified") and not r.get("noop")
                print(json.dumps({"mode":mode,"expected":target,"success":bool(ok),**r},ensure_ascii=False),flush=True)
                if ok: results.append(r["total_ms"])
                elif r.get("target") not in (None,target):raise SystemExit("Unexpected selection")
            timings=sorted(results)
            if timings:
                print(json.dumps(dict(mode=mode,successes=len(timings),n=12,p50=timings[math.ceil(.5*len(timings))-1],
                                     p95=timings[math.ceil(.95*len(timings))-1],under_1s=sum(x<1000 for x in timings))))
        unrelated=api("voice",clips["今天天气怎么样"])
        assert "error" in unrelated and not unrelated.get("verified"),unrelated
        with concurrent.futures.ThreadPoolExecutor(2) as pool:
            work=pool.submit(api,"text","打开秒表，再世界时钟，再打开计时器")
            time.sleep(.36)
            stop=api("voice",clips["停止"])
            task=work.result()
            print(json.dumps({"voice_stop":stop,"interrupted":task},ensure_ascii=False))
            assert stop.get("stopped") and (task.get("stopped") or "取消" in task.get("error","")),task
        assert api("text","世界时钟").get("verified")

if __name__ == "__main__":
    main()
