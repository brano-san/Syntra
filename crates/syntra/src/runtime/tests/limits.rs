use super::*;
use serde_json::{json, Value};
use syntra_core::quota::{LimitChoice as Choice, LimitPhase as Phase, LimitPolicy as Policy};

fn interrupt(e: &mut Engine, id: SessionId, turn: &str, delay: i64) {
    stop_at_limit(e, id, turn, delay);
    allow(e);
}

thread_local! {
    static TRUSTED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

fn allow(e: &mut Engine) {
    TRUSTED.set(true);
    renew(e);
}

pub(super) fn renew(e: &mut Engine) {
    while TRUSTED.get() {
        let looks = e.looks();
        if looks.is_empty() {
            return;
        }
        for (id, token) in looks {
            e.looked(id, &token, import::Look { checked: true, ..Default::default() });
        }
    }
}

fn stop_at_limit(e: &mut Engine, id: SessionId, turn: &str, delay: i64) {
    event(e, id, AgentEvent::TurnStarted { turn: turn.into(), origin: TurnOrigin::Unknown });
    let reset = e.ms + delay;
    let signal = AgentEvent::UsageLimit(UsageLimit { turn: turn.into(), account: Some("fixture".into()), limit_id: "five_hour".into(), resets_at_ms: (delay > 0).then_some(reset), resumable: true, windows: vec![300], blocking_ids: vec![] });
    let end = AgentEvent::TurnEnded { turn: turn.into(), outcome: TurnOutcome::Failed { message: "Usage limit reached".into() } };
    for _ in 0..2 {
        event(e, id, signal.clone());
        event(e, id, end.clone());
    }
}

fn choose(e: &mut Engine, id: SessionId, choice: Choice) {
    let generation = e.quota.continuations.iter().find(|w| w.session == id).unwrap().generation.clone();
    e.effect(Effect::LimitChoice { session: id, generation, choice });
    renew(e);
}

fn setup(provider: ProviderKind, policy: Policy) -> (Engine, Arc<Log>) {
    let (mut e, log) = engine();
    log.limit_account.store(123, Ordering::Release);
    start(&mut e, &log, A, provider);
    e.settings.limit_policy = policy;
    log.hold_refresh.store(true, Ordering::Release);
    (e, log)
}

fn observation(e: &mut Engine, id: SessionId, reset: Option<i64>) {
    let bucket = QuotaBucket { id: "five_hour".into(), window_minutes: Some(300), name: None, status: if reset.is_some() { BucketStatus::Exhausted } else { BucketStatus::Normal }, resets_at_ms: reset, used_percent: Some(if reset.is_some() { 100. } else { 11. }) };
    event(e, id, AgentEvent::Quota(QuotaObservation { account: Some("fixture".into()), buckets: vec![bucket], availability: QuotaAvailability::Reported, plan: None, coverage: QuotaCoverage::Full { asked_ms: e.ms }, blocked: Some(reset.is_some()) }));
}

#[test]
fn ask_on_upgrade_and_each_interruption_without_retroactive_consent() {
    assert_eq!(Settings::default().limit_policy, Policy::Ask);
    assert_eq!(serde_json::from_str::<Settings>("{}").unwrap().limit_policy, Policy::Ask);
    for provider in [ProviderKind::Claude, ProviderKind::Codex] {
        for policy in [Policy::Nothing, Policy::Ask, Policy::Automatic] {
            let (mut e, log) = setup(provider, policy);
            let before = log.refresh.load(Ordering::Acquire);
            interrupt(&mut e, A, "one", 4000);
            let expected = match policy {
                Policy::Ask => Phase::Question,
                Policy::Automatic => Phase::Automatic,
                Policy::Nothing => Phase::Paused,
            };
            assert_eq!(e.quota.continuations[0].phase, expected);
            if policy == Policy::Ask {
                choose(&mut e, A, Choice::Cancel);
            }
            if policy == Policy::Automatic {
                e.settings.limit_policy = Policy::Ask;
                e.reconcile_limits();
            }
            e.settings.limit_policy = Policy::Automatic;
            e.reconcile_limits();
            advance(&mut e, 5000);
            assert_eq!(log.refresh.load(Ordering::Acquire), before);
            assert!(log.commands.lock().unwrap().is_empty());
            assert_eq!(e.quota.continuations[0].phase, Phase::Paused);
            let persisted = serde_json::to_string(&e.quota).unwrap();
            assert_eq!(serde_json::from_str::<QuotaCache>(&persisted).unwrap(), e.quota);
        }
    }
}

#[test]
fn a_new_reset_moves_the_deadline_and_duplicate_acknowledgements_are_safe() {
    for provider in [ProviderKind::Claude, ProviderKind::Codex] {
        let (mut e, log) = setup(provider, Policy::Ask);
        let before = log.refresh.load(Ordering::Acquire);
        interrupt(&mut e, A, "one", 4000);
        advance(&mut e, 1000);
        choose(&mut e, A, Choice::Schedule);
        let at = e.ms + 6000;
        observation(&mut e, A, Some(at));
        advance(&mut e, 5999);
        assert_eq!(log.refresh.load(Ordering::Acquire), before);
        advance(&mut e, 1);
        assert_eq!(log.refresh.load(Ordering::Acquire), before + 1);
        allow(&mut e);
        observation(&mut e, A, None);
        assert_eq!(e.quota.continuations[0].phase, Phase::Dispatching);
        let ticket = log.ticket(|w| matches!(w, Write::Reserve(..)));
        assert!(log.commands.lock().unwrap().is_empty());
        ack(&mut e, ticket);
        ack(&mut e, ticket);
        advance(&mut e, 5000);
        observation(&mut e, A, None);
        let key = match log.commands.lock().unwrap().as_slice() {
            [(A, AgentCommand::Send { message, text, .. })] if text.starts_with("Continue the interrupted task") => message.clone(),
            other => panic!("{other:?}"),
        };
        event(&mut e, A, AgentEvent::TurnStarted { turn: "retry".into(), origin: TurnOrigin::User { message: key } });
        interrupt(&mut e, A, "retry", 2000);
        advance(&mut e, 120000);
        assert_eq!(e.quota.continuations[0].phase, Phase::Review);
        assert_eq!(log.commands.lock().unwrap().len(), 1);
    }
}

#[test]
fn storage_race_never_authorizes_a_changed_chat_or_lost_consent() {
    for case in 0..8 {
        let (mut e, log) = setup(ProviderKind::Codex, Policy::Automatic);
        interrupt(&mut e, A, "one", 4000);
        advance(&mut e, 78000);
        observation(&mut e, A, None);
        let ticket = log.ticket(|w| matches!(w, Write::Reserve(..)));
        match case {
            0 => e.effect(Effect::DeleteSession { session: A }),
            1 => e.effect(Effect::EditSession { session: A, edit: SessionEdit::Archived(true) }),
            2 => {
                e.settings.limit_policy = Policy::Nothing;
                e.reconcile_limits();
            }
            3 => {
                log.limit_account.store(456, Ordering::Release);
            }
            4 => e.sessions.get_mut(&A).unwrap().meta.settings.model = Some("other".into()),
            5 => e.effect(Effect::Submit(submit(A))),
            6 => {
                let conn = e.sessions[&A].connection().unwrap();
                event(&mut e, A, AgentEvent::ApprovalRequested(question(conn)));
            }
            _ => e.effect(Effect::ClearSession { session: A, connection: e.sessions[&A].connection(), turn: None, revision: e.sessions[&A].published }),
        }
        ack(&mut e, ticket);
        assert!(log.commands.lock().unwrap().is_empty(), "{case}");
        if case == 6 {
            assert_eq!(e.sessions[&A].state.status().approvals.len(), 1);
        }
    }
}

#[test]
fn inconclusive_quota_and_dropped_reservation_never_emit_a_send() {
    for case in 0..4 {
        let (mut e, log) = setup(ProviderKind::Claude, Policy::Automatic);
        interrupt(&mut e, A, "one", if case == 0 { 0 } else { 1000 });
        advance(&mut e, 1500);
        let asked_ms = e.ms;
        match case {
            0 => assert_eq!(e.quota.continuations[0].phase, Phase::Automatic),
            1 => event(&mut e, A, AgentEvent::Quota(QuotaObservation { account: Some("fixture".into()), buckets: vec![], availability: QuotaAvailability::Reported, plan: None, coverage: QuotaCoverage::Full { asked_ms }, blocked: None })),
            2 => {
                observation(&mut e, A, None);
                e.ack(Ack { ticket: log.ticket(|w| matches!(w, Write::Reserve(..))), result: Err(Error::Closed) });
            }
            _ => advance(&mut e, 32000),
        }
        assert!(log.commands.lock().unwrap().is_empty());
        assert_eq!(e.quota.continuations[0].phase, if matches!(case, 0 | 3) { Phase::Automatic } else { Phase::Review });
    }
}

#[test]
fn an_approval_while_the_pipe_is_busy_rejects_the_unsent_continuation() {
    let (mut e, log) = setup(ProviderKind::Codex, Policy::Automatic);
    interrupt(&mut e, A, "one", 1000);
    advance(&mut e, 1000);
    observation(&mut e, A, None);
    let conn = e.sessions[&A].connection().unwrap();
    e.processes.get_mut(&conn).unwrap().writing = Some((None, None, None));
    ack(&mut e, log.ticket(|w| matches!(w, Write::Reserve(..))));
    assert!(e.sessions[&A].continuation_key.is_some());
    event(&mut e, A, AgentEvent::ApprovalRequested(question(conn)));
    e.written(conn, None);
    advance(&mut e, 60000);
    assert_eq!(e.quota.continuations[0].phase, Phase::Review);
    assert!(e.sessions[&A].continuation_key.is_none());
    assert!(e.sessions[&A].waiting.is_none());
    assert_eq!(e.sessions[&A].state.status().approvals.len(), 1);
    assert!(!log.host.lock().unwrap().iter().any(|c| matches!(c, HostCommand::Write {bytes,..} if bytes.as_slice() == b"send")));
}

#[test]
fn an_unfinished_or_unconfirmed_edit_requires_review() {
    for unknown in [false, true] {
        let (mut e, log) = setup(ProviderKind::Claude, Policy::Automatic);
        event(&mut e, A, AgentEvent::TurnStarted { turn: "one".into(), origin: TurnOrigin::Unknown });
        event(&mut e, A, AgentEvent::OperationStarted { key: "edit".into(), operation: Operation { kind: OperationKind::Edit, invocation: None, title: "Edit".into(), input: None, cwd: None, paths: vec![], background: false } });
        if unknown {
            event(&mut e, A, AgentEvent::OperationFinished { key: "edit".into(), result: OperationResult { status: OperationStatus::Unknown, ..OperationResult::running() } });
        }
        interrupt(&mut e, A, "one", 1000);
        advance(&mut e, 5000);
        assert_eq!(e.quota.continuations[0].phase, Phase::Review);
        assert!(log.commands.lock().unwrap().is_empty());
    }
}

#[test]
fn a_shared_account_staggers_two_chats_and_only_the_due_chat_can_send() {
    let (mut e, log) = setup(ProviderKind::Claude, Policy::Automatic);
    start(&mut e, &log, B, ProviderKind::Claude);
    interrupt(&mut e, A, "first", 1000);
    interrupt(&mut e, B, "second", 1000);
    let before = log.refresh.load(Ordering::Acquire);
    advance(&mut e, 1000);
    observation(&mut e, A, None);
    ack(&mut e, log.ticket(|w| matches!(w, Write::Reserve(A, ..))));
    advance(&mut e, 1999);
    assert_eq!(log.refresh.load(Ordering::Acquire), before + 1);
    assert_eq!(log.commands.lock().unwrap().len(), 1);
    advance(&mut e, 1);
    assert_eq!(log.refresh.load(Ordering::Acquire), before + 2);
    observation(&mut e, B, None);
    ack(&mut e, log.ticket(|w| matches!(w, Write::Reserve(B, ..))));
    assert!(matches!(log.commands.lock().unwrap().as_slice(), [(A, AgentCommand::Send { .. }), (B, AgentCommand::Send { .. })]));
}

#[test]
fn unknown_reset_needs_a_full_observation_and_a_second_check_in_the_original_chat() {
    for consent in [false, true] {
        let (mut e, log) = setup(ProviderKind::Claude, Policy::Ask);
        interrupt(&mut e, A, "one", 0);
        if consent {
            choose(&mut e, A, Choice::Schedule);
        }
        let before = log.refresh.load(Ordering::Acquire);
        advance(&mut e, 5000);
        assert_eq!(log.refresh.load(Ordering::Acquire), before);
        let asked_ms = e.ms;
        let bucket = QuotaBucket { id: "five_hour".into(), name: None, window_minutes: Some(300), status: BucketStatus::Exhausted, used_percent: Some(100.), resets_at_ms: None };
        event(&mut e, A, AgentEvent::Quota(QuotaObservation { account: Some("fixture".into()), plan: None, availability: QuotaAvailability::Reported, buckets: vec![bucket], blocked: Some(true), coverage: QuotaCoverage::Full { asked_ms } }));
        advance(&mut e, 1000);
        assert_eq!(e.quota.continuations[0].phase, if consent { Phase::Consented } else { Phase::Question });
        observation(&mut e, A, None);
        advance(&mut e, 5);
        assert_eq!(log.refresh.load(Ordering::Acquire), before + usize::from(consent));
        assert!(log.lines().is_empty());
        allow(&mut e);
        observation(&mut e, A, None);
        if consent {
            ack(&mut e, log.ticket(|w| matches!(w, Write::Reserve(..))));
        }
        assert_eq!(log.lines().len(), usize::from(consent));
    }
}

#[test]
fn a_running_agent_prevents_automatic_dispatch_and_the_queue_is_preserved_in_both_paths() {
    for running in [false, true] {
        let (mut e, log) = setup(ProviderKind::Codex, Policy::Automatic);
        event(&mut e, A, AgentEvent::TurnStarted { turn: "one".into(), origin: TurnOrigin::Unknown });
        super::queue::committed(&mut e, &log, A, "later");
        if running {
            event(
                &mut e,
                A,
                AgentEvent::WorkerUpserted(Worker {
                    id: "worker".into(),
                    run: 1,
                    kind: WorkerKind::Agent,
                    parent: None,
                    operation: None,
                    title: "working".into(),
                    role: None,
                    status: WorkerStatus::Running,
                    started_ms: None,
                    ended_ms: None,
                    summary: None,
                    output_path: None,
                    can_stop: true,
                    can_message: false,
                }),
            );
        }
        interrupt(&mut e, A, "one", 1000);
        advance(&mut e, 2000);
        observation(&mut e, A, None);
        if running {
            assert_eq!(e.quota.continuations[0].phase, Phase::Review);
            assert!(log.lines().is_empty());
        } else {
            ack(&mut e, log.ticket(|w| matches!(w, Write::Reserve(..))));
            event(&mut e, A, AgentEvent::TurnStarted { turn: "next".into(), origin: TurnOrigin::Unknown });
            event(&mut e, A, AgentEvent::TurnEnded { turn: "next".into(), outcome: TurnOutcome::Completed });
            advance(&mut e, 5000);
            assert_eq!(log.lines().len(), 1);
        }
        let view = super::queue::view(&log, A);
        assert_eq!(view.items[0].draft.text, "later");
        assert_eq!(view.pause, Some(QueuePause::Error));
    }
}

#[test]
fn crash_at_either_side_of_dispatch_never_replays_a_reserved_attempt() {
    for sent in [false, true] {
        let (mut e, log) = setup(ProviderKind::Codex, Policy::Automatic);
        interrupt(&mut e, A, "one", 1000);
        advance(&mut e, 2000);
        observation(&mut e, A, None);
        if sent {
            ack(&mut e, log.ticket(|w| matches!(w, Write::Reserve(..))));
            event(&mut e, A, AgentEvent::TurnStarted { turn: "continued".into(), origin: TurnOrigin::Unknown });
        }
        let (mut restored, other) = engine();
        restored.settings.limit_policy = Policy::Automatic;
        restored.quota = serde_json::from_slice(&serde_json::to_vec(&e.quota).unwrap()).unwrap();
        let next_block = restored.quota.continuations[0].blocks;
        restored.saved.insert(A, (e.sessions[&A].meta.clone(), Resume { next_block, ..Default::default() }));
        restored.restore_limits();
        advance(&mut restored, 90000);
        assert_eq!(restored.quota.continuations[0].phase, Phase::Review);
        assert!(other.commands.lock().unwrap().is_empty());
        assert_eq!(log.lines().len(), usize::from(sent));
    }
}

#[test]
fn separate_logins_on_one_provider_check_only_their_own_deadlines() {
    let (mut e, log) = setup(ProviderKind::Codex, Policy::Automatic);
    let scope = QuotaScope { provider: ProviderKind::Codex, target: Target::Local, login: Some(73) };
    e.settings.logins.push(syntra_core::quota::SavedLogin { scope: scope.clone(), preferred: false, name: "other".into() });
    let mut profile = meta(B, ProviderKind::Codex);
    Arc::make_mut(&mut profile.history).login = scope.login;
    e.effect(Effect::OpenSession { meta: profile, open: Open::New { wanted: "other".into() } });
    e.reconnect(B);
    let conn = e.sessions[&B].connection().unwrap();
    e.host_event(HostEvent::Spawned { connection: conn, executable: "cli".into() });
    ack(&mut e, log.ticket(|w| matches!(w, Write::BindExternal { session: B, .. })));
    observation(&mut e, B, None);
    interrupt(&mut e, A, "one", 1000);
    interrupt(&mut e, B, "two", 2000);
    assert_ne!(e.quota.continuations[0].account, e.quota.continuations[1].account);
    advance(&mut e, 1000);
    observation(&mut e, A, None);
    ack(&mut e, log.ticket(|w| matches!(w, Write::Reserve(A, ..))));
    assert_eq!(log.lines().len(), 1);
    advance(&mut e, 1000);
    observation(&mut e, B, None);
    ack(&mut e, log.ticket(|w| matches!(w, Write::Reserve(B, ..))));
    assert_eq!(log.lines().len(), 2);
    assert_eq!(log.lines()[1].0, conn);
}

#[test]
fn reconnect_after_sleep_requires_fresh_availability_on_the_new_connection() {
    let (mut e, log) = setup(ProviderKind::Claude, Policy::Automatic);
    interrupt(&mut e, A, "one", 2000);
    let old = e.sessions[&A].connection().unwrap();
    exit(&mut e, old);
    advance(&mut e, 120000);
    let conn = e.sessions[&A].connection().unwrap();
    assert_ne!(old, conn);
    e.host_event(HostEvent::Spawned { connection: conn, executable: "cli".into() });
    observation(&mut e, A, None);
    advance(&mut e, 100);
    assert!(log.lines().is_empty());
    observation(&mut e, A, None);
    ack(&mut e, log.ticket(|w| matches!(w, Write::Reserve(A, ..))));
    assert_eq!(log.lines().len(), 1);
    assert_eq!(log.lines()[0].0, conn);
}

fn failed(e: &mut Engine, id: SessionId) {
    event(e, id, AgentEvent::Quota(QuotaObservation { account: None, buckets: vec![], availability: QuotaAvailability::Failed { reason: "offline".into() }, plan: None, coverage: QuotaCoverage::Full { asked_ms: e.ms }, blocked: None }));
}

fn restored(from: &Engine, policy: Policy) -> (Engine, Arc<Log>) {
    let (mut e, log) = engine();
    e.settings.limit_policy = policy;
    e.quota = serde_json::from_slice(&serde_json::to_vec(&from.quota).unwrap()).unwrap();
    let next_block = e.quota.continuations[0].blocks;
    e.saved.insert(A, (from.sessions[&A].meta.clone(), Resume { next_block, ..Default::default() }));
    (e, log)
}

#[test]
fn a_failed_or_unanswered_check_keeps_the_plan_and_continues_once_later() {
    for silent in [false, true] {
        for provider in [ProviderKind::Claude, ProviderKind::Codex] {
            let (mut e, log) = setup(provider, Policy::Automatic);
            interrupt(&mut e, A, "one", 100_000);
            failed(&mut e, A);
            assert_eq!(e.quota.continuations[0].phase, Phase::Automatic);
            advance(&mut e, 100_000);
            let asked = log.refresh.load(Ordering::Acquire);
            if silent {
                advance(&mut e, 32_000);
            } else {
                failed(&mut e, A);
            }
            assert_eq!(e.quota.continuations[0].phase, Phase::Automatic);
            advance(&mut e, 50_000);
            assert_eq!(log.refresh.load(Ordering::Acquire), asked);
            for _ in 0..200 {
                advance(&mut e, 1000);
                if log.refresh.load(Ordering::Acquire) > asked {
                    break;
                }
            }
            assert_eq!(log.refresh.load(Ordering::Acquire), asked + 1);
            assert!(log.commands.lock().unwrap().is_empty());
            observation(&mut e, A, None);
            ack(&mut e, log.ticket(|w| matches!(w, Write::Reserve(..))));
            advance(&mut e, 600_000);
            assert_eq!(log.commands.lock().unwrap().len(), 1);
        }
    }
}

#[test]
fn checks_that_never_succeed_stop_with_a_request_for_review() {
    let (mut e, log) = setup(ProviderKind::Codex, Policy::Automatic);
    interrupt(&mut e, A, "one", 1000);
    let before = log.refresh.load(Ordering::Acquire);
    for _ in 0..6 * 60 * 6 {
        advance(&mut e, 10_000);
        failed(&mut e, A);
    }
    assert_eq!(e.quota.continuations[0].phase, Phase::Review);
    let checks = log.refresh.load(Ordering::Acquire) - before;
    assert!((2..=40).contains(&checks), "{checks}");
    assert!(log.commands.lock().unwrap().is_empty());
}

#[test]
fn an_updated_cli_does_not_cancel_the_plan() {
    let (mut e, log) = setup(ProviderKind::Claude, Policy::Automatic);
    interrupt(&mut e, A, "one", 1000);
    e.quota.continuations[0].version = Some("0.0.1-old".into());
    advance(&mut e, 1000);
    observation(&mut e, A, None);
    ack(&mut e, log.ticket(|w| matches!(w, Write::Reserve(..))));
    assert_eq!(log.commands.lock().unwrap().len(), 1);
}

#[test]
fn a_paused_review_can_be_continued_by_the_user() {
    let (mut e, log) = setup(ProviderKind::Codex, Policy::Automatic);
    interrupt(&mut e, A, "one", 1000);
    e.quota.continuations[0].phase = Phase::Review;
    advance(&mut e, 2000);
    assert!(log.commands.lock().unwrap().is_empty());
    choose(&mut e, A, Choice::Resume);
    ack(&mut e, log.ticket(|w| matches!(w, Write::Reserve(..))));
    assert_eq!(log.commands.lock().unwrap().len(), 1);
}

#[test]
fn the_sent_instruction_is_recorded_in_the_chat_and_choices_are_saved_durably() {
    let (mut e, log) = setup(ProviderKind::Codex, Policy::Automatic);
    interrupt(&mut e, A, "one", 1000);
    advance(&mut e, 1000);
    observation(&mut e, A, None);
    ack(&mut e, log.ticket(|w| matches!(w, Write::Reserve(..))));
    let (key, sent) = match log.commands.lock().unwrap().as_slice() {
        [(A, AgentCommand::Send { message, text, .. })] => (message.clone(), text.to_string()),
        other => panic!("{other:?}"),
    };
    event(&mut e, A, AgentEvent::TurnStarted { turn: "next".into(), origin: TurnOrigin::User { message: key } });
    assert!(e.sessions[&A].state.transcript().live().any(|b| matches!(&b.body, Body::Notice { detail: Some(detail), .. } if *detail == sent)));
    let (mut e, log) = setup(ProviderKind::Codex, Policy::Ask);
    interrupt(&mut e, A, "one", 1000);
    choose(&mut e, A, Choice::Cancel);
    let ticket = log.ticket(|w| matches!(w, Write::Limits(cache) if cache.continuations[0].phase == Phase::Paused));
    ack(&mut e, ticket);
}

fn live(provider: ProviderKind) -> (Engine, Arc<Log>, ConnectionId, usize) {
    let (mut e, log) = setup(provider, Policy::Automatic);
    let conn = e.sessions[&A].connection().unwrap();
    let mut out = Outbox::default();
    let mut adapter: Box<dyn Adapter> = match provider {
        ProviderKind::Claude => Box::new(syntra_providers::claude::ClaudeAdapter::new(conn, A, e.sessions[&A].spec())),
        _ => Box::new(syntra_providers::codex::CodexAdapter::new(conn, Target::Local)),
    };
    if provider == ProviderKind::Codex {
        adapter.attach(A, e.sessions[&A].spec(), &mut out);
    }
    adapter.set_prompt_suggestions(e.settings.prompt_suggestions);
    adapter.started(0, &mut out);
    let external = &e.sessions[&A].state.status().ready.as_ref().unwrap().external_id;
    let mut written = 0;
    while let Some(line) = out.lines.get(written) {
        let rpc: Value = serde_json::from_slice(&line.bytes).unwrap();
        written += 1;
        let result = match name(&rpc) {
            "thread/start" | "thread/resume" => json!({"thread":{"id":external.as_str()}}),
            "model/list" => json!({"data":[]}),
            _ => match healthy(&rpc) {
                Some(result) => result,
                None => continue,
            },
        };
        adapter.line(1, success(&rpc, result).to_string().as_bytes(), &mut out);
    }
    assert!(adapter.continuation_account().is_some());
    Arc::make_mut(&mut e.sessions.get_mut(&A).unwrap().meta.history).account = adapter.account_tag();
    e.processes.get_mut(&conn).unwrap().adapter = adapter;
    let sent = log.lines().len();
    interrupt(&mut e, A, "one", 100_000);
    e.quota.continuations[0].limit.account = Some(if provider == ProviderKind::Claude { "verified:owner:org:max" } else { "fixture" }.into());
    (e, log, conn, sent)
}

fn name(rpc: &Value) -> &str {
    rpc["method"].as_str().or_else(|| rpc["request"]["subtype"].as_str()).or_else(|| rpc["type"].as_str()).unwrap()
}

fn success(rpc: &Value, result: Value) -> Value {
    match rpc["request_id"].as_str() {
        Some(id) => json!({"type":"control_response","response":{"subtype":"success","request_id":id,"response":result}}),
        None => json!({"id":rpc["id"],"result":result}),
    }
}

fn healthy(rpc: &Value) -> Option<Value> {
    Some(match name(rpc) {
        "initialize" => json!({"stored_login_organization_uuid":"org","capabilities":["get_usage_detached_v1"],"account":{"accountId":"owner","apiProvider":"firstParty","tokenSource":"claude.ai","subscriptionType":"max"}}),
        "account/read" => json!({"account":{"type":"chatgpt","planType":"pro","email":"sample@example.invalid"}}),
        "account/rateLimits/read" => json!({"accountId":"fixture","rateLimits":{"limitId":"five_hour","primary":{"usedPercent":11,"windowDurationMins":300}}}),
        "get_usage" => json!({"rate_limits_available":true,"rate_limits":{"five_hour":{"utilization":11}}}),
        _ => return None,
    })
}

fn exchange(e: &mut Engine, log: &Log, conn: ConnectionId, sent: &mut usize, reply: impl Fn(&Value) -> Option<Value>) -> Vec<Value> {
    let mut seen = Vec::new();
    while let Some((_, bytes)) = log.lines().get(*sent).cloned() {
        *sent += 1;
        if let Some((_, tag, _)) = e.processes[&conn].writing.clone() {
            e.host_event(HostEvent::Written { connection: conn, tag });
        }
        for line in bytes.split_inclusive(|b| *b == b'\n') {
            let rpc: Value = serde_json::from_slice(line).unwrap();
            if let Some(answer) = reply(&rpc) {
                e.host_event(HostEvent::Line { connection: conn, bytes: answer.to_string().into_bytes() });
            }
            if name(&rpc) != "get_context_usage" {
                seen.push(rpc);
            }
        }
    }
    seen
}

fn names(seen: &[Value]) -> Vec<&str> {
    seen.iter().map(name).collect()
}

fn continued(e: &mut Engine, log: &Log, conn: ConnectionId, sent: &mut usize) -> bool {
    ack(e, log.ticket(|w| matches!(w, Write::Reserve(..))));
    let seen = exchange(e, log, conn, sent, |_| None);
    seen.iter().filter(|rpc| rpc.to_string().contains(syntra_core::quota::CONTINUE_INSTRUCTION)).count() == 1
}

#[test]
fn a_silent_provider_is_asked_again_and_its_late_answer_is_ignored() {
    for (provider, answers_late) in [ProviderKind::Claude, ProviderKind::Codex].into_iter().flat_map(|provider| [(provider, true), (provider, false)]) {
        let (mut e, log, conn, mut sent) = live(provider);
        advance(&mut e, 100_000);
        let silent = exchange(&mut e, &log, conn, &mut sent, |_| None);
        assert_eq!(names(&silent), if provider == ProviderKind::Claude { vec!["get_usage"] } else { vec!["account/read", "account/rateLimits/read"] });
        advance(&mut e, 16_000);
        for rpc in silent.iter().filter(|_| answers_late) {
            let late = success(rpc, healthy(rpc).unwrap());
            e.host_event(HostEvent::Line { connection: conn, bytes: late.to_string().into_bytes() });
        }
        assert_eq!(e.quota.continuations[0].phase, Phase::Automatic);
        assert!(!log.store.lock().unwrap().iter().any(|(_, w)| matches!(w, Write::Reserve(..))));
        let mut asked = Vec::new();
        for _ in 0..120 {
            advance(&mut e, 1000);
            asked = exchange(&mut e, &log, conn, &mut sent, |rpc| Some(success(rpc, healthy(rpc)?)));
            if !asked.is_empty() {
                break;
            }
        }
        assert_eq!(names(&asked), names(&silent));
        assert!(continued(&mut e, &log, conn, &mut sent), "{provider:?} {answers_late}");
    }
}

#[test]
fn an_unconfirmed_codex_account_is_read_again_before_anything_is_sent() {
    let failure = |rpc: &Value| json!({"id":rpc["id"],"error":{"code":-1,"message":"offline"}});
    for limits_fail in [true, false] {
        let (mut e, log, conn, mut sent) = live(ProviderKind::Codex);
        advance(&mut e, 100_000);
        for _ in 0..2 {
            for _ in 0..200 {
                let asked = exchange(&mut e, &log, conn, &mut sent, |rpc| Some(if limits_fail || name(rpc) == "account/read" { failure(rpc) } else { success(rpc, healthy(rpc)?) }));
                if !asked.is_empty() {
                    assert_eq!(names(&asked), ["account/read", "account/rateLimits/read"]);
                    break;
                }
                advance(&mut e, 1000);
            }
            assert!(e.processes[&conn].adapter.continuation_account().is_none());
            assert_eq!(e.quota.continuations[0].phase, Phase::Automatic);
        }
        for _ in 0..400 {
            exchange(&mut e, &log, conn, &mut sent, |rpc| Some(success(rpc, healthy(rpc)?)));
            if log.store.lock().unwrap().iter().any(|(_, w)| matches!(w, Write::Reserve(..))) {
                break;
            }
            advance(&mut e, 1000);
        }
        assert!(e.processes[&conn].adapter.continuation_account().is_some());
        assert!(continued(&mut e, &log, conn, &mut sent));
    }
}

#[test]
fn continue_now_waits_for_a_confirmed_codex_account() {
    let failure = |rpc: &Value| json!({"id":rpc["id"],"error":{"code":-1,"message":"offline"}});
    let (mut e, log, conn, mut sent) = live(ProviderKind::Codex);
    advance(&mut e, 100_000);
    exchange(&mut e, &log, conn, &mut sent, |rpc| Some(failure(rpc)));
    choose(&mut e, A, Choice::Cancel);
    assert_eq!(e.quota.continuations[0].phase, Phase::Paused);
    assert!(e.processes[&conn].adapter.account_unconfirmed());
    choose(&mut e, A, Choice::Resume);
    let asked = exchange(&mut e, &log, conn, &mut sent, |rpc| Some(success(rpc, healthy(rpc)?)));
    assert_eq!(names(&asked), ["account/read", "account/rateLimits/read"]);
    assert!(!reserved(&log));
    assert_eq!(log.ui.lock().unwrap().iter().filter(|u| matches!(u, Update::Failure { session: Some(A), message } if message.contains("Nothing was sent"))).count(), 1);
    choose(&mut e, A, Choice::Resume);
    assert!(continued(&mut e, &log, conn, &mut sent));
}

#[test]
fn another_codex_account_after_a_failed_check_stops_the_plan() {
    let (mut e, log, conn, mut sent) = live(ProviderKind::Codex);
    advance(&mut e, 100_000);
    exchange(&mut e, &log, conn, &mut sent, |rpc| Some(json!({"id":rpc["id"],"error":{"code":-1,"message":"offline"}})));
    for _ in 0..200 {
        advance(&mut e, 1000);
        exchange(&mut e, &log, conn, &mut sent, |rpc| Some(success(rpc, if name(rpc) == "account/read" { json!({"account":{"type":"chatgpt","email":"other@example.invalid"}}) } else { healthy(rpc)? })));
    }
    assert!(e.quota.continuations.iter().all(|w| w.phase == Phase::Review));
    assert!(!log.store.lock().unwrap().iter().any(|(_, w)| matches!(w, Write::Reserve(..))));
}

#[test]
fn a_clock_moved_back_after_the_interruption_does_not_lose_the_check() {
    let (mut e, log) = setup(ProviderKind::Codex, Policy::Automatic);
    interrupt(&mut e, A, "one", 1000);
    e.quota.continuations[0].limit.resets_at_ms = Some(e.ms - 3_600_000);
    e.ms -= 3_600_000;
    allow(&mut e);
    advance(&mut e, 1000);
    observation(&mut e, A, None);
    ack(&mut e, log.ticket(|w| matches!(w, Write::Reserve(..))));
    assert_eq!(log.commands.lock().unwrap().len(), 1);
}

const THREAD: &str = "12345678-1000-4000-8000-000000000001";
const EARLIER: &str = "1970-01-01T00:00:00Z";
const LATER: &str = "9999-01-01T00:00:00Z";

pub(super) fn session_file(request: Request, content: &[u8], copies: usize, modified_ms: i64) -> Reply {
    use syntra_host::proto::{DirEntry, FileStat, Payload};
    let size = content.len() as u64;
    match request {
        Request::Stat { path, .. } => Reply::Stat(FileStat { directory: !path.ends_with(".jsonl"), path, size, modified_ms }),
        Request::List { path, .. } => {
            let rollout = format!("rollout-2026-01-01T00-00-00-{THREAD}.jsonl");
            let names = match path.rsplit('/').next().unwrap() {
                "projects" => (0..=copies).map(|copy| format!("-project{copy}")).collect(),
                "sessions" => vec!["2026".into()],
                "2026" => vec!["01".into()],
                "01" if path.ends_with("2026/01") => (1..=copies + 1).map(|day| format!("0{day}")).collect(),
                "01" | "02" if content != b"missing" => vec![rollout],
                "archived_sessions" => Vec::new(),
                _ if content == b"missing" => Vec::new(),
                _ => vec![format!("{THREAD}.jsonl")],
            };
            Reply::Entries { entries: names.into_iter().map(|name| DirEntry { directory: !name.ends_with(".jsonl"), name, size }).collect(), truncated: false }
        }
        Request::Read { .. } if content.starts_with(b"denied") => Reply::GitIdle,
        Request::Read { offset, limit, .. } => {
            let end = content.len().min(offset as usize + limit as usize);
            Reply::Bytes { bytes: Payload(content[offset as usize..end].to_vec()), total: size }
        }
        other => panic!("{other:?}"),
    }
}

fn prompt(provider: ProviderKind, text: &str, at: &str) -> String {
    let row = match provider {
        ProviderKind::Claude => json!({"type":"user","uuid":text,"timestamp":at,"sessionId":THREAD,"cwd":"/","message":{"role":"user","content":text}}),
        _ => json!({"type":"event_msg","timestamp":at,"payload":{"type":"user_message","message":text}}),
    };
    format!("{row}\n")
}

fn answer(provider: ProviderKind, text: &str, at: &str) -> String {
    match provider {
        ProviderKind::Claude => format!("{}\n", json!({"type":"assistant","uuid":text,"timestamp":at,"sessionId":THREAD,"cwd":"/","message":{"role":"assistant","stop_reason":"end_turn","content":[{"type":"text","text":text}]}})),
        _ => format!("{}\n{}\n", json!({"type":"event_msg","timestamp":at,"payload":{"type":"agent_message","message":text}}), json!({"type":"event_msg","timestamp":at,"payload":{"type":"task_complete"}})),
    }
}

fn compacted(provider: ProviderKind) -> String {
    let rows = match provider {
        ProviderKind::Claude => [
            json!({"type":"user","timestamp":LATER,"sessionId":THREAD,"message":{"role":"user","content":"<command-name>/compact</command-name>"}}),
            json!({"type":"user","timestamp":LATER,"sessionId":THREAD,"message":{"role":"user","content":"<local-command-stdout>Compacted</local-command-stdout>"}}),
        ],
        _ => [json!({"type":"event_msg","timestamp":LATER,"payload":{"type":"task_started"}}), json!({"type":"event_msg","timestamp":LATER,"payload":{"type":"task_complete"}})],
    };
    rows.iter().map(|row| format!("{row}\n")).collect()
}

fn first(provider: ProviderKind) -> String {
    prompt(provider, "Do it", EARLIER)
}

fn exchanged(provider: ProviderKind) -> String {
    prompt(provider, "From the terminal", LATER) + &answer(provider, "Done in the terminal", LATER)
}

fn stopped(provider: ProviderKind, policy: Policy, file: Option<String>, copies: usize) -> (Engine, Arc<Log>) {
    TRUSTED.set(false);
    let (mut e, log) = engine();
    log.session_copies.store(copies, Ordering::Release);
    log.limit_account.store(123, Ordering::Release);
    e.settings.limit_policy = policy;
    let mut meta = meta(A, provider);
    meta.external_id = Some(THREAD.into());
    e.effect(Effect::OpenSession { meta, open: Open::Resume(THREAD.into()) });
    e.effect(Effect::Reconnect { session: A });
    home(&mut e);
    let bind = || log.ticket(|w| matches!(w, Write::BindExternal { .. }));
    if provider == ProviderKind::Claude {
        ack(&mut e, bind());
    }
    spawn(&mut e);
    if provider == ProviderKind::Codex {
        ack(&mut e, bind());
    }
    log.hold_refresh.store(true, Ordering::Release);
    *log.session_file.lock().unwrap() = file;
    stop_at_limit(&mut e, A, "one", 1000);
    (e, log)
}

fn home(e: &mut Engine) {
    let generation = e.hosts[&Target::Local].generation;
    let home = if cfg!(windows) { "C:/Users/mock" } else { "/home/mock" };
    e.host_event(HostEvent::Ready { generation, facts: TargetFacts { home: home.into(), ..facts() } });
}

fn spawn(e: &mut Engine) {
    if let Some(connection) = e.sessions.get(&A).and_then(Session::connection).filter(|conn| e.processes[conn].executable.is_none()) {
        e.host_event(HostEvent::Spawned { connection, executable: "cli".into() });
    }
}

fn inspected(e: &mut Engine) {
    e.completed(e.pool.results.recv_timeout(GRACE).unwrap());
}

fn append(log: &Log, line: &str) {
    log.session_file.lock().unwrap().as_mut().unwrap().push_str(line);
}

fn touch(e: &Engine, log: &Log) {
    log.session_modified.store(e.ms as usize, Ordering::Release);
}

fn advance_after_edit(e: &mut Engine, log: &Log, ms: u64, quiet_ms: i64) {
    log.session_modified.store((e.ms + ms as i64 - quiet_ms) as usize, Ordering::Release);
    advance(e, ms);
}

fn reserved(log: &Log) -> bool {
    log.store.lock().unwrap().iter().any(|(_, w)| matches!(w, Write::Reserve(..)))
}

fn phase(e: &Engine) -> Option<Phase> {
    e.quota.continuations.first().map(|w| w.phase)
}

fn until_reserved(e: &mut Engine, log: &Log) {
    for _ in 0..16 {
        while !e.looks().is_empty() {
            inspected(e);
        }
        spawn(e);
        e.tick();
        if !e.looks().is_empty() {
            continue;
        }
        if phase(e).is_none_or(|phase| !phase.scheduled()) || e.quota.continuations[0].busy {
            return;
        }
        if e.sessions[&A].connection().is_some() {
            observation(e, A, None);
        }
        if reserved(log) {
            return;
        }
    }
}

fn settled(e: &mut Engine, log: &Log) {
    until_reserved(e, log);
    if phase(e) == Some(Phase::Dispatching) {
        ack(e, log.ticket(|w| matches!(w, Write::Reserve(..))));
        while !e.looks().is_empty() {
            inspected(e);
        }
    }
}

fn sends(log: &Log) -> usize {
    log.commands.lock().unwrap().iter().filter(|(_, command)| matches!(command, AgentCommand::Send { .. })).count()
}

fn failures(log: &Log, text: &str) -> usize {
    log.ui.lock().unwrap().iter().filter(|u| matches!(u, Update::Failure { session: Some(A), message } if message.contains(text))).count()
}

fn texts(e: &Engine) -> Vec<String> {
    let text = |block: &Block| match &block.body {
        Body::User { text, .. } => Some(text.to_string()),
        Body::Assistant { text, .. } => Some(text.to_string()),
        Body::Notice { text, .. } => Some(text.to_string()),
        _ => None,
    };
    e.sessions[&A].state.transcript().live().filter_map(text).collect()
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Outcome {
    Sent,
    SentAfterResume,
    Shown,
    Waiting,
    Paused,
}

fn outcome(e: &Engine, log: &Log, old: Option<ConnectionId>) -> Outcome {
    let connection = e.sessions[&A].connection();
    match phase(e) {
        Some(Phase::Dispatching) => {
            assert_eq!(sends(log), 1);
            if connection == old {
                Outcome::Sent
            } else {
                Outcome::SentAfterResume
            }
        }
        found => {
            assert_eq!(sends(log), 0);
            match found {
                None => {
                    assert_eq!(connection, None);
                    let texts = texts(e);
                    let end = &texts[texts.len() - 3..];
                    assert_eq!(end[..2], ["From the terminal", "Done in the terminal"]);
                    assert!(end[2].contains("continued outside Syntra"));
                    assert_eq!(texts.iter().filter(|text| text.contains("outside Syntra")).count(), 1);
                    Outcome::Shown
                }
                Some(Phase::Paused) => {
                    assert_eq!(connection, None);
                    assert_eq!(failures(log, "could not be shown here"), 1);
                    Outcome::Paused
                }
                Some(phase) => {
                    assert!(phase.scheduled() && e.quota.continuations[0].busy, "{phase:?}");
                    Outcome::Waiting
                }
            }
        }
    }
}

#[test]
fn a_reset_continues_shows_or_waits_without_a_question() {
    use Outcome::*;
    type Change = fn(ProviderKind, &str) -> Option<String>;
    let table: [(&str, usize, Change, Outcome); 14] = [
        ("unchanged", 0, |_, old| Some(old.into()), Sent),
        ("late answer", 0, |p, old| Some(old.to_owned() + &answer(p, "late", LATER)), Sent),
        ("late service records", 0, |_, old| Some(old.to_owned() + "{\"type\":\"file-history-snapshot\"}\n{\"type\":\"event_msg\",\"payload\":{\"type\":\"token_count\"}}\n{\"type\":\"future\"}\n"), Sent),
        ("broken line", 0, |_, old| Some(old.to_owned() + "{\"type\":\n"), SentAfterResume),
        ("compacted elsewhere", 0, |p, old| Some(old.to_owned() + &compacted(p)), SentAfterResume),
        ("shortened", 0, |_, old| Some(old[..old.len() / 2].to_owned() + "\n"), SentAfterResume),
        ("replaced", 0, |_, old| Some(old.replace("Do it", "Do at")), SentAfterResume),
        ("two files", 1, |_, old| Some(old.into()), SentAfterResume),
        ("continued", 0, |p, old| Some(old.to_owned() + &exchanged(p)), Shown),
        ("continued after late records", 0, |p, old| Some(old.to_owned() + &answer(p, "late", LATER) + &exchanged(p)), Shown),
        ("replaced and continued", 0, |p, old| Some(old.replace("Do it", "Do at") + &exchanged(p)), Shown),
        ("two files, continued", 1, |p, old| Some(old.to_owned() + &exchanged(p)), Shown),
        ("turn is open", 0, |p, old| Some(old.to_owned() + &prompt(p, "From the terminal", LATER)), Waiting),
        ("too long to show", 0, |p, old| Some(old.to_owned() + &exchanged(p) + &answer(p, &"long ".repeat(20_000), LATER)), Paused),
    ];
    for provider in [ProviderKind::Claude, ProviderKind::Codex] {
        for (name, copies, change, expected) in &table {
            for restart in [false, true] {
                let case = format!("{provider:?} {name} restart={restart}");
                let old = first(provider);
                let (mut e, mut log) = stopped(provider, Policy::Automatic, Some(old.clone()), 0);
                inspected(&mut e);
                assert!(e.quota.continuations[0].mark.is_some(), "{case}");
                let mut connection = e.sessions[&A].connection();
                if restart {
                    let (next, fresh) = restored(&e, Policy::Automatic);
                    let ms = e.ms;
                    (e, log) = (next, fresh);
                    e.ms = ms;
                    log.limit_account.store(123, Ordering::Release);
                    log.hold_refresh.store(true, Ordering::Release);
                    e.restore_limits();
                    connection = None;
                }
                *log.session_file.lock().unwrap() = change(provider, &old);
                log.session_copies.store(*copies, Ordering::Release);
                advance_after_edit(&mut e, &log, 5000, 0);
                if restart {
                    home(&mut e);
                }
                settled(&mut e, &log);
                let expected = if restart && *expected == Sent { SentAfterResume } else { *expected };
                assert_eq!(outcome(&e, &log, connection), expected, "{case}");
                advance(&mut e, 5000);
                assert!(sends(&log) <= 1, "{case}");
                assert!(e.quota.continuations.iter().all(|w| w.phase != Phase::Question), "{case}");
            }
        }
    }
}

#[test]
fn a_busy_session_is_checked_again_until_its_turn_ends() {
    for provider in [ProviderKind::Claude, ProviderKind::Codex] {
        let (mut e, log) = stopped(provider, Policy::Automatic, Some(first(provider)), 0);
        inspected(&mut e);
        append(&log, &prompt(provider, "From the terminal", LATER));
        advance_after_edit(&mut e, &log, 1000, 0);
        let mut looks = 0;
        for _ in 0..60 {
            touch(&e, &log);
            if !e.looks().is_empty() {
                looks += 1;
            }
            settled(&mut e, &log);
            assert_eq!(outcome(&e, &log, None), Outcome::Waiting);
            append(&log, &answer(provider, "step", LATER).replace("end_turn", "tool_use").replace("task_complete", "token_count"));
            advance(&mut e, 60_000);
        }
        assert!((8..=16).contains(&looks), "{looks}");
        *log.session_file.lock().unwrap() = Some(first(provider) + &exchanged(provider));
        for _ in 0..11 {
            touch(&e, &log);
            settled(&mut e, &log);
            advance(&mut e, 60_000);
        }
        assert_eq!(outcome(&e, &log, None), Outcome::Shown);
    }
}

#[test]
fn an_abandoned_turn_or_torn_line_does_not_block_the_chat_forever() {
    for provider in [ProviderKind::Claude, ProviderKind::Codex] {
        for (torn, quiet_ms, waits) in [(true, 60_000, true), (true, 180_000, false), (false, 60_000, true), (false, 1_860_000, false)] {
            let (mut e, log) = stopped(provider, Policy::Automatic, Some(first(provider)), 0);
            inspected(&mut e);
            append(&log, &if torn { "{\"type\":\"user\"".to_owned() } else { prompt(provider, "From the terminal", LATER) });
            advance_after_edit(&mut e, &log, 1000, quiet_ms);
            settled(&mut e, &log);
            assert_eq!(e.quota.continuations.first().is_some_and(|w| w.busy), waits, "{provider:?} {torn} {quiet_ms}");
            assert_eq!(sends(&log), usize::from(torn && !waits));
            assert_eq!(e.quota.continuations.is_empty(), !torn && !waits);
        }
    }
}

#[test]
fn a_prompt_between_the_check_and_the_send_is_caught() {
    for provider in [ProviderKind::Claude, ProviderKind::Codex] {
        for finished in [true, false] {
            let (mut e, log) = stopped(provider, Policy::Automatic, Some(first(provider)), 0);
            inspected(&mut e);
            advance(&mut e, 1000);
            until_reserved(&mut e, &log);
            assert_eq!(phase(&e), Some(Phase::Dispatching));
            touch(&e, &log);
            append(&log, &if finished { exchanged(provider) } else { prompt(provider, "From the terminal", LATER) });
            ack(&mut e, log.ticket(|w| matches!(w, Write::Reserve(..))));
            assert_eq!(sends(&log), 0);
            inspected(&mut e);
            assert_eq!(outcome(&e, &log, None), if finished { Outcome::Shown } else { Outcome::Waiting });
            let saved = log.store.lock().unwrap().iter().rev().find_map(|(_, w)| if let Write::Limits(cache) = w { Some(cache.continuations.first().map(|w| w.phase)) } else { None });
            assert_eq!(saved, Some((!finished).then_some(Phase::Automatic)));
        }
    }
}

#[test]
fn a_change_without_a_prompt_before_the_send_is_checked_again_a_few_times() {
    for provider in [ProviderKind::Claude, ProviderKind::Codex] {
        for changes in [1, 5] {
            let (mut e, log) = stopped(provider, Policy::Automatic, Some(first(provider)), 0);
            inspected(&mut e);
            let old = e.sessions[&A].connection();
            advance(&mut e, 1000);
            let mut rounds = 0;
            while sends(&log) == 0 {
                log.store.lock().unwrap().clear();
                until_reserved(&mut e, &log);
                if rounds < changes {
                    append(&log, &compacted(provider));
                }
                ack(&mut e, log.ticket(|w| matches!(w, Write::Reserve(..))));
                inspected(&mut e);
                rounds += 1;
                advance(&mut e, 600_000);
            }
            assert_eq!(rounds, changes.min(3) + 1);
            assert_eq!(outcome(&e, &log, old), Outcome::SentAfterResume);
        }
    }
}

#[test]
fn a_check_without_an_answer_continues_once_after_a_fresh_resume() {
    for last in [false, true] {
        let (mut e, log) = stopped(ProviderKind::Claude, Policy::Automatic, Some(first(ProviderKind::Claude)), 0);
        inspected(&mut e);
        let old = e.sessions[&A].connection();
        advance(&mut e, 1000);
        if last {
            until_reserved(&mut e, &log);
            ack(&mut e, log.ticket(|w| matches!(w, Write::Reserve(..))));
        }
        let late = e.pool.results.recv_timeout(GRACE).unwrap();
        assert_eq!(e.looks().len(), 1);
        advance(&mut e, 29_000);
        assert_eq!((e.looks().len(), sends(&log)), (1, 0));
        advance(&mut e, 1000);
        e.completed(late);
        if last {
            assert_eq!((sends(&log), phase(&e), e.sessions[&A].connection()), (0, Some(Phase::Automatic), None));
            log.store.lock().unwrap().clear();
            advance(&mut e, 60_000);
        }
        settled(&mut e, &log);
        assert_eq!(outcome(&e, &log, old), Outcome::SentAfterResume);
    }
}

#[test]
fn the_next_message_after_a_continued_session_uses_a_new_process() {
    for provider in [ProviderKind::Claude, ProviderKind::Codex] {
        let (mut e, log) = stopped(provider, Policy::Automatic, Some(first(provider)), 0);
        inspected(&mut e);
        let old = e.sessions[&A].connection().unwrap();
        let mut other = meta(B, provider);
        other.external_id = Some("other".into());
        e.effect(Effect::OpenSession { meta: other, open: Open::Resume("other".into()) });
        e.effect(Effect::Reconnect { session: B });
        let neighbour = e.sessions[&B].connection().unwrap();
        assert_eq!(neighbour == old, provider == ProviderKind::Codex);
        append(&log, &exchanged(provider));
        advance(&mut e, 1000);
        settled(&mut e, &log);
        assert_eq!(outcome(&e, &log, None), Outcome::Shown);
        assert_eq!(e.sessions[&B].connection(), Some(neighbour));
        e.effect(Effect::Submit(submit(A)));
        let next = e.sessions[&A].connection().unwrap();
        assert!(next != old && next != neighbour);
        assert!(matches!(&e.sessions[&A].open, Open::Resume(key) if key.as_str() == THREAD));
    }
}

#[test]
fn continue_now_uses_the_same_check() {
    for provider in [ProviderKind::Claude, ProviderKind::Codex] {
        let stopped = || {
            let (mut e, log) = stopped(provider, Policy::Ask, Some(first(provider)), 0);
            inspected(&mut e);
            choose(&mut e, A, Choice::Cancel);
            (e, log)
        };
        let (mut e, log) = stopped();
        touch(&e, &log);
        append(&log, &prompt(provider, "From the terminal", LATER));
        choose(&mut e, A, Choice::Resume);
        inspected(&mut e);
        assert_eq!((phase(&e), sends(&log), failures(&log, "in use in another program")), (Some(Phase::Paused), 0, 1));
        append(&log, &answer(provider, "Done in the terminal", LATER));
        choose(&mut e, A, Choice::Resume);
        inspected(&mut e);
        assert_eq!(outcome(&e, &log, None), Outcome::Shown);
        let (mut e, log) = stopped();
        append(&log, &(exchanged(provider) + &answer(provider, &"long ".repeat(20_000), LATER)));
        let old = e.sessions[&A].connection();
        choose(&mut e, A, Choice::Resume);
        inspected(&mut e);
        spawn(&mut e);
        e.tick();
        settled(&mut e, &log);
        assert_eq!(outcome(&e, &log, old), Outcome::SentAfterResume);
    }
}

fn dispatched(provider: ProviderKind) -> (Engine, Arc<Log>, NativeId) {
    let (mut e, log) = setup(provider, Policy::Automatic);
    interrupt(&mut e, A, "one", 4000);
    advance(&mut e, 78000);
    observation(&mut e, A, None);
    ack(&mut e, log.ticket(|w| matches!(w, Write::Reserve(..))));
    let key = log.commands.lock().unwrap().iter().find_map(|(_, c)| if let AgentCommand::Send { message, .. } = c { Some(message.clone()) } else { None }).unwrap();
    assert_eq!(phase(&e), Some(Phase::Dispatching));
    (e, log, key)
}

fn unknown(e: &mut Engine, turn: &str) {
    event(e, A, AgentEvent::TurnStarted { turn: turn.into(), origin: TurnOrigin::Unknown });
}

fn completed(e: &mut Engine, turn: &str) {
    event(e, A, AgentEvent::TurnEnded { turn: turn.into(), outcome: TurnOutcome::Completed });
}

fn continued_notices(e: &Engine) -> usize {
    texts(e).iter().filter(|t| t.contains("Continued after the usage limit")).count()
}

#[test]
fn a_background_turn_does_not_consume_the_sent_continuation() {
    for limited in [false, true] {
        let (mut e, log, key) = dispatched(ProviderKind::Claude);
        unknown(&mut e, "auto");
        assert_eq!(phase(&e), Some(Phase::Dispatching));
        event(&mut e, A, AgentEvent::BackgroundTurn { turn: "auto".into(), id: Some("worker".into()), pending: key.clone() });
        if limited {
            stop_at_limit(&mut e, A, "auto", 9000);
        } else {
            completed(&mut e, "auto");
        }
        assert_eq!(phase(&e), Some(Phase::Dispatching));
        assert_eq!(continued_notices(&e), 0);
        unknown(&mut e, "ours");
        event(&mut e, A, AgentEvent::UserTurnConfirmed { turn: "ours".into(), message: key });
        assert_eq!(phase(&e), Some(Phase::Running));
        assert_eq!(continued_notices(&e), 1);
        stop_at_limit(&mut e, A, "ours", 2000);
        assert_eq!(phase(&e), Some(Phase::Review));
        advance(&mut e, 600_000);
        assert_eq!(sends(&log), 1);
    }
}

#[test]
fn a_codex_reply_for_a_finished_turn_settles_the_continuation() {
    let (mut e, log, key) = dispatched(ProviderKind::Codex);
    let conn = e.sessions[&A].connection().unwrap();
    unknown(&mut e, "ours");
    completed(&mut e, "ours");
    assert_eq!(phase(&e), Some(Phase::Dispatching));
    e.confirm_turn(A, conn, &key, br#"{"result":{"turn":{"id":"ours"}}}"#);
    assert_eq!(phase(&e), None);
    assert_eq!(sends(&log), 1);
}

#[test]
fn an_unconfirmed_continuation_asks_for_review_and_is_never_sent_again() {
    for provider in [ProviderKind::Claude, ProviderKind::Codex] {
        let (mut e, log, key) = dispatched(provider);
        if provider == ProviderKind::Claude {
            event(&mut e, A, AgentEvent::MessageUnconfirmed { key: "other".into() });
            assert_eq!(phase(&e), Some(Phase::Dispatching));
            event(&mut e, A, AgentEvent::MessageUnconfirmed { key: key.clone() });
        } else {
            unknown(&mut e, "lost");
            completed(&mut e, "lost");
            advance(&mut e, 10_000);
        }
        assert_eq!(phase(&e), Some(Phase::Review));
        advance(&mut e, 600_000);
        assert_eq!(sends(&log), 1);
        event(&mut e, A, AgentEvent::TurnStarted { turn: "late".into(), origin: TurnOrigin::User { message: key } });
        assert_eq!(phase(&e), Some(Phase::Running));
        stop_at_limit(&mut e, A, "late", 2000);
        assert_eq!(phase(&e), Some(Phase::Review));
        advance(&mut e, 600_000);
        assert_eq!(sends(&log), 1);
    }
}

#[test]
fn a_prompt_before_the_first_read_of_the_session_is_not_missed() {
    for provider in [ProviderKind::Claude, ProviderKind::Codex] {
        let cases = [
            (exchanged(provider), Outcome::Shown),
            (answer(provider, "late", LATER) + &exchanged(provider), Outcome::Shown),
            (prompt(provider, "From the terminal", LATER), Outcome::Waiting),
            (exchanged(provider) + &answer(provider, &"long ".repeat(60_000), LATER), Outcome::Paused),
            (exchanged(provider) + &answer(provider, &"long ".repeat(1000), LATER).repeat(60), Outcome::Paused),
        ];
        for (found, expected) in cases {
            let (mut e, log) = stopped(provider, Policy::Automatic, Some(first(provider) + &found), 0);
            inspected(&mut e);
            advance_after_edit(&mut e, &log, 5000, 0);
            settled(&mut e, &log);
            assert_eq!(outcome(&e, &log, None), expected, "{provider:?}");
        }
    }
}

#[test]
fn a_message_stopped_before_its_confirmation_plans_no_continuation() {
    for stopped in [true, false] {
        for confirmed in [true, false] {
            let (mut e, log) = setup(ProviderKind::Claude, Policy::Automatic);
            let connection = e.sessions[&A].connection().unwrap();
            let sub = submit(A);
            let message = sub.message.clone();
            e.effect(Effect::Submit(sub));
            ack(&mut e, log.ticket(|w| matches!(w, Write::Submit { .. })));
            e.written(connection, Some(message.clone()));
            unknown(&mut e, "asked");
            if stopped {
                e.effect(Effect::StopDeliveryWait { session: A, connection, message: message.clone() });
            }
            let mut out = Outbox::default();
            if confirmed {
                out.emit(A, Scope::Foreground, AgentEvent::MessageAccepted { key: message.clone() });
                out.emit(A, Scope::Foreground, AgentEvent::UserTurnConfirmed { turn: "asked".into(), message });
            } else {
                out.emit(A, Scope::Foreground, AgentEvent::MessageUnconfirmed { key: message });
            }
            let limit = UsageLimit { turn: "asked".into(), account: Some("fixture".into()), limit_id: "five_hour".into(), resets_at_ms: Some(e.ms + 4000), resumable: true, windows: vec![300], blocking_ids: vec![] };
            out.emit(A, Scope::Foreground, AgentEvent::UsageLimit(limit));
            out.emit(A, Scope::Foreground, AgentEvent::TurnEnded { turn: "asked".into(), outcome: TurnOutcome::Failed { message: "Usage limit reached".into() } });
            e.route(connection, out);
            assert_eq!(phase(&e), (!stopped).then_some(Phase::Automatic), "stopped {stopped} confirmed {confirmed}");
        }
    }
}

#[test]
fn an_accepted_continuation_without_a_turn_ends_in_review() {
    for later_turn in [false, true] {
        let (mut e, log, key) = dispatched(ProviderKind::Claude);
        unknown(&mut e, "auto");
        event(&mut e, A, AgentEvent::BackgroundTurn { turn: "auto".into(), id: Some("worker".into()), pending: key.clone() });
        completed(&mut e, "auto");
        event(&mut e, A, AgentEvent::MessageAccepted { key: key.clone() });
        if later_turn {
            unknown(&mut e, "unnamed");
            advance(&mut e, 600_000);
            assert_eq!(phase(&e), Some(Phase::Dispatching));
            completed(&mut e, "unnamed");
        }
        assert!(e.deadline().is_some_and(|at| at <= e.now + Duration::from_secs(120)));
        advance(&mut e, 119_999);
        assert_eq!(phase(&e), Some(Phase::Dispatching));
        advance(&mut e, 1);
        assert_eq!(phase(&e), Some(Phase::Review));
        advance(&mut e, 600_000);
        assert_eq!(sends(&log), 1);
        event(&mut e, A, AgentEvent::TurnStarted { turn: "late".into(), origin: TurnOrigin::User { message: key } });
        assert_eq!(phase(&e), Some(Phase::Running));
        assert_eq!(sends(&log), 1);
    }
}

#[test]
fn only_an_accepted_command_that_changes_the_chat_cancels_the_plan() {
    use syntra_core::command::CodexOperation as Op;
    let codex = |op, args: &str| AgentCommand::Codex { request: 1, op, args: args.into() };
    let cases = [
        (AgentCommand::Interrupt { turn: "earlier".into() }, false, true),
        (codex(Op::Hooks, ""), false, true),
        (codex(Op::Apps, ""), false, true),
        (codex(Op::Plugins, ""), false, true),
        (codex(Op::Goal, ""), false, true),
        (codex(Op::Goal, "resume"), false, false),
        (codex(Op::Review, ""), false, false),
        (codex(Op::Review, ""), true, true),
        (AgentCommand::Compact, false, false),
        (AgentCommand::Compact, true, true),
    ];
    for (command, busy, kept) in cases {
        let (mut e, _) = setup(ProviderKind::Codex, Policy::Automatic);
        interrupt(&mut e, A, "one", 100_000);
        assert_eq!(phase(&e), Some(Phase::Automatic));
        e.sessions.get_mut(&A).unwrap().waiting = busy.then(|| "earlier".into());
        let connection = e.sessions[&A].connection().unwrap();
        let case = format!("{command:?} busy={busy}");
        e.effect(Effect::Agent(CommandEnvelope { session: A, connection, command }));
        assert_eq!(phase(&e), kept.then_some(Phase::Automatic), "{case}");
    }
}

#[test]
fn a_session_changed_elsewhere_drops_the_measured_context() {
    use syntra_core::records::SavedContext;
    let usage = ContextUsage { used_tokens: 9000, window_tokens: Some(10_000) };
    for (found, kept) in [(String::new(), true), (compacted(ProviderKind::Codex), false), (exchanged(ProviderKind::Codex), false)] {
        let (mut e, log) = stopped(ProviderKind::Codex, Policy::Automatic, Some(first(ProviderKind::Codex)), 0);
        inspected(&mut e);
        event(&mut e, A, AgentEvent::Context(usage));
        let model = e.sessions[&A].state.status().applied.as_ref().unwrap().model.clone();
        let saved = SavedContext { external: THREAD.into(), model, effective_model: None, usage };
        Arc::make_mut(&mut e.sessions.get_mut(&A).unwrap().meta.history).context = Some(saved);
        append(&log, &found);
        advance_after_edit(&mut e, &log, 5000, 0);
        settled(&mut e, &log);
        let s = &e.sessions[&A];
        assert_eq!((s.meta.history.context.is_some(), s.state.status().context.is_some()), (kept, kept), "{found}");
        if !kept {
            let stored = log.store.lock().unwrap().iter().rev().find_map(|(_, w)| if let Write::History { meta, .. } = w { Some(meta.history.context.is_some()) } else { None });
            assert_eq!(stored, Some(false));
        }
    }
}

#[test]
fn a_session_that_cannot_be_checked_continues_once_over_a_fresh_connection() {
    for provider in [ProviderKind::Claude, ProviderKind::Codex] {
        let missing = || Some("missing".to_owned());
        for (before, found, expected) in [(missing(), missing(), 1), (Some(first(provider)), missing(), 1), (None, None, 4), (Some(first(provider)), Some("denied".repeat(200)), 4)] {
            let (mut e, log) = stopped(provider, Policy::Automatic, before, 0);
            inspected(&mut e);
            let old = e.sessions[&A].connection();
            *log.session_file.lock().unwrap() = found;
            advance(&mut e, 5000);
            let mut checks = 0;
            while sends(&log) == 0 {
                checks += 1;
                assert!(checks <= expected, "{provider:?}");
                log.store.lock().unwrap().clear();
                settled(&mut e, &log);
                assert!(sends(&log) == 1 || phase(&e) == Some(Phase::Automatic) && e.sessions[&A].connection().is_none());
                if sends(&log) == 0 {
                    advance(&mut e, 40_000);
                }
            }
            assert_eq!((checks, outcome(&e, &log, old)), (expected, Outcome::SentAfterResume));
            advance(&mut e, 600_000);
            assert_eq!(sends(&log), 1);
        }
    }
}

#[test]
fn a_history_that_disappears_before_every_send_still_continues_once() {
    for provider in [ProviderKind::Claude, ProviderKind::Codex] {
        for (found, pause) in [(Some("missing".to_owned()), 0), (Some("denied".repeat(200)), 40_000)] {
            let (mut e, log) = stopped(provider, Policy::Automatic, Some(first(provider)), 0);
            inspected(&mut e);
            let mut old = e.sessions[&A].connection();
            advance(&mut e, 1000);
            for check in 0..4 {
                log.store.lock().unwrap().clear();
                until_reserved(&mut e, &log);
                let current = e.sessions[&A].connection();
                *log.session_file.lock().unwrap() = found.clone();
                ack(&mut e, log.ticket(|w| matches!(w, Write::Reserve(..))));
                inspected(&mut e);
                assert_eq!(sends(&log), usize::from(check == 3), "{provider:?} {check}");
                if check < 3 {
                    old = current;
                    assert_eq!((phase(&e), e.sessions[&A].connection()), (Some(Phase::Automatic), None));
                    *log.session_file.lock().unwrap() = Some(first(provider));
                    e.now += Duration::from_secs(2);
                    advance(&mut e, pause);
                }
            }
            assert_eq!(outcome(&e, &log, old), Outcome::SentAfterResume);
        }
    }
}

#[test]
fn a_history_that_became_unreadable_before_the_send_postpones_it() {
    for manual in [false, true] {
        for provider in [ProviderKind::Claude, ProviderKind::Codex] {
            let policy = if manual { Policy::Ask } else { Policy::Automatic };
            let (mut e, log) = stopped(provider, policy, Some(first(provider)), 0);
            inspected(&mut e);
            let old = e.sessions[&A].connection();
            event(&mut e, A, AgentEvent::Context(ContextUsage { used_tokens: 9000, window_tokens: Some(10_000) }));
            if manual {
                choose(&mut e, A, Choice::Resume);
            } else {
                advance(&mut e, 1000);
            }
            until_reserved(&mut e, &log);
            assert_eq!((phase(&e), e.sessions[&A].connection()), (Some(Phase::Dispatching), old));
            *log.session_file.lock().unwrap() = Some("denied".repeat(200));
            ack(&mut e, log.ticket(|w| matches!(w, Write::Reserve(..))));
            inspected(&mut e);
            let authorized = if manual { Phase::Question } else { Phase::Automatic };
            assert_eq!((sends(&log), phase(&e), e.sessions[&A].connection()), (0, Some(authorized), None));
            assert!(e.sessions[&A].state.status().context.is_none());
            assert_eq!(failures(&log, "Nothing was sent"), usize::from(manual));
            *log.session_file.lock().unwrap() = Some(first(provider));
            log.store.lock().unwrap().clear();
            if manual {
                choose(&mut e, A, Choice::Resume);
            } else {
                advance(&mut e, 60_000);
            }
            settled(&mut e, &log);
            assert_eq!(outcome(&e, &log, old), Outcome::SentAfterResume);
        }
    }
}

#[test]
fn a_command_the_codex_adapter_refuses_keeps_the_plan() {
    use syntra_core::command::CodexOperation as Op;
    for (op, args, kept) in [(Op::Review, "--bad", true), (Op::Hooks, "all", true), (Op::Review, "", false), (Op::Goal, "resume", false)] {
        let (mut e, _, connection, _) = live(ProviderKind::Codex);
        assert_eq!(phase(&e), Some(Phase::Automatic));
        e.effect(Effect::Agent(CommandEnvelope { session: A, connection, command: AgentCommand::Codex { request: 1, op, args: args.into() } }));
        assert_eq!(phase(&e), kept.then_some(Phase::Automatic), "{op:?} {args}");
    }
}

#[test]
fn a_refused_message_or_queue_keeps_the_plan() {
    let changed = || ProviderSettings { permissions: syntra_core::command::PermissionMode::Plan, ..Default::default() };
    for refused in [true, false] {
        let settings = if refused { changed() } else { Default::default() };
        let (mut e, log) = setup(ProviderKind::Claude, Policy::Automatic);
        interrupt(&mut e, A, "one", 100_000);
        e.effect(Effect::Submit(Submission { settings: settings.clone(), ..submit(A) }));
        assert_eq!(phase(&e), Some(Phase::Automatic));
        if !refused {
            ack(&mut e, log.ticket(|w| matches!(w, Write::Submit { .. })));
        }
        assert_eq!(phase(&e), refused.then_some(Phase::Automatic), "submit refused={refused}");

        let (mut e, log) = {
            drop(log);
            setup(ProviderKind::Claude, Policy::Automatic)
        };
        event(&mut e, A, AgentEvent::TurnStarted { turn: "zero".into(), origin: TurnOrigin::User { message: "first".into() } });
        queue::committed(&mut e, &log, A, "queued");
        event(&mut e, A, AgentEvent::TurnEnded { turn: "zero".into(), outcome: TurnOutcome::Interrupted });
        interrupt(&mut e, A, "one", 100_000);
        assert_eq!(phase(&e), Some(Phase::Automatic));
        e.effect(Effect::Queue { session: A, message: "other".into(), action: QueueAction::Continue, settings: Default::default() });
        assert_eq!(phase(&e), Some(Phase::Automatic));
        e.effect(Effect::Queue { session: A, message: "queued".into(), action: QueueAction::Continue, settings });
        assert_eq!(phase(&e), refused.then_some(Phase::Automatic), "queue refused={refused}");

        e.effect(Effect::RestartClaude { session: A, connection: ConnectionId::fresh() });
        assert_eq!(phase(&e), refused.then_some(Phase::Automatic));
    }
}

#[test]
fn a_turn_whose_stop_was_refused_plans_no_continuation() {
    for stopped in [true, false] {
        let (mut e, _) = setup(ProviderKind::Claude, Policy::Automatic);
        let connection = e.sessions[&A].connection().unwrap();
        event(&mut e, A, AgentEvent::TurnStarted { turn: "one".into(), origin: TurnOrigin::User { message: "asked".into() } });
        if stopped {
            e.effect(Effect::Agent(CommandEnvelope { session: A, connection, command: AgentCommand::Interrupt { turn: "one".into() } }));
            event(&mut e, A, AgentEvent::InterruptRejected { turn: "one".into(), detail: "refused".into() });
            assert!(!e.sessions[&A].state.status().turn.as_ref().unwrap().interrupting);
        }
        stop_at_limit(&mut e, A, "one", 4000);
        assert_eq!(phase(&e), (!stopped).then_some(Phase::Automatic));
    }
}

#[test]
fn a_command_that_leaves_the_catalogue_while_it_is_saved_keeps_the_plan() {
    for withdrawn in [true, false] {
        for due in [false, true] {
            let (mut e, log, conn) = claude_slash::start_claude();
            log.limit_account.store(123, Ordering::Release);
            e.settings.limit_policy = Policy::Automatic;
            e.quota.continuations.push(planned(ProviderKind::Claude, &e));
            let submission = Submission { text: "/orchard:check".into(), ..submit(A) };
            e.effect(Effect::ConfirmedSlash { revision: 0, connection: conn, submission });
            assert_eq!(phase(&e), Some(Phase::Automatic));
            if due {
                advance(&mut e, 200_000);
                assert_eq!(phase(&e), Some(Phase::Automatic));
                assert!(e.looks().is_empty());
            }
            if withdrawn {
                e.call(conn, |a, out| a.line(2, br#"{"type":"system","subtype":"commands_changed","commands":[]}"#, out));
            }
            ack(&mut e, log.ticket(|w| matches!(w, Write::Submit { .. })));
            assert_eq!(log.lines().is_empty(), withdrawn);
            assert_eq!(phase(&e), withdrawn.then_some(Phase::Automatic));
        }
    }
}

#[test]
fn a_message_during_the_last_check_stops_the_check_and_sends_no_continuation() {
    let (mut e, log) = stopped(ProviderKind::Claude, Policy::Automatic, Some(first(ProviderKind::Claude)), 0);
    inspected(&mut e);
    advance(&mut e, 1000);
    until_reserved(&mut e, &log);
    let reserve = log.ticket(|w| matches!(w, Write::Reserve(..)));
    e.effect(Effect::Submit(submit(A)));
    assert_eq!(phase(&e), Some(Phase::Automatic));
    ack(&mut e, reserve);
    assert!(e.looks().is_empty());
    assert_eq!(sends(&log), 0);
    ack(&mut e, log.ticket(|w| matches!(w, Write::Submit { .. })));
    assert_eq!((sends(&log), phase(&e)), (1, None));
}

fn planned(provider: ProviderKind, target: &Engine) -> syntra_core::quota::Interruption {
    let (mut e, _) = setup(provider, Policy::Automatic);
    interrupt(&mut e, A, "one", 100_000);
    syntra_core::quota::Interruption { interrupted_ms: target.ms, ..e.quota.continuations.remove(0) }
}
