"""A scripted OpenAI-style model server for the background-helpers end-to-end check.

    python3 fake_model.py PORT LOG

Listens on 127.0.0.1:PORT. Every POST to /v1/chat/completions appends one JSON line to LOG:
{"helper": bool, "last_user": str, "time": float, "answer": str}. It answers as a stream (SSE) when the request
asks for one ("stream": true), as plain JSON otherwise. Any other path gets 404.

Rules, first match wins:
0. rak's guess of the next request ("Guess what the person types next") -> "NONE" (no guess shown; logged with
   "suggest": true so the check can leave it out);
1. the system prompt contains "You are a helper:" -> wait 3 s, answer "HELPER-ANSWER: 3 dead links"
   (the log line is written when the answer is sent, so its time is when the helper ends). A helper started by a
   request with "slow" in it waits 30 s instead, so it is still working when the check quits;
   A helper whose task has "RETRY-ME" in it answers "HELPER-ANSWER: RETRY-ME" instead;
2. the last message is a tool result -> "STARTED-OK"; but after a delivery with "RETRY-ME" in it (rule 3),
   "REPORTED-AFTER-REFUSAL", logged with "refused": whether the tool result is rak's refusal to start background
   work during a delivery;
3. the last user message contains "Background helper N" (a delivery; not the running note "Background helpers
   still running") -> "REPORTED-OK"; if it has "RETRY-ME" in it, one call to delegate, background, instead (the
   model tries to start the work again; rak must refuse);
4. the last user message contains "in the background" -> one call to delegate, background (its task has
   "RETRY-ME" in it when the message says "retry");
5. otherwise -> "PLAIN-ANSWER".
"""
import json, re, sys, threading, time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

PORT, LOG = int(sys.argv[1]), sys.argv[2]
LOCK = threading.Lock()
SLOW = {"next": False}  # the next helper started is a slow one
DELEGATE_ARGS = json.dumps({"task": "check every link in docs/", "background": True})
RETRY_ARGS = json.dumps({"task": "find RETRY-ME", "background": True})
AGAIN_ARGS = json.dumps({"task": "check every link in docs/ again", "background": True})
REFUSAL = ("This request only reports what background helpers found, so no new background work starts now. "
           "Tell the person what came back; they can ask for more.")


def text_of(content):
    if isinstance(content, str):
        return content
    if isinstance(content, list):
        return "".join(p.get("text", "") for p in content if isinstance(p, dict))
    return ""


def log(entry):
    with LOCK, open(LOG, "a") as f:
        f.write(json.dumps(entry) + "\n")


class Handler(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def log_message(self, *args):
        pass

    def _reply(self, code, kind, body):
        data = body.encode()
        self.send_response(code)
        self.send_header("Content-Type", kind)
        self.send_header("Content-Length", str(len(data)))
        self.send_header("Connection", "close")
        self.end_headers()
        self.wfile.write(data)
        self.close_connection = True

    def do_GET(self):
        self._reply(404, "text/plain", "")

    def do_POST(self):
        body = self.rfile.read(int(self.headers.get("Content-Length") or 0))
        if not self.path.endswith("/chat/completions"):
            return self._reply(404, "text/plain", "")
        request = json.loads(body or b"{}")
        messages = request.get("messages", [])
        system = "".join(text_of(m.get("content")) for m in messages if m.get("role") == "system")
        users = [text_of(m.get("content")) for m in messages if m.get("role") == "user"]
        last_user = users[-1] if users else ""
        helper = "You are a helper:" in system
        suggest = "Guess what the person types next" in last_user
        tool, refused = None, None
        delivery = bool(re.search(r"Background helper \d", last_user))
        if suggest:
            answer = "NONE"
        elif helper:
            with LOCK:
                slow, SLOW["next"] = SLOW["next"], False
            time.sleep(30 if slow else 3)
            answer = "HELPER-ANSWER: RETRY-ME" if "RETRY-ME" in last_user else "HELPER-ANSWER: 3 dead links"
        elif messages and messages[-1].get("role") == "tool":
            if delivery and "RETRY-ME" in last_user:
                refused = REFUSAL in text_of(messages[-1].get("content"))
                answer = "REPORTED-AFTER-REFUSAL"
            else:
                answer = "STARTED-OK"
        elif delivery and "RETRY-ME" in last_user:
            answer, tool = "", {"id": "c2", "type": "function", "function": {"name": "delegate", "arguments": AGAIN_ARGS}}
        elif delivery:
            answer = "REPORTED-OK"
        elif "in the background" in last_user:
            with LOCK:
                SLOW["next"] = "slow" in last_user
            args = RETRY_ARGS if "retry" in last_user else DELEGATE_ARGS
            answer, tool = "", {"id": "c1", "type": "function", "function": {"name": "delegate", "arguments": args}}
        else:
            answer = "PLAIN-ANSWER"
        log({"helper": helper, "suggest": suggest, "last_user": last_user, "time": time.time(), "answer": answer or "delegate",
             "stream": bool(request.get("stream")), "refused": refused})
        if request.get("stream"):
            if tool:
                delta = {"tool_calls": [dict(tool, index=0)]}
                finish = "tool_calls"
            else:
                delta = {"content": answer}
                finish = "stop"
            chunks = [
                {"choices": [{"index": 0, "delta": delta, "finish_reason": None}]},
                {"choices": [{"index": 0, "delta": {}, "finish_reason": finish}]},
            ]
            sse = "".join(f"data: {json.dumps(c)}\n\n" for c in chunks) + "data: [DONE]\n\n"
            self._reply(200, "text/event-stream", sse)
        else:
            message = {"role": "assistant", "content": answer or None}
            if tool:
                message["tool_calls"] = [tool]
            reply = {"choices": [{"index": 0, "message": message, "finish_reason": "tool_calls" if tool else "stop"}],
                     "usage": {"prompt_tokens": 1, "completion_tokens": 1}}
            self._reply(200, "application/json", json.dumps(reply))


if __name__ == "__main__":
    ThreadingHTTPServer(("127.0.0.1", PORT), Handler).serve_forever()
