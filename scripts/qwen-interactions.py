"""Verify multimodal turns and asynchronous input against an isolated Qwen Code CLI."""

import base64
import contextlib
import io
import json
import runpy
import time
import uuid
import wave
from pathlib import Path


recovery = runpy.run_path(str(Path(__file__).with_name("qwen-recovery.py")))
Chat = recovery["Chat"]
sandbox = recovery["sandbox"]
serve = recovery["serve"]

PNG = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII="
IMAGE = {"type": "image", "mimeType": "image/png", "data": PNG}
PDF = base64.b64encode(b"%PDF-1.4\n1 0 obj\n<< /Type /Catalog >>\nendobj\ntrailer\n<< /Root 1 0 R >>\n%%EOF").decode()
VIDEO = base64.b64encode(bytes.fromhex("000000186674797069736F6D0000020069736F6D69736F32")).decode()


def audio_block():
    buffer = io.BytesIO()
    with wave.open(buffer, "wb") as stream:
        stream.setparams((1, 2, 8000, 0, "NONE", "NONE"))
        stream.writeframes(bytes(1600))
    return {"type": "audio", "mimeType": "audio/wav", "data": base64.b64encode(buffer.getvalue()).decode()}


def resource(name, mime, data):
    return {"type": "resource", "resource": {"uri": "attachment:///" + name, "mimeType": mime, "blob": data}}


QUESTIONS = [
    {"header": "Build", "question": "Which targets?", "multiSelect": True, "options": [
        {"label": "Local", "description": "On this machine"},
        {"label": "Remote", "description": "On another machine"}]},
    {"header": "Details", "question": "What label?", "multiSelect": False, "options": [
        {"label": "First", "description": "The first option"},
        {"label": "Second", "description": "The second option"}]},
]
ANSWERS = [{"questionIndex": 0, "answer": "Local, Remote"}, {"questionIndex": 1, "answer": "Other <тест>"}]


def tool(name, args, index):
    function = {"name": name, "arguments": json.dumps(args)}
    return {"tool_calls": [{"index": 0, "id": f"call_{index}", "type": "function", "function": function}]}


class InteractionModel(recovery["LocalModel"]):
    def complete(self):
        if self.path != "/v1/chat/completions" or self.headers.get("Authorization") != "Bearer local-only-test":
            return self.send_error(403)
        length = int(self.headers.get("Content-Length", 0))
        if not 0 < length <= 4 << 20 or len(self.server.requests) >= 12:
            return self.send_error(400)
        request = json.loads(self.rfile.read(length))
        if request.get("model") != "local-test" or request.get("stream") is not True:
            return self.send_error(400)
        messages = request["messages"]
        last = messages[-1]
        tools = {t["function"]["name"] for t in request.get("tools", [])}
        content = last["content"]
        blocks = content if isinstance(content, list) else [{"type": "text", "text": content}]
        text = "".join(b.get("text", "") for b in blocks)
        images = [b["image_url"]["url"] for b in blocks if b["type"] == "image_url"]
        self.server.requests.append((last["role"], [b["type"] for b in blocks]))
        if "stage-media" in text:
            self.server.media_ok = "fn main() {}" in text and "second line" in text and images == ["data:image/png;base64," + PNG]
        if "stage-audio" in text:
            self.server.audio_ok = any(b.get("input_audio", {}).get("data") == audio_block()["data"] for b in blocks)
        if "stage-docs" in text:
            self.server.pdf_ok = any(b.get("file", {}).get("file_data") == "data:application/pdf;base64," + PDF for b in blocks)
            self.server.video_ok = any(b.get("video_url", {}).get("url") == "data:video/mp4;base64," + VIDEO for b in blocks)
        if "stage-async" in text and last["role"] == "user":
            self.server.async_supported = {"ask_user_question_async", "wait_for_user_input"}.issubset(tools)
            delta = tool("ask_user_question_async", {"questions": QUESTIONS}, len(self.server.requests))
        elif last["role"] == "tool" and "Questions published." in text:
            delta = tool("wait_for_user_input", {}, len(self.server.requests))
        elif "<ask_user_reply>" in text:
            self.server.reply = json.loads(text.split("<ask_user_reply>", 1)[1].split("</ask_user_reply>", 1)[0])
            delta = {"content": "Answer verified"}
        elif "stage-stream" in text:
            delta = {"content": "Progress"}
        elif "stage-steer" in text:
            self.server.steered = images == ["data:image/png;base64," + PNG] and any(
                b.get("input_audio", {}).get("data") == audio_block()["data"] for b in blocks)
            delta = {"content": "Steer verified"}
        else:
            delta = {"content": "Media verified"}
        self.send_response(200)
        self.send_header("Content-Type", "text/event-stream")
        self.end_headers()
        finish = "tool_calls" if "tool_calls" in delta else "stop"
        for part in [{"role": "assistant"}, delta, {}]:
            chunk = {"id": "chatcmpl-demo", "object": "chat.completion.chunk", "created": int(time.time()),
                     "model": "local-test", "choices": [{"index": 0, "delta": part, "finish_reason": None if part else finish}]}
            self.wfile.write(("data: " + json.dumps(chunk) + "\n\n").encode())
            if part.get("content") == "Progress":
                self.wfile.flush()
                self.server.stopped.wait(25)
                return
        self.wfile.write(b"data: [DONE]\n\n")


def async_question(chat, model):
    before = len(model.requests)
    chat.send("stage-async " + str(before))
    question_id = None
    published = False
    for _ in range(32):
        data, _ = chat.until("session_update")
        update = data["update"]
        if update["sessionUpdate"] not in ("tool_call", "tool_call_update"):
            continue
        name = update.get("_meta", {}).get("toolName")
        if name == "ask_user_question_async" and update.get("status") == "in_progress":
            assert update["rawInput"]["questions"] == QUESTIONS
            question_id = update["toolCallId"]
        if name == "ask_user_question_async" and update.get("status") == "completed":
            published = update["toolCallId"] == question_id
        if name == "wait_for_user_input" and update.get("status") == "in_progress":
            break
    else:
        raise TimeoutError("Wait for async input")
    assert model.async_supported and published and question_id and chat.call("/status")["pendingInteractionCount"] == 0
    epoch = chat.stream.getheader("X-Qwen-Event-Epoch")
    assert chat.cursor and epoch
    chat.close()
    chat.connection, chat.stream = chat.call("/events", headers={"Last-Event-ID": chat.cursor, "X-Qwen-Event-Epoch": epoch})
    reply = {"toolUseId": question_id, "answers": ANSWERS}
    message = "<ask_user_reply>" + json.dumps(reply, ensure_ascii=False).replace("<", "\\u003c") + "</ask_user_reply>"
    mid = str(uuid.uuid4())
    receipt = chat.call("/mid-turn-message", {"messageId": mid, "message": message})
    assert receipt["accepted"] and receipt["messageId"] == mid
    injections = []

    def observe(frame):
        if frame["type"] == "mid_turn_message_injected":
            assert frame["promptId"] == chat.prompt and frame["data"]["messages"] == [message]
            injections.extend(frame["data"]["messageIds"])

    assert chat.until("turn_complete", observe=observe)[1] == "Answer verified"
    assert model.reply == reply and injections == [mid] and len(model.requests) == before + 3
    print("Verified asynchronous questions, SSE reconnect and one exact multi-select and Unicode reply")
    return question_id


def steer_media(chat, model):
    before = len(model.requests)
    chat.send("stage-stream")
    for _ in range(32):
        if chat.until("session_update")[1] == "Progress":
            break
    else:
        raise TimeoutError("Streaming text")
    first, second = str(uuid.uuid4()), str(uuid.uuid4())
    for key in (first, second):
        queued = chat.call("/mid-turn-message", {"messageId": key, "message": "Queued " + key})
        assert queued["accepted"] and queued["messageId"] == key
    order = {"messageId": second, "targetId": first, "position": "before"}
    assert chat.call("/mid-turn-messages/reorder", order)["reordered"]
    assert [row["messageId"] for row in chat.call("/mid-turn-messages")["messages"]] == [second, first]
    for key in (first, second):
        assert chat.call("/mid-turn-messages/" + key, method="DELETE")["removed"]
    assert not chat.call("/mid-turn-messages")["messages"] and len(model.requests) == before + 1
    print("Verified remote mid-turn order, removal and no model dispatch before Send now")
    mid = str(uuid.uuid4())
    audio = audio_block()
    content = [IMAGE, resource("clip.wav", audio["mimeType"], audio["data"])]
    receipt = chat.call("/mid-turn-message", {"messageId": mid, "message": "stage-steer", "content": content})
    assert receipt["accepted"] and receipt["messageId"] == mid
    assert chat.call("/mid-turn-messages/send-now", {})["requested"]
    _, text = chat.until("turn_complete")
    if "Steer verified" not in text:
        chat.prompt = mid
        _, text = chat.until("turn_complete")
    assert "Steer verified" in text and model.steered and len(model.requests) == before + 2
    print("Verified immediate follow-up carrying exact image and audio bytes")


def main():
    with sandbox(InteractionModel, modalities={"image": True, "audio": True, "pdf": True, "video": True}) as (node, cli, work, _, env, model):
        with serve(node, cli, work, env) as api, contextlib.closing(Chat(api, work)) as chat:
            capabilities = api.request("/capabilities")
            assert {"session_attachments", "session_mid_turn_send_now", "session_mid_turn_reorder", "session_async_user_questions"}.issubset(capabilities["features"])
            catalog = chat.call("/context")["state"]["models"]
            current = next(m for m in catalog["availableModels"] if m["modelId"] == catalog["currentModelId"])
            assert all(current["_meta"]["modalities"][kind] for kind in ("image", "audio", "video", "pdf"))
            source = work / "src" / "Тест файл.rs"
            source.write_text("fn main() {}")
            link = {"type": "resource_link", "uri": "file://" + source.as_posix(), "name": source.name, "mimeType": "text/plain"}
            chat.send("stage-media\nsecond line", attachments=[IMAGE, link])
            assert chat.until("turn_complete")[1] == "Media verified"
            first = async_question(chat, model)
            second = async_question(chat, model)
            assert first != second
            published = []
            replies = []
            for event in chat.call("/transcript?limit=64")["events"]:
                data = event.get("data", {})
                meta = data.get("_meta", {})
                if data.get("sessionUpdate") == "user_message_chunk" and meta.get("source") == "mid_turn_message_injected":
                    assert meta["qwenDiscreteMessage"] is True
                    text = data["content"]["text"]
                    replies.append(json.loads(text.removeprefix("<ask_user_reply>").removesuffix("</ask_user_reply>")))
                if meta.get("toolName") == "ask_user_question_async" and data.get("status") == "completed":
                    published.append(data["toolCallId"])
            assert published == [first, second]
            assert replies == [{"toolUseId": key, "answers": ANSWERS} for key in published]
            print("Verified two independent answers persisted exactly once with the corresponding tool IDs")
            chat.send("stage-audio", attachments=[audio_block()])
            assert chat.until("turn_complete")[1] == "Media verified"
            files = [resource("doc.pdf", "application/pdf", PDF), resource("sample.mp4", "video/mp4", VIDEO)]
            chat.send("stage-docs", attachments=files)
            assert chat.until("turn_complete")[1] == "Media verified"
            assert model.media_ok and model.audio_ok and model.pdf_ok and model.video_ok
            print("Verified multiline input, project file in a Unicode path, PNG, WAV, PDF and MP4 transport bytes")
            steer_media(chat, model)


if __name__ == "__main__":
    main()
