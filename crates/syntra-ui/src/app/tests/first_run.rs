use super::*;
use syntra_core::document::BlockMeta;
use syntra_core::failure::FailureKind;
use syntra_core::transcript::Block;

fn settle(a: &mut App) {
    while !a.queue.is_empty() {
        a.drain();
    }
}

fn change(a: &mut App, session: SessionId, changes: Vec<Change>) {
    let from = a.chats[&session].revision;
    a.update(Update::Session(Batch { session, from, through: from + 1, changes: Arc::new(changes) }));
    settle(a);
}

fn put(id: u32, body: Body) -> Change {
    let block = Arc::new(Block { id: BlockId(id), revision: 1, at_ms: 1, body });
    Change::Block { stream: Scope::Foreground, patch: Patch::Put { meta: BlockMeta::of(&block), block } }
}

fn prompt(id: u32, key: &NativeId, text: &str, delivery: Delivery) -> Change {
    put(id, Body::User { key: key.clone(), text: text.into(), attachments: vec![], steering: false, delivery })
}

fn answer(text: &str) -> Arc<Block> {
    Arc::new(Block { id: BlockId(0), at_ms: 0, revision: 1, body: Body::Assistant { key: "a".into(), text: text.into(), complete: true, summary: None, duration_ms: None } })
}

fn claude_with(blocks: Vec<Arc<Block>>) -> (App, SessionId) {
    let mut a = scene(1);
    let id = a.current().unwrap();
    let c = a.chats.get_mut(&id).unwrap();
    c.meta.provider = ProviderKind::Claude;
    let s = c.current_mut().unwrap();
    s.document = Document::new(blocks.iter().map(|b| BlockMeta::of(b)).collect());
    s.document.supply(blocks);
    a.take_effects();
    (a, id)
}

fn asked(a: &mut App) -> Option<Arc<str>> {
    a.take_effects().into_iter().find_map(|e| if let Effect::SideAsk { prompt, .. } = e { Some(prompt) } else { None })
}

#[test]
fn long_last_answer_reaches_the_side_question_shortened() {
    let text = format!("первое{}последнее", "ж".repeat(10 * 1024));
    let (mut a, id) = claude_with(vec![answer(&text)]);
    assert!(a.open_side(id, "Почему?"));
    let prompt = asked(&mut a).unwrap();
    assert!(prompt.contains("последнее") && !prompt.contains("первое"));
    assert!(prompt.contains("[earlier text omitted]"));
    assert!(prompt.matches('ж').count() * 2 > 15 * 1024);
    let excerpt = prompt.split_once("assistant: ").unwrap().1.split_once("\nSide question: ").unwrap().0;
    assert!(excerpt.trim_end().len() <= 16384);
}

#[test]
fn side_question_without_context_needs_a_second_send() {
    let (mut a, id) = claude_with(vec![]);
    assert!(a.open_side(id, "Почему?"));
    assert!(asked(&mut a).is_none());
    assert_eq!(a.sides[&id].editor.draft.text, "Почему?");
    frame(&mut a, 1280.);
    assert!(a.surface.tree.nodes.iter().any(|n| n.role == Role::Status && n.name == a.lang().t(L::SideNoContext)));
    a.side_action(id, side::Op::Send);
    assert!(asked(&mut a).unwrap().contains("Почему?"));
}

fn new_chat(a: &mut App, provider: ProviderKind) -> SessionId {
    a.settings.provider_defaults.clear();
    a.settings.preferred = provider;
    key(a, &mut Window::default(), Key::Char('t'), Mods::CTRL);
    a.current().unwrap()
}

#[test]
fn missing_recommendation_falls_back_to_the_provider_default_in_every_new_chat() {
    for provider in ProviderKind::ALL {
        let mut a = scene(0);
        let mut cx = Window::default();
        let mut setup = model_setup("Other");
        if let ProviderSetup::Ready { models, .. } = &mut setup {
            models[0].id = "listed-default".into();
            models[0].efforts = vec!["low".into()];
            models[0].default_effort = None;
        }
        let first = new_chat(&mut a, provider);
        a.update(Update::Setup { login: None, provider, target: Target::Local, setup });
        settle(&mut a);
        for round in 0..2 {
            let id = if round == 0 { first } else { new_chat(&mut a, provider) };
            let settings = a.chats[&id].meta.settings.clone();
            assert_eq!(settings.model.as_deref(), Some("listed-default"));
            assert_eq!(settings.effort, None);
            assert_eq!(settings.permissions, PermissionMode::Ask);
            frame(&mut a, 1280.);
            assert!(a.surface.tree.nodes.iter().any(|n| n.role == Role::Button && n.name.contains(a.lang().t(L::ModelSubstituted))));
            a.event(Event::Text("hello".into()), &mut cx);
            key(&mut a, &mut cx, Key::Enter, Mods::NONE);
            assert!(a.take_effects().iter().any(|e| matches!(e, Effect::Submit(s) if s.session == id && s.settings.model.as_deref() == Some("listed-default"))));
        }
        let id = new_chat(&mut a, provider);
        a.choose(id, Choice::Model(provider, Some("id2".into())));
        assert!(a.before_send(&a.chats[&id]).is_none());
    }
}

#[test]
fn a_catalogue_without_a_default_still_waits_for_a_choice() {
    let mut a = scene(0);
    let id = new_chat(&mut a, ProviderKind::Codex);
    let mut setup = model_setup("Other");
    if let ProviderSetup::Ready { models, .. } = &mut setup {
        models.remove(0);
    }
    a.update(Update::Setup { login: None, provider: ProviderKind::Codex, target: Target::Local, setup });
    settle(&mut a);
    assert!(a.chats[&id].meta.settings.awaiting_catalog);
}

#[test]
fn sending_before_the_catalogue_explains_the_wait_and_keeps_the_draft() {
    for checking in [false, true] {
        let mut a = scene(0);
        let mut cx = Window::default();
        let provider = ProviderKind::Claude;
        let id = new_chat(&mut a, provider);
        if checking {
            a.update(Update::Setup { login: None, provider, target: Target::Local, setup: ProviderSetup::Checking });
            settle(&mut a);
        }
        a.event(Event::Text("early".into()), &mut cx);
        key(&mut a, &mut cx, Key::Enter, Mods::NONE);
        assert!(a.popup.is_none());
        assert_eq!(a.toast.as_ref().unwrap().0, a.lang().t(L::ModelsLoading));
        assert_eq!(a.chats[&id].editor.draft.text, "early");
        assert!(!a.take_effects().iter().any(|e| matches!(e, Effect::Submit(_))));
    }
}

#[test]
fn a_message_typed_before_the_turn_starts_is_queued() {
    let mut a = scene(1);
    let id = a.current().unwrap();
    let mut cx = Window::default();
    a.chats.get_mut(&id).unwrap().status.turn = None;
    a.take_effects();
    a.event(Event::Text("alpha".into()), &mut cx);
    key(&mut a, &mut cx, Key::Enter, Mods::NONE);
    let effects = a.take_effects();
    let Some(Effect::Submit(first)) = effects.iter().find(|e| matches!(e, Effect::Submit(_))) else { panic!() };
    a.update(Update::SubmissionResult { session: id, message: first.message.clone(), stored: true });
    settle(&mut a);
    a.event(Event::Text("beta".into()), &mut cx);
    key(&mut a, &mut cx, Key::Enter, Mods::NONE);
    let effects = a.take_effects();
    let Some(Effect::Enqueue { item, during: None, .. }) = effects.iter().find(|e| matches!(e, Effect::Enqueue { .. })) else { panic!() };
    assert_eq!(item.draft.text, "beta");
    assert!(!effects.iter().any(|e| matches!(e, Effect::Submit(_))));
    a.update(Update::SubmissionResult { session: id, message: item.message.clone(), stored: true });
    settle(&mut a);
    assert!(a.chats[&id].editor.draft.text.is_empty());
    change(&mut a, id, vec![prompt(1, &first.message, "alpha", Delivery::Accepted)]);
    assert!(!a.chats[&id].must_queue());
}

#[test]
fn retry_clears_only_the_unchanged_restored_draft() {
    for edited in [false, true] {
        let mut a = scene(1);
        let id = a.current().unwrap();
        let mut cx = Window::default();
        a.chats.get_mut(&id).unwrap().status.turn = None;
        a.take_effects();
        a.event(Event::Text("once".into()), &mut cx);
        key(&mut a, &mut cx, Key::Enter, Mods::NONE);
        let effects = a.take_effects();
        let Some(Effect::Submit(first)) = effects.iter().find(|e| matches!(e, Effect::Submit(_))) else { panic!() };
        a.update(Update::SubmissionResult { session: id, message: first.message.clone(), stored: true });
        settle(&mut a);
        change(&mut a, id, vec![prompt(1, &first.message, "once", Delivery::Rejected)]);
        assert_eq!(a.chats[&id].editor.draft.text, "once");
        if edited {
            a.event(Event::Text(" more".into()), &mut cx);
        }
        a.repeat_prompt(id, BlockId(1), None);
        let effects = a.take_effects();
        let Some(Effect::Submit(retry)) = effects.iter().find(|e| matches!(e, Effect::Submit(_))) else { panic!() };
        assert_eq!(retry.text.as_ref(), "once");
        assert_ne!(retry.message, first.message);
        a.update(Update::SubmissionResult { session: id, message: retry.message.clone(), stored: true });
        settle(&mut a);
        assert_eq!(a.chats[&id].editor.draft.text, if edited { "once more" } else { "" });
    }
}

fn unassigned() -> (App, SessionId) {
    let mut a = App::new(false);
    a.update(Update::Loaded(Box::default()));
    settle(&mut a);
    for project in scene(0).projects {
        a.update(Update::Project(project));
    }
    settle(&mut a);
    a.take_effects();
    let id = a.current().unwrap();
    assert!(a.chats[&id].meta.root.path.is_empty());
    (a, id)
}

#[test]
fn attaching_without_a_project_asks_for_one() {
    let (mut a, id) = unassigned();
    let mut cx = Window::default();
    a.run(Action::Attach(id), Rect::default(), &mut cx);
    assert_eq!(a.popup.as_ref().unwrap().kind, Panel::Select(id, Selector::Project));
    assert_eq!(cx.token, 0);
    assert!(a.waiting_attachments.is_empty());
}

#[test]
fn a_pasted_file_is_attached_once_after_the_project_is_chosen() {
    let (mut a, id) = unassigned();
    let mut cx = Window::default();
    key(&mut a, &mut cx, Key::Char('v'), Mods::CTRL);
    let content = ClipboardContent { files: vec!["D:/notes.txt".into()], ..Default::default() };
    a.event(Event::Clipboard { token: cx.token, content }, &mut cx);
    assert_eq!(a.popup.as_ref().unwrap().kind, Panel::Select(id, Selector::Project));
    assert_eq!(a.toast.as_ref().unwrap().0, a.lang().t(L::AttachAfterProject));
    assert!(!a.take_effects().iter().any(|e| matches!(e, Effect::AttachFiles { .. })));
    for expected in [1, 0] {
        a.run(Action::Pick(id, Choice::Workspace(ProjectId(1), WorkspaceId(11))), Rect::default(), &mut cx);
        let effects = a.take_effects();
        assert_eq!(effects.iter().filter(|e| matches!(e, Effect::AttachFiles { session, paths } if *session == id && paths.len() == 1)).count(), expected);
    }
    assert_eq!(a.chats[&id].attaching, 1);
}

#[test]
fn an_instant_failure_does_not_show_the_previous_duration() {
    let failed = |finished_turns| Change::Status(Box::new(SessionStatus { finished_turns, failure: Some(FailureKind::Session), last_outcome: Some(TurnOutcome::Failed { message: "refused".into() }), ..Default::default() }));
    let reply = |ms| put(1, Body::Assistant { key: "r".into(), text: "done".into(), complete: true, summary: None, duration_ms: Some(ms) });
    let mut a = scene(1);
    let id = a.current().unwrap();
    change(&mut a, id, vec![reply(72_000)]);
    change(&mut a, id, vec![failed(1)]);
    assert_eq!(a.chats[&id].last_duration, Some(72_000));
    change(&mut a, id, vec![failed(2)]);
    assert_eq!(a.chats[&id].last_duration, None);
    change(&mut a, id, vec![reply(5_000), failed(3)]);
    assert_eq!(a.chats[&id].last_duration, Some(5_000));
}

#[test]
fn background_failures_are_named_and_stay_visible_together() {
    for language in [Language::Russian, Language::English] {
        let mut a = scene(1);
        a.settings.language = language;
        let current = a.current().unwrap();
        let ids = ["Метрики проекта", "Сборка Linux"].map(|title| a.chats.values().find(|c| c.meta.title == title).unwrap().meta.id);
        assert!(!ids.contains(&current));
        for id in ids {
            a.update(Update::Failure { session: Some(id), message: "disk full".into() });
        }
        settle(&mut a);
        frame(&mut a, 1280.);
        let alerts: Vec<_> = a.surface.tree.nodes.iter().filter(|n| n.role == Role::Alert).map(|n| (n.name.to_string(), n.bounds)).collect();
        assert_eq!(alerts.iter().map(|(name, _)| name.as_str()).collect::<Vec<_>>(), ["Сборка Linux: disk full", "Метрики проекта: disk full"]);
        assert!(alerts[1].1.bottom() < alerts[0].1.y);
        a.update(Update::Failure { session: Some(current), message: "own failure".into() });
        settle(&mut a);
        assert_eq!(a.toast.as_ref().unwrap().0, "own failure");
        for i in 0..5 {
            a.update(Update::Failure { session: Some(ids[0]), message: format!("error {i}") });
        }
        settle(&mut a);
        assert_eq!(a.failures.len(), 3);
        let expired = Instant::now() - Duration::from_millis(1);
        a.failures.iter_mut().for_each(|(_, until)| *until = expired);
        a.toast = None;
        frame(&mut a, 1280.);
        assert!(a.failures.is_empty() && !a.surface.tree.nodes.iter().any(|n| n.role == Role::Alert));
    }
}
