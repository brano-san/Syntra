use super::*;
use crate::app::questions::Op;
use syntra_core::session::{PendingApproval, QuestionChange};

fn question(id: &str, text: &str) -> Question {
    Question { id: id.into(), header: String::new(), text: text.into(), choices: Vec::new(), multiple: false, free_text: true, secret: false, optional: false }
}

fn ask(a: &mut App, id: SessionId, block: u32, items: Vec<Question>, live: bool) -> ApprovalId {
    let c = a.chats.get_mut(&id).unwrap();
    let request = ApprovalId { connection: c.status.connection.unwrap(), serial: 900 + block };
    if live {
        let option = |kind, id: &str| ApprovalOption { id: id.into(), kind, detail: None };
        let request = ApprovalRequest { id: request, operation: None, blocking: true, reason: None, subject: ApprovalSubject::Questions(items.clone()), options: vec![option(ApprovalChoice::Answer, "codex-input"), option(ApprovalChoice::Deny, "decline")] };
        c.status.approvals.push(PendingApproval { request, block: BlockId(block), worker: None, answered: false, failures: 0 });
    }
    c.questions.receive(&QuestionChange::Asked { block: BlockId(block), key: format!("key-{block}").into(), request: Some(request), items: items.into(), form: false });
    request
}

fn quiet() -> (App, SessionId) {
    let mut a = scene(1);
    a.settings.reduce_motion = true;
    let id = a.current().unwrap();
    let c = a.chats.get_mut(&id).unwrap();
    c.status.turn = None;
    c.status.approvals.clear();
    c.questions = Default::default();
    a.take_effects();
    (a, id)
}

fn answer(a: &mut App, id: SessionId, block: u32, text: &str) {
    let c = a.chats.get_mut(&id).unwrap();
    c.questions.editor(BlockId(block), 0).unwrap().insert(text, false);
    c.questions.edited(BlockId(block), 0);
}

fn submitted_qwen_form(blocking: bool) -> (App, SessionId, ApprovalId) {
    let mut a = scene(1);
    a.settings.acp.insert(AcpAgent::Qwen);
    let id = a.current().unwrap();
    let c = a.chats.get_mut(&id).unwrap();
    c.meta.provider = ProviderKind::Qwen;
    let approval = ApprovalId { connection: c.status.connection.unwrap(), serial: 12 };
    let items = vec![question("0", "Which?")];
    let request = ApprovalRequest { id: approval, operation: None, blocking, reason: None, subject: ApprovalSubject::Questions(items.clone()), options: vec![ApprovalOption { id: "accept".into(), kind: ApprovalChoice::Answer, detail: None }] };
    c.questions.receive(&QuestionChange::Asked { block: BlockId(1), key: request.question_key(), request: Some(approval), items: items.into(), form: true });
    c.status.approvals.push(PendingApproval { request, block: BlockId(1), worker: None, answered: false, failures: 0 });
    answer(&mut a, id, 1, "saved");
    a.take_effects();
    a.submit_question(id, BlockId(1));
    assert!(a.take_effects().iter().any(|e| matches!(e, Effect::Agent(CommandEnvelope { command: AgentCommand::ResolveApproval { id, .. }, .. }) if *id == approval)));
    (a, id, approval)
}

fn qwen_vote_change(a: &mut App, id: SessionId, approval: ApprovalId, status: SessionStatus) {
    let from = a.chats[&id].revision;
    let changes = Arc::new(vec![Change::Question(QuestionChange::Failed(approval)), Change::Status(Box::new(status))]);
    a.update(Update::Session(Batch { session: id, from, through: from + 1, changes }));
    while !a.queue.is_empty() {
        a.drain();
    }
    frame(a, 1100.);
    assert!(!a.take_effects().iter().any(|e| matches!(e, Effect::Agent(_) | Effect::Submit(_) | Effect::Enqueue { .. })));
}

#[test]
fn qwen_pending_vote_keeps_answers_until_an_explicit_retry() {
    let (mut a, id, approval) = submitted_qwen_form(true);
    let mut status = a.chats[&id].status.clone();
    status.approvals[0].answered = false;
    status.approvals[0].failures += 1;
    qwen_vote_change(&mut a, id, approval, status);
    assert_eq!(a.chats[&id].questions.input(BlockId(1), 0).unwrap().draft.text, "saved");
    assert!(a.surface.tree.nodes.iter().any(|n| n.role == Role::Button && n.name == "Повторить"));
    a.submit_question(id, BlockId(1));
    assert!(a.take_effects().is_empty());
    a.question_action(id, BlockId(1), Op::Send(Some(approval)));
    assert!(a.take_effects().iter().any(|e| matches!(e, Effect::Agent(CommandEnvelope { command: AgentCommand::ResolveApproval { id, answers, .. }, .. }) if *id == approval && answers.0["0"] == ["saved"])));
}

#[test]
fn qwen_removes_externally_resolved_forms_but_keeps_uncertain_answers() {
    for (blocking, lost) in [(true, false), (true, true), (false, false)] {
        let (mut a, id, approval) = submitted_qwen_form(blocking);
        let mut status = a.chats[&id].status.clone();
        status.approvals.clear();
        if lost {
            status.connection = None;
            status.link = Link::Lost { reason: DisconnectReason::ProcessExited, detail: String::new(), resumable: true };
        }
        qwen_vote_change(&mut a, id, approval, status);
        let saved = a.chats[&id].questions.input(BlockId(1), 0).map(|editor| editor.draft.text.as_str());
        assert_eq!(saved, (lost || !blocking).then_some("saved"));
    }
}

#[test]
fn an_answer_to_a_withdrawn_question_is_shown_before_it_becomes_a_message() {
    let (mut a, id) = quiet();
    let first = ask(&mut a, id, 1, vec![question("one", "First?")], true);
    let second = ask(&mut a, id, 2, vec![question("two", "Second?")], true);
    answer(&mut a, id, 1, "alpha");
    a.question_action(id, BlockId(1), Op::Next(0));
    answer(&mut a, id, 2, "beta");
    let c = a.chats.get_mut(&id).unwrap();
    c.status.approvals.retain(|p| p.request.id != first);
    c.questions.receive(&QuestionChange::Failed(first));
    a.question_action(id, BlockId(2), Op::Send(Some(second)));
    assert!(a.take_effects().is_empty());
    assert!(a.chats[&id].questions.input(BlockId(1), 0).is_some());
    frame(&mut a, 1200.);
    assert!(a.surface.tree.nodes.iter().any(|n| n.role == Role::Heading && n.name.starts_with("Запрос закрыт")));
    a.question_action(id, BlockId(1), Op::Next(0));
    a.question_action(id, BlockId(2), Op::Send(Some(second)));
    let effects = a.take_effects();
    let answered: Vec<_> = effects.iter().filter_map(|e| if let Effect::Agent(CommandEnvelope { command: AgentCommand::ResolveApproval { id, answers, .. }, .. }) = e { Some((*id, answers.0.clone())) } else { None }).collect();
    assert_eq!(answered, [(second, [("two".to_owned(), vec!["beta".to_owned()])].into())]);
    assert_eq!(effects.iter().filter(|e| matches!(e, Effect::Enqueue { .. } | Effect::Submit(_))).count(), 1);
}

#[test]
fn enter_before_the_first_frame_never_sends_an_answer_to_a_question_withdrawn_in_the_background() {
    for pages in [1, 2] {
        let (mut a, id) = quiet();
        let request = ask(&mut a, id, 1, (0..pages).map(|i| question(&format!("q{i}"), &format!("Question {i}?"))).collect(), true);
        for i in 0..pages {
            let questions = &mut a.chats.get_mut(&id).unwrap().questions;
            questions.editor(BlockId(1), i).unwrap().insert("alpha", false);
            questions.edited(BlockId(1), i);
        }
        if pages == 2 {
            a.question_action(id, BlockId(1), Op::Next(0));
        }
        frame(&mut a, 1200.);
        a.take_effects();
        let c = a.chats.get_mut(&id).unwrap();
        c.status.approvals.clear();
        c.questions.receive(&QuestionChange::Failed(request));
        for _ in 0..2 {
            a.submit_question(id, BlockId(1));
            assert!(a.take_effects().is_empty());
        }
        frame(&mut a, 1200.);
        assert!(a.surface.tree.nodes.iter().any(|n| n.role == Role::Heading && n.name.starts_with("Запрос закрыт")));
        a.submit_question(id, BlockId(1));
        assert_eq!(a.take_effects().iter().filter(|e| matches!(e, Effect::Enqueue { .. } | Effect::Submit(_))).count(), 1);
    }
}

#[test]
fn a_reply_that_was_not_sent_says_when_its_question_was_withdrawn() {
    let (mut a, id) = quiet();
    let request = ask(&mut a, id, 1, vec![question("one", "First?")], true);
    answer(&mut a, id, 1, "alpha");
    a.submit_question(id, BlockId(1));
    a.take_effects();
    a.update(Update::ApprovalNotSent { session: id, id: request });
    a.drain();
    let title = |a: &App, text: &str| a.surface.tree.nodes.iter().any(|n| n.role == Role::Heading && n.name.starts_with(text));
    frame(&mut a, 1200.);
    assert!(title(&a, "Не отправлено"));
    let c = a.chats.get_mut(&id).unwrap();
    c.status.approvals.clear();
    c.questions.receive(&QuestionChange::Failed(request));
    a.submit_question(id, BlockId(1));
    let sent = a.take_effects();
    assert!(!sent.iter().any(|e| matches!(e, Effect::Agent(_) | Effect::Enqueue { .. } | Effect::Submit(_))));
    frame(&mut a, 1200.);
    assert!(title(&a, "Запрос закрыт"));
}

#[test]
fn a_secret_answer_never_reaches_the_composer_draft() {
    let (mut a, id) = quiet();
    ask(&mut a, id, 1, vec![question("one", "Which value?")], false);
    answer(&mut a, id, 1, "password: correct-horse-battery");
    frame(&mut a, 1200.);
    let before = a.chats[&id].editor.draft.text.clone();
    a.question_action(id, BlockId(1), Op::Insert);
    assert_eq!(a.chats[&id].editor.draft.text, before);
    let c = a.chats.get_mut(&id).unwrap();
    c.questions.editor(BlockId(1), 0).unwrap().select_all();
    answer(&mut a, id, 1, "blue");
    a.question_action(id, BlockId(1), Op::Insert);
    assert!(a.chats[&id].editor.draft.text.contains("blue"));
}

#[test]
fn pinned_forms_name_their_fields_and_show_direction_controls() {
    let (mut a, id) = quiet();
    let mut items = vec![question("source", "Copy\u{202e} files"), question("destination", "Copy files")];
    for item in &mut items {
        item.header = item.id.clone();
        item.choices = vec![QuestionChoice { label: "a\u{2066}b".into(), description: "c\u{202e}d".into() }];
    }
    let c = a.chats.get_mut(&id).unwrap();
    c.questions.receive(&QuestionChange::Asked { block: BlockId(1), key: "form".into(), request: None, items: items.into(), form: true });
    frame(&mut a, 1200.);
    let nodes = &a.surface.tree.nodes;
    assert!(nodes.iter().any(|n| n.role == Role::Text && n.name == "source\nCopy⟨U+202E⟩ files"));
    assert!(nodes.iter().any(|n| n.role == Role::ToggleButton && n.name == "a⟨U+2066⟩b" && n.help.as_deref() == Some("c⟨U+202E⟩d")));
    a.question_action(id, BlockId(1), Op::Next(0));
    frame(&mut a, 1200.);
    assert!(a.surface.tree.nodes.iter().any(|n| n.name == "destination\nCopy files"));
}

#[test]
fn a_question_without_choices_is_a_plain_field() {
    for (language, name, head) in [(Language::English, "Your answer", "Type an answer"), (Language::Russian, "Ваш ответ", "Введите ответ")] {
        let (mut a, id) = quiet();
        a.settings.language = language;
        let optional = Question { optional: true, ..question("note", "Note?") };
        let picked = Question { choices: vec![QuestionChoice { label: "Stable".into(), description: String::new() }], ..question("pick", "Which?") };
        ask(&mut a, id, 1, vec![question("count", "How many?"), optional, picked], true);
        let edit = |a: &App| a.surface.tree.nodes.iter().find(|n| n.role == Role::Edit && n.name.starts_with(name)).map(|n| (n.name.clone(), n.selected)).unwrap();
        frame(&mut a, 1200.);
        assert_eq!(edit(&a), (name.to_owned(), None));
        a.chats.get_mut(&id).unwrap().questions.focus_editor(BlockId(1), 0);
        frame(&mut a, 1200.);
        assert!(a.surface.tree.nodes.iter().any(|n| n.role == Role::Heading && n.name.starts_with(head)));
        answer(&mut a, id, 1, "3");
        a.question_action(id, BlockId(1), Op::Next(0));
        a.chats.get_mut(&id).unwrap().questions.focus_editor(BlockId(1), 1);
        a.question_action(id, BlockId(1), Op::Next(1));
        frame(&mut a, 1200.);
        assert!(edit(&a).0.contains(" · ") && edit(&a).1.is_some());
    }
}
