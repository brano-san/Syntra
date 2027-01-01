use super::login::{auth_engine, begin, last_status, reply};
use super::*;
use serde_json::{Value, json};
use syntra_ui::effect::{AuthMethod, AuthResult};

const LINK: &str = "https://www.kimi.ai/code/authorize_device?user_code=ABCD-1234";

fn line(e: &mut Engine, connection: ConnectionId, text: &str) {
    e.host_event(HostEvent::Line { connection, bytes: text.as_bytes().to_vec() });
}

fn exited(e: &mut Engine, connection: ConnectionId, code: i32) {
    e.host_event(HostEvent::Exited { connection, code: Some(code), signal: None, stderr_tail: String::new(), truncated: false, cleanup: Cleanup::Complete });
}

fn show_code(e: &mut Engine, connection: ConnectionId, link: &str, code: &str) {
    line(e, connection, &format!("Opening browser for Kimi device login: {link}"));
    line(e, connection, &format!("If the browser did not open, paste the URL above and enter code: {code}"));
    line(e, connection, "Code expires in 1800s.");
}

fn codes(log: &Log) -> Vec<(String, String)> {
    let ui = log.ui.lock().unwrap();
    ui.iter().filter_map(|u| if let Update::SignInCode { request: 90, url, code } = u { Some((url.clone(), code.clone())) } else { None }).collect()
}

fn result(log: &Log) -> Option<AuthResult> {
    log.ui.lock().unwrap().iter().rev().find_map(|u| if let Update::Authentication { request: 90, result } = u { Some(*result) } else { None })
}

fn kimi(e: &Engine) -> Vec<ConnectionId> {
    e.processes.iter().filter(|(_, p)| p.scope.provider == ProviderKind::Kimi && !p.retired).map(|(id, _)| *id).collect()
}

fn answer(e: &mut Engine, log: &Log, connection: ConnectionId) {
    loop {
        e.written(connection, None);
        let asked: Vec<Value> = log.lines().iter().filter(|(id, _)| *id == connection).map(|(_, bytes)| serde_json::from_slice(bytes).unwrap()).collect();
        let Some(frame) = asked.iter().rev().find(|frame| frame["method"].is_string() && frame["id"].is_u64()).cloned() else { return };
        let session = format!("session_{}", frame["id"]);
        let value = match frame["method"].as_str().unwrap() {
            "initialize" => {
                json!({"protocolVersion":1,"agentInfo":{"name":"Kimi Code CLI","version":"2.12.0"},"agentCapabilities":{"loadSession":true,"sessionCapabilities":{"resume":{},"close":{},"delete":{}}},"authMethods":[{"id":"login","type":"terminal","name":"Login"}]})
            }
            "session/new" => {
                json!({"sessionId":session,"configOptions":[{"type":"select","category":"model","id":"model","currentValue":"kimi-code/k2","options":[{"value":"kimi-code/k2","name":"K2"}]}]})
            }
            _ => json!({}),
        };
        let before = log.lines().len();
        reply(e, connection, json!({"jsonrpc":"2.0","id":frame["id"],"result":value}));
        e.written(connection, None);
        if log.lines().len() == before {
            return;
        }
    }
}

fn checked() -> (Engine, Arc<Log>, ConnectionId) {
    let (mut e, log, scope) = auth_engine(Target::Local, ProviderKind::Kimi);
    e.check_profile(scope);
    let connection = kimi(&e)[0];
    e.host_event(HostEvent::Spawned { connection, executable: "/opt/kimi".into() });
    answer(&mut e, &log, connection);
    assert!(matches!(last_status(&log, ProviderKind::Kimi, &Target::Local), ProviderSetup::Ready { .. }));
    (e, log, connection)
}

#[test]
fn app_start_never_launches_kimi_but_a_requested_check_does() {
    let (mut e, _, scope) = auth_engine(Target::Local, ProviderKind::Kimi);
    e.setup_providers(Target::Local, false);
    assert!(kimi(&e).is_empty());
    e.check_profile(scope.clone());
    e.check_profile(scope);
    assert_eq!(kimi(&e).len(), 1);
}

#[test]
fn device_login_shows_only_official_links_and_every_replaced_code() {
    for target in [Target::Local, Target::wsl("guid", "Ubuntu", "user")] {
        let (mut e, log, scope) = auth_engine(target, ProviderKind::Kimi);
        let id = begin(&mut e, &scope, AuthMethod::Device);
        assert!(log.host.lock().unwrap().iter().any(|cmd| matches!(cmd, HostCommand::Spawn { connection, launch, .. } if *connection == id && launch.args == ["login"])));
        for link in ["https://kimi.ai.example.invalid/?user_code=X", "https://notkimi.com/a", "https://kimi.com@example.invalid/", "http://www.kimi.com/a"] {
            show_code(&mut e, id, link, "ABCD-1234");
        }
        line(&mut e, id, "\u{1b}[31mnoise\u{1b}[0m");
        assert!(codes(&log).is_empty());
        show_code(&mut e, id, LINK, "ABCD-1234");
        show_code(&mut e, id, LINK, "WXYZ-5678");
        assert_eq!(codes(&log), [(LINK.to_owned(), "ABCD-1234".to_owned()), (LINK.to_owned(), "WXYZ-5678".to_owned())]);
        assert!(kimi(&e).is_empty());
        exited(&mut e, id, 0);
        assert_eq!(result(&log), Some(AuthResult::Recheck));
        assert!(e.auth.is_empty());
        assert!(e.processes.values().any(|p| p.scope == scope && p.probe_until.is_some()));
    }
}

#[test]
fn every_unfinished_device_login_reports_its_reason_and_ends() {
    for (text, expected) in
        [("Login cancelled: Authorization denied by the user.", AuthResult::Denied), ("Login failed: The device code expired.", AuthResult::Expired), ("Login failed: TypeError: fetch failed", AuthResult::Offline), ("Login failed: unexpected answer", AuthResult::Failed)]
    {
        let (mut e, log, scope) = auth_engine(Target::Local, ProviderKind::Kimi);
        let id = begin(&mut e, &scope, AuthMethod::Device);
        let writes = log.store.lock().unwrap().len();
        show_code(&mut e, id, LINK, "ABCD-1234");
        line(&mut e, id, text);
        exited(&mut e, id, 1);
        assert_eq!(result(&log), Some(expected));
        assert!(e.auth.is_empty() && e.processes.is_empty());
        assert_eq!(log.store.lock().unwrap().len(), writes);
    }
}

#[test]
fn cancelling_or_outliving_the_code_stops_the_cli_login_process() {
    for expected in [AuthResult::Cancelled, AuthResult::TimedOut] {
        let (mut e, log, scope) = auth_engine(Target::Local, ProviderKind::Kimi);
        let id = begin(&mut e, &scope, AuthMethod::Device);
        show_code(&mut e, id, LINK, "ABCD-1234");
        if expected == AuthResult::Cancelled {
            e.cancel_authentication(90);
        } else {
            e.now += Duration::from_secs(899);
            e.expire_authentication();
            assert_eq!(result(&log), None);
            e.now += Duration::from_secs(60);
            e.expire_authentication();
        }
        assert_eq!(result(&log), Some(expected));
        assert!(log.host.lock().unwrap().iter().any(|cmd| matches!(cmd, HostCommand::Kill { connection, .. } if *connection == id)));
        let shown = codes(&log).len();
        show_code(&mut e, id, LINK, "LATE-0000");
        exited(&mut e, id, 0);
        assert_eq!(codes(&log).len(), shown);
        assert_eq!(result(&log), Some(expected));
        assert!(e.processes.is_empty());
    }
}

#[test]
fn the_checked_process_serves_every_chat_and_stops_with_the_last_one() {
    let (mut e, log, connection) = checked();
    for id in [A, B] {
        open(&mut e, id, ProviderKind::Kimi);
        e.effect(Effect::Reconnect { session: id });
        answer(&mut e, &log, connection);
    }
    assert_eq!(kimi(&e), [connection]);
    assert_eq!(e.processes[&connection].members, HashSet::from([A, B]));
    let external = |id| e.sessions[&id].state.status().ready.as_ref().map(|ready| ready.external_id.clone());
    assert!(external(A).is_some() && external(A) != external(B));
    e.effect(Effect::ReleaseSession { session: A });
    assert_eq!(kimi(&e), [connection]);
    e.effect(Effect::ReleaseSession { session: B });
    advance(&mut e, 200_000);
    assert!(kimi(&e).is_empty());
}

#[test]
fn an_unused_checked_process_is_released_after_its_grace_period() {
    let (mut e, _, connection) = checked();
    advance(&mut e, 60_000);
    assert_eq!(kimi(&e), [connection]);
    advance(&mut e, 61_000);
    assert!(kimi(&e).is_empty());
}

#[test]
fn a_different_cli_path_never_joins_the_running_process() {
    let (mut e, _, connection) = checked();
    e.settings.provider_paths.push((ProviderKind::Kimi, Target::Local, "/other/kimi".into()));
    open(&mut e, A, ProviderKind::Kimi);
    e.effect(Effect::Reconnect { session: A });
    assert_ne!(e.sessions[&A].connection(), Some(connection));
}

#[test]
fn a_crash_of_the_shared_process_reaches_every_chat_without_resending() {
    let (mut e, log, connection) = checked();
    for id in [A, B] {
        open(&mut e, id, ProviderKind::Kimi);
        e.effect(Effect::Reconnect { session: id });
        answer(&mut e, &log, connection);
    }
    exit(&mut e, connection);
    for id in [A, B] {
        assert!(matches!(e.sessions[&id].state.status().link, Link::Lost { .. }));
    }
    assert!(!log.requests().iter().any(|frame| frame["method"] == "session/prompt"));
}

#[test]
fn a_check_tells_signed_out_incompatible_and_broken_installations_apart() {
    for case in ["signed out", "other program", "exited"] {
        let (mut e, log, scope) = auth_engine(Target::Local, ProviderKind::Kimi);
        e.check_profile(scope);
        let connection = kimi(&e)[0];
        e.host_event(HostEvent::Spawned { connection, executable: "/opt/kimi".into() });
        e.written(connection, None);
        if case == "exited" {
            exit(&mut e, connection);
        } else {
            let name = if case == "other program" { "Something else" } else { "Kimi Code CLI" };
            reply(&mut e, connection, json!({"jsonrpc":"2.0","id":log.requests().last().unwrap()["id"],"result":{"protocolVersion":1,"agentInfo":{"name":name,"version":"2.12.0"},"agentCapabilities":{}}}));
            e.written(connection, None);
        }
        if case == "signed out" {
            assert_eq!(log.requests().last().unwrap()["method"], "session/new");
            reply(&mut e, connection, json!({"jsonrpc":"2.0","id":log.requests().last().unwrap()["id"],"error":{"code":-32000,"message":"Authentication required"}}));
        }
        let status = last_status(&log, ProviderKind::Kimi, &Target::Local);
        match case {
            "signed out" => assert!(matches!(&status, ProviderSetup::SignedOut { executable, command, .. } if executable == "/opt/kimi" && command == "kimi login"), "{status:?}"),
            "other program" => assert!(matches!(&status, ProviderSetup::Incompatible { .. }), "{status:?}"),
            _ => assert!(matches!(&status, ProviderSetup::Failed { .. }), "{status:?}"),
        }
        assert!(kimi(&e).is_empty());
    }
}

#[test]
fn a_failed_first_chat_reports_the_setup_problem() {
    let (mut e, log, _) = auth_engine(Target::Local, ProviderKind::Kimi);
    open(&mut e, A, ProviderKind::Kimi);
    e.effect(Effect::Reconnect { session: A });
    let connection = e.sessions[&A].connection().unwrap();
    e.host_event(HostEvent::Spawned { connection, executable: "/opt/kimi".into() });
    exit(&mut e, connection);
    assert!(matches!(last_status(&log, ProviderKind::Kimi, &Target::Local), ProviderSetup::Failed { .. }));
    assert!(matches!(e.sessions[&A].state.status().link, Link::Lost { .. }));
}

#[test]
fn signing_out_first_closes_idle_chats_and_is_refused_during_work() {
    let (mut e, log, connection) = checked();
    open(&mut e, A, ProviderKind::Kimi);
    e.effect(Effect::Reconnect { session: A });
    answer(&mut e, &log, connection);
    let sign_out = |request| Effect::Utility { request, root: TargetPath { target: Target::Local, path: "/home".into() }, provider: ProviderKind::Kimi, profile: Default::default(), operation: syntra_core::command::Utility::Logout(ProviderKind::Kimi) };
    event(&mut e, A, AgentEvent::TurnStarted { turn: "1".into(), origin: TurnOrigin::Unknown });
    e.effect(sign_out(1));
    assert_eq!(kimi(&e), [connection]);
    assert!(log.ui.lock().unwrap().iter().any(|u| matches!(u, Update::Utility { request: 1, result: Err(_), .. })));
    event(&mut e, A, AgentEvent::TurnEnded { turn: "1".into(), outcome: TurnOutcome::Completed });
    e.effect(sign_out(2));
    assert!(kimi(&e).is_empty());
}

#[test]
fn an_approval_is_still_delivered_after_another_chat_reports_a_lost_sign_in() {
    let (mut e, log, connection) = checked();
    for id in [A, B] {
        open(&mut e, id, ProviderKind::Kimi);
        e.effect(Effect::Reconnect { session: id });
        answer(&mut e, &log, connection);
    }
    let external = e.sessions[&B].state.status().ready.as_ref().unwrap().external_id.clone();
    e.sign_out(connection);
    let asked = json!({"jsonrpc":"2.0","id":77,"method":"session/request_permission","params":{"sessionId":external.as_str(),
        "options":[{"optionId":"approve_once","name":"Approve once","kind":"allow_once"},{"optionId":"reject","name":"Reject","kind":"reject_once"}],
        "toolCall":{"toolCallId":"0:call_1_0","title":"Bash","kind":"execute","rawInput":{"command":"echo"},"content":[]}}});
    reply(&mut e, connection, asked);
    let id = e.sessions[&B].state.status().approvals[0].request.id;
    e.command(CommandEnvelope { session: B, connection, command: AgentCommand::ResolveApproval { id, option: "approve_once".into(), answers: Answers::default(), note: None } });
    ack(&mut e, receipt_ticket(&log));
    e.written(connection, None);
    assert!(log.requests().iter().any(|frame| frame["id"] == 77 && frame["result"]["outcome"]["optionId"] == "approve_once"));
}

#[test]
fn skills_added_by_a_project_are_announced_once_and_again_when_new_ones_appear() {
    let (mut e, log, _) = checked();
    open(&mut e, A, ProviderKind::Kimi);
    let root = || TargetPath { target: Target::Local, path: "C:/Work".into() };
    e.warn_about_skills(A, syntra_core::records::ProjectSkills { root: root(), names: vec!["deploy".into()] });
    let updates = || log.ui.lock().unwrap().iter().map(|update| (matches!(update, Update::DraftSkills { session: A, .. }), matches!(update, Update::ProjectSkills(_)))).collect::<Vec<_>>();
    assert!(updates().iter().any(|(draft, _)| *draft) && !updates().iter().any(|(_, seen)| *seen), "a draft is warned without marking the skills as seen");
    e.effect(Effect::Reconnect { session: A });
    let mut found = |names: &[&str]| {
        e.warn_about_skills(A, syntra_core::records::ProjectSkills { root: root(), names: names.iter().map(|name| (*name).to_owned()).collect() });
        let notices = e.sessions[&A].state.transcript().live().filter_map(|block| match &block.body {
            Body::Notice { severity: Severity::Warning, text, .. } => Some(text.to_string()),
            _ => None,
        });
        notices.collect::<Vec<_>>()
    };
    let first = found(&["deploy"]);
    assert!(matches!(first.as_slice(), [text] if text.contains("skills: deploy. Kimi Code loads them")), "{first:?}");
    assert_eq!(found(&["deploy"]).len(), 1);
    let more = found(&["a", "b", "c", "d", "deploy", "e", "f"]);
    assert!(more.len() == 2 && more[1].contains("a, b, c, d, e and 1 more") && !more[1].contains("deploy"), "{more:?}");
    assert_eq!(log.ui.lock().unwrap().iter().filter(|update| matches!(update, Update::ProjectSkills(_))).count(), 2);
}

#[test]
fn an_unfinished_payment_check_is_reported_as_unknown() {
    let (mut e, log, _) = checked();
    let target = Target::wsl("gone", "Gone", "user");
    let effect = Effect::InspectAccess { provider: ProviderKind::Kimi, target: target.clone() };
    e.pool.deferred.push_back((target.clone(), effect, 0));
    e.resume_work(&target, false);
    assert!(log.ui.lock().unwrap().iter().any(|update| matches!(update, Update::ProviderAccess { target: found, access: None, .. } if *found == target)));
}
