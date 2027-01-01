use super::*;

#[test]
fn same_prompt_different_client_cannot_admit_or_finish_a_turn() {
    let mut a = ready();
    send(&mut a, ProviderSettings::default());
    for mut item in [permission("other", json!({"title":"Other"})), delta("other-delta", "no"), done()] {
        item["data"]["originatorClientId"] = json!("foreign");
        assert!(line(&mut a, item).events.is_empty());
    }
    assert!(!a.turn.unwrap().started);
}

#[test]
fn evicted_terminal_and_promotion_recover_from_a_verified_pending_snapshot() {
    let mut a = running();
    a.remember_mid_turn("follow".into(), false);
    let status = wire(&line(&mut a, json!({"type":"resync","status":{"sessionId":ID,"hasActivePrompt":true},"queue":{"pendingPrompts":[{"state":"running","promptId":"follow","originatorClientId":"local"}]},"pending":[],"transcript":{"sessionId":ID,"events":[]}})));
    let out = response(&mut a, &status, 200, json!({"promptId":PROMPT,"state":"completed","resultText":"hello"}));
    assert_eq!(wire(&out)["op"], "sync");
    assert!(a.active(&"follow".into()));
}

#[test]
fn promoted_steer_during_terminal_recovery_waits_for_the_original_turn() {
    let mut a = running();
    a.remember_mid_turn("follow".into(), false);
    a.sync(&mut Outbox::default());
    let check = wire(&line(&mut a, done()));
    let started =
        json!({"type":"event","event":"pending_prompt_started","generation":"one","workspace":"work","epoch":"epoch","id":"next","data":{"type":"pending_prompt_started","promptId":"follow","originatorClientId":"local","data":{"sessionId":ID,"promptId":"follow"}}});
    assert!(line(&mut a, started).events.is_empty());
    let out = response(&mut a, &check, 200, json!({"state":"completed","promptId":PROMPT,"resultText":"hello"}));
    assert!(out.events.iter().any(|e| matches!(&e.event,AgentEvent::TurnStarted{turn,..} if turn.as_str()=="follow")));
    assert!(a.active(&"follow".into()));
}

#[test]
fn resync_does_not_confirm_a_prompt_from_another_clients_permission() {
    for (prompt, client) in [("other", "local"), (PROMPT, "other")] {
        let mut a = ready();
        let req = wire(&send(&mut a, ProviderSettings::default()));
        response(&mut a, &req, 409, Value::Null);
        let out = line(
            &mut a,
            json!({"type":"resync","status":{"sessionId":ID,"hasActivePrompt":true},"queue":{"pendingPrompts":[{"state":"running","promptId":prompt,"originatorClientId":client}]},"pending":[{"requestId":"other","options":[{"optionId":"cancel","kind":"reject_once"}]}],"transcript":{"sessionId":ID,"events":[]}}),
        );
        assert!(out.events.is_empty());
        let result = response(&mut a, &wire(&out), 404, json!({}));
        assert!(result.events.iter().any(|e| matches!(e.event, AgentEvent::MessageUnconfirmed { .. })));
        assert!(!result.events.iter().any(|e| matches!(e.event, AgentEvent::ApprovalRequested(_) | AgentEvent::MessageAccepted { .. } | AgentEvent::TurnStarted { .. })));
    }
}

#[test]
fn promoted_steer_is_a_new_addressable_turn_without_a_second_send_or_receipt() {
    let mut a = running();
    let steer = cmd(&mut a, AgentCommand::Steer { turn: PROMPT.into(), message: "steer".into(), text: "follow up".into(), attachments: vec![] });
    let now = response(&mut a, &wire(&steer), 200, json!({"accepted":true,"messageId":"steer"}));
    response(&mut a, &wire(&now), 200, json!({"requested":true}));
    line(&mut a, done());
    let started = |client: &str| json!({"type":"event","event":"pending_prompt_started","generation":"one","workspace":"work","epoch":"epoch","id":client,"data":{"type":"pending_prompt_started","promptId":"steer","originatorClientId":client,"data":{"sessionId":ID,"promptId":"steer"}}});
    assert!(line(&mut a, started("other")).events.is_empty());
    let out = line(&mut a, started("local"));
    assert!(out.events.iter().any(|e| matches!(&e.event,AgentEvent::TurnStarted{turn,..} if turn.as_str()=="steer")));
    assert!(!out.events.iter().any(|e| matches!(e.event, AgentEvent::MessageAccepted { .. })));
    assert!(out.lines.is_empty());
    let check = wire(&cmd(&mut a, AgentCommand::Interrupt { turn: "steer".into() }));
    assert_eq!(check["path"], "/turns/steer");
    let cancel = wire(&response(&mut a, &check, 200, json!({"promptId":"steer","state":"running","originatorClientId":"local"})));
    let recheck = wire(&response(&mut a, &cancel, 200, json!({"removed":false})));
    assert_eq!(recheck["method"], "GET");
    assert_eq!(recheck["path"], "/turns/steer");
    assert!(response(&mut a, &recheck, 200, json!({"promptId":"steer","state":"running"})).lines.is_empty());
}

#[test]
fn review_is_explicit_builtin_only_and_never_compresses_or_forwards_options() {
    let mut a = ready();
    let mut out = Outbox::default();
    let request = |text: &str| AgentCommand::ConfirmedSlash { connection: C, message: PROMPT.into(), text: text.into(), settings: ProviderSettings::default() };
    let mut commands = json!({"availableCommands":[{"name":"review","_meta":{"source":"user-skill","isSkill":true,"modelInvocable":true,"supportedModes":["acp"]}}]});
    a.commands(&commands, &mut out);
    assert!(!a.supports_slash("review"));
    commands["availableCommands"][0]["_meta"]["source"] = "bundled-skill".into();
    a.commands(&commands, &mut out);
    assert!(a.supports_slash("review"));
    assert!(cmd(&mut a, request("/review --fix")).lines.is_empty());
    let review = cmd(&mut a, request("/review"));
    assert_eq!(wire(&review)["body"]["prompt"][0]["text"], "/review");
    assert!(!a.turn.unwrap().compact);
}

#[test]
fn qwen_branch_requires_a_verified_different_child_and_correct_parent() {
    let spec = SessionSpec { open: Open::Fork { source: "parent".into(), last_turn: Some(PROMPT.into()) }, ..spec() };
    let mut a = opening(spec.clone());
    assert!(matches!(line(&mut a, hello()).events[0].event, AgentEvent::Disconnected { .. }));
    let mut a = opening(spec);
    let mut h = hello();
    h["session"]["forkedFrom"] = "parent".into();
    h["capabilities"]["features"].as_array_mut().unwrap().push(json!("session_branch"));
    assert!(matches!(&line(&mut a,h).events[0].event,AgentEvent::Ready(r) if r.capabilities.fork_at_turn));
}

#[test]
fn admission_and_provider_limits_do_not_imply_a_reset_time_or_authorize_a_retry() {
    for (body, expected) in [(json!({}), RATE), (json!({"code":"session_limit_exceeded"}), CAPACITY), (json!({"error":{"code":"insufficient_quota"}}), QUOTA), (json!({"code":"insufficient_balance"}), BALANCE)] {
        let mut a = ready();
        let request = wire(&send(&mut a, ProviderSettings::default()));
        let out = response(&mut a, &request, 429, body);
        assert!(out.lines.is_empty() && a.turn.is_none());
        assert!(matches!(&out.events[0].event,AgentEvent::CommandRejected{detail:Some(detail),..} if detail==expected));
    }
}
