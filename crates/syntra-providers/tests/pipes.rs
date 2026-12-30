#![allow(clippy::unwrap_used, clippy::panic)]

use syntra_core::command::{AgentCommand, Answers, Open, PermissionMode, ProviderSettings, SessionSpec};
use syntra_core::event::{AgentEvent, ApprovalChoice, ApprovalSubject, TurnOutcome};
use syntra_core::ids::{ConnectionId, SessionId};
use syntra_core::target::{Target, TargetPath};
use syntra_providers::{Adapter, Outbox, claude::ClaudeAdapter, codex::CodexAdapter};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::sync_channel;
use std::time::Duration;

struct Process(Child);

impl Drop for Process {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn profile_folder(target: &Path, test: &Path) -> Option<PathBuf> {
    let inside = test.strip_prefix(target).ok()?;
    let parts: Vec<_> = inside.iter().map(|part| part.to_str()).collect::<Option<_>>()?;
    let ([profile @ .., "deps", _] | [profile @ .., "build", _, _, "out", _]) = parts.as_slice() else { return None };
    (1..=2).contains(&profile.len()).then(|| target.join(profile.iter().collect::<PathBuf>()))
}

fn lab() -> PathBuf {
    std::env::var_os("SYNTRA_LAB").map(PathBuf::from).unwrap_or_else(|| {
        let test = std::env::current_exe().unwrap();
        let folder = Path::new(env!("CARGO_TARGET_TMPDIR")).parent().and_then(|target| profile_folder(target, &test)).unwrap_or_else(|| panic!("set SYNTRA_LAB: {} is not where Cargo built it", test.display()));
        let built = folder.join(format!("syntra-lab{}", std::env::consts::EXE_SUFFIX));
        assert!(built.is_file(), "build syntra-lab first: cargo build -p syntra-lab --bins");
        built
    })
}

#[test]
fn syntra_lab_is_taken_only_from_known_layouts_of_this_target_folder() {
    let target = Path::new("/build/project/target");
    let found = |test: &str| profile_folder(target, Path::new(test));
    for test in ["debug/deps/pipes-1", "debug/build/syntra-providers/1/out/pipes-1"] {
        assert_eq!(found(&format!("/build/project/target/{test}")), Some(target.join("debug")));
        assert_eq!(found(&format!("/build/project/target/triple/{test}")), Some(target.join("triple/debug")));
    }
    for other in ["/build/project/target/debug/pipes", "/build/project/target/deps/pipes", "/build/project/target/debug/build/pipes", "/build/project/target/a/b/c/deps/pipes", "/build/other/target/debug/deps/pipes-1", "/deps/pipes"] {
        assert_eq!(found(other), None, "{other}");
    }
}

#[test]
fn fake_cli_dialogs() {
    let exe = lab();
    let session = SessionId(1);
    for claude in [true, false] {
        let spec = SessionSpec { open: Open::New { wanted: "23fe110d-19b0-4632-98e7-91adae1bf650".into() }, settings: Default::default(), cwd: TargetPath { target: Target::Local, path: std::env::current_dir().unwrap().to_string_lossy().into_owned().into() } };
        let mut a: Box<dyn Adapter> = if claude { Box::new(ClaudeAdapter::new(ConnectionId(1), session, spec.clone())) } else { Box::new(CodexAdapter::new(ConnectionId(2), Target::Local)) };
        let mut o = Outbox::default();
        a.attach(session, spec, &mut o);
        let plan = a.launch();
        let mut process = Process(Command::new(&exe).arg(format!("fake-{}", plan.program)).args(plan.args).stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap());
        let mut input = process.0.stdin.take().unwrap();
        let output = process.0.stdout.take().unwrap();
        let (tx, rx) = sync_channel(32);
        let reader = std::thread::spawn(move || {
            for line in BufReader::new(output).lines() {
                if tx.send(line.unwrap()).is_err() {
                    break;
                }
            }
        });
        a.started(0, &mut o);
        let mut next = 0;
        let mut approvals = 0;
        let mut boundaries = 0;
        let mut texts = 0;
        let mut full = false;
        let mut restored = false;
        let messages = ["text hello", "approve", "question", "compact"];
        for now in 1..512 {
            for line in o.lines.drain(..) {
                input.write_all(&line.bytes).unwrap();
            }
            let line = rx.recv_timeout(Duration::from_secs(5)).unwrap();
            a.line(now, line.as_bytes(), &mut o);
            for routed in std::mem::take(&mut o.events) {
                match routed.event {
                    AgentEvent::Ready(_) | AgentEvent::TurnEnded { outcome: TurnOutcome::Completed, .. } => {
                        if next == messages.len() {
                            next += 1;
                            break;
                        }
                        let settings = if next == 0 { ProviderSettings { permissions: PermissionMode::Full, fast: !claude, ..Default::default() } } else { ProviderSettings { model: Some("test-model".into()), effort: Some("high".into()), ..Default::default() } };
                        let command = if messages[next] == "compact" { AgentCommand::Compact } else { AgentCommand::Send { message: format!("m{next}").into(), text: messages[next].into(), settings, attachments: vec![] } };
                        a.command(now, session, command, &mut o);
                        next += 1;
                    }
                    AgentEvent::SettingsApplied(s) if s.permissions == PermissionMode::Full => {
                        assert_ne!(s.fast, claude);
                        if !claude {
                            assert_eq!(s.effort.as_deref(), Some("high"));
                        }
                        full = true;
                    }
                    AgentEvent::SettingsApplied(s) if full && s.permissions == PermissionMode::Ask && !s.fast => restored = true,
                    AgentEvent::ApprovalRequested(q) => {
                        approvals += 1;
                        let mut answers = Answers::default();
                        let kind = if let ApprovalSubject::Questions(list) = q.subject {
                            for question in list {
                                answers.0.insert(question.id, vec![question.choices[0].label.clone()]);
                            }
                            ApprovalChoice::Answer
                        } else {
                            ApprovalChoice::AllowOnce
                        };
                        let option = q.options.into_iter().find(|c| c.kind == kind).unwrap().id;
                        a.command(now, session, AgentCommand::ResolveApproval { id: q.id, option, answers, note: None }, &mut o);
                    }
                    AgentEvent::TextFinished { .. } => texts += 1,
                    AgentEvent::HistoryBoundary { compacted: true, .. } => boundaries += 1,
                    e @ (AgentEvent::Disconnected { .. } | AgentEvent::CommandRejected { .. } | AgentEvent::TurnEnded { .. }) => panic!("{} {e:?}", plan.program),
                    _ => {}
                }
            }
            if next > messages.len() {
                break;
            }
        }
        drop(input);
        drop(rx);
        drop(process);
        reader.join().unwrap();
        assert_eq!((next, approvals, boundaries), (5, 2, 1), "{}", plan.program);
        assert!(full && restored);
        assert!(texts >= 3);
    }
}
