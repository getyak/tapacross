#!/usr/bin/env python3
"""Planner bridge for TapAcross: Codex app-server protocol -> standard model API.

TapAcross normally asks `codex app-server` to plan a turn.  This module speaks
the small subset of Codex's JSON-RPC protocol used by src/agent.rs, but calls a
standard API directly.  It is a separate client (not Codex): OpenAI requests
use the Responses API and other supported providers use Chat Completions.

Configuration is a JSON file (default ~/.config/sidehand/planner.json):

  {
    "active": "openai",
    "providers": {
      "openai": {
        "kind": "responses",
        "base_url": "https://api.openai.com/v1",
        "api_key": "sk-...",
        "model": "gpt-6.1-terra",
        "reasoning_effort": "low"
      },
      "deepseek": {
        "kind": "chat_completions",
        "base_url": "https://api.deepseek.com/v1",
        "api_key": "...",
        "model": "deepseek-v4-pro"
      }
    }
  }

Set SIDEHAND_PLANNER_CONFIG to use another file.  The secret is read only from
this local 0600 file and is never printed.
"""
from __future__ import annotations

import json
import os
import sys
import threading
import time
import urllib.error
import urllib.request
import uuid


DEFAULT_CONFIG = os.path.expanduser("~/.config/sidehand/planner.json")
OUT_LOCK = threading.Lock()
PENDING_LOCK = threading.Lock()
PENDING: dict[int, tuple[threading.Event, dict]] = {}
NEXT_ID = [900000]
THREADS: dict[str, dict] = {}
TURNS: dict[str, "Turn"] = {}


class ApiError(Exception):
    pass


class Cancelled(Exception):
    pass


def emit(payload: dict) -> None:
    line = json.dumps(payload, ensure_ascii=False, separators=(",", ":"))
    with OUT_LOCK:
        sys.stdout.write(line + "\n")
        sys.stdout.flush()


def note(message: str) -> None:
    # stderr is discarded by TapAcross; it is useful when running the bridge
    # directly and contains no prompts, arguments or credentials.
    print(f"[tapacross-api-planner] {message}", file=sys.stderr, flush=True)


def load_config() -> tuple[dict, str, dict]:
    path = os.environ.get("SIDEHAND_PLANNER_CONFIG") or DEFAULT_CONFIG
    with open(path, "r", encoding="utf-8") as handle:
        config = json.load(handle)
    active = config.get("active")
    providers = config.get("providers") or {}
    provider = providers.get(active) if isinstance(providers, dict) else None
    if not active or not isinstance(provider, dict):
        raise ApiError(
            f"No active provider in {path}. Set providers keys and active."
        )
    if not provider.get("api_key"):
        raise ApiError(f"Provider {active} has no api_key in {path}.")
    if not provider.get("model"):
        raise ApiError(f"Provider {active} has no model in {path}.")
    return config, active, provider


def _post_json(url: str, api_key: str, payload: dict, timeout: float = 300.0) -> dict:
    data = json.dumps(payload, ensure_ascii=False).encode("utf-8")
    request = urllib.request.Request(
        url,
        data=data,
        method="POST",
        headers={
            "Authorization": "Bearer " + api_key,
            "Content-Type": "application/json",
            "Accept": "application/json",
            "User-Agent": "TapAcross-API-Planner/1.0",
        },
    )
    try:
        with urllib.request.urlopen(request, timeout=timeout) as response:
            raw = response.read().decode("utf-8", "replace")
        try:
            return json.loads(raw)
        except json.JSONDecodeError as exc:
            raise ApiError(f"API returned non-JSON ({exc}); body: {raw[:300]}")
    except urllib.error.HTTPError as exc:
        raw = exc.read().decode("utf-8", "replace")
        try:
            body = json.loads(raw)
        except Exception:
            body = {}
        err = body.get("error") if isinstance(body, dict) else None
        if isinstance(err, dict):
            message = err.get("message") or json.dumps(err, ensure_ascii=False)
        else:
            message = (str(err) if err else raw[:800]) or f"HTTP {exc.code}"
        raise ApiError(f"HTTP {exc.code}: {message}")
    except urllib.error.URLError as exc:
        raise ApiError(f"Network error: {exc.reason}")
    except TimeoutError:
        raise ApiError("API request timed out")


def _responses_tools(dynamic_tools: list) -> list:
    tools = []
    for tool in dynamic_tools:
        if not isinstance(tool, dict) or tool.get("type") != "function":
            continue
        name = tool.get("name")
        if not name:
            continue
        parameters = tool.get("inputSchema")
        if not isinstance(parameters, dict):
            parameters = tool.get("parameters")
        if not isinstance(parameters, dict):
            parameters = {"type": "object", "properties": {}}
        tools.append(
            {
                "type": "function",
                "name": name,
                "description": tool.get("description", ""),
                "parameters": parameters,
                "strict": False,
            }
        )
    return tools


def _chat_tools(dynamic_tools: list) -> list:
    tools = []
    for tool in _responses_tools(dynamic_tools):
        tools.append(
            {
                "type": "function",
                "function": {
                    "name": tool["name"],
                    "description": tool["description"],
                    "parameters": tool["parameters"],
                },
            }
        )
    return tools


def _response_text(response: dict) -> str:
    parts = []
    for item in response.get("output") or []:
        if not isinstance(item, dict) or item.get("type") != "message":
            continue
        for content in item.get("content") or []:
            if not isinstance(content, dict):
                continue
            text = content.get("text")
            if content.get("type") in ("output_text", "text") and text:
                parts.append(text)
            elif content.get("type") == "refusal" and content.get("refusal"):
                parts.append(content["refusal"])
    return "\n".join(part.strip() for part in parts if part and part.strip())


def _result_text(result) -> str:
    if isinstance(result, dict):
        content_items = result.get("contentItems")
        if isinstance(content_items, list):
            texts = [
                str(item.get("text", ""))
                for item in content_items
                if isinstance(item, dict) and item.get("text") is not None
            ]
            if texts:
                return "\n".join(texts)
    try:
        return json.dumps(result, ensure_ascii=False)
    except Exception:
        return str(result)


class Turn:
    def __init__(self, turn_id: str, thread: dict, text: str, effort: str):
        self.id = turn_id
        self.thread = thread
        self.text = text
        self.effort = effort
        self.stop = threading.Event()
        self.deadline = time.monotonic() + 300.0


def _new_id() -> int:
    with PENDING_LOCK:
        value = NEXT_ID[0]
        NEXT_ID[0] += 1
        return value


def _call_tool(turn: Turn, call_id: str, tool: str, arguments):
    if turn.stop.is_set():
        raise Cancelled()
    request_id = _new_id()
    event = threading.Event()
    holder: dict = {}
    with PENDING_LOCK:
        PENDING[request_id] = (event, holder)
    emit(
        {
            "id": request_id,
            "method": "item/tool/call",
            "params": {
                "threadId": turn.thread["id"],
                "turnId": turn.id,
                "callId": call_id,
                "tool": tool,
                "arguments": arguments,
            },
        }
    )
    try:
        while not event.wait(0.2):
            if turn.stop.is_set():
                raise Cancelled()
        if "error" in holder:
            err = holder["error"]
            message = (
                err.get("message") if isinstance(err, dict) else str(err)
            )
            return {"success": False, "error": message or "tool call failed"}
        return holder.get("result")
    finally:
        with PENDING_LOCK:
            PENDING.pop(request_id, None)


def _finish(turn: Turn, answer: str, streamed: bool = False) -> None:
    text = answer.strip() or "No response"
    params = {"threadId": turn.thread["id"], "turnId": turn.id}
    if not streamed:
        emit({"method": "item/agentMessage/delta", "params": {**params, "delta": text}})
    emit(
        {
            "method": "item/completed",
            "params": {
                **params,
                "item": {"type": "agentMessage", "text": text},
            },
        }
    )
    emit(
        {
            "method": "turn/completed",
            "params": {
                "threadId": turn.thread["id"],
                "turn": {"id": turn.id, "status": "completed"},
            },
        }
    )


def _fail(turn: Turn, message: str) -> None:
    note(f"turn failed: {message}")
    emit(
        {
            "method": "turn/completed",
            "params": {
                "threadId": turn.thread["id"],
                "turn": {
                    "id": turn.id,
                    "status": "failed",
                    "error": {"message": message},
                },
            },
        }
    )


def _parse_arguments(value):
    if isinstance(value, dict):
        return value
    if not isinstance(value, str):
        return {}
    try:
        parsed = json.loads(value)
        return parsed if isinstance(parsed, dict) else {}
    except Exception:
        return {}


def _post_sse(url: str, api_key: str, payload: dict, on_event, timeout: float = 300.0) -> dict:
    """Post a Responses streaming request and return its response.completed payload."""
    request = urllib.request.Request(
        url,
        data=json.dumps(payload, ensure_ascii=False).encode("utf-8"),
        method="POST",
        headers={
            "Authorization": "Bearer " + api_key,
            "Content-Type": "application/json",
            "Accept": "text/event-stream",
            "User-Agent": "TapAcross-API-Planner/1.0",
        },
    )
    completed = None
    try:
        with urllib.request.urlopen(request, timeout=timeout) as response:
            for raw in response:
                line = raw.decode("utf-8", "replace").strip()
                if not line.startswith("data:"):
                    continue
                data = line[5:].strip()
                if not data or data == "[DONE]":
                    continue
                try:
                    event = json.loads(data)
                except json.JSONDecodeError:
                    continue
                kind = event.get("type")
                if kind == "response.completed":
                    completed = event.get("response") or event
                if kind == "response.failed":
                    error = event.get("response", {}).get("error") or event
                    raise ApiError(str(error))
                if kind == "error":
                    raise ApiError(str(event.get("message") or event))
                on_event(event)
        if completed is None:
            raise ApiError("Responses stream ended before response.completed")
        return completed
    except urllib.error.HTTPError as exc:
        raw = exc.read().decode("utf-8", "replace")
        try:
            err = json.loads(raw).get("error")
        except Exception:
            err = None
        message = (err.get("message") if isinstance(err, dict) else str(err or raw[:800]))
        raise ApiError(f"HTTP {exc.code}: {message}")
    except urllib.error.URLError as exc:
        raise ApiError(f"Network error: {exc.reason}")
    except TimeoutError:
        raise ApiError("API request timed out")


def _run_responses(turn: Turn, provider: dict) -> None:
    thread = turn.thread
    effective = provider.get("reasoning_effort") or turn.effort or "low"
    current = thread.get("prev_response_id")
    pending_input = turn.text
    for _ in range(16):
        if turn.stop.is_set():
            raise Cancelled()
        body = {
            "model": provider["model"],
            "instructions": thread["instructions"],
            "input": pending_input,
            "tools": thread["response_tools"],
            "tool_choice": "auto",
            "store": True,
            "stream": True,
            "reasoning": {"effort": effective},
        }
        if current:
            body["previous_response_id"] = current
        streamed_any = False

        def on_event(event: dict) -> None:
            nonlocal streamed_any
            if event.get("type") == "response.output_text.delta":
                delta = event.get("delta")
                if delta:
                    streamed_any = True
                    emit(
                        {
                            "method": "item/agentMessage/delta",
                            "params": {
                                "threadId": thread["id"],
                                "turnId": turn.id,
                                "delta": delta,
                            },
                        }
                    )

        response = _post_sse(
            provider["base_url"].rstrip("/") + "/responses",
            provider["api_key"],
            body,
            on_event,
        )
        if response.get("error"):
            raise ApiError(str(response["error"]))
        status = response.get("status")
        if status not in (None, "completed"):
            if status == "incomplete":
                reason = (response.get("incomplete_details") or {}).get("reason")
                raise ApiError(f"Response incomplete: {reason or 'unknown reason'}")
            raise ApiError(f"Response status: {status}")
        current = response.get("id") or current
        calls = [
            item
            for item in (response.get("output") or [])
            if isinstance(item, dict) and item.get("type") == "function_call"
        ]
        if not calls:
            text = _response_text(response)
            thread["prev_response_id"] = current
            _finish(turn, text, streamed=streamed_any)
            return
        outputs = []
        for call in calls:
            if turn.stop.is_set():
                raise Cancelled()
            name = call.get("name") or ""
            args = _parse_arguments(call.get("arguments"))
            result = _call_tool(turn, call.get("call_id") or "", name, args)
            if turn.stop.is_set():
                raise Cancelled()
            outputs.append(
                {
                    "type": "function_call_output",
                    "call_id": call.get("call_id"),
                    "output": _result_text(result),
                }
            )
        pending_input = outputs
    raise ApiError("Too many tool rounds in one turn")


def _run_chat(turn: Turn, provider: dict) -> None:
    thread = turn.thread
    if thread.get("messages") is None:
        thread["messages"] = [
            {"role": "system", "content": thread["instructions"]}
        ]
    messages = list(thread["messages"])
    messages.append({"role": "user", "content": turn.text})
    for _ in range(16):
        if turn.stop.is_set():
            raise Cancelled()
        body = {
            "model": provider["model"],
            "messages": messages,
            "tools": thread["chat_tools"],
            "tool_choice": "auto",
            "stream": False,
        }
        if provider.get("reasoning_effort"):
            body["reasoning_effort"] = provider["reasoning_effort"]
        response = _post_json(
            provider["base_url"].rstrip("/") + "/chat/completions",
            provider["api_key"],
            body,
        )
        if response.get("error"):
            raise ApiError(str(response["error"]))
        choices = response.get("choices") or []
        if not choices:
            raise ApiError("API returned no choices")
        message = choices[0].get("message") or {}
        tool_calls = message.get("tool_calls") or []
        assistant = {
            "role": "assistant",
            "content": message.get("content") or "",
        }
        if tool_calls:
            assistant["tool_calls"] = tool_calls
        messages.append(assistant)
        if not tool_calls:
            thread["messages"] = messages
            _finish(turn, message.get("content") or "")
            return
        for call in tool_calls:
            if turn.stop.is_set():
                raise Cancelled()
            function = call.get("function") or {}
            name = function.get("name") or ""
            args = _parse_arguments(function.get("arguments"))
            result = _call_tool(turn, call.get("id") or "", name, args)
            if turn.stop.is_set():
                raise Cancelled()
            messages.append(
                {
                    "role": "tool",
                    "tool_call_id": call.get("id") or "",
                    "content": _result_text(result),
                }
            )
    raise ApiError("Too many tool rounds in one turn")


def _worker(turn: Turn) -> None:
    thread = turn.thread
    provider = thread["provider"]
    try:
        kind = provider.get("kind")
        if kind == "responses":
            _run_responses(turn, provider)
        elif kind == "chat_completions":
            _run_chat(turn, provider)
        else:
            raise ApiError(f"Unsupported provider kind: {kind}")
    except Cancelled:
        return
    except ApiError as exc:
        _fail(turn, str(exc))
    except Exception as exc:  # keep a protocol response for unexpected errors
        _fail(turn, f"{type(exc).__name__}: {exc}")


MAC_OCR_GUIDANCE = """
On macOS, computer.read can return controls_empty together with ocr entries
[text, x, y]. The ocr entries are evidence from the actual front window;
use them instead of saying you have no permission or no contact list.

WeChat has no Accessibility controls. Follow this exact loop for a named
WeChat chat:
1. computer.read (app = the observed WeChat bundle) -> take the fresh ocr.
2. clickPoint the OCR line for the search field (usually "Search" / "搜索").
3. typeText the contact name, then pressKey return.
4. computer.read again. If the OCR shows the matching result row, clickPoint
   that row's [x,y]. A result page may show multiple categories; prefer the
   matching text row, not a category tab.
5. Read the OCR returned after the click to verify the chat header.
Do not press unsupported key names. Supported pressKey names are: return,
escape, tab, space, down, up, left, right, backspace.
After any coordinate click or typing, use the ocr attached to that result;
do not repeat the same read blindly. Do not send any message.
"""


def _handle(method: str, request_id, params: dict) -> None:
    if method == "initialize":
        emit({"id": request_id, "result": {"userAgent": "tap-planner-bridge/1.0"}})
        return
    if method == "initialized":
        return
    if method == "thread/start":
        config, active, provider = load_config()
        thread_id = "thr_" + uuid.uuid4().hex[:16]
        dynamic_tools = params.get("dynamicTools") or []
        thread = {
            "id": thread_id,
            "instructions": (params.get("baseInstructions") or "") + "\n\n" + MAC_OCR_GUIDANCE,
            "dynamic_tools": dynamic_tools,
            "response_tools": _responses_tools(dynamic_tools),
            "chat_tools": _chat_tools(dynamic_tools),
            "provider": dict(provider),
            "provider_name": active,
            "prev_response_id": None,
            "messages": None,
        }
        THREADS[thread_id] = thread
        emit(
            {
                "id": request_id,
                "result": {
                    "thread": {"id": thread_id},
                    "model": provider["model"],
                },
            }
        )
        return
    if method == "turn/start":
        thread_id = params.get("threadId")
        thread = THREADS.get(thread_id)
        if not thread:
            emit(
                {
                    "id": request_id,
                    "error": {"code": -32602, "message": "Unknown thread"},
                }
            )
            return
        pieces = []
        for item in params.get("input") or []:
            if isinstance(item, str):
                pieces.append(item)
            elif isinstance(item, dict) and item.get("text") is not None:
                pieces.append(str(item["text"]))
        turn_id = "turn_" + uuid.uuid4().hex[:16]
        turn = Turn(
            turn_id,
            thread,
            "\n".join(pieces),
            params.get("effort") or "",
        )
        TURNS[turn_id] = turn
        # The response must be written before the worker can emit a server
        # request; Chat::request rejects requests arriving before its reply.
        emit({"id": request_id, "result": {"turn": {"id": turn_id}}})
        threading.Thread(target=_worker, args=(turn,), daemon=True).start()
        return
    if method == "turn/interrupt":
        turn = TURNS.get(params.get("turnId"))
        if turn:
            turn.stop.set()
        return
    if request_id is not None:
        emit(
            {
                "id": request_id,
                "error": {"code": -32601, "message": f"Unknown method: {method}"},
            }
        )


def main() -> int:
    try:
        load_config()
    except Exception as exc:
        note(str(exc))
        return 1
    for line in sys.stdin:
        line = line.strip()
        if not line:
            continue
        try:
            message = json.loads(line)
        except Exception:
            continue
        method = message.get("method")
        if method:
            request_id = message.get("id")
            try:
                _handle(method, request_id, message.get("params") or {})
            except Exception as exc:
                note(f"{method} failed: {exc}")
                if request_id is not None:
                    emit(
                        {
                            "id": request_id,
                            "error": {"code": -32603, "message": str(exc)},
                        }
                    )
        else:
            # A response from TapAcross to an item/tool/call server request.
            request_id = message.get("id")
            if request_id is None:
                continue
            with PENDING_LOCK:
                pending = PENDING.get(request_id)
                if pending:
                    event, holder = pending
                    if "error" in message:
                        holder["error"] = message["error"]
                    else:
                        holder["result"] = message.get("result")
                    event.set()
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
