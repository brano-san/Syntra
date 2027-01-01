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
    put(id, Body::User { answers: None, key: key.clone(), text: text.into(), attachments: vec![], steering: false, delivery })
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
    let start = prompt.find("assistant: ").unwrap();
    let excerpt = prompt[start..].split_once("\nSide question: ").unwrap().0;
    assert!(excerpt.len() <= 16384 && excerpt.len() > 16300);
}

#[test]
fn an_oversized_side_answer_counts_as_missing_context() {
    let (mut a, id) = claude_with(vec![]);
    assert!(a.open_side(id, "Почему?"));
    a.side_action(id, side::Op::Send);
    let request = a.take_effects().into_iter().find_map(|e| if let Effect::SideAsk { request, .. } = e { Some(request) } else { None }).unwrap();
    a.side_reply(id, request, "x".repeat(25_000), true, false);
    assert!(a.open_side(id, "А теперь?"));
    assert!(asked(&mut a).is_none());
    frame(&mut a, 1280.);
    assert!(a.surface.tree.nodes.iter().any(|n| n.role == Role::Status && n.name == a.lang().t(L::SideNoContext)));
    a.side_action(id, side::Op::Send);
    assert!(asked(&mut a).unwrap().contains("А теперь?"));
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
    for provider in ProviderKind::ALL.into_iter().filter(|p| !p.suggested_model().is_empty()) {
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
    for (provider, count) in [(ProviderKind::Codex, 14), (ProviderKind::Codex, 1), (ProviderKind::Claude, 1)] {
        let mut a = scene(0);
        let id = new_chat(&mut a, provider);
        let mut setup = model_setup("Other");
        if let ProviderSetup::Ready { models, .. } = &mut setup {
            models.remove(0);
            models.truncate(count);
        }
        a.update(Update::Setup { login: None, provider, target: Target::Local, setup });
        settle(&mut a);
        assert!(a.chats[&id].meta.settings.awaiting_catalog);
        assert_eq!(a.chats[&id].meta.settings.model, None);
    }
}

fn catalogue_with_default(id: &str) -> ProviderSetup {
    let mut setup = model_setup("Other");
    if let ProviderSetup::Ready { models, .. } = &mut setup {
        models.remove(0);
        for model in models {
            model.is_default = model.id == id;
        }
    }
    setup
}

fn note(a: &App, id: SessionId) -> Option<L> {
    a.before_send(&a.chats[&id]).map(|review| review.reason)
}

#[test]
fn the_model_note_matches_the_model_that_will_be_used() {
    let provider = ProviderKind::Codex;
    let mut a = scene(0);
    let id = new_chat(&mut a, provider);
    let load = |a: &mut App, setup| {
        a.update(Update::Setup { login: None, provider, target: Target::Local, setup });
        settle(a);
    };
    load(&mut a, catalogue_with_default("id1"));
    assert_eq!(note(&a, id), Some(L::ModelSubstituted));
    load(&mut a, catalogue_with_default("id2"));
    assert_eq!(a.chats[&id].meta.settings.model.as_deref(), Some("id1"));
    assert_eq!(note(&a, id), Some(L::ModelDiffers));
    let mut listed = catalogue_with_default("id2");
    if let ProviderSetup::Ready { models, .. } = &mut listed {
        models[5].label = provider.suggested_model().into();
    }
    load(&mut a, listed);
    assert_eq!(a.chats[&id].meta.settings.model.as_deref(), Some("id1"));
    assert_eq!(note(&a, id), Some(L::ModelDiffers));
    a.choose(id, Choice::Model(provider, Some("id1".into())));
    assert_eq!(note(&a, id), None);
}

#[test]
fn a_restored_draft_still_reports_the_substituted_model() {
    let provider = ProviderKind::Codex;
    for awaiting in [true, false] {
        let mut a = scene(0);
        let id = new_chat(&mut a, provider);
        if !awaiting {
            a.update(Update::Setup { login: None, provider, target: Target::Local, setup: catalogue_with_default("id1") });
            settle(&mut a);
        }
        let mut meta = a.chats[&id].meta.clone();
        assert_eq!(meta.settings.awaiting_catalog, awaiting);
        meta.id = SessionId::fresh();
        let restored = meta.id;
        a.chats.insert(restored, Chat::stored(StoredSession { meta, revision: 0, blocks: 0, workers: Default::default(), draft: Draft { text: "saved".into(), ..Default::default() }, view: Default::default() }));
        for (default, reason) in [("id1", L::ModelSubstituted), ("id2", L::ModelDiffers)] {
            a.update(Update::Setup { login: None, provider, target: Target::Local, setup: catalogue_with_default(default) });
            settle(&mut a);
            assert_eq!(a.chats[&restored].meta.settings.model.as_deref(), Some("id1"));
            assert_eq!(note(&a, restored), Some(reason));
        }
    }
}

#[test]
fn a_restarted_draft_remembers_whether_the_model_was_chosen_automatically() {
    let provider = ProviderKind::Codex;
    let load = |a: &mut App, setup| {
        a.update(Update::Setup { login: None, provider, target: Target::Local, setup });
        settle(a);
    };
    let saved = |a: &mut App| {
        a.save_due(Instant::now(), true);
        a.take_effects().into_iter().filter_map(|e| if let Effect::SaveDraft { draft, .. } = e { Some(draft) } else { None }).next_back().unwrap()
    };
    for chosen in [false, true] {
        let mut a = scene(0);
        let id = new_chat(&mut a, provider);
        load(&mut a, catalogue_with_default("id1"));
        a.event(Event::Text("saved".into()), &mut Window::default());
        let mut draft = saved(&mut a);
        assert_eq!(draft.automatic_model, Some(true));
        if chosen {
            a.choose(id, Choice::Model(provider, Some("id1".into())));
            let revision = draft.revision;
            draft = saved(&mut a);
            assert!(draft.revision > revision);
            assert_eq!(draft.automatic_model, Some(false));
        }
        let meta = a.chats[&id].meta.clone();
        let mut b = scene(0);
        b.settings.provider_defaults.clear();
        b.chats.insert(id, Chat::stored(StoredSession { meta, revision: 0, blocks: 0, workers: Default::default(), draft, view: Default::default() }));
        let mut listed = catalogue_with_default("id2");
        if let ProviderSetup::Ready { models, .. } = &mut listed {
            models[5].label = provider.suggested_model().into();
        }
        load(&mut b, listed);
        assert_eq!(b.chats[&id].meta.settings.model.as_deref(), Some("id1"));
        assert_eq!(note(&b, id), (!chosen).then_some(L::ModelDiffers));
    }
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
        assert_eq!(a.notification_host.toast.as_ref().unwrap().0, a.lang().t(L::ModelsLoading));
        assert_eq!(a.chats[&id].editor.draft.text, "early");
        assert!(!a.take_effects().iter().any(|e| matches!(e, Effect::Submit(_))));
    }
}

#[test]
fn removing_or_taking_the_waiting_message_makes_the_chat_ready_again() {
    for taking in [false, true] {
        let mut a = scene(1);
        let id = a.current().unwrap();
        let mut cx = Window::default();
        a.chats.get_mut(&id).unwrap().status.turn = None;
        a.take_effects();
        a.event(Event::Text("alpha".into()), &mut cx);
        key(&mut a, &mut cx, Key::Enter, Mods::NONE);
        let effects = a.take_effects();
        let Some(Effect::Submit(first)) = effects.iter().find(|e| matches!(e, Effect::Submit(_))) else { panic!() };
        let item = Arc::new(QueueItem { answers: None, message: first.message.clone(), draft: Draft { text: "alpha".into(), ..Default::default() } });
        a.update(Update::Queue { session: id, state: QueueView { items: vec![item.clone()], ..Default::default() } });
        a.update(Update::SubmissionResult { session: id, message: first.message.clone(), stored: true });
        settle(&mut a);
        assert!(a.chats[&id].must_queue());
        if taking {
            let revision = a.chats[&id].editor.draft.revision + 1;
            a.queue_action(id, item.message.clone(), QueueAction::Take(revision));
            a.update(Update::Taken { session: id, draft: Draft { revision, ..item.draft.clone() } });
        } else {
            a.update(Update::QueueRemoved { session: id, item, index: 0, origin: crate::effect::QueueOrigin::Paused(QueuePause::Restart) });
        }
        a.update(Update::Queue { session: id, state: QueueView::default() });
        settle(&mut a);
        assert!(!a.chats[&id].must_queue());
        a.take_effects();
        a.event(Event::Text("beta".into()), &mut cx);
        key(&mut a, &mut cx, Key::Enter, Mods::NONE);
        let effects = a.take_effects();
        assert!(effects.iter().any(|e| matches!(e, Effect::Submit(_))));
        assert!(!effects.iter().any(|e| matches!(e, Effect::Enqueue { .. })));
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
    frame(&mut a, 1280.);
    for cancel in [true, false] {
        a.run(Action::Attach(id), Rect::default(), &mut cx);
        a.flush_window(&mut cx);
        assert_eq!(a.popup.as_ref().unwrap().kind, Panel::Select(id, Selector::Project));
        if cancel {
            key(&mut a, &mut cx, Key::Escape, Mods::NONE);
            assert!(a.popup.is_none() && a.waiting_attachments.is_empty());
        }
        assert_eq!(cx.token, 0);
    }
    a.run(Action::Pick(id, Choice::Workspace(ProjectId(1), WorkspaceId(11))), Rect::default(), &mut cx);
    a.flush_window(&mut cx);
    let token = cx.token;
    assert!(matches!(a.requests.get(&token), Some(Request::Files(session)) if *session == id));
    a.flush_window(&mut cx);
    assert_eq!(cx.token, token);
}

fn paste_file(a: &mut App, cx: &mut Window) {
    key(a, cx, Key::Char('v'), Mods::CTRL);
    let content = ClipboardContent { files: vec!["D:/notes.txt".into()], ..Default::default() };
    a.event(Event::Clipboard { token: cx.token, content }, cx);
}

#[test]
fn a_pasted_file_is_forgotten_when_the_project_choice_is_cancelled() {
    for escape in [true, false] {
        let (mut a, id) = unassigned();
        let mut cx = Window::default();
        paste_file(&mut a, &mut cx);
        assert_eq!(a.waiting_attachments.len(), 1);
        if escape {
            key(&mut a, &mut cx, Key::Escape, Mods::NONE);
        } else {
            a.event(Event::Focus(false), &mut cx);
        }
        assert!(a.popup.is_none() && a.waiting_attachments.is_empty());
        assert_eq!(a.notification_host.toast.as_ref().unwrap().0, a.lang().t(L::AttachCancelled));
        a.event(Event::Text("another request".into()), &mut cx);
        a.run(Action::Pick(id, Choice::Workspace(ProjectId(1), WorkspaceId(11))), Rect::default(), &mut cx);
        a.flush_window(&mut cx);
        assert!(!a.take_effects().iter().any(|e| matches!(e, Effect::AttachFiles { .. })));
        assert_eq!(a.chats[&id].attaching, 0);
    }
}

#[test]
fn a_pasted_file_waits_while_a_new_folder_is_being_added() {
    let (mut a, id) = unassigned();
    let mut cx = Window::default();
    paste_file(&mut a, &mut cx);
    a.run(Action::Add(None), Rect::default(), &mut cx);
    a.event(Event::Focus(false), &mut cx);
    assert_eq!(a.waiting_attachments.len(), 1);
    a.event(Event::Picked { token: cx.token, paths: vec![] }, &mut cx);
    assert!(a.waiting_attachments.is_empty());
    a.run(Action::Pick(id, Choice::Workspace(ProjectId(1), WorkspaceId(11))), Rect::default(), &mut cx);
    assert!(!a.take_effects().iter().any(|e| matches!(e, Effect::AttachFiles { .. })));
}

#[test]
fn a_pasted_file_is_attached_once_after_the_project_is_chosen() {
    let (mut a, id) = unassigned();
    let mut cx = Window::default();
    paste_file(&mut a, &mut cx);
    assert_eq!(a.popup.as_ref().unwrap().kind, Panel::Select(id, Selector::Project));
    assert_eq!(a.notification_host.toast.as_ref().unwrap().0, a.lang().t(L::AttachAfterProject));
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
    let completed = Change::Status(Box::new(SessionStatus { finished_turns: 3, last_outcome: Some(TurnOutcome::Completed), ..Default::default() }));
    change(&mut a, id, vec![reply(5_000), completed]);
    assert_eq!(a.chats[&id].last_duration, Some(5_000));
}

#[test]
fn a_failure_in_the_same_batch_does_not_keep_the_earlier_duration() {
    use syntra_core::session::{Resume, SessionState};
    let mut a = scene(1);
    let id = a.current().unwrap();
    let mut state = SessionState::new(id, Resume::default());
    let connection = ConnectionId::fresh();
    state.connecting(connection);
    let mut feed = |at_ms, event| state.apply(SessionEvent { connection, session: id, scope: Scope::Foreground, event, at_ms });
    feed(1_000, AgentEvent::TurnStarted { turn: "one".into(), origin: TurnOrigin::Unknown });
    feed(2_000, AgentEvent::TextFinished { key: "text".into(), text: "done".into() });
    feed(73_000, AgentEvent::TurnEnded { turn: "one".into(), outcome: TurnOutcome::Completed });
    feed(73_000, AgentEvent::TurnStarted { turn: "two".into(), origin: TurnOrigin::Unknown });
    feed(73_000, AgentEvent::TurnEnded { turn: "two".into(), outcome: TurnOutcome::Failed { message: "refused".into() } });
    let batch = state.take_batch().unwrap();
    assert!(batch.changes.iter().any(|c| matches!(c, Change::Block { patch: Patch::Put { block, .. }, .. } if matches!(block.body, Body::Assistant { duration_ms: Some(72_000), .. }))));
    a.chats.get_mut(&id).unwrap().last_duration = None;
    change(&mut a, id, batch.changes.to_vec());
    assert_eq!(a.chats[&id].last_duration, None);
    assert_eq!(a.chats[&id].status.finished_turns, 2);
}

#[test]
fn equal_failures_of_two_chats_with_one_title_are_both_shown() {
    let mut a = scene(1);
    let current = a.current().unwrap();
    let ids: Vec<_> = a.chats.keys().copied().filter(|id| *id != current).take(2).collect();
    for &id in &ids {
        a.chats.get_mut(&id).unwrap().meta.title = "Same".into();
    }
    for _ in 0..2 {
        for &id in &ids {
            a.update(Update::Failure { session: Some(id), message: "disk full".into() });
        }
    }
    settle(&mut a);
    frame(&mut a, 1280.);
    assert_eq!(a.surface.tree.nodes.iter().filter(|n| n.role == Role::Alert && n.name == "Same: disk full").count(), 2);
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
        assert_eq!(a.notification_host.toast.as_ref().unwrap().0, "own failure");
        for i in 0..5 {
            a.update(Update::Failure { session: Some(ids[0]), message: format!("error {i}") });
        }
        settle(&mut a);
        assert_eq!(a.notification_host.failures.len(), 3);
        let expired = Instant::now() - Duration::from_millis(1);
        a.notification_host.failures.iter_mut().for_each(|(.., until)| *until = expired);
        a.notification_host.toast = None;
        frame(&mut a, 1280.);
        assert!(a.notification_host.failures.is_empty() && !a.surface.tree.nodes.iter().any(|n| n.role == Role::Alert));
    }
}
