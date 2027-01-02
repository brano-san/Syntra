use super::*;
use serde_json::{Value, json};

pub(super) fn reply(e: &mut Engine, connection: ConnectionId, value: Value) {
    e.host_event(HostEvent::Line { connection, bytes: serde_json::to_vec(&value).unwrap() });
}

pub(super) fn last_status(log: &Log, provider: ProviderKind, target: &Target) -> ProviderSetup {
    log.ui
        .lock()
        .unwrap()
        .iter()
        .rev()
        .find_map(|u| match u {
            Update::Setup { login: None, provider: p, target: t, setup } if *p == provider && t == target => Some(setup.clone()),
            _ => None,
        })
        .unwrap()
}

#[test]
fn wsl_installation_probe_waits_for_login_and_rechecks_immediately_without_a_chat() {
    let (mut e, log) = engine();
    e.ports.adapters = Box::new(crate::boot::Adapters);
    let target = Target::wsl("guid", "Ubuntu", "user");
    e.setup(target.clone());
    let generation = e.hosts[&target].generation;
    e.host_event(HostEvent::Ready { generation, facts: TargetFacts { registration: Some("guid".into()), distro: Some("Ubuntu".into()), ..facts() } });
    for authenticated in [false, true] {
        if authenticated {
            e.setup(target.clone());
        }
        e.setup(target.clone());
        assert_eq!(e.processes.len(), 2);
        for provider in [ProviderKind::Claude, ProviderKind::Codex] {
            let connection = *e.processes.iter().find(|(_, p)| p.scope.provider == provider).unwrap().0;
            let executable = match provider {
                ProviderKind::ZCode | ProviderKind::Antigravity | ProviderKind::Acp(_) => unreachable!(),
                ProviderKind::Claude => "/opt/cli/claude",
                ProviderKind::Codex => "/opt/cli/codex",
            };
            e.host_event(HostEvent::Spawned { connection, executable: executable.into() });
            e.written(connection, None);
            assert_eq!(last_status(&log, provider, &target), ProviderSetup::Checking);
            match provider {
                ProviderKind::ZCode | ProviderKind::Antigravity | ProviderKind::Acp(_) => unreachable!(),
                ProviderKind::Claude => {
                    let source = if authenticated { "oauth" } else { "none" };
                    let init = json!({"account":{"apiProvider":"firstParty","tokenSource":source},"capabilities":["get_usage_detached_v1"],"claude_code_version":"2.1"});
                    reply(&mut e, connection, json!({"type":"control_response","response":{"request_id":"init","subtype":"success","response":init}}));
                    assert_eq!(last_status(&log, provider, &target), ProviderSetup::Checking);
                    let usage: Value = serde_json::from_slice(&log.lines().last().unwrap().1).unwrap();
                    assert_eq!(usage["request"]["subtype"], "get_usage");
                    reply(&mut e, connection, json!({"type":"control_response","response":{"request_id":usage["request_id"],"subtype":"success","response":{"rate_limits_available":authenticated}}}));
                }
                ProviderKind::Codex => {
                    reply(&mut e, connection, json!({"id":1,"result":{}}));
                    e.written(connection, None);
                    assert!(e.processes[&connection].writing.is_none());
                    reply(&mut e, connection, json!({"id":2,"result":{"data":[{"id":"model"}]}}));
                    assert_eq!(last_status(&log, provider, &target), ProviderSetup::Checking);
                    let account = if authenticated { json!({"type":"chatgpt"}) } else { Value::Null };
                    reply(&mut e, connection, json!({"id":3,"result":{"account":account,"requiresOpenaiAuth":true}}));
                    if authenticated {
                        reply(&mut e, connection, json!({"id":4,"result":{"rateLimits":{}}}));
                    } else {
                        assert!(!e.processes.contains_key(&connection));
                        reply(&mut e, connection, json!({"id":4,"result":{"accountId":"obsolete"}}));
                    }
                }
            }
            assert!(!e.processes.contains_key(&connection));
            let status = last_status(&log, provider, &target);
            if authenticated {
                assert!(matches!(status, ProviderSetup::Ready{executable: ref path, ..} if path == executable));
            } else {
                assert!(matches!(status, ProviderSetup::SignedOut{executable: ref path, ..} if path == executable));
                if provider == ProviderKind::Claude {
                    assert!(matches!(status,ProviderSetup::SignedOut{version:Some(ref v),..} if v=="2.1"));
                }
            }
        }
    }
    assert!(e.sessions.is_empty());
    assert!(!log.store.lock().unwrap().iter().any(|(_, w)| matches!(w, Write::Submit { .. } | Write::Create(_) | Write::BindExternal { .. })));
    assert!(log.requests().iter().all(|rpc| { matches!(rpc["method"].as_str(), Some("initialize" | "initialized" | "model/list" | "account/read" | "account/rateLimits/read")) || matches!(rpc["request"]["subtype"].as_str(), Some("initialize" | "get_usage")) }));
}

#[test]
fn failed_initialization_reports_an_actionable_setup_error_immediately() {
    let (mut e, log) = engine();
    e.ports.adapters = Box::new(crate::boot::Adapters);
    e.setup(Target::Local);
    ready(&mut e);
    for provider in [ProviderKind::Claude, ProviderKind::Codex] {
        let connection = *e.processes.iter().find(|(_, p)| p.scope.provider == provider).unwrap().0;
        e.host_event(HostEvent::Spawned { connection, executable: "/bin/cli".into() });
        e.written(connection, None);
        match provider {
            ProviderKind::ZCode | ProviderKind::Antigravity | ProviderKind::Acp(_) => unreachable!(),
            ProviderKind::Claude => reply(&mut e, connection, json!({"type":"control_response","response":{"request_id":"init","subtype":"error","error":"private test detail"}})),
            ProviderKind::Codex => reply(&mut e, connection, json!({"id":1,"error":{"code":-32601,"message":"private test detail"}})),
        }
        let ProviderSetup::Failed { reason } = last_status(&log, provider, &Target::Local) else { panic!() };
        assert!(reason.contains("CLI") && !reason.contains("private"));
        assert!(!e.processes.contains_key(&connection));
    }
}

#[test]
fn failed_sign_in_checks_never_show_ready_or_echo_provider_error_contents() {
    let (mut e, log) = engine();
    e.ports.adapters = Box::new(crate::boot::Adapters);
    e.setup(Target::Local);
    ready(&mut e);
    for provider in [ProviderKind::Claude, ProviderKind::Codex] {
        let connection = *e.processes.iter().find(|(_, p)| p.scope.provider == provider).unwrap().0;
        e.host_event(HostEvent::Spawned { connection, executable: "/bin/cli".into() });
        e.written(connection, None);
        match provider {
            ProviderKind::ZCode | ProviderKind::Antigravity | ProviderKind::Acp(_) => unreachable!(),
            ProviderKind::Claude => {
                let init = json!({"account":{"apiProvider":"firstParty","tokenSource":"none"},"capabilities":["get_usage_detached_v1"]});
                reply(&mut e, connection, json!({"type":"control_response","response":{"request_id":"init","subtype":"success","response":init}}));
                let usage: Value = serde_json::from_slice(&log.lines().last().unwrap().1).unwrap();
                reply(&mut e, connection, json!({"type":"control_response","response":{"request_id":usage["request_id"],"subtype":"error","error":"private test detail"}}));
            }
            ProviderKind::Codex => {
                reply(&mut e, connection, json!({"id":1,"result":{}}));
                reply(&mut e, connection, json!({"id":4,"result":{"rateLimits":{}}}));
                reply(&mut e, connection, json!({"id":3,"error":{"code":-32000,"message":"private test detail"}}));
            }
        }
        assert!(matches!(last_status(&log, provider, &Target::Local), ProviderSetup::Failed { reason } if !reason.contains("private test detail")));
        assert!(!e.processes.contains_key(&connection));
    }
    assert!(!log.ui.lock().unwrap().iter().any(|u| matches!(u, Update::Setup { setup: ProviderSetup::Ready { .. }, .. })));
}

#[test]
fn rechecking_shared_codex_keeps_both_chats_and_restores_the_installed_capabilities() {
    let (mut e, log) = engine();
    let conn = start(&mut e, &log, A, ProviderKind::Codex);
    start(&mut e, &log, B, ProviderKind::Codex);
    let initial = last_status(&log, ProviderKind::Codex, &Target::Local);
    assert!(matches!(initial, ProviderSetup::Ready { .. }));
    event(&mut e, A, AgentEvent::Quota(QuotaObservation { account: None, plan: None, availability: QuotaAvailability::SignedOut, buckets: Vec::new(), coverage: QuotaCoverage::Patch, blocked: None }));
    assert!(matches!(last_status(&log, ProviderKind::Codex, &Target::Local), ProviderSetup::SignedOut { .. }));
    e.setup(Target::Local);
    assert_eq!(e.processes[&conn].members, HashSet::from([A, B]));
    assert_eq!(last_status(&log, ProviderKind::Codex, &Target::Local), initial);
    assert_eq!(log.refresh.load(Ordering::Acquire), 2);
    assert!(log.commands.lock().unwrap().is_empty());
}

#[test]
fn login_completing_before_the_catalogue_keeps_the_probe_alive() {
    let (mut e, log) = engine();
    e.ports.adapters = Box::new(crate::boot::Adapters);
    e.settings.claude = false;
    e.setup(Target::Local);
    let generation = e.hosts[&Target::Local].generation;
    e.host_event(HostEvent::Ready { generation, facts: facts() });
    let conn = *e.processes.keys().next().unwrap();
    e.host_event(HostEvent::Spawned { connection: conn, executable: "codex".into() });
    e.written(conn, None);
    reply(&mut e, conn, json!({"id":1,"result":{}}));
    e.written(conn, None);
    reply(&mut e, conn, json!({"id":3,"result":{"account":{"type":"chatgpt"}}}));
    reply(&mut e, conn, json!({"id":4,"result":{"rateLimits":{}}}));
    assert!(e.processes.contains_key(&conn));
    reply(&mut e, conn, json!({"id":2,"result":{"data":[{"id":"late"}]}}));
    assert!(!e.processes.contains_key(&conn));
    assert!(matches!(last_status(&log,ProviderKind::Codex,&Target::Local),ProviderSetup::Ready{models,..} if models.len()==1 && models[0].id=="late"));
}

#[test]
fn a_replaced_probe_never_overwrites_the_result_for_the_new_executable() {
    use syntra_host::proto::{HostError, HostErrorKind};
    #[derive(Clone, Copy, Debug)]
    enum Late {
        Failed,
        Exited,
        Answered,
        Expired,
    }
    for provider in [ProviderKind::Claude, ProviderKind::Codex] {
        for late in [Late::Failed, Late::Exited, Late::Answered, Late::Expired] {
            let (mut e, log) = engine();
            e.connect(Target::Local);
            ready(&mut e);
            let recheck = || Effect::RecheckProvider { target: Target::Local, provider };
            let probe = |e: &Engine| *e.processes.iter().find(|(_, p)| p.scope.provider == provider && p.catalog_owner).unwrap().0;
            let answer = |e: &mut Engine, connection, executable: &str| {
                e.host_event(HostEvent::Spawned { connection, executable: executable.into() });
                let mut out = Outbox::default();
                out.account.push(AgentEvent::ModelsListed { models: Vec::new() });
                out.account.push(AgentEvent::Quota(QuotaObservation { account: None, plan: None, availability: QuotaAvailability::Reported, buckets: Vec::new(), coverage: QuotaCoverage::Full { asked_ms: 0 }, blocked: None }));
                e.route(connection, out);
            };
            e.effect(recheck());
            let old = probe(&e);
            advance(&mut e, 1000);
            e.effect(recheck());
            let new = probe(&e);
            assert_ne!(old, new);
            answer(&mut e, new, "new");
            let current = last_status(&log, provider, &Target::Local);
            assert!(matches!(&current, ProviderSetup::Ready { executable, .. } if executable == "new"), "{provider:?} {current:?}");
            let shown = log.ui.lock().unwrap().iter().filter(|u| matches!(u, Update::Setup { .. })).count();
            match late {
                Late::Failed => e.host_event(HostEvent::SpawnFailed { connection: old, error: HostError { kind: HostErrorKind::NotFound, message: "old".into() } }),
                Late::Exited => {
                    e.host_event(HostEvent::Spawned { connection: old, executable: "old".into() });
                    exit(&mut e, old);
                }
                Late::Answered => answer(&mut e, old, "old"),
                Late::Expired => advance(&mut e, 60_000),
            }
            assert!(!e.processes.contains_key(&old), "{provider:?} {late:?}");
            assert_eq!(last_status(&log, provider, &Target::Local), current, "{provider:?} {late:?}");
            assert_eq!(log.ui.lock().unwrap().iter().filter(|u| matches!(u, Update::Setup { .. })).count(), shown, "{provider:?} {late:?}");
        }
    }
}

#[test]
fn a_recheck_reads_usage_from_the_new_process_even_when_another_read_is_running() {
    #[derive(Clone, Copy, Debug)]
    enum Release {
        Free,
        Answered,
        TimedOut,
        Exited,
    }
    let usage = |log: &Log, connection: ConnectionId| -> Vec<Value> { log.lines().iter().filter(|(id, _)| *id == connection).map(|(_, bytes)| serde_json::from_slice::<Value>(bytes).unwrap()).filter(|v| v["request"]["subtype"] == "get_usage").collect() };
    let answer = |e: &mut Engine, connection, request: &Value| reply(e, connection, json!({"type":"control_response","response":{"request_id":request["request_id"],"subtype":"success","response":{"rate_limits_available":true}}}));
    for release in [Release::Free, Release::Answered, Release::TimedOut, Release::Exited] {
        let (mut e, log) = engine();
        e.ports.adapters = Box::new(crate::boot::Adapters);
        e.settings.codex = false;
        let initialize = |e: &mut Engine, connection| {
            e.written(connection, None);
            let init = json!({"account":{"apiProvider":"firstParty","tokenSource":"oauth"},"capabilities":["get_usage_detached_v1"]});
            reply(e, connection, json!({"type":"control_response","response":{"request_id":"init","subtype":"success","response":init}}));
            e.written(connection, None);
        };
        let old = start(&mut e, &log, A, ProviderKind::Claude);
        initialize(&mut e, old);
        let running = usage(&log, old);
        assert_eq!(running.len(), 1);
        if matches!(release, Release::Free) {
            answer(&mut e, old, &running[0]);
        }
        e.effect(Effect::RecheckProvider { target: Target::Local, provider: ProviderKind::Claude });
        let new = *e.processes.iter().find(|(_, p)| p.catalog_owner && p.probe_until.is_some()).unwrap().0;
        assert_ne!(old, new);
        e.host_event(HostEvent::Spawned { connection: new, executable: "new".into() });
        initialize(&mut e, new);
        match release {
            Release::Free => {}
            Release::Answered => {
                assert!(usage(&log, new).is_empty());
                answer(&mut e, old, &running[0]);
            }
            Release::TimedOut => advance(&mut e, 15_000),
            Release::Exited => exit(&mut e, old),
        }
        e.written(new, None);
        let asked = usage(&log, new);
        assert_eq!(asked.len(), 1, "{release:?}");
        advance(&mut e, 10_000);
        assert!(e.processes.contains_key(&new), "{release:?}");
        answer(&mut e, new, &asked[0]);
        let status = last_status(&log, ProviderKind::Claude, &Target::Local);
        assert!(matches!(&status, ProviderSetup::Ready { executable, .. } if executable == "new"), "{release:?} {status:?}");
        assert!(!e.processes.contains_key(&new), "{release:?}");
        advance(&mut e, 60_000);
        assert_eq!(usage(&log, new).len(), 1, "{release:?}");
    }
}

#[test]
fn a_probe_gets_the_full_time_for_its_own_usage_read_within_an_overall_bound() {
    #[derive(Clone, Copy, Debug, PartialEq)]
    enum Case {
        Busy,
        BusyUntilTimeout,
        SlowStart,
        Silent,
    }
    let usage = |log: &Log, connection: ConnectionId| -> Vec<Value> { log.lines().iter().filter(|(id, _)| *id == connection).map(|(_, bytes)| serde_json::from_slice::<Value>(bytes).unwrap()).filter(|v| v["request"]["subtype"] == "get_usage").collect() };
    let answer = |e: &mut Engine, connection, request: &Value| {
        reply(e, connection, json!({"type":"control_response","response":{"request_id":request["request_id"],"subtype":"success","response":{"rate_limits_available":true}}}));
        e.written(connection, None);
    };
    for case in [Case::Busy, Case::BusyUntilTimeout, Case::SlowStart, Case::Silent] {
        let (mut e, log) = engine();
        e.ports.adapters = Box::new(crate::boot::Adapters);
        e.settings.codex = false;
        let initialize = |e: &mut Engine, connection| {
            e.written(connection, None);
            let init = json!({"account":{"apiProvider":"firstParty","tokenSource":"oauth"},"capabilities":["get_usage_detached_v1"]});
            reply(e, connection, json!({"type":"control_response","response":{"request_id":"init","subtype":"success","response":init}}));
            e.written(connection, None);
        };
        let old = start(&mut e, &log, A, ProviderKind::Claude);
        initialize(&mut e, old);
        answer(&mut e, old, &usage(&log, old)[0]);
        e.effect(Effect::RecheckProvider { target: Target::Local, provider: ProviderKind::Claude });
        let new = *e.processes.iter().find(|(_, p)| p.catalog_owner && p.probe_until.is_some()).unwrap().0;
        e.host_event(HostEvent::Spawned { connection: new, executable: "new".into() });
        let mut elapsed = 0;
        let mut at = |e: &mut Engine, second: u64| {
            while elapsed < second {
                advance(e, 1000);
                elapsed += 1;
            }
        };
        let sent = match case {
            Case::SlowStart => {
                at(&mut e, 19);
                initialize(&mut e, new);
                19
            }
            _ => {
                at(&mut e, 8);
                e.read_usage(e.sessions[&A].scope(), true);
                e.written(old, None);
                assert_eq!(usage(&log, old).len(), 2);
                at(&mut e, 10);
                initialize(&mut e, new);
                assert!(usage(&log, new).is_empty());
                if case == Case::Busy {
                    at(&mut e, 21);
                    answer(&mut e, old, &usage(&log, old)[1]);
                    21
                } else {
                    at(&mut e, 23);
                    23
                }
            }
        };
        e.written(new, None);
        assert_eq!(usage(&log, new).len(), 1, "{case:?}");
        at(&mut e, sent + 14);
        assert!(e.processes.contains_key(&new), "{case:?}");
        if case == Case::Silent {
            at(&mut e, sent + 15);
            assert!(!e.processes.contains_key(&new));
            let ProviderSetup::Failed { reason } = last_status(&log, ProviderKind::Claude, &Target::Local) else { panic!() };
            assert!(reason.contains("38"), "{reason}");
        } else {
            answer(&mut e, new, &usage(&log, new)[0]);
            let status = last_status(&log, ProviderKind::Claude, &Target::Local);
            assert!(matches!(&status, ProviderSetup::Ready { executable, .. } if executable == "new"), "{case:?} {status:?}");
        }
        assert_eq!(usage(&log, new).len(), 1, "{case:?}");
    }
}

#[test]
fn a_manual_refresh_does_not_cancel_the_read_of_a_new_process() {
    let usage = |log: &Log, connection: ConnectionId| -> Vec<Value> { log.lines().iter().filter(|(id, _)| *id == connection).map(|(_, bytes)| serde_json::from_slice::<Value>(bytes).unwrap()).filter(|v| v["request"]["subtype"] == "get_usage").collect() };
    for answered in [true, false] {
        let (mut e, log) = engine();
        e.ports.adapters = Box::new(crate::boot::Adapters);
        e.settings.codex = false;
        e.connect(Target::Local);
        ready(&mut e);
        e.effect(Effect::RecheckProvider { target: Target::Local, provider: ProviderKind::Claude });
        let new = *e.processes.iter().find(|(_, p)| p.catalog_owner && p.probe_until.is_some()).unwrap().0;
        e.host_event(HostEvent::Spawned { connection: new, executable: "new".into() });
        advance(&mut e, 1000);
        let scope = QuotaScope { provider: ProviderKind::Claude, target: Target::Local, login: None };
        e.check_usage(scope.clone(), e.quota.profile(&scope), 77);
        let checked = |log: &Log| log.ui.lock().unwrap().iter().find_map(|u| if let Update::QuotaChecked { request: 77, success } = u { Some(*success) } else { None });
        for _ in 1..10 {
            advance(&mut e, 1000);
        }
        e.written(new, None);
        let init = json!({"account":{"apiProvider":"firstParty","tokenSource":"oauth"},"capabilities":["get_usage_detached_v1"]});
        reply(&mut e, new, json!({"type":"control_response","response":{"request_id":"init","subtype":"success","response":init}}));
        e.written(new, None);
        let asked = usage(&log, new);
        assert_eq!(asked.len(), 1);
        for _ in 10..20 {
            advance(&mut e, 1000);
        }
        assert_eq!(checked(&log), None);
        if answered {
            reply(&mut e, new, json!({"type":"control_response","response":{"request_id":asked[0]["request_id"],"subtype":"success","response":{"rate_limits_available":true}}}));
            let status = last_status(&log, ProviderKind::Claude, &Target::Local);
            assert!(matches!(&status, ProviderSetup::Ready { executable, .. } if executable == "new"), "{status:?}");
        } else {
            for _ in 20..25 {
                advance(&mut e, 1000);
            }
            assert!(matches!(last_status(&log, ProviderKind::Claude, &Target::Local), ProviderSetup::Failed { .. }));
        }
        assert_eq!(checked(&log), Some(answered));
        assert!(!e.processes.contains_key(&new) && e.checks.is_empty());
    }
}

use syntra_ui::effect::{AuthResult, AuthMethod};

pub(super) fn auth_engine(target: Target, provider: ProviderKind) -> (Engine, Arc<Log>, QuotaScope) {
    let (mut e, log) = engine();
    e.ports.adapters = Box::new(crate::boot::Adapters);
    if !e.settings.enabled(provider) {
        e.settings.toggle_provider(provider);
    }
    e.connect(target.clone());
    let generation = e.hosts[&target].generation;
    let facts = if target.is_local() { facts() } else { TargetFacts { registration: Some("guid".into()), distro: Some("Ubuntu".into()), ..facts() } };
    e.host_event(HostEvent::Ready { generation, facts });
    (e, log, QuotaScope { provider, target, login: None })
}

pub(super) fn begin(e: &mut Engine, scope: &QuotaScope, method: AuthMethod) -> ConnectionId {
    e.authenticate(90, scope.clone(), method, "/opt/cli".into());
    let id = *e.auth.keys().next().unwrap();
    e.host_event(HostEvent::Spawned { connection: id, executable: "/opt/cli".into() });
    id
}

#[test]
fn qwen_browser_rechecks_only_a_completed_flow_in_the_requested_environment() {
    for target in [Target::Local, Target::wsl("guid", "Ubuntu", "user")] {
        for expected in [AuthResult::Recheck, AuthResult::Cancelled, AuthResult::Expired, AuthResult::BrowserFailed, AuthResult::Denied, AuthResult::Failed] {
            let (mut e, log, scope) = auth_engine(target.clone(), ProviderKind::Qwen);
            let id = begin(&mut e, &scope, AuthMethod::Browser);
            assert_eq!(log.requests().last().unwrap()["op"], "login");
            if expected == AuthResult::Failed {
                reply(&mut e, id, json!({"type":"login","status":"authorized"}));
            } else {
                let url = if expected == AuthResult::BrowserFailed { "https://chat.qwen.ai.invalid/authorize?user_code=TEST" } else { "https://chat.qwen.ai/authorize?user_code=TEST" };
                reply(&mut e, id, json!({"type":"login","status":"pending","url":url}));
                match expected {
                    AuthResult::Cancelled => e.cancel_authentication(90),
                    AuthResult::Expired => reply(&mut e, id, json!({"type":"login","status":"expired"})),
                    AuthResult::Denied => reply(&mut e, id, json!({"type":"login","status":"denied"})),
                    _ => {}
                }
                reply(&mut e, id, json!({"type":"login","status":"authorized"}));
            }
            assert!(e.auth.is_empty());
            assert_eq!(e.processes.values().any(|p| p.scope == scope && p.probe_until.is_some()), expected == AuthResult::Recheck);
            let ui = log.ui.lock().unwrap();
            assert!(ui.iter().any(|event| matches!(event,Update::Authentication{request:90,result} if *result==expected)));
            assert!(!format!("{ui:?}").contains("user_code"));
        }
    }
}

#[test]
fn codex_browser_login_is_one_instance_and_checks_completion_and_account_again() {
    for target in [Target::Local, Target::wsl("guid", "Ubuntu", "user")] {
        let (mut e, log, scope) = auth_engine(target, ProviderKind::Codex);
        let id = begin(&mut e, &scope, AuthMethod::Browser);
        e.authenticate(91, scope.clone(), AuthMethod::Device, "/opt/cli".into());
        assert_eq!(e.auth.len(), 1);
        assert!(log.ui.lock().unwrap().iter().any(|u| matches!(u, Update::Authentication { request: 91, result: AuthResult::Busy })));
        reply(&mut e, id, json!({"id":1,"result":{}}));
        reply(&mut e, id, json!({"id":2,"result":{"account":null,"requiresOpenaiAuth":true}}));
        assert_eq!(log.requests().last().unwrap()["method"], "account/login/start");
        reply(&mut e, id, json!({"id":3,"result":{"authUrl":"https://auth.openai.com/fixture","loginId":"fixture"}}));
        reply(&mut e, id, json!({"method":"account/login/completed","params":{"loginId":"other","success":true}}));
        assert_eq!(log.requests().last().unwrap()["method"], "account/login/start");
        reply(&mut e, id, json!({"method":"account/login/completed","params":{"loginId":"fixture","success":true}}));
        assert_eq!(log.requests().last().unwrap()["method"], "account/read");
        assert!(log.lines().iter().all(|(connection, _)| *connection == id));
        reply(&mut e, id, json!({"id":4,"result":{"account":{"type":"chatgpt"}}}));
        assert!(e.auth.is_empty());
        assert!(e.processes.values().any(|p| p.scope == scope && p.probe_until.is_some()));
        assert!(!format!("{:?}", log.ui.lock().unwrap()).contains("auth.openai.com"));
    }
}

#[test]
fn codex_login_failure_cancellation_and_changed_profile_never_publish_success() {
    for expected in [AuthResult::Cancelled, AuthResult::BrowserFailed, AuthResult::Denied, AuthResult::Expired, AuthResult::Offline, AuthResult::TimedOut, AuthResult::Changed] {
        let (mut e, log, scope) = auth_engine(Target::Local, ProviderKind::Codex);
        let id = begin(&mut e, &scope, AuthMethod::Browser);
        reply(&mut e, id, json!({"id":1,"result":{}}));
        reply(&mut e, id, json!({"id":2,"result":{"account":null,"requiresOpenaiAuth":true}}));
        match expected {
            AuthResult::Cancelled => {
                reply(&mut e, id, json!({"id":3,"result":{"authUrl":"https://auth.openai.com/fixture","loginId":"fixture"}}));
                e.cancel_authentication(90);
                assert_eq!(log.requests().last().unwrap()["method"], "account/login/cancel");
            }
            AuthResult::BrowserFailed => reply(&mut e, id, json!({"id":3,"result":{"authUrl":"https://auth.openai.com.example.invalid/","loginId":"fixture"}})),
            AuthResult::Denied => reply(&mut e, id, json!({"id":3,"error":{"code":403}})),
            AuthResult::Expired => reply(&mut e, id, json!({"id":3,"error":{"code":401}})),
            AuthResult::Offline => reply(&mut e, id, json!({"id":3,"error":{"message":"network unavailable"}})),
            AuthResult::TimedOut => {
                e.now += Duration::from_secs(301);
                e.expire_authentication();
            }
            AuthResult::Changed => {
                e.settings.provider_paths.push((scope.provider, scope.target, "/other".into()));
                e.expire_authentication();
            }
            _ => unreachable!(),
        }
        reply(&mut e, id, json!({"method":"account/login/completed","params":{"loginId":"fixture","success":true}}));
        assert!(e.auth.is_empty() && e.processes.is_empty());
        assert!(log.ui.lock().unwrap().iter().any(|u| matches!(u,Update::Authentication{request:90,result} if *result==expected)));
    }
}

#[test]
fn existing_cli_login_is_checked_without_launching_another_interactive_flow() {
    for (provider, method, args) in [(ProviderKind::Codex, AuthMethod::Device, ["login", "status"]), (ProviderKind::Claude, AuthMethod::Terminal, ["auth", "status"])] {
        let (mut e, log, scope) = auth_engine(Target::Local, provider);
        let id = begin(&mut e, &scope, method);
        assert!(log.host.lock().unwrap().iter().any(|cmd| matches!(cmd,HostCommand::Spawn{connection,launch,..} if *connection==id && launch.args==args)));
        e.host_event(HostEvent::Exited { connection: id, code: Some(0), signal: None, stderr_tail: String::new(), truncated: false, cleanup: Cleanup::Complete });
        assert!(e.auth.is_empty());
        assert!(log.ui.lock().unwrap().iter().any(|u| matches!(u, Update::Authentication { request: 90, result: AuthResult::Recheck })));
    }
}

#[test]
fn antigravity_ready_probe_after_signed_out_does_not_wait_for_missing_usage() {
    let provider = ProviderKind::Antigravity;
    let (mut e, log, scope) = auth_engine(Target::Local, provider);
    e.quota.observe(scope.clone(), e.ms, QuotaObservation { account: None, plan: None, availability: QuotaAvailability::SignedOut, coverage: QuotaCoverage::Patch, buckets: vec![], blocked: None });
    e.recheck_provider(scope.clone());
    let connection = *e.processes.iter().find(|(_, p)| p.scope == scope && p.catalog_owner).unwrap().0;
    e.host_event(HostEvent::Spawned { connection, executable: "/opt/agy".into() });
    e.written(connection, None);
    reply(&mut e, connection, json!({"jsonrpc":"2.0","id":1,"result":{"protocolVersion":1,"agentInfo":{"name":"Antigravity ACP Server","version":"1.6.7"},"agentCapabilities":{"sessionCapabilities":{"list":{}}}}}));
    e.written(connection, None);
    reply(&mut e, connection, json!({"jsonrpc":"2.0","id":2,"result":{"sessions":[]}}));
    e.antigravity_result(connection, None);
    assert!(!e.processes.contains_key(&connection));
    assert!(matches!(last_status(&log, provider, &Target::Local), ProviderSetup::Ready { .. }));
    assert!(!log.requests().iter().any(|r| r["method"] == "session/new"));
}

#[test]
fn antigravity_login_retires_idle_sessions_and_rejects_late_identity_results() {
    let (mut e, log) = engine();
    e.settings.antigravity = true;
    let conn = start(&mut e, &log, A, ProviderKind::Antigravity);
    let scope = e.sessions[&A].scope();
    assert_eq!(e.processes[&conn].account_tag(), Some(17));
    let login = begin(&mut e, &scope, AuthMethod::Agent("oauth-personal".into()));
    assert!(!e.processes.contains_key(&conn));
    assert_ne!(conn, login);
    e.agy_identity(conn, Ok(Some(99)));
    assert!(e.sessions[&A].connection().is_none());
    assert!(e.auth.contains_key(&login));
    e.cancel_authentication(90);
    assert!(e.auth.is_empty());
}

#[test]
fn all_acp_profiles_revalidate_agent_methods_and_reprobe_without_prompting() {
    for provider in ProviderKind::all_providers().filter(|p| p.uses_acp()) {
        let (mut e, log, scope) = auth_engine(Target::Local, provider);
        let method = if provider == ProviderKind::Antigravity { "oauth-personal" } else { "test-login" };
        let id = begin(&mut e, &scope, AuthMethod::Agent(method.into()));
        let mut result = json!({"protocolVersion":1,"authMethods":[{"id":method,"name":"Sign in"}]});
        if provider == ProviderKind::Antigravity {
            result["agentInfo"] = json!({"name":"Antigravity ACP Server","version":"1.6.7"});
        }
        reply(&mut e, id, json!({"jsonrpc":"2.0","id":1,"result":result}));
        let sent = log.requests();
        assert_eq!(sent.last().unwrap()["method"], "authenticate");
        assert_eq!(sent.last().unwrap()["params"]["methodId"], method);
        reply(&mut e, id, json!({"jsonrpc":"2.0","id":2,"result":{}}));
        assert!(e.auth.is_empty());
        assert!(e.processes.values().any(|p| p.scope == scope && p.probe_until.is_some()));
    }
}

#[test]
fn sign_in_blocks_new_turns_only_in_the_authenticating_profile() {
    let (mut e, log, scope) = auth_engine(Target::Local, ProviderKind::Codex);
    open(&mut e, A, ProviderKind::Codex);
    let separate = QuotaScope { login: Some(73), ..scope.clone() };
    e.settings.logins.push(syntra_core::quota::SavedLogin { scope: separate.clone(), preferred: false, name: "Work".into() });
    let mut profile = meta(B, ProviderKind::Codex);
    Arc::make_mut(&mut profile.history).login = separate.login;
    e.effect(Effect::OpenSession { meta: profile, open: Open::New { wanted: "profile".into() } });
    begin(&mut e, &scope, AuthMethod::Browser);
    e.effect(Effect::Submit(submit(A)));
    e.submit(submit(A));
    assert!(e.sessions[&A].connection().is_none());
    assert!(!log.store.lock().unwrap().iter().any(|(_, w)| matches!(w, Write::Submit { .. })));
    e.effect(Effect::Submit(submit(B)));
    assert!(e.sessions[&B].connection().is_some());
    e.cancel_authentication(90);
    e.effect(Effect::Submit(submit(A)));
    assert!(e.sessions[&A].connection().is_some());
}

#[test]
fn zcode_starts_only_the_local_account_sign_in() {
    for target in [Target::Local, Target::wsl("guid", "Ubuntu", "user")] {
        for method in [AuthMethod::Terminal, AuthMethod::Browser, AuthMethod::Device] {
            if target.is_local() && method == AuthMethod::Browser {
                continue;
            }
            let (mut e, log, scope) = auth_engine(target.clone(), ProviderKind::ZCode);
            e.settings.zcode = true;
            log.host.lock().unwrap().clear();
            e.authenticate(90, scope, method, "/opt/cli".into());
            assert!(e.auth.is_empty());
            assert!(log.ui.lock().unwrap().iter().any(|u| matches!(u, Update::Authentication { request: 90, result: AuthResult::Unsupported })));
            assert!(!log.host.lock().unwrap().iter().any(|cmd| matches!(cmd, HostCommand::Spawn { .. })));
        }
    }
}

#[test]
fn zcode_account_login_follows_only_its_own_sign_in_page_and_rechecks_after_success() {
    const PAGE: &str = "https://chat.z.ai/api/oauth/authorize?client_id=fixture";
    let exit = |connection, code| HostEvent::Exited { connection, code: Some(code), signal: None, stderr_tail: String::new(), truncated: false, cleanup: Cleanup::Complete };
    for (page, code, expected) in [(PAGE, 0, AuthResult::Recheck), (PAGE, 1, AuthResult::Failed), ("https://chat.z.ai.example.invalid/api/oauth/authorize?client_id=fixture", 0, AuthResult::Failed)] {
        let (mut e, log, scope) = auth_engine(Target::Local, ProviderKind::ZCode);
        e.settings.zcode = true;
        let id = begin(&mut e, &scope, AuthMethod::Browser);
        assert!(log.host.lock().unwrap().iter().any(|cmd| matches!(cmd, HostCommand::Spawn { connection, launch, .. } if *connection == id && launch.args == ["login", "zai", "--no-browser"])));
        for line in ["Open this URL to sign in:", page, ""] {
            e.host_event(HostEvent::Line { connection: id, bytes: line.as_bytes().to_vec() });
        }
        assert!(e.auth.contains_key(&id) && log.lines().is_empty());
        e.host_event(exit(id, code));
        assert!(e.auth.is_empty());
        let shown = log.ui.lock().unwrap();
        assert!(shown.iter().any(|u| matches!(u, Update::Authentication { request: 90, result } if *result == expected)), "{expected:?}");
        assert!(!format!("{shown:?}").contains("client_id"));
    }
}

#[test]
fn zcode_account_login_is_refused_in_wsl_and_without_the_desktop_application() {
    let (mut e, log, scope) = auth_engine(Target::wsl("guid", "Ubuntu", "user"), ProviderKind::ZCode);
    e.settings.zcode = true;
    e.authenticate(90, scope, AuthMethod::Browser, "/opt/cli".into());
    assert!(e.auth.is_empty());
    assert!(log.ui.lock().unwrap().iter().any(|u| matches!(u, Update::Authentication { request: 90, result: AuthResult::Unsupported })));
    let (mut e, log, scope) = auth_engine(Target::Local, ProviderKind::ZCode);
    e.settings.zcode = true;
    e.authenticate(90, scope, AuthMethod::Browser, "/opt/cli".into());
    let id = *e.auth.keys().next().unwrap();
    e.host_event(HostEvent::SpawnFailed { connection: id, error: syntra_host::proto::HostError { kind: syntra_host::proto::HostErrorKind::Unsupported, message: "zcode account unavailable".into() } });
    assert!(e.auth.is_empty());
    assert!(log.ui.lock().unwrap().iter().any(|u| matches!(u, Update::Authentication { request: 90, result: AuthResult::Unsupported })));
}
