use super::*;
use serde_json::{Value, json};

fn reply(e: &mut Engine, connection: ConnectionId, value: Value) {
    e.host_event(HostEvent::Line { connection, bytes: serde_json::to_vec(&value).unwrap() });
}

fn last_status(log: &Log, provider: ProviderKind, target: &Target) -> ProviderSetup {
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
        for provider in ProviderKind::ALL {
            let connection = *e.processes.iter().find(|(_, p)| p.scope.provider == provider).unwrap().0;
            let executable = match provider {
                ProviderKind::Acp(_) => unreachable!(),
                ProviderKind::Claude => "/opt/cli/claude",
                ProviderKind::Codex => "/opt/cli/codex",
            };
            e.host_event(HostEvent::Spawned { connection, executable: executable.into() });
            e.written(connection, None);
            assert_eq!(last_status(&log, provider, &target), ProviderSetup::Checking);
            match provider {
                ProviderKind::Acp(_) => unreachable!(),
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
    for provider in ProviderKind::ALL {
        let connection = *e.processes.iter().find(|(_, p)| p.scope.provider == provider).unwrap().0;
        e.host_event(HostEvent::Spawned { connection, executable: "/bin/cli".into() });
        e.written(connection, None);
        match provider {
            ProviderKind::Acp(_) => unreachable!(),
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
    for provider in ProviderKind::ALL {
        let connection = *e.processes.iter().find(|(_, p)| p.scope.provider == provider).unwrap().0;
        e.host_event(HostEvent::Spawned { connection, executable: "/bin/cli".into() });
        e.written(connection, None);
        match provider {
            ProviderKind::Acp(_) => unreachable!(),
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

use syntra_ui::effect::{AuthResult, AuthMethod};

fn auth_engine(target: Target, provider: ProviderKind) -> (Engine, Arc<Log>, QuotaScope) {
    let (mut e, log) = engine();
    e.ports.adapters = Box::new(crate::boot::Adapters);
    if let ProviderKind::Acp(agent) = provider {
        e.settings.acp.insert(agent);
    }
    e.connect(target.clone());
    let generation = e.hosts[&target].generation;
    let facts = if target.is_local() { facts() } else { TargetFacts { registration: Some("guid".into()), distro: Some("Ubuntu".into()), ..facts() } };
    e.host_event(HostEvent::Ready { generation, facts });
    (e, log, QuotaScope { provider, target, login: None })
}

fn begin(e: &mut Engine, scope: &QuotaScope, method: AuthMethod) -> ConnectionId {
    e.authenticate(90, scope.clone(), method, "/opt/cli".into());
    let id = *e.auth.keys().next().unwrap();
    e.host_event(HostEvent::Spawned { connection: id, executable: "/opt/cli".into() });
    id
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
fn all_acp_profiles_revalidate_agent_methods_and_reprobe_without_prompting() {
    for &agent in AcpAgent::ALL {
        let (mut e, log, scope) = auth_engine(Target::Local, ProviderKind::Acp(agent));
        let id = begin(&mut e, &scope, AuthMethod::Agent("test-login".into()));
        reply(&mut e, id, json!({"jsonrpc":"2.0","id":1,"result":{"protocolVersion":1,"authMethods":[{"id":"test-login","name":"Sign in"}]}}));
        let sent = log.requests();
        assert_eq!(sent.last().unwrap()["method"], "authenticate");
        assert_eq!(sent.last().unwrap()["params"]["methodId"], "test-login");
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
