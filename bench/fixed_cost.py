#!/usr/bin/env python3
"""What rak sends with every model call: the system prompt and each tool's definition.

Runs rak once as a one-off request and once as a chat against a local fake server that records each request,
and prints the sizes. With --model it also runs one one-off request on a real Ollama model and prints the
input tokens of its first call (the real fixed cost, in that model's tokens).

  python3 bench/fixed_cost.py [--rak target/release/rak] [--model kimi-k2.6:cloud]
"""
import argparse, json, os, pathlib, subprocess, sys, tempfile, threading
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

HERE = pathlib.Path(__file__).resolve().parent
sys.path.insert(0, str(HERE / "terminal"))
import ptycheck  # noqa: E402

SEEN = []


class Fake(BaseHTTPRequestHandler):
    def log_message(self, *a):
        pass

    def do_GET(self):
        self.send_response(404)
        self.end_headers()

    def do_POST(self):
        body = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
        SEEN.append(body)
        usage = {"prompt_tokens": 10, "completion_tokens": 1}
        if body.get("stream"):
            self.send_response(200)
            self.send_header("Content-Type", "text/event-stream")
            self.end_headers()
            for chunk in ({"choices": [{"index": 0, "delta": {"role": "assistant", "content": "hi"}}]},
                          {"choices": [{"index": 0, "delta": {}, "finish_reason": "stop"}], "usage": usage}):
                self.wfile.write(b"data: " + json.dumps(chunk).encode() + b"\n\n")
            self.wfile.write(b"data: [DONE]\n\n")
        else:
            data = json.dumps({"choices": [{"index": 0, "message": {"role": "assistant", "content": "NONE"},
                                            "finish_reason": "stop"}], "usage": usage}).encode()
            self.send_response(200)
            self.send_header("Content-Type", "application/json")
            self.send_header("Content-Length", str(len(data)))
            self.end_headers()
            self.wfile.write(data)


def first_request_with_tools():
    for body in SEEN:
        if body.get("tools"):
            return body
    return None


def report(label, body):
    system = body["messages"][0]["content"] if body["messages"][0]["role"] == "system" else ""
    tools = body.get("tools", [])
    sizes = sorted(((t["function"]["name"], len(json.dumps(t))) for t in tools), key=lambda x: -x[1])
    total = len(system) + len(json.dumps(tools))
    print(f"\n{label}: system prompt {len(system)} chars · {len(tools)} tools, {len(json.dumps(tools))} chars · total {total} chars")
    for name, size in sizes:
        print(f"    {name:<16} {size}")


def show_failure(proc):
    """Say why a capture came back empty: rak's exit code and the end of its stderr."""
    if isinstance(proc, subprocess.TimeoutExpired):
        print("    rak timed out")
        err = proc.stderr
    else:
        print(f"    rak exit code {proc.returncode}")
        err = proc.stderr
    if isinstance(err, bytes):
        err = err.decode(errors="replace")
    for line in (err or "").splitlines()[-20:]:
        print("    stderr: " + line)


def run(argv, **kw):
    try:
        return subprocess.run(argv, capture_output=True, **kw)
    except subprocess.TimeoutExpired as e:
        return e


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--rak", default=str(HERE.parent / "target" / "release" / "rak"))
    ap.add_argument("--model", help="also measure the first call's input tokens on this Ollama model")
    a = ap.parse_args()
    server = ThreadingHTTPServer(("127.0.0.1", 0), Fake)
    port = server.server_address[1]
    threading.Thread(target=server.serve_forever, daemon=True).start()
    base = f"http://127.0.0.1:{port}/v1"
    try:
        with tempfile.TemporaryDirectory() as tmp:
            home, project = pathlib.Path(tmp, "home"), pathlib.Path(tmp, "project")
            home.mkdir()
            project.mkdir()
            env = {"HOME": str(home), "PATH": os.environ["PATH"], "TERM": "xterm-256color"}
            one_off_proc = run([a.rak, "-y", "-m", "test-model", "--base-url", base, "reply with: hi"],
                               cwd=project, env=env, timeout=60)
            one_off = first_request_with_tools()
            SEEN.clear()
            # A first chat asks once about a profile; answering n keeps it from asking again.
            with ptycheck.Session([a.rak, "-m", "test-model", "--base-url", base], str(project), env=env) as session:
                session.settle(most=6)
                if "Tell rak about yourself" in session.screen():
                    session.send("n\r")
                    session.settle(most=3)
                session.send("hello\r")
                session.settle(most=8)
            chat = first_request_with_tools()
            for label, body, proc in (("one-off", one_off, one_off_proc), ("chat", chat, None)):
                if body is None:
                    print(f"\n{label}: no request with tools was seen")
                    if proc is not None:
                        show_failure(proc)
                else:
                    report(label, body)
            if a.model:
                log = pathlib.Path(tmp, "log.jsonl")
                proc = run([a.rak, "-y", "--json", "--log", str(log), "--provider", "ollama", "-m", a.model,
                            "reply with: hi"], cwd=project, env=env, timeout=300)
                lines = log.read_text().splitlines() if log.exists() else []
                calls = [json.loads(line) for line in lines if '"model_call"' in line]
                if calls:
                    print(f"\none-off on {a.model}: first call {calls[0]['input_tokens']} input tokens")
                else:
                    print(f"\none-off on {a.model}: no model call was logged")
                    show_failure(proc)
    finally:
        server.shutdown()


if __name__ == "__main__":
    main()
