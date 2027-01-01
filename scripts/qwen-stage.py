import argparse
import base64
import json
import os
import runpy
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
        if getattr(self.server, "exercise_history", False):
            parts = [{"content": f"Archive reply {len(self.server.requests)}"}]
        elif getattr(self.server, "exercise_tools", False) and len(self.server.requests) > getattr(self.server, "initial_greetings", 4):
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
            if not delta and getattr(self.server, "measure_usage", False):
                chunk["usage"] = {"prompt_tokens": 13000, "completion_tokens": 13, "total_tokens": 13013,
                                  "prompt_tokens_details": {"cached_tokens": 30}}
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
    parser.add_argument("--history", action="store_true", help="Run the qwen_import Stage binary against a private Qwen Code history")
    parser.add_argument("--rewind", action="store_true", help="Use the before-turn draft flow instead of the after-turn branch")
    parser.add_argument("--legacy", action="store_true", help="Verify Syntra migration from an actual isolated ACP session")
    parser.add_argument("--media", action="store_true", help="Verify desktop attachments against the multimodal loopback model")
    args = parser.parse_args()
    if sum((args.rewind, args.history, args.legacy, args.media)) > 1:
        parser.error("Choose one scenario")
    if not args.node or not all(path.is_file() for path in (args.node, args.cli, args.test_binary)):
        parser.error("Provide valid paths to Node.js, the Qwen Code CLI and the Stage test executable")
    env = {k: os.environ[k] for k in ("SystemRoot", "PATHEXT", "ComSpec") if k in os.environ}
    if args.shots:
        args.shots.mkdir(parents=True, exist_ok=True)
        env["SYNTRA_SHOTS"] = str(args.shots.absolute())
    media = runpy.run_path(str(Path(__file__).with_name("qwen-interactions.py"))) if args.media else {}
    with tempfile.TemporaryDirectory(prefix="qwen-stage-") as home, ThreadingHTTPServer(("127.0.0.1", 0), media.get("InteractionModel", LocalModel)) as server:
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
        test = "qwen_http_history_preserves_source_and_live_chat" if args.history else "qwen_managed_local_stream_tray_and_resume"
        if args.rewind:
            env["SYNTRA_TEST_QWEN_REWIND"] = "1"
        if args.legacy:
            env["SYNTRA_TEST_QWEN_LEGACY"] = "1"
        if args.media:
            env["SYNTRA_TEST_QWEN_MEDIA"] = "1"
            for name, encoded in [("sample.png", media["PNG"]), ("clip.wav", media["audio_block"]()["data"]),
                                  ("sample.mp4", media["VIDEO"]), ("test.pdf", media["PDF"])]:
                (Path(home) / name).write_bytes(base64.b64decode(encoded))
        command = [args.test_binary.absolute(), "--ignored", "--exact", "--nocapture", test]
        server.requests = []
        server.sandbox = Path(home)
        server.writes = 0
        server.stop_requests = server.failed_children = 0
        server.steer_requests = 0
        server.steered = threading.Event()
        server.stopped = threading.Event()
        server.exercise_history = args.history
        server.measure_usage = not args.history
        server.exercise_tools = not args.history
        threading.Thread(target=server.serve_forever, daemon=True).start()
        try:
            if args.legacy:
                check_legacy(command, env, Path(home), args)
            else:
                subprocess.run(command, env=env, cwd=home, timeout=180, check=True)
        finally:
            server.steered.set()
            server.stopped.set()
            server.shutdown()
        if args.media:
            if not (server.media_ok and server.audio_ok and server.video_ok and server.pdf_ok and len(server.requests) == 6):
                raise SystemExit("Media was lost, changed or repeated")
            if server.reply != {"toolUseId": "call_4", "answers": media["ANSWERS"]}:
                raise SystemExit("Incorrect asynchronous response")
            print("Verified Syntra attachment picker, Unicode path, multiline input, PNG, WAV, PDF, MP4 and asynchronous form")
            return
        if args.legacy:
            if server.requests != [2, 2, 4, 6]:
                raise SystemExit(f"Unexpected requests during legacy migration {server.requests}")
            print("Verified Syntra attachment to an official ACP session, promotion and second native resume")
            return
        if args.history:
            if server.requests != [*range(2, 103, 2), 2, 4]:
                raise SystemExit(f"Unexpected model requests during history test {server.requests}")
            print(f"Verified read-only import between two live prompts with message counts {server.requests}")
            return
        if server.requests != [2, 4, 6, 4, 6, 9, 11, 13, 15, 17, 19, 21, 23, 25, 27, 29] or (server.writes, server.steer_requests, server.stop_requests) != (2, 1, 1):
            raise SystemExit(f"Unexpected model requests {server.requests}, write calls {server.writes}, steer calls {server.steer_requests}, stop calls {server.stop_requests}")
        print(f"Verified resume, migration, branch, deny, allow, read, question, queue, steer and stop with message counts {server.requests}")


def check_legacy(command, env, root, args):
    entry = args.cli.resolve().parent / "node_modules/@qwen-code/qwen-code/cli-entry.js"
    create = runpy.run_path(str(Path(__file__).with_name("qwen-recovery.py")))["legacy_session"]
    with subprocess.Popen(command, env=env, cwd=root) as test:
        try:
            deadline = time.monotonic() + 90
            while not (root / "prepare-acp").is_file():
                if time.monotonic() >= deadline or test.poll() is not None:
                    raise RuntimeError("Stage failed to prepare the legacy profile")
                time.sleep(0.05)
            folder, = root.glob("syntra-stage-*/Orchard")
            if not folder.resolve().is_relative_to(root.resolve()) or not entry.is_file():
                raise RuntimeError("Expected private Stage project and npm installation")
            profile = folder.parent / ".qwen"
            isolated = dict(env, QWEN_HOME=str(profile), QWEN_RUNTIME_DIR=str(profile), QWEN_CODE_NO_RELAUNCH="true",
                            USERPROFILE=str(folder.parent), HOME=str(folder.parent), OPENAI_MODEL="local-test", OPENAI_API_KEY="local-only-test")
            session, _ = create(args.node.absolute(), entry, folder, isolated, "Reply with a short local greeting.")
            temporary = root / "legacy.tmp"
            temporary.write_text(session, encoding="utf-8")
            temporary.rename(root / "legacy.id")
            if test.wait(timeout=120):
                raise RuntimeError("Legacy Stage test failed")
        finally:
            if test.poll() is None:
                test.kill()


if __name__ == "__main__":
    main()
