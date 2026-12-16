"""A real, opt-in Clock navigation benchmark. Requires a running default server."""
import concurrent.futures
import http.client
import json
import pathlib
import subprocess
import tempfile
import time

ORIGIN = "http://127.0.0.1:18280"
def api(path, data=None):
    audio=isinstance(data,bytes)
    headers={"Origin":ORIGIN,"X-VeloTap":"local","Content-Type":"audio/wav" if audio else "application/json"}
    conn=http.client.HTTPConnection("127.0.0.1",18280,timeout=90)
    try:
        conn.request("POST","/api/"+path,data if audio else json.dumps({"text":data}).encode(),headers)
        response=conn.getresponse()
        return json.loads(response.read())
    finally:
        conn.close()

def audio(root,text):
    wav=root/(text+'.wav')
    subprocess.run(["say","-v","Samantha","-r","165","-o",str(root/"sample.aiff"),text],check=True)
    subprocess.run(["ffmpeg","-v","error","-y","-i",str(root/"sample.aiff"),"-ac","1","-ar","16000","-af","apad=pad_dur=0.08",str(wav)],check=True)
    return wav.read_bytes()

def main():
    """Requires a live session and an unlocked test phone already in Clock."""
    if api("context").get("bundle") != "com.apple.mobiletimer":
        raise SystemExit("Open Clock on your test iPhone before starting.")
    with tempfile.TemporaryDirectory() as temp:
        clip = audio(pathlib.Path(temp), "Show my iPhone")
        for mode, query, op in [
            ("voice", clip, "show"),
            ("text", "What tabs are available?", "tabs"),
            ("text", "Switch to Stopwatch without starting it.", "tab"),
            ("text", "Return to World Clock.", "tab"),
        ]:
            r = api(mode, query)
            print(json.dumps(r, ensure_ascii=False), flush=True)
            if not any(event["tool"] == "iphone" and event["op"] == op and event["verified"]
                       for event in r.get("events", [])):
                raise SystemExit("Unexpected tool sequence. Inspect the phone before retrying.")
        with concurrent.futures.ThreadPoolExecutor(2) as pool:
            work = pool.submit(api, "text", "Describe the purpose of three tools.")
            time.sleep(.55)
            stop = api("stop")
            result = work.result()
            print(json.dumps({"stop": stop, "interrupted": result}, ensure_ascii=False))
            assert stop["stopped"] and result.get("superseded"), result

if __name__ == "__main__":
    main()
