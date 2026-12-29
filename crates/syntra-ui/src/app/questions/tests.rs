#![allow(clippy::unwrap_used)]
use super::*;

fn ask(block: u32, request: Option<ApprovalId>, description: &str) -> QuestionChange {
    let q = Question { id: "a".into(), header: "Release".into(), text: "Which channel?".into(), multiple: false, free_text: true, secret: false, choices: vec![QuestionChoice { label: "Stable".into(), description: description.into() }] };
    QuestionChange::Asked { block: BlockId(block), request, key: format!("x{block}/thread/1:t/choice").into(), items: Arc::from([q]) }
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
    panel.receive(&QuestionChange::Asked { items: Arc::from([first, items[0].clone()]), key: "group".into(), block: BlockId(1), request: None });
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
