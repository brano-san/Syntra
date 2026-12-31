#![allow(clippy::unwrap_used)]
use super::*;

fn ask(block: u32, request: Option<ApprovalId>, description: &str) -> QuestionChange {
    let q = Question { id: "a".into(), header: "Release".into(), text: "Which channel?".into(), multiple: false, free_text: true, secret: false, optional: false, choices: vec![QuestionChoice { label: "Stable".into(), description: description.into() }] };
    QuestionChange::Asked { form: false, block: BlockId(block), request, key: format!("x{block}/thread/1:t/choice").into(), items: Arc::from([q]) }
}

fn lost() -> SessionStatus {
    SessionStatus { link: Link::Lost { reason: DisconnectReason::ProcessExited, detail: String::new(), resumable: true }, ..Default::default() }
}

#[test]
fn connection_loss_cannot_detach_a_durable_queue_receipt_or_a_late_acceptance() {
    let mut panel = Panel::default();
    let key = NativeId::unique();
    panel.receive(&ask(1, None, "one"));
    panel.cards[0].sending = Some(Sending::Message(key.clone(), true));
    panel.connection(&lost());
    assert!(panel.stored(&key, true));
    assert!(panel.cards.is_empty());
    panel.receive(&ask(2, None, "two"));
    panel.cards[0].sending = Some(Sending::Message(key.clone(), false));
    panel.connection(&lost());
    panel.delivery(&key, Delivery::Unconfirmed);
    assert!(panel.cards[0].data.uncertain);
    panel.delivery(&NativeId::unique(), Delivery::Accepted);
    assert_eq!(panel.cards.len(), 1);
    panel.delivery(&key, Delivery::Accepted);
    assert!(panel.cards.is_empty());
}

#[test]
fn replay_deduplicates_but_distinct_request_shapes_remain_separate() {
    let id = ApprovalId { connection: ConnectionId(1), serial: 1 };
    let mut panel = Panel::default();
    panel.receive(&ask(1, None, "one"));
    panel.receive(&ask(2, None, "one"));
    panel.receive(&ask(3, Some(id), "one"));
    panel.receive(&ask(4, Some(ApprovalId { serial: 2, ..id }), "two"));
    assert_eq!(panel.cards.len(), 3);
    panel.cards[1].sending = Some(Sending::Protocol(id));
    panel.not_sent(ApprovalId { serial: 9, ..id });
    assert!(panel.cards[1].sending.is_some());
    panel.not_sent(id);
    assert!(panel.cards[1].failed && panel.cards[1].sending.is_none());
    panel.cards[1].sending = Some(Sending::Protocol(id));
    panel.receive(&QuestionChange::Failed(id));
    assert!(panel.cards[1].data.uncertain);
    panel.remove(0);
    let mut restored = Panel::restore(panel.snapshot(&None).as_deref());
    restored.receive(&ask(5, None, "one"));
    assert_eq!(restored.cards.len(), 2);
    assert!(restored.cards[0].request.is_none());
}

#[test]
fn grouped_input_keeps_selection_text_and_cursor_without_reusing_a_live_id() {
    let QuestionChange::Asked { items, .. } = ask(1, None, "one") else { return };
    let mut first = items[0].clone();
    first.id = "first".into();
    let mut panel = Panel::default();
    panel.receive(&QuestionChange::Asked { form: false, items: Arc::from([first, items[0].clone()]), key: "group".into(), block: BlockId(1), request: None });
    panel.cards[0].fields[0].choice = Some(0);
    assert!(panel.cards[0].answers(true).is_none());
    panel.editor(BlockId(1), 1).unwrap().insert("Two\nlines", false);
    panel.edited(BlockId(1), 1);
    let restored = Panel::restore(panel.snapshot(&None).as_deref());
    let card = &restored.cards[0];
    assert_eq!(card.fields[1].editor.draft.cursor, 9);
    assert_eq!(card.answers(true).unwrap().0["a"], ["Two\nlines"]);
    assert_eq!(card.answers(true).unwrap().0["first"], ["Stable"]);
}

#[test]
fn partial_failures_keep_only_unconfirmed_request_and_no_duplicate_dispatch() {
    let mut panel = Panel::default();
    let ids = [1, 2, 3].map(|serial| ApprovalId { connection: ConnectionId(12), serial });
    for id in ids {
        panel.receive(&ask(id.serial, Some(id), &id.serial.to_string()));
    }
    assert!(panel.navigate(1));
    panel.receive(&ask(4, None, "additional"));
    assert_eq!(panel.page(), 1);
    assert_eq!(panel.pages().count(), 4);
    let status = SessionStatus::default();
    assert_eq!(panel.incomplete(&status), Some(0));
    for (card, id) in panel.cards.iter_mut().zip(ids) {
        card.sending = Some(Sending::Protocol(id));
    }
    panel.receive(&QuestionChange::Confirmed(ids[0]));
    panel.receive(&QuestionChange::Confirmed(ids[0]));
    panel.not_sent(ids[1]);
    panel.receive(&QuestionChange::Confirmed(ids[2]));
    assert_eq!(panel.cards.len(), 2);
    assert_eq!(panel.cards[panel.current].request, Some(ids[1]));
    assert!(panel.cards[panel.current].failed);
    assert!(panel.cards.iter().all(|c| c.sending.is_none()));
}

#[test]
fn batch_followup_matches_all_and_only_the_bound_cards() {
    let mut panel = Panel::default();
    let key = NativeId::unique();
    for i in 0..8 {
        panel.receive(&ask(i, None, &i.to_string()));
        panel.cards[i as usize].sending = Some(Sending::Message(key.clone(), false));
    }
    panel.receive(&ask(8, None, "new"));
    panel.delivery(&key, Delivery::Accepted);
    assert_eq!(panel.cards.len(), 1);
    assert_eq!(panel.cards[0].data.block, BlockId(8));
}

#[test]
fn optional_questions_can_stay_empty_and_a_restored_card_learns_which_ones() {
    let id = ApprovalId { connection: ConnectionId(1), serial: 1 };
    let QuestionChange::Asked { items, .. } = ask(1, None, "one") else { return };
    let mut note = items[0].clone();
    note.id = "note".into();
    let asked = |optional| {
        let note = Question { optional, ..note.clone() };
        QuestionChange::Asked { form: true, items: Arc::from([items[0].clone(), note]), key: "form".into(), block: BlockId(1), request: Some(id) }
    };
    let status = SessionStatus::default();
    let mut panel = Panel::default();
    panel.receive(&asked(false));
    panel.cards[0].fields[0].choice = Some(0);
    assert_eq!(panel.incomplete(&status), Some(1));
    assert!(panel.cards[0].answers(true).is_none());
    panel.receive(&asked(true));
    assert_eq!(panel.cards.len(), 1);
    assert_eq!(panel.incomplete(&status), None);
    assert_eq!(panel.cards[0].answers(true).unwrap().0.into_keys().collect::<Vec<_>>(), ["a"]);
    let mut pairs = Vec::new();
    panel.cards[0].follow_up(&mut pairs).unwrap();
    assert_eq!(pairs.iter().map(|pair| pair.question.as_str()).collect::<Vec<_>>(), ["a"]);
    panel.cards[0].fields[0].choice = None;
    assert_eq!(panel.incomplete(&status), Some(0));
}

#[test]
fn simultaneous_forms_with_one_tool_call_keep_their_own_answers() {
    let ids = [1, 2].map(|serial| ApprovalId { connection: ConnectionId(1), serial });
    let QuestionChange::Asked { items, .. } = ask(1, None, "one") else { return };
    let asked = |i: usize| QuestionChange::Asked { form: true, items: items.clone(), key: "tool".into(), block: BlockId(i as u32), request: Some(ids[i]) };
    let mut panel = Panel::default();
    panel.receive(&asked(0));
    panel.cards[0].fields[0].choice = Some(0);
    panel.receive(&asked(1));
    panel.receive(&asked(1));
    panel.receive(&asked(0));
    assert_eq!(panel.cards.iter().map(|c| (c.request, c.data.block, c.fields[0].choice)).collect::<Vec<_>>(), [(Some(ids[0]), BlockId(0), Some(0)), (Some(ids[1]), BlockId(1), None)]);
    panel.receive(&QuestionChange::Failed(ids[0]));
    panel.receive(&asked(1));
    assert_eq!(panel.cards.iter().map(|c| c.request).collect::<Vec<_>>(), [Some(ids[1])]);
}

#[test]
fn deliberate_other_focus_deselects_preset_and_retains_the_draft() {
    let mut panel = Panel::default();
    panel.receive(&ask(1, None, "channel"));
    let block = BlockId(1);
    let field = &mut panel.cards[0].fields[0];
    assert!(!field.other);
    field.choice = Some(0);
    panel.focus_editor(block, 0);
    assert!(panel.cards[0].answers(true).is_none());
    panel.editor(block, 0).unwrap().insert("   ", false);
    assert!(panel.cards[0].answers(true).is_none());
    panel.editor(block, 0).unwrap().insert("Preview", false);
    let field = &mut panel.cards[0].fields[0];
    field.choice = Some(0);
    field.other = false;
    assert_eq!(panel.cards[0].answers(true).unwrap().0["a"], ["Stable"]);
    panel.focus_editor(block, 0);
    assert_eq!(panel.cards[0].answers(true).unwrap().0["a"], ["   Preview"]);
}
