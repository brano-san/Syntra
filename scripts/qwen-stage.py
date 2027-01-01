import argparse
import json
import os
import shutil
import subprocess
import tempfile
import threading
import time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path


class LocalModel(BaseHTTPRequestHandler):
    def log_message(self, *args):
        pass

    def do_POST(self):
        try:
            self.complete()
        except (BrokenPipeError, ConnectionResetError, ConnectionAbortedError):
            pass

    def do_GET(self):
        if self.path != "/v1/models":
            return self.send_error(404)
        self.send_response(200)
        self.send_header("Content-Type", "application/json")
        self.end_headers()
        self.wfile.write(b'{"data":[{"id":"local-test","object":"model"}]}')

    def complete(self):
        if self.path != "/v1/chat/completions":
            return self.send_error(404)
        if self.headers.get("Authorization") != "Bearer local-only-test":
            return self.send_error(401)
        length = int(self.headers.get("Content-Length", 0))
        if not 0 < length <= 4 << 20:
            return self.send_error(413)
        request = json.loads(self.rfile.read(length))
        if request.get("model") not in ("local-test", "local-alt") or request.get("stream") is not True:
            return self.send_error(400)
        self.server.requests.append(len(request["messages"]))
        if "stage-child-failure" in str(request["messages"][-1]) and len(request["messages"]) == 2:
            self.server.failed_children += 1
            return self.send_error(400)
        finish = "stop"
        parts = [{"content": "Local "}, {"content": "test"}]
        if getattr(self.server, "exercise_tools", False) and len(self.server.requests) > getattr(self.server, "initial_greetings", 4):
            last = request["messages"][-1]
            text = str(last.get("content", ""))
            if last["role"] == "user" and ("stage-write" in text or "stage-read" in text):
                main_file, = self.server.sandbox.glob("**/Orchard/src/main.rs")
                output = main_file.parents[1] / "proof.txt"
                if not output.resolve().is_relative_to(self.server.sandbox.resolve()):
                    return self.send_error(400)
            if last["role"] == "user" and "stage-write" in text:
                self.server.writes += 1
                args = {"file_path": str(output), "content": "permission verified"}
                call = {"index": 0, "id": f"call_write_{self.server.writes}", "type": "function",
                        "function": {"name": "write_file", "arguments": json.dumps(args)}}
                parts = [{"tool_calls": [call]}]
                finish = "tool_calls"
            elif last["role"] == "user" and "stage-read" in text:
                args = {"file_path": str(output)}
                call = {"index": 0, "id": "call_read", "type": "function",
                        "function": {"name": "read_file", "arguments": json.dumps(args)}}
                parts = [{"tool_calls": [call]}]
                finish = "tool_calls"
            elif last["role"] == "user" and "stage-question" in text:
                args = {"questions": [{"header": "Fruit", "question": "Which fruit?", "multiSelect": False,
                        "options": [{"label": "Oranges", "description": "Citrus"}, {"label": "Apples", "description": "Pome"}]}]}
                call = {"index": 0, "id": "call_question", "type": "function",
                        "function": {"name": "ask_user_question", "arguments": json.dumps(args)}}
                parts = [{"tool_calls": [call]}]
                finish = "tool_calls"
            elif last["role"] == "tool" and last.get("tool_call_id") == "call_read":
                parts = [{"content": "Read verified" if "permission verified" in text else "Read failed"}]
            elif last["role"] == "tool" and last.get("tool_call_id") == "call_question":
                parts = [{"content": "Answer verified" if "Oranges" in text else "Answer missing"}]
            elif "stage-later" in text:
                parts = [{"content": "Queue delivered"}]
            elif "stage-now" in text:
                self.server.steer_requests += 1
                self.server.steered.set()
                parts = [{"content": "Steer delivered"}]
            elif last["role"] == "user" and "stage-gate" in text:
                parts = [{"content": "Queue open"}, {"content": " and closed"}]
            elif last["role"] == "user" and "stage-live" in text:
                parts = [{"content": "Steer open"}, {"content": " and closed"}]
            elif last["role"] == "user" and "stage-stop" in text:
                self.server.stop_requests += 1
                parts = [{"content": "Partial answer"}, {"content": " continued"}]
            else:
                parts = [{"content": f"Write finished {self.server.writes}"}]
        self.send_response(200)
        self.send_header("Content-Type", "text/event-stream")
        self.end_headers()
        for delta in [{"role": "assistant"}, *parts, {}]:
            chunk = {
                "id": "chatcmpl-demo",
                "object": "chat.completion.chunk",
                "created": int(time.time()),
                "model": "local-test",
                "choices": [{"index": 0, "delta": delta, "finish_reason": None if delta else finish}],
            }
            if delta.get("content") == "Queue open":
                (self.server.sandbox / "emitted").write_text(str(time.time_ns()))
            self.wfile.write(("data: " + json.dumps(chunk) + "\n\n").encode())
            self.wfile.flush()
            if delta.get("content") == "Steer open":
                self.server.steered.wait(30)
                return
            if delta.get("content") == "Queue open":
                for _ in range(1200):
                    if (self.server.sandbox / "queued").is_file() or self.server.stopped.wait(0.025):
                        break
            if delta.get("content") == "Partial answer":
                self.server.stopped.wait(25)
                return
        self.wfile.write(b"data: [DONE]\n\n")


def main():
    parser = argparse.ArgumentParser(description="Exercise the managed Qwen Code Stage test against a loopback model.")
    parser.add_argument("--cli", type=Path, required=True, help="Global npm qwen.cmd shim or qwen executable")
    parser.add_argument("--test-binary", type=Path, required=True, help="Executable from cargo test -p syntra --test qwen --no-run")
    parser.add_argument("--node", type=Path, default=shutil.which("node"))
    parser.add_argument("--shots", type=Path)
    args = parser.parse_args()
    if not args.node or not all(path.is_file() for path in (args.node, args.cli, args.test_binary)):
        parser.error("Provide valid paths to Node.js, the Qwen Code CLI and the Stage test executable")
    env = {k: os.environ[k] for k in ("SystemRoot", "PATHEXT", "ComSpec") if k in os.environ}
    if args.shots:
        args.shots.mkdir(parents=True, exist_ok=True)
        env["SYNTRA_SHOTS"] = str(args.shots.absolute())
    with tempfile.TemporaryDirectory(prefix="qwen-stage-") as home, ThreadingHTTPServer(("127.0.0.1", 0), LocalModel) as server:
        for key in ("HOME", "USERPROFILE", "APPDATA", "LOCALAPPDATA", "TEMP", "TMP", "TMPDIR"):
            env[key] = home
        env.update(
            PATH=str(args.node.absolute().parent),
            CI="true",
            NO_COLOR="1",
            SYNTRA_TEST_NODE=str(args.node.absolute()),
            SYNTRA_TEST_QWEN_CLI=str(args.cli.absolute()),
            OPENAI_BASE_URL=f"http://127.0.0.1:{server.server_port}/v1",
        )
        command = [args.test_binary.absolute(), "--ignored", "--exact", "--nocapture", "qwen_managed_local_stream_tray_and_resume"]
        server.requests = []
        server.sandbox = Path(home)
        server.writes = 0
        server.stop_requests = server.failed_children = 0
        server.steer_requests = 0
        server.steered = threading.Event()
        server.stopped = threading.Event()
        server.exercise_tools = True
        threading.Thread(target=server.serve_forever, daemon=True).start()
        try:
            subprocess.run(command, env=env, cwd=home, timeout=180, check=True)
        finally:
            server.steered.set()
            server.stopped.set()
            server.shutdown()
        if server.requests != [2, 4, 6, 4, 6, 9, 11, 13, 15, 17, 19, 21, 23, 25, 27, 29] or (server.writes, server.steer_requests, server.stop_requests) != (2, 1, 1):
            raise SystemExit(f"Unexpected model requests {server.requests}, write calls {server.writes}, steer calls {server.steer_requests}, stop calls {server.stop_requests}")
        print(f"Verified resume, migration, branch, deny, allow, read, question, queue, steer and stop with message counts {server.requests}")


if __name__ == "__main__":
    main()
