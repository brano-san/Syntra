use super::*;
use base64::{engine::general_purpose::STANDARD, Engine as _};
use serde_json::{json, Value};
use syntra_ui::dot::State;

fn open_panel(e: &mut Engine, target: Target) -> ConnectionId {
    let connection = ConnectionId::fresh();
    e.effect(Effect::OpenDot { connection, root: TargetPath { target, path: "/workspace".into() }, rows: 24, cols: 80 });
    connection
}

fn frame(e: &mut Engine, connection: ConnectionId, value: Value) {
    e.host_event(HostEvent::Line { connection, bytes: value.to_string().into_bytes() });
}

fn written(e: &mut Engine, connection: ConnectionId) {
    e.host_event(HostEvent::Written { connection, tag: None });
}

fn line(log: &Log, index: usize) -> Value {
    serde_json::from_slice(&log.lines()[index].1).unwrap()
}

#[test]
fn dot_uses_a_dedicated_process_orders_writes_and_never_touches_chats() {
    let (mut e, log) = engine();
    let main = start(&mut e, &log, A, ProviderKind::Codex);
    let dot = open_panel(&mut e, Target::Local);
    assert_ne!(dot, main);
    assert!(log.host.lock().unwrap().iter().any(|c| matches!(c,HostCommand::Spawn{connection,launch,..} if *connection == dot && launch.program == "codex" && launch.args == ["app-server"] && launch.cwd == "/workspace")));
    e.host_event(HostEvent::Spawned { connection: dot, executable: "/bin/codex".into() });
    let init = line(&log, 0);
    assert_eq!(init["method"], "initialize");
    frame(&mut e, dot, json!({"id":init["id"], "result":{}}));
    assert_eq!(log.lines().len(), 1);
    written(&mut e, dot);
    assert_eq!(line(&log, 1)["method"], "initialized");
    written(&mut e, dot);
    let spawn = line(&log, 2);
    assert_eq!(spawn["method"], "process/spawn");
    assert_eq!(spawn["params"]["command"], json!(["/bin/codex", "--enable", "tui_dots", "--no-daemon"]));
    assert_eq!(spawn["params"]["cwd"], "/workspace");
    e.effect(Effect::ResizeDot { connection: dot, rows: 40, cols: 123 });
    written(&mut e, dot);
    frame(&mut e, dot, json!({"id":spawn["id"],"result":{}}));
    assert_eq!(line(&log, 3)["params"]["size"], json!({"rows":40,"cols":123}));
    written(&mut e, dot);
    for text in ["Personal ", "Dot"] {
        frame(&mut e, dot, json!({"method":"process/outputDelta","params":{"processHandle":"syntra-dot","stream":"stdout","deltaBase64":STANDARD.encode(text)}}));
    }
    advance(&mut e, 20);
    let screen = {
        let ui = log.ui.lock().unwrap();
        let frames: Vec<_> = ui
            .iter()
            .filter_map(|u| match u {
                Update::Dot { connection, state: State::Frame(f) } if *connection == dot => Some(f.clone()),
                _ => None,
            })
            .collect();
        assert_eq!(frames.len(), 1);
        frames[0].clone()
    };
    assert!(screen.plain_text().contains("Personal Dot"));
    let input = screen.text("hello").unwrap();
    e.effect(Effect::DotInput { connection: main, input: input.clone() });
    e.effect(Effect::CloseDot { connection: main });
    assert_eq!(log.lines().len(), 4);
    e.effect(Effect::DotInput { connection: dot, input });
    assert_eq!(line(&log, 4)["params"]["deltaBase64"], STANDARD.encode("hello"));
    e.effect(Effect::CloseDot { connection: dot });
    assert_eq!(line(&log, 5)["method"], "process/kill");
    assert!(e.dot.is_none());
    assert_eq!(e.sessions.len(), 1);
    assert_eq!(e.sessions[&A].connection(), Some(main));
    assert!(log.commands.lock().unwrap().is_empty());
}

#[test]
fn dot_rejects_mismatched_target_and_never_falls_back_to_local_codex() {
    let (mut e, log) = engine();
    let target = Target::wsl("registration", "Ubuntu", "user");
    let id = open_panel(&mut e, target.clone());
    e.host_event(HostEvent::Ready { generation: e.hosts[&target].generation, facts: facts() });
    assert!(e.dot.is_none());
    assert!(log.ui.lock().unwrap().iter().any(|u| matches!(u, Update::Dot { connection, state: State::Error } if *connection == id)));
    assert!(!log.host.lock().unwrap().iter().any(|c| matches!(c, HostCommand::Spawn { .. })));
}

#[test]
fn dot_does_not_retry_after_timeout_or_unsupported_rpc() {
    for timeout in [true, false] {
        let (mut e, log) = engine();
        let id = open_panel(&mut e, Target::Local);
        ready(&mut e);
        e.host_event(HostEvent::Spawned { connection: id, executable: "/bin/codex".into() });
        let init = line(&log, 0);
        if timeout {
            advance(&mut e, 41_000);
        } else {
            frame(&mut e, id, json!({"id":init["id"],"error":{"code":-32601,"message":"unsupported"}}));
        }
        frame(&mut e, id, json!({"id":init["id"], "result":{}}));
        assert_eq!(log.lines().len(), 1);
        assert!(e.dot.is_none());
        assert!(log.host.lock().unwrap().iter().any(|c| matches!(c, HostCommand::Kill { connection, .. } if *connection == id)));
        assert!(log.ui.lock().unwrap().iter().any(|u| matches!(u, Update::Dot { state: State::Unavailable | State::Error, .. })));
    }
}
