use super::*;

fn enabled() -> ClaudeAdapter {
    let mut a = adapter();
    a.set_prompt_suggestions(true);
    let mut out = Outbox::default();
    a.started(0, &mut out);
    assert_eq!(parsed(&out.lines[0])["request"], json!({"subtype":"initialize","promptSuggestions":true}));
    reply(&mut a, &json!("init"), json!({}));
    a
}

fn suggestion(a: &ClaudeAdapter, id: &str) -> Value {
    json!({"type":"prompt_suggestion","uuid":id,"session_id":a.external.as_str(),"suggestion":"  Проверь тесты  "})
}

fn finish(a: &mut ClaudeAdapter, key: &str) -> NativeId {
    assert_eq!(cmd(a, send(key, Default::default())).lines.len(), 1);
    a.written(&key.into(), &mut Outbox::default());
    let out = input(a, json!({"type":"result","subtype":"success","session_id":a.external.as_str()}));
    let AgentEvent::TurnEnded { turn, outcome: TurnOutcome::Completed } = &out.events.last().unwrap().event else { panic!() };
    turn.clone()
}

#[test]
fn opt_in_is_fixed_at_initialize_and_excludes_account_probes() {
    let mut probe = ClaudeAdapter::account_only(CONNECTION, SESSION, spec());
    probe.set_prompt_suggestions(true);
    for mut a in [probe, adapter()] {
        let frame = suggestion(&a, "one");
        let mut out = Outbox::default();
        a.started(0, &mut out);
        assert_eq!(parsed(&out.lines[0])["request"], json!({"subtype":"initialize"}));
        a.set_prompt_suggestions(true);
        assert!(!a.prompt_suggestions_enabled());
        reply(&mut a, &json!("init"), json!({}));
        finish(&mut a, "first");
        assert!(input(&mut a, frame).prompt_suggestion.is_none());
    }
    let mut a = enabled();
    a.set_prompt_suggestions(false);
    assert!(a.prompt_suggestions_enabled());
}

#[test]
fn delivers_one_ephemeral_suggestion_per_successful_user_turn() {
    let mut a = enabled();
    let first = suggestion(&a, "one");
    let duplicate = suggestion(&a, "two");
    let turn = finish(&mut a, "first");
    let out = input(&mut a, first.clone());
    assert!(out.events.is_empty() && out.lines.is_empty() && out.account.is_empty());
    assert!(!format!("{out:?}").contains("Проверь"));
    assert_eq!(out.prompt_suggestion, Some((SESSION, turn, "Проверь тесты".into())));
    assert!(input(&mut a, duplicate).prompt_suggestion.is_none());
    let next = finish(&mut a, "next");
    assert!(input(&mut a, first).prompt_suggestion.is_none());
    let valid = suggestion(&a, "three");
    assert_eq!(input(&mut a, valid).prompt_suggestion.unwrap().1, next);
    assert!(a.is_idle());
}

#[test]
fn stale_unknown_interrupted_and_failed_turns_do_not_produce_suggestions() {
    let mut a = enabled();
    for result in [json!({"subtype":"success","terminal_reason":"aborted"}), json!({"subtype":"error","is_error":true}), json!({"subtype":"success","session_id":"other"}), json!({"subtype":"unknown"})] {
        finish(&mut a, "previous");
        let before = suggestion(&a, &format!("before-{}", a.turn_count));
        cmd(&mut a, send("next", Default::default()));
        assert!(input(&mut a, before).prompt_suggestion.is_none());
        input(&mut a, json!({"type":"system","subtype":"init"}));
        let mut result = result;
        result["type"] = json!("result");
        let foreign = result["session_id"] == "other";
        input(&mut a, result);
        let late = suggestion(&a, &format!("late-{}", a.turn_count));
        assert!(input(&mut a, late).prompt_suggestion.is_none());
        if foreign {
            assert!(a.turn(&Scope::Foreground).is_some());
            input(&mut a, json!({"type":"result","subtype":"success","terminal_reason":"aborted"}));
            assert!(a.turn(&Scope::Foreground).is_none());
        }
    }
    input(&mut a, json!({"type":"result","subtype":"success"}));
    let unknown = suggestion(&a, "unknown");
    assert!(input(&mut a, unknown).prompt_suggestion.is_none());
}

#[test]
fn wrong_session_subagents_and_malformed_suggestions_do_not_consume_the_turn() {
    let mut a = enabled();
    let turn = finish(&mut a, "first");
    let valid = suggestion(&a, "valid");
    for (i, (field, value)) in [
        ("session_id", json!("other")),
        ("session_id", json!(null)),
        ("session_id", json!({"invalid": true})),
        ("subtype", json!("error")),
        ("agent_id", json!(false)),
        ("parent_tool_use_id", json!("tool")),
        ("agent_id", json!("agent")),
        ("task_id", json!("task")),
        ("uuid", json!(null)),
        ("result_index", json!(45)),
        ("suggestion", json!({"nested":true})),
        ("suggestion", json!("a".repeat(9000))),
        ("error", json!("provider_error")),
        ("suggestion", json!("!run")),
    ]
    .into_iter()
    .enumerate()
    {
        let mut frame = suggestion(&a, &i.to_string());
        frame[field] = value;
        let out = input(&mut a, frame);
        assert!(out.prompt_suggestion.is_none() && out.events.is_empty() && out.lines.is_empty());
    }
    assert_eq!(input(&mut a, valid).prompt_suggestion.unwrap().1, turn);
}

#[test]
fn suggestion_text_accepts_natural_language_and_rejects_hidden_or_sensitive_content() {
    use crate::valid_prompt_suggestion;
    for text in ["  Исправь тесты ", "查看结果", "Show result #5", &"ю".repeat(320)] {
        assert!(valid_prompt_suggestion(text));
    }
    for text in ["", " ", " <NONE>", "<none>", " /login", "!echo", "$cmd", "@file", "x\ny", "\rhidden", "a\u{1e}b", "a\u{202e}b", "a\u{2066}b", "a\u{200b}b", "a\u{feff}b", "a\u{2028}b", "Bearer value", &"ю".repeat(321)] {
        assert!(!valid_prompt_suggestion(text));
    }
}
