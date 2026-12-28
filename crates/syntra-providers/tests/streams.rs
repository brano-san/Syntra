#![allow(clippy::unwrap_used)]
use syntra_core::command::{AgentCommand, Open, RejectReason, SessionSpec};
use syntra_core::event::{AgentEvent, Scope, SessionEvent, TurnOutcome};
use syntra_core::ids::{ConnectionId, SessionId};
use syntra_core::session::SessionState;
use syntra_core::target::{Target, TargetPath};
use syntra_core::transcript::Body;
use syntra_providers::{Adapter, Outbox, claude::ClaudeAdapter, codex::CodexAdapter};
use serde_json::{Value, json};

const SESSION: SessionId = SessionId(1);
const LINK: ConnectionId = ConnectionId(12);

#[derive(Clone, Copy)]
enum Recording {
    Claude,
    Codex,
}

struct Chat {
    kind: Recording,
    adapter: Box<dyn Adapter>,
    state: SessionState,
    warnings: usize,
}

impl Chat {
    fn new(kind: Recording) -> Self {
        let spec = SessionSpec { cwd: TargetPath { target: Target::Local, path: "/project".into() }, settings: Default::default(), open: Open::New { wanted: "test".into() } };
        let mut adapter: Box<dyn Adapter> = match kind {
            Recording::Claude => Box::new(ClaudeAdapter::new(LINK, SESSION, spec.clone())),
            Recording::Codex => Box::new(CodexAdapter::new(LINK, Target::Local)),
        };
        let mut state = SessionState::new(SESSION, Default::default());
        state.connecting(LINK);
        let mut out = Outbox::default();
        adapter.attach(SESSION, spec, &mut out);
        adapter.started(0, &mut out);
        let mut chat = Self { kind, adapter, state, warnings: 0 };
        match kind {
            Recording::Claude => chat.line(br#"{"type":"control_response","response":{"request_id":"init","subtype":"success","response":{}}}"#),
            Recording::Codex => {
                chat.line(br#"{"id":1,"result":{}}"#);
                chat.line(br#"{"id":5,"result":{"thread":{"id":"main"}}}"#);
            }
        }
        assert!(chat.state.status().ready.is_some());
        chat
    }

    fn line(&mut self, line: &[u8]) {
        let mut out = Outbox::default();
        self.adapter.line(10, line, &mut out);
        for r in out.events {
            assert_eq!((r.session, &r.scope), (SESSION, &Scope::Foreground));
            self.warnings += usize::from(matches!(r.event, AgentEvent::Notice { .. }));
            assert!(self.state.apply(SessionEvent { session: r.session, connection: LINK, scope: r.scope, at_ms: 10, event: r.event }));
        }
        for line in out.lines {
            assert!(line.session.is_none_or(|id| id == SESSION));
            assert!(line.only_during.is_none_or(|turn| self.state.during(&line.scope, &turn)));
            assert!(line.message.is_none());
        }
    }

    fn feed(&mut self, v: Value) {
        self.line(&serde_json::to_vec(&v).unwrap());
    }

    fn complete(&mut self, turn: &str, text: &str) {
        match self.kind {
            Recording::Claude => {
                self.feed(json!({"type":"assistant","message":{"id":"m","content":[{"type":"text","text":text}]}}));
                self.line(br#"{"type":"result","subtype":"success"}"#);
            }
            Recording::Codex => {
                self.feed(json!({"method":"item/completed","params":{"threadId":"main","turnId":turn,"item":{"id":"i1","type":"agentMessage","text":text}}}));
                self.feed(json!({"method":"turn/completed","params":{"threadId":"main","turn":{"id":turn,"status":"completed"}}}));
            }
        }
        assert!(self.state.status().turn.is_none());
        assert_eq!(self.state.status().last_outcome, Some(TurnOutcome::Completed));
        assert!(matches!(&self.state.transcript().live().last().unwrap().body, Body::Assistant { text: got, complete: true, .. } if got == text));
        self.state.take_batch();
    }

    fn begin(&mut self, turn: &str) {
        match self.kind {
            Recording::Claude => self.line(br#"{"type":"stream_event","api_message_id":"m","event":{"type":"message_start"}}"#),
            Recording::Codex => self.feed(json!({"method":"turn/started","params":{"threadId":"main","turn":{"id":turn,"status":"inProgress"}}})),
        }
        assert!(self.state.status().turn.is_some());
        let mut out = Outbox::default();
        self.adapter.command(11, SESSION, AgentCommand::Interrupt { turn: "old".into() }, &mut out);
        assert!(out.lines.is_empty());
        assert!(matches!(out.events[0].event, AgentEvent::CommandRejected { reason: RejectReason::StaleTurn, .. }));
    }
}

fn recorded(kind: Recording) -> Vec<Vec<u8>> {
    let source = match kind {
        Recording::Claude => include_str!("../fixtures/claude/run1.jsonl"),
        Recording::Codex => include_str!("../fixtures/codex/run1.jsonl"),
    };
    source
        .lines()
        .filter_map(|line| {
            let mut row: Value = serde_json::from_str(line).unwrap();
            match kind {
                Recording::Claude if row["m"]["event"]["delta"]["type"] == "text_delta" => {
                    let mut m = row["m"].take();
                    m["session_id"] = "test".into();
                    m["api_message_id"] = "m".into();
                    m["event"]["index"] = 0.into();
                    Some(serde_json::to_vec(&m).unwrap())
                }
                Recording::Codex if row["method"] == "item/agentMessage/delta" => Some(line.as_bytes().to_vec()),
                _ => None,
            }
        })
        .collect()
}

#[test]
fn seeded_recorded_delivery_and_recovery() {
    let rounds = std::env::var("SYNTRA_TEST_ROUNDS").map_or(16, |n| n.parse::<u32>().unwrap());
    let mut seed = 0x5ca1_4ea7u32;
    let mut next = || {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        seed as usize
    };
    for kind in [Recording::Claude, Recording::Codex] {
        let lines = recorded(kind);
        assert!(lines.len() > 10);
        for _ in 0..rounds {
            let mut chat = Chat::new(kind);
            chat.begin("t");
            let mut order: Vec<_> = (0..lines.len()).collect();
            for i in 1..order.len() {
                if next() % 3 == 0 {
                    order.swap(i - 1, i);
                }
            }
            for index in order {
                for _ in 0..next() % 3 {
                    chat.line(&lines[index]);
                }
            }
            assert!(!chat.state.transcript().is_empty());
            chat.complete("t", "snapshot");
            chat.begin("next");
            chat.complete("next", "ok");
            assert_eq!(chat.state.status().finished_turns, 2);
            assert_eq!(chat.state.transcript().len(), 2);
            assert_eq!(chat.warnings, 0);
        }
    }
}

#[test]
fn invalid_line_notice_once_then_clean_turn() {
    for kind in [Recording::Claude, Recording::Codex] {
        let mut chat = Chat::new(kind);
        let line = &recorded(kind)[0];
        for cut in [1, line.len() / 2, line.len() - 1] {
            chat.line(&line[..cut]);
        }
        for line in [
            b"\0".as_slice(),
            br#"{"type":3,"method":false}"#,
            br#"{"type":"future","method":"future","params":{"x":"NaN"}}"#,
            br#"{"message":"\ud800","method":"\ud800"}"#,
            br#"{"result_index":18446744073709551616,"id":18446744073709551616,"result":{}}"#,
            br#"{"type":"future","method":"future","message":1e999,"params":{"x":1e999}}"#,
        ] {
            chat.line(line);
        }
        let nested = format!(r#"{{"type":"future","method":"future","message":{}0{}}}"#, "[".repeat(160), "]".repeat(160));
        chat.line(nested.as_bytes());
        assert_eq!(chat.warnings, 1);
        assert!(chat.state.status().turn.is_none());
        chat.begin("t");
        chat.complete("t", "ok");
    }
}

#[test]
fn tiny_deltas_and_one_mib_snapshot() {
    for kind in [Recording::Claude, Recording::Codex] {
        let mut chat = Chat::new(kind);
        chat.begin("t");
        let delta: &[u8] = match kind {
            Recording::Claude => br#"{"type":"stream_event","api_message_id":"m","event":{"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"x"}}}"#,
            Recording::Codex => br#"{"method":"item/agentMessage/delta","params":{"threadId":"main","turnId":"t","itemId":"i1","delta":"x"}}"#,
        };
        for i in 0..4096 {
            chat.line(delta);
            if i % 64 == 63 {
                chat.state.take_batch();
            }
        }
        assert!(matches!(&chat.state.transcript().live().next().unwrap().body, Body::Assistant { text, .. } if text.len() == 4096));
        chat.complete("t", &"x".repeat(1 << 20));
        assert_eq!(chat.state.transcript().live().count(), 0);
    }
}
