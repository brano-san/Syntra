#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{sync_channel, Receiver};
use std::time::Duration;
use syntra_core::command::{AgentCommand, Answers, Open, ProviderSettings, SessionSpec};
use syntra_core::event::{AgentEvent, ApprovalSubject, OperationStatus, Scope, TurnOutcome};
use syntra_core::ids::{ApprovalId, ConnectionId, NativeId, SessionId};
use syntra_core::target::{Target, TargetPath};
use syntra_providers::{Adapter, Outbox, antigravity::AntigravityAdapter};

const CLI: &str = env!("CARGO_BIN_EXE_fake-acp");

struct Workspace(PathBuf);

impl Workspace {
    fn new(name: &str) -> Self {
        let path = std::env::temp_dir().join(format!("syntra-agy-{}-{name}", std::process::id()));
        std::fs::create_dir(&path).unwrap();
        Self(path)
    }
}

impl Drop for Workspace {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir(&self.0);
    }
}

struct Pipe {
    child: Child,
    frames: Receiver<Vec<u8>>,
    id: SessionId,
    adapter: AntigravityAdapter,
    events: Vec<AgentEvent>,
    upstream: NativeId,
}

impl Drop for Pipe {
    fn drop(&mut self) {
        drop(self.child.stdin.take());
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Pipe {
    fn open(root: &Path, chat: u64, generation: u64, resume: Option<NativeId>) -> Self {
        let mut child = Command::new(CLI).args(["acp", "--process-per-session"]).current_dir(root).stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
        let stdout = child.stdout.take().unwrap();
        let (send, frames) = sync_channel(4);
        std::thread::spawn(move || {
            for frame in BufReader::with_capacity(3, stdout).split(b'\n') {
                if send.send(frame.unwrap()).is_err() {
                    break;
                }
            }
        });
        let id = SessionId(chat);
        let spec = SessionSpec { cwd: TargetPath { target: Target::Local, path: root.to_str().unwrap().into() }, settings: ProviderSettings::default(), open: resume.map_or_else(|| Open::New { wanted: NativeId::unique() }, Open::Resume) };
        let adapter = AntigravityAdapter::new(ConnectionId(generation), id, spec);
        let mut pipe = Self { child, frames, id, adapter, events: Vec::new(), upstream: NativeId::unique() };
        let mut start = Outbox::default();
        pipe.adapter.started(0, &mut start);
        pipe.write(start);
        let AgentEvent::Ready(ready) = pipe.until(|e| matches!(e, AgentEvent::Ready(_))) else { panic!() };
        pipe.upstream = ready.external_id.clone();
        assert!(pipe.adapter.supports_slash("usage") && !pipe.adapter.supports_slash("logout"));
        pipe
    }

    fn write(&mut self, out: Outbox) {
        for routed in out.events {
            assert_eq!(routed.session, self.id);
            assert_eq!(routed.scope, Scope::Foreground);
            self.events.push(routed.event);
        }
        for line in out.lines {
            assert_eq!(line.session, Some(self.id));
            let stdin = self.child.stdin.as_mut().unwrap();
            stdin.write_all(&line.bytes).unwrap();
            stdin.flush().unwrap();
            if let Some(message) = line.message {
                let mut out = Outbox::default();
                self.adapter.written(&message, &mut out);
                self.write(out);
            }
        }
    }

    fn until(&mut self, expected: impl Fn(&AgentEvent) -> bool) -> &AgentEvent {
        for _ in 0..32 {
            if let Some(index) = self.events.iter().position(&expected) {
                return &self.events[index];
            }
            let frame = self.frames.recv_timeout(Duration::from_secs(8)).expect("fixture did not answer");
            let mut out = Outbox::default();
            self.adapter.line(0, &frame, &mut out);
            self.write(out);
        }
        panic!("missing expected event")
    }

    fn command(&mut self, cmd: AgentCommand) {
        let mut out = Outbox::default();
        self.adapter.command(1, self.id, cmd, &mut out);
        self.write(out);
    }

    fn send(&mut self, text: &str) -> NativeId {
        self.events.clear();
        self.command(AgentCommand::Send { message: NativeId::unique(), text: text.into(), settings: ProviderSettings::default(), attachments: Vec::new() });
        let AgentEvent::TurnStarted { turn, .. } = self.until(|e| matches!(e, AgentEvent::TurnStarted { .. })) else { panic!() };
        turn.clone()
    }

    fn approval(&mut self) -> ApprovalId {
        let AgentEvent::ApprovalRequested(a) = self.until(|e| matches!(e, AgentEvent::ApprovalRequested(_))) else { panic!() };
        assert!(matches!(&a.subject,ApprovalSubject::Edit {changes} if changes.len()==1 && changes[0].path=="sample.txt"));
        a.id
    }

    fn answer(&mut self, id: ApprovalId, option: &str) {
        self.command(AgentCommand::ResolveApproval { id, option: option.into(), answers: Answers::default(), note: None });
    }

    fn done(&mut self, expected: &str) {
        assert!(matches!(self.until(|e| matches!(e, AgentEvent::TurnEnded { .. })), AgentEvent::TurnEnded { outcome: TurnOutcome::Completed, .. }));
        assert_eq!(self.events.iter().filter_map(|e| if let AgentEvent::TextDelta { text, .. } = e { Some(text.as_ref()) } else { None }).collect::<String>(), expected);
        assert_eq!(self.events.iter().filter(|e| matches!(e, AgentEvent::TurnStarted { .. })).count(), 1);
        assert_eq!(self.events.iter().filter(|e| matches!(e,AgentEvent::TurnUsage {usage,..} if usage.total==Some(12))).count(), 1);
        assert!(self.adapter.is_idle());
    }
}

#[test]
fn three_stdio_chats_keep_approvals_steering_cancellation_and_resume_isolated() {
    let root = Workspace::new("shared");
    let other = Workspace::new("other");
    let mut a = Pipe::open(&root.0, 1, 1, None);
    let mut b = Pipe::open(&root.0, 2, 2, None);
    let mut c = Pipe::open(&other.0, 3, 3, None);
    assert_ne!(a.upstream, b.upstream);
    a.send("deny edit");
    b.send("approve edit");
    let running = c.send("long");
    let deny = a.approval();
    let approve = b.approval();
    b.answer(deny, "yes");
    assert!(matches!(b.events.last(), Some(AgentEvent::CommandRejected { .. })));
    b.answer(approve, "yes");
    a.answer(deny, "no");
    a.done("Edit denied");
    b.done("Edit approved");
    assert!(a.events.iter().any(|e| matches!(e,AgentEvent::OperationFinished {result,..} if result.status==OperationStatus::Denied && result.changes.is_empty())));
    assert!(b.events.iter().any(|e| matches!(e,AgentEvent::OperationFinished {result,..} if result.status==OperationStatus::Succeeded && result.changes.len()==1)));
    c.until(|e| matches!(e, AgentEvent::OperationStarted { .. }));
    c.command(AgentCommand::Steer { turn: running.clone(), message: "extra".into(), text: "clarify".into(), attachments: vec![] });
    c.done("Steered once");
    assert!(c.events.iter().any(|e| matches!(e,AgentEvent::MessageAccepted {key} if key.as_str()=="extra")));
    let next = c.send("long");
    c.until(|e| matches!(e, AgentEvent::OperationStarted { .. }));
    c.command(AgentCommand::Interrupt { turn: running });
    assert!(matches!(c.events.last(), Some(AgentEvent::CommandRejected { .. })));
    c.command(AgentCommand::Interrupt { turn: next });
    assert!(matches!(c.until(|e| matches!(e, AgentEvent::TurnEnded { .. })), AgentEvent::TurnEnded { outcome: TurnOutcome::Interrupted, .. }));
    assert!(c.events.iter().any(|e| matches!(e,AgentEvent::OperationFinished{result,..} if result.status==OperationStatus::Cancelled)));
    let exact = b.upstream.clone();
    drop(b);
    let mut restored = Pipe::open(&root.0, 2, 4, Some(exact.clone()));
    assert_eq!(restored.upstream, exact);
    restored.send("проверка 🪴");
    restored.done(&format!("Resumed {} проверка 🪴", exact.as_str()));
    a.send("large");
    a.done("Large result");
    assert!(a.events.iter().any(|e| matches!(e,AgentEvent::OperationFinished{result,..} if result.output.as_ref().is_some_and(|s|s.len()==512<<10))));
    assert_eq!(std::fs::read_dir(&root.0).unwrap().count(), 0);
}

#[test]
fn fixture_diagnostic_commands_match_the_public_shapes() {
    for (args, expected) in [
        (vec!["--version"], "1.6.7"),
        (vec!["--help"], "Usage: agy"),
        (vec!["acp", "--help"], "--process-per-session"),
        (vec!["login", "--help"], "--status"),
        (vec!["login", "--status"], "Signed in as test@example.invalid (Google OAuth)."),
        (vec!["usage", "--help"], "--json"),
        (vec!["models"], "gemini-fixture-low\tGemini Fixture (Low)"),
        (vec!["usage", "--json"], "remaining_fraction"),
    ] {
        let result = Command::new(CLI).args(&args).output().unwrap();
        assert!(result.status.success());
        assert!(String::from_utf8_lossy(&result.stdout).contains(expected) || String::from_utf8_lossy(&result.stderr).contains(expected));
    }
}
