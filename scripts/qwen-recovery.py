"""Windows-only opt-in compatibility checks against a disposable qwen serve."""

import argparse
import contextlib
import http.client
import json
import os
import queue
import re
import runpy
import secrets
import shutil
import subprocess
import tempfile
import threading
import time
import uuid
from http.server import ThreadingHTTPServer
from pathlib import Path


LocalModel = runpy.run_path(str(Path(__file__).with_name("qwen-stage.py")))["LocalModel"]


class Daemon:
    def __init__(self, port, token):
        self.port = port
        self.token = token

    def request(self, path, body=None, client=None, *, status=None, headers=None, method=None, discard=False):
        conn = http.client.HTTPConnection("127.0.0.1", self.port, timeout=30)
        h = {"Authorization": f"Bearer {self.token}", "Content-Type": "application/json", **(headers or {})}
        if client:
            h["X-Qwen-Client-Id"] = client
        try:
            conn.request(method or ("GET" if body is None else "POST"), path, None if body is None else json.dumps(body), h)
            response = conn.getresponse()
            if response.status not in (status or range(200, 300)):
                raise RuntimeError(f"Unexpected HTTP {response.status} for {path.split('?')[0]}")
            if discard:
                response.close()
                return None
            if path.endswith("/events"):
                assert response.getheader("Content-Type").startswith("text/event-stream")
                owner, conn = conn, None
                return owner, response
            data = response.read(12 << 20)
            return json.loads(data) if data else None
        finally:
            if conn is not None:
                conn.close()


@contextlib.contextmanager
def serve(node, cli, work, env, ring=8000):
    token = secrets.token_hex(32)
    ports = queue.Queue()
    args = [node, cli, "serve", "--port", "0", "--hostname", "127.0.0.1", "--require-auth",
            "--no-web", "--no-token-qr", "--workspace", work, "--max-total-sessions", "16",
            "--max-pending-prompts-per-session", "2", "--event-ring-size", str(ring)]
    process = subprocess.Popen(args, cwd=work, stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
                               env={**env, "QWEN_SERVER_TOKEN": token})

    def drain():
        for line in process.stdout:
            match = re.search(rb"listening on http://127\.0\.0\.1:(\d+)", line)
            if match:
                ports.put(int(match[1]))
        ports.put(None)

    reader = threading.Thread(target=drain, daemon=True)
    reader.start()
    try:
        port = ports.get(timeout=30)
        assert port
        api = Daemon(port, token)
        Daemon(port, "unauthorized-fixture").request("/health", status=[401])
        assert api.request("/health")["status"] == "ok"
        for _ in range(120):
            caps = api.request("/capabilities")
            if any(row["cwd"] == str(work) and row["trusted"] for row in caps.get("workspaces", [])):
                break
            time.sleep(0.2)
        else:
            raise TimeoutError("Workspace registration")
        assert caps["v"] == 1
        print("Verified authenticated loopback and trusted workspace", caps["qwenCodeVersion"])
        yield api
    finally:
        if process.poll() is None:
            subprocess.run([Path(env["SystemRoot"]) / "System32/taskkill.exe", "/pid", str(process.pid), "/T", "/F"],
                           check=True, capture_output=True)
        process.wait(timeout=10)
        reader.join(timeout=3)
        process.stdout.close()


class Chat:
    def __init__(self, api, work):
        self.api = api
        session = api.request("/session", {"cwd": str(work), "approvalMode": "default", "sessionScope": "thread"})
        assert session["workspaceCwd"] == str(work) and not session["attached"]
        self.path = "/session/" + session["sessionId"]
        self.client = session["clientId"]
        self.connection, self.stream = self.call("/events")
        self.cursor = None

    def call(self, route, body=None, **options):
        return self.api.request(self.path + route, body, self.client, **options)

    def send(self, text, discard=False, attachments=()):
        self.prompt = str(uuid.uuid4())
        body = {"blocking": False, "promptId": self.prompt, "prompt": [{"type": "text", "text": text}, *attachments],
                "_meta": {"qwen.daemon.followupSuggestionCount": 0, "qwen.asyncUserQuestions": True}}
        result = self.call("/prompt", body, status=[202], discard=discard)
        if not discard:
            assert result["promptId"] == self.prompt

    def until(self, kind, observe=None):
        deadline = time.monotonic() + 40
        text = ""
        while time.monotonic() < deadline:
            line = self.stream.readline(12 << 20)
            if not line:
                break
            if line.startswith(b"id:"):
                self.cursor = line[3:].strip().decode()
            if not line.startswith(b"data:"):
                continue
            frame = json.loads(line[5:])
            data = frame.get("data", {})
            if frame["type"] == "sub_session_task_changed" and data.get("sessionId") != self.path.split("/")[-1]:
                continue
            if data.get("sessionId"):
                assert self.path == "/session/" + data["sessionId"]
            if observe:
                observe(frame)
            if frame.get("promptId") != self.prompt:
                continue
            update = data.get("update", {})
            if update.get("sessionUpdate") == "agent_message_chunk":
                text += update["content"].get("text", "")
            if frame["type"] == kind:
                return data, text
            if frame["type"] in ("turn_error", "turn_complete"):
                raise RuntimeError(f"Turn ended before {kind}")
        raise TimeoutError(kind)

    def close(self):
        self.stream.close()
        self.connection.close()


def exercise(api, work, other, model):
    first = Chat(api, work)
    first.send("local greeting", discard=True)
    first.until("session_update")
    epoch = first.stream.getheader("X-Qwen-Event-Epoch")
    assert first.cursor and epoch
    first.close()
    for _ in range(100):
        state = first.call("/turns/" + first.prompt)
        if state["state"] == "completed":
            break
        time.sleep(0.1)
    assert state["resultText"] == "Local test"
    first.connection, first.stream = first.call("/events", headers={"Last-Event-ID": first.cursor, "X-Qwen-Event-Epoch": epoch})
    assert first.until("turn_complete")[1] == "Local test" and model.requests == [2]
    print("Admission body discarded, exact reply replayed once")
    assert api.request("/workspaces", {"cwd": str(other)})["cwd"] == str(other)
    second, third = Chat(api, work), Chat(api, other)
    assert len({first.path, second.path, third.path}) == 3
    guest = api.request(first.path + "/load", {"cwd": str(work), "historyPageSize": 10})["clientId"]
    assert guest != first.client
    model.exercise_tools = True
    first.send("stage-write")
    second.send("stage-question")
    write = first.until("permission_request")[0]
    question = second.until("permission_request")[0]
    context = third.call("/context")
    assert context["workspaceCwd"] == str(other) and context["modelSwitchGuard"]["workspaceCwd"] == str(other)
    desired = "local-alt(openai)"
    change = {"modelId": desired, "_meta": {"qwen.session.modelPersistDefault": False,
                                           "qwenModelSwitchGuard": context["modelSwitchGuard"]["token"]}}
    third.call("/model", change)
    assert third.call("/context")["state"]["models"]["currentModelId"] == desired
    for chat in (first, second):
        assert chat.call("/context")["state"]["models"]["currentModelId"] == "local-test(openai)"
    third.send("stage-stop")
    third.until("session_update")
    child = first.call("/sub-sessions", {"prompt": "stage-child-failure"})["sessionId"]
    for _ in range(120):
        state = first.call("/tasks?includeSubSessions=true")
        rows = [r for r in state["subSessions"] if r["sessionId"] == child]
        if len(rows) == 1 and rows[0]["status"] == "failed":
            break
        time.sleep(0.1)
    else:
        raise TimeoutError("Child failure")
    assert rows[0]["workspaceCwd"] == str(work) and model.failed_children == 1
    assert all(r["sessionId"] != child for r in second.call("/tasks?includeSubSessions=true")["subSessions"])
    assert first.call("/status")["pendingInteractionCount"] == 1
    print("Child failure reported only to its parent, pending decision retained")
    assert write["requestId"] != question["requestId"] and not (work / "proof.txt").exists()
    decision = {"outcome": {"outcome": "selected", "optionId": "proceed_once"}}
    vote = "/permission/" + write["requestId"]
    api.request(first.path + vote, decision, guest)
    resolved = first.until("permission_resolved")[0]
    assert resolved["requestId"] == write["requestId"] and resolved["voterClientId"] == guest
    first.call(vote, decision, status=[404])
    assert second.call("/status")["pendingInteractionCount"] == 1
    second.call("/permission/" + question["requestId"], {**decision, "answers": {"0": "Oranges"}})
    cancel = "/pending-prompts/" + third.prompt
    assert third.call(cancel, method="DELETE")["removed"]
    assert third.until("turn_complete")[0]["stopReason"] == "cancelled"
    assert not third.call(cancel, method="DELETE")["removed"]
    assert first.until("turn_complete")[1] == "Write finished 1"
    assert second.until("turn_complete")[1] == "Answer verified"
    assert (work / "proof.txt").read_text().strip() == "permission verified"
    assert not (other / "proof.txt").exists()
    api.request(first.path + "/detach", {}, guest)
    second.close()
    third.close()
    print("Three chats, two workspaces, isolated model switch, one external vote, stale vote refused, answer and scoped cancellation verified")
    first.send("stage-stop")
    first.until("session_update")
    assert first.call("/turns/" + first.prompt)["state"] == "running"
    first.close()
    return first.path


def overflow(api, work, model):
    model.exercise_tools = False
    before = len(model.requests)
    chat = Chat(api, work)
    chat.send("slow consumer")
    chat.until("session_update")
    epoch = chat.stream.getheader("X-Qwen-Event-Epoch")
    chat.close()
    for _ in range(120):
        state = chat.call("/turns/" + chat.prompt)
        if state["state"] == "completed":
            break
        time.sleep(0.1)
    assert state["resultText"] == "Local test"
    chat.connection, chat.stream = chat.call("/events", headers={"Last-Event-ID": chat.cursor, "X-Qwen-Event-Epoch": epoch})
    try:
        gap = False
        for _ in range(80):
            line = chat.stream.readline(12 << 20)
            if not line.startswith(b"data:"):
                continue
            frame = json.loads(line[5:])
            if frame["type"] == "state_resync_required":
                assert frame["data"]["reason"] == "ring_evicted"
                gap = True
            if frame["type"] == "replay_complete":
                break
        else:
            raise TimeoutError("Replay boundary")
        assert gap
        page = chat.call("/transcript?limit=32")
        text = "".join(e["data"]["content"]["text"] for e in page["events"]
                       if e["data"].get("sessionUpdate") == "agent_message_chunk" and e["data"].get("content", {}).get("type") == "text")
        assert text == state["resultText"] and len(model.requests) == before + 1
        print("Two-event ring overflow, replay boundary and authoritative transcript verified")
    finally:
        chat.close()


def legacy_session(node, cli, work, env, prompt):
    lines = queue.Queue(maxsize=256)
    process = subprocess.Popen([node, cli, "--acp"], cwd=work, env=env, stdin=subprocess.PIPE,
                               stdout=subprocess.PIPE, stderr=subprocess.DEVNULL)

    def collect():
        for line in process.stdout:
            if line.startswith(b"{"):
                lines.put_nowait(json.loads(line))
        lines.put_nowait(None)

    def call(number, method, params):
        request = {"jsonrpc": "2.0", "id": number, "method": method, "params": params}
        process.stdin.write(json.dumps(request).encode() + b"\n")
        process.stdin.flush()
        text = ""
        for _ in range(256):
            event = lines.get(timeout=30)
            if not event:
                raise RuntimeError(f"ACP closed before {method}")
            if event.get("id") == number and "method" not in event:
                if "result" not in event:
                    raise RuntimeError(f"ACP rejected {method}")
                return event["result"], text
            update = event.get("params", {}).get("update", {})
            if update.get("sessionUpdate") == "agent_message_chunk":
                text += update["content"].get("text", "")
        raise TimeoutError(method)

    reader = threading.Thread(target=collect, daemon=True)
    reader.start()
    try:
        call(1, "initialize", {"protocolVersion": 1, "clientCapabilities": {}})
        session = call(2, "session/new", {"cwd": str(work), "mcpServers": []})[0]["sessionId"]
        end, reply = call(3, "session/prompt", {"sessionId": session, "prompt": [{"type": "text", "text": prompt}]})
        assert end["stopReason"] == "end_turn" and reply == "Local test"
    finally:
        process.stdin.close()
        try:
            process.wait(timeout=5)
        except subprocess.TimeoutExpired:
            subprocess.run([Path(env["SystemRoot"]) / "System32/taskkill.exe", "/pid", str(process.pid), "/T", "/F"],
                           check=True, capture_output=True)
            process.wait(timeout=10)
        reader.join(timeout=3)
        process.stdout.close()
    return session, reply


def legacy_check(node, cli, work, env, model):
    before = len(model.requests)
    prompt = "Legacy migration example"
    session, reply = legacy_session(node, cli, work, env, prompt)
    with serve(node, cli, work, env) as api:
        workspace = next(w["id"] for w in api.request("/capabilities")["workspaces"] if w["cwd"] == str(work))
        transcript = api.request(f"/workspaces/{workspace}/session/{session}/transcript?limit=32")
        assert transcript["sessionId"] == session and not transcript["hasMore"] and not transcript.get("partial")
        messages = [e["data"]["content"]["text"] for e in transcript["events"]
                    if e["data"].get("sessionUpdate") in ("user_message_chunk", "agent_message_chunk")
                    and e["data"]["content"].get("text") != "" and e["data"]["_meta"]["qwenTranscript"]["segmentId"]]
        assert messages == [prompt, reply]
        path = "/session/" + session
        bound = api.request(path + "/resume", {"cwd": str(work), "approvalMode": "default"})
        assert bound["sessionId"] == session and bound["workspaceCwd"] == str(work)
        assert model.requests[before:] == [2]
        api.request(path + "/detach", {}, bound["clientId"])
        print("Official ACP session verified against scoped transcript and resumed via HTTP without re-sending")


@contextlib.contextmanager
def sandbox(handler=LocalModel, *, modalities=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--cli-entry", type=Path, required=True)
    args = parser.parse_args()
    node = shutil.which("node")
    if os.name != "nt" or not node or not args.cli_entry.is_file() or not __debug__:
        parser.error("Use normal Windows Python, Node.js and the isolated official cli-entry.js")
    with tempfile.TemporaryDirectory(prefix="qwen-recovery-") as tmp, ThreadingHTTPServer(("127.0.0.1", 0), handler) as model:
        base = Path(tmp)
        work, other, home = base / "Orchard", base / "Meadow", base / "Home"
        (work / "src").mkdir(parents=True)
        (work / "src/main.rs").write_text("fn main() {}")
        other.mkdir()
        profile = home / ".qwen"
        profile.mkdir(parents=True)
        url = f"http://127.0.0.1:{model.server_port}/v1"
        settings = {"security": {"auth": {"selectedType": "openai"}}, "telemetry": {"enabled": False},
                    "model": {"name": "local-test"}, "modelProviders": {"openai": [
                        {"id": "local-test", "name": "Local test", "baseUrl": url, "envKey": "OPENAI_API_KEY"},
                        {"id": "local-alt", "name": "Alternative", "baseUrl": url, "envKey": "OPENAI_API_KEY"}]}}
        if modalities:
            settings["modelProviders"]["openai"][0]["generationConfig"] = {"modalities": modalities}
        (profile / "settings.json").write_text(json.dumps(settings))
        env = {k: os.environ[k] for k in ("SystemRoot", "ComSpec", "PATHEXT")}
        env.update({k: str(home) for k in ("USERPROFILE", "HOME", "APPDATA", "LOCALAPPDATA", "TEMP", "TMP", "TMPDIR")})
        env.update(PATH=str(Path(node).parent), CI="true", NO_COLOR="1", QWEN_HOME=str(profile),
                   QWEN_RUNTIME_DIR=str(profile), OPENAI_BASE_URL=url, OPENAI_MODEL="local-test",
                   OPENAI_API_KEY="local-only-test", QWEN_CODE_NO_RELAUNCH="true")
        model.sandbox = base
        model.requests, model.writes = [], 0
        model.failed_children = model.stop_requests = 0
        model.initial_greetings = 1
        model.stopped = threading.Event()
        threading.Thread(target=model.serve_forever, daemon=True).start()
        try:
            yield node, args.cli_entry.resolve(), work, other, env, model
        finally:
            model.stopped.set()
            model.shutdown()


def context_and_usage(api, work, model):
    seen, compression = [], []

    def observe(frame):
        meta = frame.get("data", {}).get("update", {}).get("_meta", {})
        if "usage" in meta:
            usage = meta["usage"]
            seen.append(tuple(usage[key] for key in ("inputTokens", "outputTokens", "totalTokens", "cachedReadTokens")))
        if "contextCompression" in meta:
            compression.append(meta["contextCompression"])

    model.measure_usage = True
    model.exercise_tools = False
    with contextlib.closing(Chat(api, work)) as chat:
        for n in range(4):
            chat.send(f"Context test {n}. " + "Many items for context. " * 480)
            assert chat.until("turn_complete", observe=observe)[1] == "Local test"
        assert seen == [(13000, 13, 13013, 30)] * 4
        before = len(model.requests)
        usage = chat.call("/context-usage")["usage"]
        assert usage["totalTokens"] == 13000 and usage["contextWindowSize"] >= 13000
        commands = chat.call("/supported-commands")["availableCommands"]
        assert any(c["name"] == "compress" and c["_meta"]["source"] in ("builtin", "builtin-command") for c in commands)
        assert len(model.requests) == before
        chat.send("/compress")
        chat.until("turn_complete", observe=observe)
        assert [c["phase"] for c in compression] == ["progress", "done"]
        done = compression[-1]
        assert done["originalTokenCount"] == 13013 and 0 < done["newTokenCount"] < 13013
        assert chat.call("/context-usage")["usage"]["totalTokens"] == done["newTokenCount"]
        print("Verified per-round tokens and cache, separate context, compression and refreshed usage", done["newTokenCount"])


def main():
    with sandbox() as (node, cli, work, other, env, model):
        with serve(node, cli, work, env) as api:
            path = exercise(api, work, other, model)
        before = len(model.requests)
        with serve(node, cli, work, env, ring=2) as api:
            bound = api.request(path + "/resume", {"cwd": str(work), "approvalMode": "default"})
            assert "/session/" + bound["sessionId"] == path
            status = api.request(path + "/status", client=bound["clientId"])
            assert not status["hasActivePrompt"] and status["pendingPromptCount"] == 0
            assert len(model.requests) == before
            print("Fresh daemon restored interrupted session idle without another model request")
            overflow(api, work, model)
        legacy_check(node, cli, work, env, model)
        with serve(node, cli, work, env) as api:
            context_and_usage(api, work, model)


if __name__ == "__main__":
    main()
