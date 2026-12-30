#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
use serde::{
    de::{MapAccess, Visitor},
    Deserializer,
};
use serde_json::{json, Value, value::RawValue};
use std::{
    io::{BufRead, BufReader, Write},
    process::{Child, Command, Stdio},
    sync::{
        LazyLock,
        mpsc::{sync_channel, Receiver},
    },
    time::Duration,
    collections::HashMap,
};

const CLAUDE: &str = env!("CARGO_BIN_EXE_fake-claude");
const CODEX: &str = env!("CARGO_BIN_EXE_fake-codex");
const LAB: &str = env!("CARGO_BIN_EXE_syntra-lab");

type Signatures = HashMap<String, Vec<String>>;
static RECORDED: LazyLock<Signatures> = LazyLock::new(|| signatures(include_str!("recorded.txt")));
static SCHEMA_ONLY: LazyLock<Signatures> = LazyLock::new(|| signatures(include_str!("schema_only.txt")));

fn signatures(list: &str) -> Signatures {
    let mut groups = Signatures::new();
    for line in list.lines() {
        let mut words = line.split_ascii_whitespace();
        let name = words.by_ref().take(3).collect::<Vec<_>>().join(" ");
        groups.entry(name).or_default().push(words.collect::<Vec<_>>().join(" "));
    }
    groups
}

struct Keys<'a> {
    kind: &'a str,
    path: String,
}
impl<'de> Visitor<'de> for Keys<'_> {
    type Value = ();
    fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str("wire object")
    }
    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<(), A::Error> {
        let mut keys = vec![];
        let mut variant = "-".to_owned();
        while let Some((key, value)) = map.next_entry::<String, &RawValue>()? {
            if self.path == "result" && keys.is_empty() {
                variant = key.clone();
            }
            if self.path == "params/item" && key == "type" {
                variant = serde_json::from_str(value.get()).unwrap();
            }
            let path = if self.path == "-" { key.clone() } else { format!("{}/{}", self.path, key) };
            assert!(self.kind != "rpc" || path != "error" || value.get().starts_with('{'), "an error reply without details: {value}");
            if value.get().starts_with('{')
                && matches!(path.as_str(), "error" | "params" | "params/item" | "params/turn" | "params/thread" | "event" | "message" | "request" | "response" | "result" | "result/thread" | "result/turn" | "rate_limit_info" | "params/rateLimits")
            {
                serde_json::Deserializer::from_str(value.get()).deserialize_map(Keys { kind: self.kind, path }).unwrap();
            }
            keys.push(key);
        }
        let name = format!("{} {} {variant}", self.kind, self.path);
        let form = keys.join(" ");
        let known = || [&RECORDED, &SCHEMA_ONLY].into_iter().filter_map(|list| list.get(&name)).flatten();
        assert!(known().any(|listed| *listed == form), "{name}: {form:?} is missing from recorded.txt and schema_only.txt, which list {:?}", known().collect::<Vec<_>>());
        Ok(())
    }
}

fn check(line: &str) -> Value {
    let v: Value = serde_json::from_str(line).unwrap();
    let mut kind = v["method"].as_str().or(v["type"].as_str()).unwrap_or("rpc").to_string();
    if let Some(subtype) = v["subtype"].as_str().or(v["event"]["type"].as_str()) {
        kind.push('/');
        kind.push_str(subtype);
    }
    serde_json::Deserializer::from_str(line).deserialize_map(Keys { kind: &kind, path: "-".into() }).unwrap();
    v
}

struct Pipe {
    child: Child,
    lines: Receiver<String>,
    claude: bool,
    key: Value,
}
impl Drop for Pipe {
    fn drop(&mut self) {
        drop(self.child.stdin.take());
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
impl Pipe {
    fn open(claude: bool) -> Self {
        let mut command = Command::new(if claude { CLAUDE } else { CODEX });
        if claude {
            command.args(["-p", "--input-format", "stream-json", "--output-format", "stream-json", "--verbose", "--include-partial-messages", "--permission-prompt-tool", "stdio", "--resume", "session-1", "--model", "haiku"]);
        } else {
            command.arg("app-server");
        }
        let mut child = command.stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
        let stdout = child.stdout.take().unwrap();
        let (tx, lines) = sync_channel(4);
        std::thread::spawn(move || {
            for line in BufReader::new(stdout).lines() {
                if tx.send(line.unwrap()).is_err() {
                    break;
                }
            }
        });
        let mut pipe = Self { child, lines, claude, key: json!("session-1") };
        if claude {
            pipe.control("init", json!({"subtype":"initialize"}));
            let m = pipe.read();
            assert_eq!(m["response"]["request_id"], "init");
            assert_eq!(m["response"]["response"]["claude_code_version"], "2.1.347");
        } else {
            pipe.send(json!({"method":"initialize","params":{"clientInfo":{"name":"syntra","version":"1"}},"id":"init"}));
            assert_eq!(pipe.read()["id"], "init");
            pipe.send(json!({"method":"initialized"}));
            pipe.send(json!({"method":"thread/start","params":{"model":"test","approvalPolicy":"untrusted"},"id":2}));
            let m = pipe.until(|m| m["id"] == 2);
            pipe.key = m.last().unwrap()["result"]["thread"]["id"].clone();
            assert!(pipe.key.is_string());
            assert_eq!(pipe.read()["method"], "thread/started");
        }
        pipe
    }
    fn send(&mut self, v: Value) {
        writeln!(self.child.stdin.as_mut().unwrap(), "{v}").unwrap();
    }
    fn control(&mut self, id: &str, p: Value) {
        self.send(json!({"type":"control_request","request_id":id,"request":p}));
    }
    fn input(&mut self, text: &str) {
        self.send(if self.claude {
            json!({"type":"user","message":{"role":"user","content":text},"parent_tool_use_id":null,"session_id":""})
        } else {
            json!({"method":"turn/start","id":9,"params":{"threadId":self.key,"input":[{"type":"text","text":text,"text_elements":[]}]}})
        });
    }
    fn read(&self) -> Value {
        let line = self.lines.recv_timeout(Duration::from_secs(8)).expect("provider stalled or exited");
        let m = check(&line);
        if self.claude && m.get("session_id").is_some() {
            assert_eq!(m["session_id"], self.key);
        }
        m
    }
    fn until(&self, done: impl Fn(&Value) -> bool) -> Vec<Value> {
        let mut rows = vec![];
        for _ in 0..2000 {
            let m = self.read();
            let end = done(&m);
            rows.push(m);
            if end {
                return rows;
            }
        }
        panic!("no terminal message")
    }
    fn finish(&self) -> Vec<Value> {
        self.until(|m| m["type"] == "result" || m["method"] == "turn/completed" && m["params"]["threadId"] == self.key)
    }
    fn run(&mut self, text: &str) -> Vec<Value> {
        self.input(text);
        let rows = self.finish();
        assert!(rows.iter().any(|m| m["subtype"] == "init" || m["method"] == "turn/started"));
        rows
    }
    fn outcome(&self, rows: &[Value], expected: &str) {
        let end = rows.last().unwrap();
        if self.claude {
            let reason = match expected {
                "completed" => "completed",
                "interrupted" => "aborted_streaming",
                _ => "error",
            };
            assert_eq!(end["terminal_reason"], reason);
            assert_eq!(end["is_error"], expected != "completed");
        } else {
            assert_eq!(end["params"]["turn"]["status"], expected);
        }
    }
}

fn pos(rows: &[Value], path: &str, value: &str) -> usize {
    rows.iter().position(|m| m.pointer(path).is_some_and(|s| s == value)).unwrap_or_else(|| panic!("missing {path}={value}"))
}
fn text(m: &Value) -> Option<&str> {
    if m["type"] == "assistant" {
        m["message"]["content"][0]["text"].as_str()
    } else if m["method"] == "item/completed" {
        m["params"]["item"]["text"].as_str()
    } else {
        None
    }
}

#[test]
fn forms_outside_the_recording_must_be_listed() {
    assert!(std::panic::catch_unwind(|| check(r#"{"method":"test/unknown","params":{},"emittedAtMs":1}"#)).is_err());
    let end = r#"{"method":"turn/completed","params":{},"emittedAtMs":1}"#;
    assert!(!RECORDED.contains_key("turn/completed - -") && SCHEMA_ONLY.contains_key("turn/completed - -"));
    assert!(std::panic::catch_unwind(|| check(end)).is_err());
    check(&end.replace("{}", r#"{"threadId":"t","turn":{"id":"1","clientTurnId":null,"rootTurnId":null,"items":[],"itemsView":"full","status":"completed","error":null,"startedAt":1,"completedAt":2,"durationMs":1}}"#));
    let both: Vec<_> = SCHEMA_ONLY.iter().flat_map(|(name, forms)| forms.iter().map(move |form| (name, form))).filter(|(name, form)| RECORDED.get(*name).is_some_and(|recorded| recorded.contains(form))).collect();
    assert!(both.is_empty(), "recorded now, remove from schema_only.txt: {both:?}");
}

#[test]
fn malformed_replies_do_not_pass_as_errors_replays_or_resumed_threads() {
    check(r#"{"id":1,"error":{"code":-32600,"message":"wrong turn"}}"#);
    for line in [
        r#"{"id":1,"error":null}"#,
        r#"{"id":1,"error":{}}"#,
        r#"{"id":1,"result":{},"error":{"code":1,"message":"both"}}"#,
        r#"{"method":"test/unknown","error":null}"#,
        r#"{"type":"user","isReplay":true}"#,
        r#"{"type":"test_unknown","isReplay":true}"#,
        r#"{"id":4,"result":{"thread":{},"turnsBackwardsCursor":null}}"#,
        r#"{"id":4,"result":{"thread":{}}}"#,
    ] {
        assert!(std::panic::catch_unwind(|| check(line)).is_err(), "{line}");
    }
}

#[test]
fn executable_paths_and_subcommands() {
    for (path, name, ver) in [(CLAUDE, "fake-claude", "2.1.347"), (CODEX, "fake-codex", "0.177.4")] {
        for command in [Command::new(path).arg("--version"), Command::new(LAB).args([name, "--version"])] {
            let result = command.output().unwrap();
            assert!(result.status.success());
            assert!(String::from_utf8(result.stdout).unwrap().contains(ver));
        }
    }
}

#[test]
fn text_tools_edits_plans_images_boundaries_errors_and_late_results() {
    for claude in [true, false] {
        let mut p = Pipe::open(claude);
        let rows = p.run("text Hello, мир! ✨ continued stream");
        let deltas: String = rows.iter().filter_map(|m| if claude { m["event"]["delta"]["text"].as_str() } else { m["params"]["delta"].as_str() }).collect();
        assert_eq!(deltas, "Hello, мир! ✨ continued stream");
        assert_eq!(rows.iter().find_map(text), Some(deltas.as_str()));
        if claude {
            let sequence = rows.iter().map(|m| m["event"]["type"].as_str().or(m["subtype"].as_str()).or(m["type"].as_str()).unwrap()).collect::<Vec<_>>();
            assert_eq!(sequence, ["init", "status", "message_start", "content_block_start", "content_block_delta", "content_block_delta", "assistant", "content_block_stop", "message_delta", "message_stop", "success"]);
        } else {
            assert!(pos(&rows, "/params/item/type", "userMessage") < pos(&rows, "/method", "item/agentMessage/delta"));
        }
        p.outcome(&rows, "completed");
        let tools = p.run("tools 3");
        let completed = tools.iter().filter(|m| if claude { m["message"]["content"][0]["type"] == "tool_result" } else { m["method"] == "item/completed" && m["params"]["item"]["type"] == "commandExecution" }).count();
        assert_eq!(completed, 3);
        let mixed = p.run("mixed");
        if claude {
            let blocks: Vec<_> = mixed.iter().filter(|v| v["event"]["type"] == "content_block_start").collect();
            for (index, kind) in ["thinking", "text", "tool_use"].iter().enumerate() {
                assert_eq!(blocks[index]["event"]["index"], index);
                assert_eq!(blocks[index]["event"]["content_block"]["type"], *kind);
                assert_eq!(blocks[index]["api_message_id"], blocks[0]["api_message_id"]);
            }
            assert_ne!(blocks[3]["api_message_id"], blocks[0]["api_message_id"]);
        }
        assert!(mixed.iter().filter_map(text).any(|s| s.contains("```rust")));
        assert!(mixed.iter().any(|m| m.get("tool_use_result").is_some() || m["params"]["item"]["type"] == "commandExecution"));
        for (op, a, b) in [("edit", "structuredPatch", "turn/diff/updated"), ("plan", "TodoWrite", "turn/plan/updated"), ("image", "image/png", "imageGeneration"), ("compact", "compact_boundary", "contextCompaction")] {
            let rows = p.run(op);
            assert!(rows.iter().any(|m| m.to_string().contains(if claude { a } else { b })));
            p.outcome(&rows, "completed");
        }
        let rows = p.run("fail");
        p.outcome(&rows, "failed");
        let rows = p.run("late");
        let op = rows
            .iter()
            .find_map(|m| {
                if claude {
                    m["message"]["content"][0]["id"].as_str()
                } else if m["params"]["item"]["type"] == "commandExecution" {
                    m["params"]["item"]["id"].as_str()
                } else {
                    None
                }
            })
            .unwrap();
        assert!(!rows.iter().any(|m| m.get("tool_use_result").is_some() || m["params"]["item"]["status"] == "completed"));
        let next = p.run("text next");
        let index = next.iter().position(|m| m["message"]["content"][0]["tool_use_id"] == op || m["params"]["item"]["id"] == op && m["method"] == "item/completed").unwrap();
        assert!(index < next.iter().position(|m| text(m) == Some("next")).unwrap());
        if !claude {
            assert_eq!(next[index]["params"]["turnId"], rows.last().unwrap()["params"]["turn"]["id"]);
        }
    }
}

#[test]
fn approvals_denials_and_answers() {
    for claude in [true, false] {
        let mut p = Pipe::open(claude);
        for (op, decision, expected) in [("approve", "accept", "approved"), ("approve", "decline", "denied"), ("question", "answer", "Русский")] {
            p.input(op);
            let rows = p.until(|m| m["type"] == "control_request" || m["method"].is_string() && m["id"].is_number());
            let request = rows.last().unwrap();
            if claude {
                assert_eq!(request["request"]["tool_name"], if op == "approve" { "Edit" } else { "AskUserQuestion" });
                assert_eq!(rows[rows.len() - 2]["event"]["type"], "content_block_stop");
                let input = if op == "approve" { request["request"]["input"].clone() } else { json!({"answers":{"Which language?":"Русский"}}) };
                p.send(json!({"type":"control_response","response":{"request_id":request["request_id"],"subtype":"success","response":{"behavior":if decision=="decline"{"deny"}else{"allow"},"updatedInput":input}}}));
            } else {
                assert_eq!(request["method"], if op == "approve" { "item/commandExecution/requestApproval" } else { "item/tool/requestUserInput" });
                assert_eq!(rows[rows.len() - 2]["method"], "thread/status/changed");
                let result = if op == "approve" { json!({"decision":decision}) } else { json!({"answers":{"language":{"answers":["Русский"]}}}) };
                p.send(json!({"id":request["id"],"result":result}));
            }
            let rows = p.finish();
            if claude {
                assert_eq!(rows[0]["event"]["type"], "message_delta");
                assert_eq!(rows[2]["message"]["content"][0]["tool_use_id"], request["request"]["tool_use_id"]);
                assert_eq!(rows[2]["message"]["content"][0]["is_error"] == true, decision == "decline");
            } else {
                assert_eq!(rows[0]["method"], "serverRequest/resolved");
                assert_eq!(rows[0]["params"]["requestId"], request["id"]);
                assert_eq!(rows.iter().any(|m| m["method"] == "item/commandExecution/outputDelta"), decision == "accept");
            }
            assert!(rows.iter().filter_map(text).any(|s| s.contains(expected)));
            p.outcome(&rows, "completed");
        }
    }
}

#[test]
fn slow_steer_and_interrupt() {
    for claude in [true, false] {
        let mut p = Pipe::open(claude);
        p.input("slow 30");
        let rows = p.until(|m| m["event"]["delta"]["type"] == "text_delta" || m["method"] == "item/agentMessage/delta");
        let turn = &rows.last().unwrap()["params"]["turnId"];
        if claude {
            p.input("change course");
        } else {
            p.send(json!({"method":"turn/interrupt","id":12,"params":{"threadId":p.key,"turnId":"wrong"}}));
            p.until(|m| m["id"] == 12 && m.get("error").is_some());
            p.send(json!({"method":"turn/settings/update","id":15,"params":{"threadId":p.key,"turnId":turn,"model":"updated"}}));
            let rows = p.until(|m| m["method"] == "thread/settings/updated");
            assert!(rows.iter().any(|m| m["result"]["status"] == "applied"));
            assert_eq!(rows.last().unwrap()["params"]["threadSettings"]["model"], "updated");
            p.send(json!({"method":"turn/steer","id":"steer","params":{"threadId":p.key,"expectedTurnId":turn,"input":[{"type":"text","text":"change course"}]}}));
        }
        p.until(|m| m.to_string().contains("Steered: change course"));
        if claude {
            p.control("stop", json!({"subtype":"interrupt"}));
        } else {
            p.send(json!({"method":"turn/interrupt","id":13,"params":{"threadId":p.key,"turnId":turn}}));
        }
        let end = p.finish();
        p.outcome(&end, "interrupted");
        if claude {
            assert!(pos(&end, "/response/request_id", "stop") < pos(&end, "/type", "assistant"));
            assert!(end.iter().any(|v| v["aborted"] == true));
            assert!(end.iter().any(|v| v["abandoned_blocks"].is_object()));
        } else {
            p.until(|v| v["id"] == 13);
        }
        let timed = p.run("slow 0.1");
        p.outcome(&timed, "completed");
    }
}

#[test]
fn quota_settings_and_resume() {
    for claude in [true, false] {
        let mut p = Pipe::open(claude);
        let rows = p.run("quota 37% 81");
        if claude {
            let windows = &rows[pos(&rows, "/type", "rate_limit_event")]["rate_limit_info"]["unifiedWindows"];
            assert_eq!(windows["five_hour"]["utilization"], 0.37);
            assert_eq!(windows["seven_day"]["utilization"], 0.81);
            p.control("usage", json!({"subtype":"get_usage"}));
            let usage = p.read();
            let limits = &usage["response"]["response"]["rate_limits"];
            assert_eq!(limits["five_hour"]["utilization"], 37);
            assert_eq!(limits["seven_day"]["utilization_precise"], 81);
            assert!(limits["five_hour"]["resets_at"].as_str().unwrap().ends_with('Z'));
            p.control("model", json!({"subtype":"set_model","model":"sonnet"}));
            assert_eq!(p.read()["response"]["response"]["model"], "sonnet");
            p.control("mode", json!({"subtype":"set_permission_mode","mode":"acceptEdits"}));
            assert_eq!(p.read()["response"]["response"]["mode"], "acceptEdits");
            let next = p.run("text ready");
            assert_eq!(next[0]["model"], "sonnet");
            assert_eq!(next[0]["permissionMode"], "acceptEdits");
            assert_eq!(next[0]["session_id"], "session-1");
        } else {
            let update = &rows[pos(&rows, "/method", "account/rateLimits/updated")]["params"]["rateLimits"];
            assert_eq!(update["primary"]["usedPercent"], 37);
            assert_eq!(update["secondary"]["usedPercent"], 81);
            p.send(json!({"method":"account/rateLimits/read","id":11}));
            let response = p.until(|v| v["id"] == 11);
            assert_eq!(&response.last().unwrap()["result"]["rateLimits"], update);
            p.send(json!({"method":"thread/settings/update","id":3,"params":{"threadId":p.key,"model":"other","approvalPolicy":"never"}}));
            let rows = p.until(|m| m["method"] == "thread/settings/updated");
            let settings = &rows.last().unwrap()["params"]["threadSettings"];
            assert_eq!(settings["model"], "other");
            assert_eq!(settings["approvalPolicy"], "never");
            p.send(json!({"method":"thread/resume","id":4,"params":{"threadId":p.key,"excludeTurns":true}}));
            let m = p.read();
            assert_eq!(m["result"]["thread"]["id"], p.key);
            assert_eq!(m["result"]["model"], "other");
            assert_eq!(m["result"]["thread"]["turns"], json!([]));
        }
    }
}

#[test]
fn codex_shared_server_keeps_threads_independent() {
    let mut p = Pipe::open(false);
    p.input("slow 30");
    let rows = p.until(|m| m["method"] == "item/agentMessage/delta");
    let turn = &rows.last().unwrap()["params"]["turnId"];
    p.send(json!({"method":"thread/start","id":7,"params":{}}));
    let rows = p.until(|m| m["id"] == 7);
    let other = &rows.last().unwrap()["result"]["thread"]["id"];
    assert_ne!(other, &p.key);
    p.send(json!({"method":"turn/start","id":8,"params":{"threadId":other,"input":[{"type":"text","text":"text independent"}]}}));
    let rows = p.until(|m| m["method"] == "turn/completed");
    assert_eq!(&rows.last().unwrap()["params"]["threadId"], other);
    p.send(json!({"method":"turn/interrupt","id":10,"params":{"threadId":p.key,"turnId":turn}}));
    p.outcome(&p.finish(), "interrupted");
}

fn workers(claude: bool) {
    let mut p = Pipe::open(claude);
    let agents = p.run("agents 2");
    let tasks = p.run("tasks 2");
    let nested = p.run("nested");
    if claude {
        assert_eq!(agents.iter().filter(|v| v["task_type"] == "local_agent").count(), 2);
        assert!(nested.iter().any(|v| v["spawn_depth"] == 2));
        let jobs: Vec<_> = tasks.iter().filter(|m| m["task_type"] == "local_bash").collect();
        assert_eq!(jobs.len(), 2);
        p.control("stop", json!({"subtype":"stop_task","task_id":jobs[0]["task_id"]}));
        let rows = p.until(|m| m["response"]["request_id"] == "stop");
        assert_eq!(rows[0]["patch"]["status"], "killed");
        assert_eq!(rows[1]["status"], "stopped");
        assert_eq!(rows[2]["tasks"].as_array().unwrap().len(), 5);
        let wake = p.finish();
        assert_eq!(wake.last().unwrap()["origin"]["runId"], jobs[0]["run_id"]);
        let agent = &agents[pos(&agents, "/subtype", "task_started")];
        p.control("stop-agent", json!({"subtype":"stop_task","task_id":agent["task_id"]}));
        p.until(|m| m["response"]["request_id"] == "stop-agent");
        p.finish();
        let mut done = vec![];
        for _ in 0..3 {
            let wake = p.finish();
            assert_eq!(wake.last().unwrap()["origin"]["kind"], "task-notification");
            done.extend(wake);
        }
        assert!(done.iter().any(|v| v["status"] == "completed" && v["task_id"] == jobs[1]["task_id"]));
        assert!(done.iter().any(|v| v["parent_tool_use_id"].is_string() && v["agent_id"].is_string()));
        assert!(done.iter().any(|v| v["tasks"] == json!([])));
    } else {
        let children: Vec<_> = agents.iter().filter(|v| v["method"] == "turn/started" && v["params"]["threadId"] != p.key).collect();
        assert_eq!(children.len(), 2);
        assert!(nested.iter().any(|v| v["method"] == "thread/started" && v["params"]["thread"]["parentThreadId"] != p.key));
        assert_eq!(tasks.iter().filter(|m| m["params"]["item"]["type"] == "commandExecution").count(), 2);
        p.send(json!({"method":"thread/backgroundTerminals/list","id":11,"params":{"threadId":p.key,"limit":1}}));
        let page = p.until(|m| m["id"] == 11);
        let result = &page.last().unwrap()["result"];
        assert_eq!(result["nextCursor"], "1");
        let pid = &result["data"][0]["processId"];
        p.send(json!({"method":"thread/backgroundTerminals/terminate","id":12,"params":{"threadId":p.key,"processId":pid}}));
        let rows = p.until(|m| m["id"] == 12);
        assert_eq!(rows.last().unwrap()["result"]["terminated"], true);
        assert!(rows.iter().any(|v| v["params"]["item"]["processId"] == *pid && v["params"]["item"]["exitCode"] == 130));
        p.finish();
        p.send(json!({"method":"thread/backgroundTerminals/list","id":13,"params":{"threadId":p.key}}));
        let rows = p.until(|m| m["id"] == 13);
        let running = rows.last().unwrap()["result"]["data"].as_array().unwrap();
        assert_eq!(running.len(), 1);
        assert_ne!(&running[0]["processId"], pid);
        let target = &children[0]["params"];
        p.send(json!({"method":"turn/interrupt","id":14,"params":{"threadId":target["threadId"],"turnId":target["turn"]["id"]}}));
        let rows = p.until(|m| m["id"] == 14);
        assert!(rows.iter().any(|v| v["params"]["item"]["kind"] == "interrupted"));
        p.finish();
        let mut completed = 0;
        let mut task = false;
        for _ in 0..3 {
            let rows = p.finish();
            completed += rows.iter().filter(|v| v["params"]["item"]["kind"] == "completed").count();
            task |= rows.iter().any(|v| v["params"]["item"]["processId"] == running[0]["processId"] && v["params"]["item"]["exitCode"] == 0);
            if completed == 3 && task {
                break;
            }
        }
        assert_eq!(completed, 3);
        assert!(task);
    }
}
#[test]
fn claude_worker_notifications() {
    workers(true)
}
#[test]
fn codex_worker_notifications() {
    workers(false)
}

#[test]
fn flood_accepts_urgent_input_between_blocks() {
    for claude in [true, false] {
        let mut p = Pipe::open(claude);
        p.input("flood 16");
        let rows = p.until(|v| v["event"]["delta"]["type"] == "text_delta" || v["method"] == "item/agentMessage/delta");
        if claude {
            p.control("stop", json!({"subtype":"interrupt"}));
        } else {
            let turn = &rows.last().unwrap()["params"]["turnId"];
            p.send(json!({"id":11,"method":"turn/interrupt","params":{"threadId":p.key,"turnId":turn}}));
        }
        p.outcome(&p.finish(), "interrupted");
    }
}

#[test]
fn flood_and_long_line_have_distinct_framing() {
    for claude in [true, false] {
        let mut p = Pipe::open(claude);
        let rows = p.run("flood 1");
        let size: usize = rows.iter().filter_map(text).filter(|s| s.starts_with('x')).map(str::len).sum();
        assert_eq!(size, 1024 * 1024);
        assert!(rows.iter().filter_map(text).all(|s| s.len() <= 65536));
        let rows = p.run("long-line 1");
        assert_eq!(rows.iter().filter_map(text).filter(|s| s.len() == 1024 * 1024).count(), 1);
    }
}

#[test]
fn crashes_and_stalled_input() {
    for claude in [true, false] {
        let mut p = Pipe::open(claude);
        p.input("crash");
        loop {
            match p.lines.recv_timeout(Duration::from_secs(5)) {
                Ok(line) => {
                    check(&line);
                }
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
                Err(e) => panic!("crash did not close stdout: {e}"),
            }
        }
        assert_eq!(p.child.wait().unwrap().code(), Some(42));
        let mut p = Pipe::open(claude);
        p.input("ignore-stdin");
        p.until(|m| text(m) == Some("ignoring stdin"));
        p.input("text forbidden");
        while let Ok(line) = p.lines.recv_timeout(Duration::from_millis(150)) {
            let m = check(&line);
            assert!(m["type"] != "result" && m["method"] != "turn/completed" && !line.contains("forbidden"));
        }
        assert!(p.child.try_wait().unwrap().is_none());
    }
}

#[test]
fn tree_includes_live_grandchild_and_clean_exit_reaps_it() {
    for claude in [true, false] {
        let mut p = Pipe::open(claude);
        let rows = p.run("child");
        let pid = rows.iter().find_map(text).unwrap().strip_prefix("child pid ").unwrap().parse::<u32>().unwrap();
        let output = Command::new(LAB).args(["procstat", &p.child.id().to_string(), "--tree"]).output().unwrap();
        assert!(output.status.success());
        let stats: Vec<Value> = String::from_utf8(output.stdout).unwrap().lines().map(|l| serde_json::from_str(l).unwrap()).collect();
        assert_eq!(stats[0]["pid"], p.child.id());
        let child = stats.iter().find(|row| row["pid"] == pid).unwrap();
        assert_eq!(child["parent_pid"], p.child.id());
        for key in ["threads", "handles", "private_bytes", "working_set_bytes", "peak_working_set_bytes"] {
            assert!(child[key].as_u64().unwrap() > 0);
        }
        assert!(child.get("gpu_bytes").is_some());
        drop(p.child.stdin.take());
        assert!(p.child.wait().unwrap().success());
        let output = Command::new(LAB).args(["procstat", &pid.to_string()]).output().unwrap();
        assert!(!output.status.success());
    }
}
