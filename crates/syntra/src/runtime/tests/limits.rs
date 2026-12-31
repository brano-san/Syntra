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
    if TRUSTED.get() {
        let ids: Vec<_> = e.quota.continuations.iter().map(|w| w.session).collect();
        for id in ids {
            e.consent(id);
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
    for provider in ProviderKind::ALL {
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
    for provider in ProviderKind::ALL {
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
        for provider in ProviderKind::ALL {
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
fn a_reset_that_passed_while_closed_asks_before_sending() {
    for (delay, wait, expected) in [(1000, 5000, Phase::Question), (0, 5000, Phase::Question), (100_000, 5000, Phase::Automatic)] {
        let (mut e, _) = setup(ProviderKind::Codex, Policy::Automatic);
        interrupt(&mut e, A, "one", delay);
        assert_eq!(e.quota.continuations[0].phase, Phase::Automatic);
        let (mut next, log) = restored(&e, Policy::Automatic);
        next.ms = e.ms + wait;
        next.restore_limits();
        assert_eq!(next.quota.continuations[0].phase, expected);
        if expected == Phase::Question {
            advance(&mut next, 600_000);
            assert!(log.commands.lock().unwrap().is_empty());
            assert!(!next.sessions.contains_key(&A));
            assert_eq!(next.quota.continuations[0].phase, Phase::Question);
        }
    }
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
    for (provider, answers_late) in ProviderKind::ALL.into_iter().flat_map(|provider| [(provider, true), (provider, false)]) {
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

pub(super) fn session_file(request: Request, content: &[u8], copies: usize) -> Reply {
    use syntra_host::proto::{DirEntry, FileStat, Payload};
    let size = content.len() as u64;
    match request {
        Request::Stat { path, .. } => Reply::Stat(FileStat { directory: !path.ends_with(".jsonl"), path, size, modified_ms: 0 }),
        Request::List { path, .. } => {
            let directory = path.ends_with("/projects");
            let names = if directory { (0..=copies).map(|copy| format!("-project{copy}")).collect() } else { vec![format!("{THREAD}.jsonl")] };
            Reply::Entries { entries: names.into_iter().map(|name| DirEntry { name, directory, size }).collect(), truncated: false }
        }
        Request::Read { .. } if content.starts_with(b"denied") => Reply::GitIdle,
        Request::Read { offset, .. } => Reply::Bytes { bytes: Payload(content[offset as usize..].to_vec()), total: size },
        other => panic!("{other:?}"),
    }
}

fn row(kind: &str, id: &str, text: &str, meta: bool) -> String {
    entry(kind, id, json!(text), meta, "9999-01-01T00:00:00Z")
}

fn entry(kind: &str, id: &str, content: Value, meta: bool, at: &str) -> String {
    format!("{}\n", json!({"type":kind,"uuid":id,"timestamp":at,"sessionId":THREAD,"cwd":"/","isMeta":meta,"message":{"role":kind,"content":content}}))
}

fn first() -> String {
    entry("user", "u1", json!("Do it"), false, "1970-01-01T00:00:00Z")
}

fn recorded(policy: Policy) -> (Engine, Arc<Log>) {
    let (mut e, log) = stopped(policy, Some(first()));
    inspected(&mut e);
    assert!(e.quota.continuations[0].mark.is_some());
    (e, log)
}

fn stopped(policy: Policy, file: Option<String>) -> (Engine, Arc<Log>) {
    stopped_with(policy, file, 0)
}

fn stopped_with(policy: Policy, file: Option<String>, copies: usize) -> (Engine, Arc<Log>) {
    let (mut e, log) = engine();
    log.session_copies.store(copies, Ordering::Release);
    log.limit_account.store(123, Ordering::Release);
    e.settings.limit_policy = policy;
    e.effect(Effect::OpenSession { meta: meta(A, ProviderKind::Claude), open: Open::New { wanted: THREAD.into() } });
    e.effect(Effect::Reconnect { session: A });
    let connection = e.sessions[&A].connection().unwrap();
    ready(&mut e);
    ack(&mut e, log.ticket(|w| matches!(w, Write::BindExternal { .. })));
    e.host_event(HostEvent::Spawned { connection, executable: "cli".into() });
    let home = if cfg!(windows) { "C:/Users/mock" } else { "/home/mock" };
    e.facts.insert(Target::Local, TargetFacts { home: home.into(), ..facts() });
    log.hold_refresh.store(true, Ordering::Release);
    *log.session_file.lock().unwrap() = file;
    stop_at_limit(&mut e, A, "one", 1000);
    (e, log)
}

fn inspected(e: &mut Engine) {
    e.completed(e.pool.results.recv_timeout(GRACE).unwrap());
}

fn append(log: &Log, line: &str) {
    log.session_file.lock().unwrap().as_mut().unwrap().push_str(line);
}

fn reserved(log: &Log) -> bool {
    log.store.lock().unwrap().iter().any(|(_, w)| matches!(w, Write::Reserve(..)))
}

#[test]
fn a_session_continued_elsewhere_while_syntra_is_open_asks_before_sending() {
    let (mut e, log) = recorded(Policy::Automatic);
    append(&log, &row("user", "u2", "Continue from the terminal", false));
    advance(&mut e, 1000);
    observation(&mut e, A, None);
    assert!(!reserved(&log));
    observation(&mut e, A, None);
    inspected(&mut e);
    assert_eq!(e.quota.continuations[0].phase, Phase::Question);
    assert!(log.ui.lock().unwrap().iter().any(|u| matches!(u, Update::Failure { session: Some(A), message } if message.contains("continued outside Syntra"))));
    advance(&mut e, 300_000);
    assert!(!reserved(&log) && log.commands.lock().unwrap().is_empty());
    choose(&mut e, A, Choice::Schedule);
    advance(&mut e, 1000);
    observation(&mut e, A, None);
    ack(&mut e, log.ticket(|w| matches!(w, Write::Reserve(..))));
    assert_eq!(log.commands.lock().unwrap().len(), 1);
}

#[test]
fn an_unchanged_session_continues_and_a_missing_history_asks() {
    let (mut e, log) = recorded(Policy::Automatic);
    advance(&mut e, 1000);
    observation(&mut e, A, None);
    inspected(&mut e);
    ack(&mut e, log.ticket(|w| matches!(w, Write::Reserve(..))));
    assert_eq!(log.commands.lock().unwrap().len(), 1);
    let (mut e, log) = recorded(Policy::Automatic);
    *log.session_file.lock().unwrap() = None;
    advance(&mut e, 1000);
    observation(&mut e, A, None);
    inspected(&mut e);
    assert_eq!(e.quota.continuations[0].phase, Phase::Question);
    assert!(!reserved(&log));
}

#[derive(Clone, Copy, Debug)]
enum Case {
    Unchanged,
    Pending,
    LateMark,
    ContinuedBeforeMark,
    NoFile,
    WrongFolder,
    BrokenHistory,
    TwoFiles,
    SecondFile,
    Gone,
    Unreadable,
    Truncated,
    Rotated,
    RotatedLonger,
    Prompt,
    ImagePrompt,
    Answer,
    ToolCall,
    ToolResult,
    MetaPrompt,
    Compacted,
    Snapshot,
    UnknownRecord,
    UnfinishedLine,
    BrokenLine,
    Lost,
    Timeout,
    Restarted,
}

#[test]
fn only_a_confirmed_unchanged_session_is_continued_without_asking() {
    use Case::*;
    let image = || json!([{"type":"image","source":{"type":"base64","media_type":"image/png","data":"iVBORw0KGgo="}}]);
    let later = "9999-01-01T00:00:00Z";
    for case in [
        Unchanged,
        Pending,
        LateMark,
        ContinuedBeforeMark,
        NoFile,
        WrongFolder,
        BrokenHistory,
        TwoFiles,
        SecondFile,
        Gone,
        Unreadable,
        Truncated,
        Rotated,
        RotatedLonger,
        Prompt,
        ImagePrompt,
        Answer,
        ToolCall,
        ToolResult,
        MetaPrompt,
        Compacted,
        Snapshot,
        UnknownRecord,
        UnfinishedLine,
        BrokenLine,
        Lost,
        Timeout,
        Restarted,
    ] {
        let initial = match case {
            NoFile => None,
            WrongFolder => Some(first().replace(THREAD, "12345678-1000-4000-8000-000000000002")),
            ContinuedBeforeMark => Some(first() + &row("user", "u2", "From the terminal", false)),
            BrokenHistory => Some(first() + "{\"type\":\"us\n"),
            _ => Some(first()),
        };
        let copies = usize::from(matches!(case, TwoFiles));
        let (mut e, log) = stopped_with(Policy::Automatic, initial, copies);
        match case {
            Pending => {}
            LateMark => {
                let late = e.pool.results.recv_timeout(GRACE).unwrap();
                e.now += Duration::from_secs(31);
                e.completed(late);
            }
            _ => inspected(&mut e),
        }
        let unmarked = matches!(case, Pending | LateMark | ContinuedBeforeMark | NoFile | WrongFolder | BrokenHistory | TwoFiles);
        assert_eq!(e.quota.continuations[0].mark.is_none(), unmarked, "{case:?}");
        let replace = |text: String| *log.session_file.lock().unwrap() = Some(text);
        match case {
            SecondFile => log.session_copies.store(1, Ordering::Release),
            Answer => append(&log, &row("assistant", "a1", "Done in the terminal", false)),
            ToolCall => append(&log, &entry("assistant", "a1", json!([{"type":"tool_use","id":"t","name":"Bash","input":{}}]), false, later)),
            ToolResult => append(&log, &entry("user", "u2", json!([{"type":"tool_result","tool_use_id":"t","content":"ok"}]), false, later)),
            MetaPrompt => append(&log, &row("user", "u2", "Continue from where you left off.", true)),
            Compacted => append(&log, "{\"type\":\"system\",\"subtype\":\"compact_boundary\"}\n"),
            Snapshot => append(&log, "{\"type\":\"file-history-snapshot\"}\n"),
            UnknownRecord => append(&log, "{\"type\":\"future\"}\n"),
            Pending | Prompt => append(&log, &row("user", "u2", "Continue from the terminal", false)),
            ImagePrompt => append(&log, &entry("user", "u2", image(), false, later)),
            UnfinishedLine => append(&log, row("assistant", "a1", "Working", false).trim_end()),
            BrokenLine => append(&log, "{\"type\":\"assistant\",\n"),
            Gone => *log.session_file.lock().unwrap() = None,
            Unreadable => replace("denied".repeat(200)),
            Truncated => replace(first()[10..].into()),
            Rotated => replace(first().replace("Do it", "Do at")),
            RotatedLonger => replace(first().replace("Do it", "Do at") + &row("assistant", "a1", "Working", false)),
            _ => {}
        }
        if matches!(case, Restarted) {
            let (next, _) = restored(&e, Policy::Automatic);
            assert_eq!(next.quota.continuations[0].mark, e.quota.continuations[0].mark);
        }
        advance(&mut e, 1000);
        observation(&mut e, A, None);
        match case {
            _ if unmarked => {}
            Lost => {
                e.pool.results.recv_timeout(GRACE).unwrap();
                advance(&mut e, 31_000);
            }
            Timeout => {
                let late = e.pool.results.recv_timeout(GRACE).unwrap();
                advance(&mut e, 31_000);
                e.completed(late);
            }
            _ => inspected(&mut e),
        }
        if matches!(case, Unchanged | Restarted) {
            ack(&mut e, log.ticket(|w| matches!(w, Write::Reserve(..))));
            assert_eq!(log.commands.lock().unwrap().len(), 1, "{case:?}");
        } else {
            if matches!(case, Pending) {
                inspected(&mut e);
            }
            advance(&mut e, 300_000);
            assert_eq!(e.quota.continuations[0].phase, Phase::Question, "{case:?}");
            assert!(!reserved(&log) && log.commands.lock().unwrap().is_empty(), "{case:?}");
            let expected = if matches!(case, Prompt | ImagePrompt) { "was continued outside" } else { "could not confirm" };
            assert_eq!(log.ui.lock().unwrap().iter().filter(|u| matches!(u, Update::Failure { session: Some(A), message } if message.contains(expected))).count(), 1, "{case:?}");
        }
    }
}

#[test]
fn an_answer_allows_one_continuation_soon_and_not_after_a_new_reset() {
    for renewed in [false, true] {
        let (mut e, log) = stopped(Policy::Automatic, None);
        inspected(&mut e);
        advance(&mut e, 1000);
        observation(&mut e, A, None);
        assert_eq!(e.quota.continuations[0].phase, Phase::Question);
        choose(&mut e, A, Choice::Schedule);
        inspected(&mut e);
        advance(&mut e, 3000);
        if renewed {
            let reset = e.ms + 5000;
            observation(&mut e, A, Some(reset));
            advance(&mut e, 10_000);
        }
        observation(&mut e, A, None);
        assert_eq!(reserved(&log), !renewed);
        assert_eq!(e.quota.continuations[0].phase, if renewed { Phase::Question } else { Phase::Dispatching });
    }
}

#[test]
fn consent_covers_one_attempt_and_a_retry_checks_the_session_again() {
    for marked in [true, false] {
        for continued in [true, false] {
            let (mut e, log) = stopped(Policy::Automatic, None);
            inspected(&mut e);
            advance(&mut e, 1000);
            observation(&mut e, A, None);
            assert_eq!(e.quota.continuations[0].phase, Phase::Question);
            if marked {
                *log.session_file.lock().unwrap() = Some(first());
            }
            choose(&mut e, A, Choice::Schedule);
            inspected(&mut e);
            assert_eq!(e.quota.continuations[0].mark.is_some(), marked);
            advance(&mut e, 3000);
            failed(&mut e, A);
            assert_eq!(e.quota.continuations[0].phase, Phase::Consented);
            if continued {
                *log.session_file.lock().unwrap() = Some(first() + &row("user", "u2", "Continue from the terminal", false));
            }
            advance(&mut e, 61_000);
            observation(&mut e, A, None);
            if marked {
                inspected(&mut e);
            }
            let sends = marked && !continued;
            assert_eq!(reserved(&log), sends, "{marked} {continued}");
            assert_eq!(e.quota.continuations[0].phase, if sends { Phase::Dispatching } else { Phase::Question }, "{marked} {continued}");
        }
    }
}

#[test]
fn consent_does_not_survive_a_restart_a_cancellation_or_a_long_wait() {
    let consented = || {
        let (mut e, log) = stopped(Policy::Automatic, None);
        inspected(&mut e);
        advance(&mut e, 1000);
        observation(&mut e, A, None);
        choose(&mut e, A, Choice::Schedule);
        inspected(&mut e);
        assert_eq!(e.quota.continuations[0].phase, Phase::Consented);
        (e, log)
    };
    let (e, _) = consented();
    let (mut next, log) = restored(&e, Policy::Automatic);
    next.ms = e.ms;
    next.restore_limits();
    assert_eq!(next.quota.continuations[0].phase, Phase::Question);
    advance(&mut next, 60_000);
    assert!(!reserved(&log));
    let (mut e, log) = consented();
    e.ms -= 180_000;
    for _ in 0..6 {
        advance(&mut e, 60_000);
        observation(&mut e, A, None);
    }
    assert_eq!(e.quota.continuations[0].phase, Phase::Question);
    assert!(!reserved(&log));
    let (mut e, log) = consented();
    choose(&mut e, A, Choice::Cancel);
    advance(&mut e, 3000);
    observation(&mut e, A, None);
    assert_eq!(e.quota.continuations[0].phase, Phase::Paused);
    assert!(!reserved(&log));
}

#[test]
fn a_session_continued_right_after_consent_is_noticed_by_the_new_mark() {
    let (mut e, log) = stopped(Policy::Automatic, None);
    inspected(&mut e);
    advance(&mut e, 1000);
    observation(&mut e, A, None);
    *log.session_file.lock().unwrap() = Some(first());
    choose(&mut e, A, Choice::Schedule);
    inspected(&mut e);
    append(&log, &row("user", "u2", "Continue from the terminal", false));
    advance(&mut e, 3000);
    observation(&mut e, A, None);
    inspected(&mut e);
    assert_eq!(e.quota.continuations[0].phase, Phase::Question);
    assert!(!reserved(&log));
}
