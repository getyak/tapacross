#!/usr/bin/env python3
"""Stdio MCP bridge to a running local TapAcross controller. No network listener."""
import http.client
import json
import sys


def api(route, payload=None):
    conn = http.client.HTTPConnection("127.0.0.1", 18280, timeout=60)
    try:
        conn.request("POST", "/api/" + route, json.dumps(payload or {}).encode(), {
            "Origin": "http://127.0.0.1:18280",
            "X-VeloTap": "local",
            "Content-Type": "application/json",
        })
        response = conn.getresponse()
        if response.status == 204:
            return {}
        return json.loads(response.read())
    finally:
        conn.close()


def invoke(name, **args):
    return api("tool", {"name": name, "args": args})


def schema(properties=None, required=()):
    return {"type": "object", "properties": properties or {},
            "required": list(required), "additionalProperties": False}


def tools():
    raw = {t["name"]: t for t in api("tools")}
    for name, tool in raw.items():
        yield {"name": "tapacross_" + name, "description": tool["description"],
               "inputSchema": tool["inputSchema"]}
    string = {"type": "string"}
    devices = {"type": "string", "enum": ["iphone", "computer"]}
    for name, description, spec in [
        ("observe", "Read current interface evidence.", raw["find"]["inputSchema"]),
        ("run_task", "Start an independent background task.", schema({"text": string}, ["text"])),
        ("task_status", "Inspect one task by ID.", schema({"id": string}, ["id"])),
        ("tasks", "List task state and results.", schema()),
        ("point", "Highlight a normalized point on the Mac or phone mirror without clicking.",
         schema({"device": devices, "x": {"type": "integer"}, "y": {"type": "integer"},
                 "text": string}, ["device", "x", "y"])),
        ("decide", "Check literal choices against one observation and return evidence.",
         schema({"device": devices, "choices": {"type": "array", "items": string}},
                ["device", "choices"])),
        ("stop", "Interrupt foreground and background tasks.", schema()),
        ("set_mode", "Suppress automatic panels while retaining results.",
         schema({"quiet": {"type": "boolean"}}, ["quiet"])),
        ("device", "Read current device and application availability.", schema()),
    ]:
        yield {"name": "tapacross_" + name, "description": description, "inputSchema": spec}


def call(name, args):
    if not name.startswith("tapacross_"):
        raise ValueError("Unknown tool")
    name = name[len("tapacross_"):]
    if name == "stop":
        return api("stop")
    if name == "device":
        return {"mac": api("desktop"), "phone": api("context"), "runtime": api("status")}
    if name == "set_mode":
        return invoke("present", op="mode", quiet=args["quiet"])
    if name == "run_task":
        return invoke("task", op="delegate", text=args["text"])
    if name in ("tasks", "task_status"):
        data = invoke("task", op="status")
        if name == "tasks":
            return data
        return next((j for j in data["jobs"] if j["id"] == args["id"]), {"error": "Unknown job"})
    if name == "point":
        return invoke("draw", target="phone" if args["device"] == "iphone" else "mac",
                      marks=[{"id": "point", "kind": "step", "text": args.get("text", "1"),
                              "points": [args["x"], args["y"]]}])
    if name == "observe":
        return invoke("find", **args)
    if name == "decide":
        result = invoke("find", device=args["device"])
        if "error" in result:
            return result
        def entries(data):
            if isinstance(data, str):
                yield data.casefold()
            if isinstance(data, list):
                for item in data:
                    yield from entries(item)
            if isinstance(data, dict):
                for key, item in data.items():
                    if key not in ("bundle", "target", "error"):
                        yield from entries(item)
        rows = list(entries(result["evidence"]))
        return {"matches": [q for q in args["choices"] if q and
                            any(q.casefold() in row for row in rows)], "evidence": result["evidence"]}
    return invoke(name, **args)


def respond(request):
    method = request["method"]
    params = request.get("params", {})
    if method == "initialize":
        return {"protocolVersion": params.get("protocolVersion", "2025-06-18"),
                "capabilities": {"tools": {}}, "serverInfo": {"name": "tapacross", "version": "0.7.0"}}
    if method == "ping":
        return {}
    if method == "tools/list":
        return {"tools": list(tools())}
    if method == "tools/call":
        try:
            obj = call(params["name"], params.get("arguments", {}))
        except Exception as exc:
            obj = {"error": str(exc), "actionState": "unknown"}
        return {"content": [{"type": "text", "text": json.dumps(obj, ensure_ascii=False)}],
                "isError": "error" in obj}
    raise ValueError("Unsupported method")


if __name__ == "__main__":
    for line in sys.stdin:
        message = {"jsonrpc": "2.0", "id": None}
        try:
            req = json.loads(line)
            if "id" not in req:
                continue
            message["id"] = req["id"]
            message["result"] = respond(req)
        except Exception as exc:
            message["error"] = {"code": -32603, "message": str(exc)}
        print(json.dumps(message, ensure_ascii=False), flush=True)
