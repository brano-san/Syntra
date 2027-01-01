use super::*;

fn invoke(a: &mut App, command: &str) -> Vec<Effect> {
    let id = a.current().unwrap();
    let c = a.chats.get_mut(&id).unwrap();
    c.editor.select_all();
    c.editor.insert(command, false);
    assert!(a.dispatch_slash(id, &mut Window::default()));
    a.take_effects()
}

fn idle(provider: ProviderKind) -> App {
    let mut a = scene(1);
    let id = a.current().unwrap();
    let c = a.chats.get_mut(&id).unwrap();
    c.meta.provider = provider;
    c.meta.external_id = Some("test".into());
    c.status.turn = None;
    c.status.ready.as_mut().unwrap().capabilities.fork = true;
    c.workers = Workers::default();
    a.take_effects();
    a
}

#[test]
fn qwen_rewind_requires_the_original_connection_and_never_sends_slash_arguments() {
    let mut a = idle(ProviderKind::Qwen);
    a.settings.acp.insert(AcpAgent::Qwen);
    let parent = a.current().unwrap();
    let c = a.chats.get_mut(&parent).unwrap();
    Arc::make_mut(&mut c.meta.history).qwen_native = true;
    c.blocks = 2;
    let ready = c.status.ready.as_mut().unwrap();
    ready.external_id = "test".into();
    ready.capabilities.fork_at_turn = true;
    for command in ["/rewind 2", "/branch name"] {
        let effects = invoke(&mut a, command);
        assert!(effects.iter().all(|effect| !matches!(effect, Effect::InspectTurn { .. } | Effect::Submit(_) | Effect::Agent(_) | Effect::Enqueue { .. } | Effect::ForkSession(_))));
        assert_eq!(a.chats[&parent].editor.draft.text, command);
    }
    let effects = invoke(&mut a, "/rewind");
    assert!(effects.iter().any(|effect| matches!(effect, Effect::InspectTurn { block: BlockId(1), rewind: true, latest: true, .. })));
    let field = a.popup.as_ref().unwrap().field;
    let point = BranchPoint { parent, turn: "t1".into(), through: 0, messages: 0, native: false };
    let preview = TurnPreview { point, ordinal: 1, label: "first".into(), context: "first".into(), included: 0, completed: true };
    a.update(Update::TurnDetails { request: field, preview: Some(Box::new(preview)) });
    a.drain();
    a.refresh_choices();
    let popup = a.popup.as_ref().unwrap();
    assert_eq!(popup.editor.draft.text, "first");
    let action = popup.entries.iter().find(|i| matches!(i.action, Action::CreateBranch(..))).unwrap().action.clone();
    a.chats.get_mut(&parent).unwrap().status.connection = None;
    a.take_effects();
    a.run(action, Rect::default(), &mut Window::default());
    assert!(a.take_effects().is_empty());
}

#[test]
fn branch_review_revalidates_source_ignores_stale_replies_and_never_resubmits() {
    for changed in [false, true] {
        let mut a = idle(ProviderKind::Claude);
        let mut cx = Window::default();
        let parent = a.current().unwrap();
        frame(&mut a, 440.);
        let review = a.review_turn(parent, BlockId(0)).unwrap();
        a.show(Panel::Turn(Arc::new(review)), Rect::default());
        let field = a.popup.as_ref().unwrap().field;
        let point = BranchPoint { parent, turn: "t1".into(), through: 2, messages: 2, native: false };
        let preview = TurnPreview { point: point.clone(), ordinal: 1, label: "answer".into(), context: "safe context".into(), included: 2, completed: true };
        a.update(Update::TurnDetails { request: field + 1, preview: Some(Box::new(preview.clone())) });
        a.drain();
        assert!(a.popup.as_ref().unwrap().editor.draft.text.is_empty());
        a.update(Update::TurnDetails { request: field, preview: Some(Box::new(preview)) });
        a.drain();
        a.event(Event::Text("!".into()), &mut cx);
        a.refresh_choices();
        let action = a.popup.as_ref().unwrap().entries.iter().find(|i| matches!(i.action, Action::CreateBranch(..))).unwrap().action.clone();
        let original = a.chats[&parent].editor.draft.clone();
        if changed {
            a.chats.get_mut(&parent).unwrap().meta.external_id = Some("other".into())
        }
        a.take_effects();
        a.run(action.clone(), Rect::default(), &mut cx);
        a.run(action, Rect::default(), &mut cx);
        let effects = a.take_effects();
        if changed {
            assert!(effects.is_empty());
            continue;
        }
        let [Effect::ForkSession(r)] = &effects[..] else { panic!("{effects:?}") };
        assert_eq!(r.prompt, "safe context!");
        let id = SessionId::fresh();
        let mut meta = a.chats[&parent].meta.clone();
        meta.id = id;
        meta.external_id = None;
        Arc::make_mut(&mut meta.history).branch = Some(point);
        let session = StoredSession { meta, blocks: 2, revision: 0, workers: Default::default(), draft: Draft { text: r.prompt.clone(), ..Default::default() }, view: Default::default() };
        a.forked(parent, r.revision, Some(Box::new(session)), false, None);
        assert_eq!(a.layout.focus_history().len(), 2);
        assert_eq!(a.chats[&parent].editor.draft, original);
        assert!(a.take_effects().iter().all(|effect| !matches!(effect, Effect::Submit(_) | Effect::Agent(_) | Effect::Enqueue { .. } | Effect::Reconnect { .. })));
    }
}

#[test]
fn fork_commands_wait_for_storage_and_only_background_preserves_focus() {
    for (provider, command, name, prompt, background) in [
        (ProviderKind::Codex, "/fork", "", "", false),
        (ProviderKind::Claude, "/fork explain", "", "explain", false),
        (ProviderKind::Claude, "/branch Моя ветка", "Моя ветка", "", false),
        (ProviderKind::Claude, "/background review", "", "review", true),
        (ProviderKind::Claude, "/bg", "", "", true),
    ] {
        let mut a = idle(provider);
        let parent = a.current().unwrap();
        let effects = invoke(&mut a, command);
        let [Effect::ForkSession(request)] = &effects[..] else { panic!("{effects:?}") };
        assert_eq!(request.parent, parent);
        assert_eq!(request.source.as_str(), "test");
        assert_eq!(request.connection, a.chats[&parent].status.connection);
        assert_eq!((request.name.as_str(), request.prompt.as_str(), request.background), (name, prompt, background));
        assert_eq!(a.current(), Some(parent));
        assert_eq!(a.chats[&parent].editor.draft.text, command);
        let id = SessionId::fresh();
        let meta = SessionMeta { id, external_id: None, pinned: false, ..a.chats[&parent].meta.clone() };
        let session = StoredSession { meta, revision: 0, blocks: 1, workers: Default::default(), draft: Default::default(), view: Default::default() };
        a.forked(parent, request.revision, Some(Box::new(session)), background, None);
        assert!(a.chats[&parent].editor.draft.text.is_empty());
        assert_eq!(a.current(), Some(if background { parent } else { id }));
        assert!(a.layout.session_tab(id).is_some());
        assert!(a.chats[&id].opened && a.chats[&id].started);
        assert!(!a.take_effects().iter().any(|e| matches!(e, Effect::Submit(_) | Effect::Agent(_))));
    }
}

#[test]
fn fork_rejects_bad_arguments_and_preserves_input_on_failure() {
    for (provider, command) in [(ProviderKind::Codex, "/fork hello"), (ProviderKind::Claude, "/branch a\nb"), (ProviderKind::Claude, "/bg /logout"), (ProviderKind::Claude, "/restart all")] {
        let mut a = idle(provider);
        assert!(invoke(&mut a, command).is_empty());
        assert_eq!(a.chats[&a.current().unwrap()].editor.draft.text, command);
    }
    let mut a = idle(ProviderKind::Claude);
    let id = a.current().unwrap();
    let _ = invoke(&mut a, "/branch demo");
    let revision = a.chats[&id].fork_revision.unwrap();
    a.forked(id, revision, None, false, None);
    assert_eq!(a.chats[&id].editor.draft.text, "/branch demo");
    assert!(a.chats[&id].fork_revision.is_none());
}

#[test]
fn fork_completion_does_not_replace_a_new_draft_or_steal_focus() {
    let mut a = idle(ProviderKind::Claude);
    let parent = a.current().unwrap();
    let effects = invoke(&mut a, "/branch Alternative");
    let [Effect::ForkSession(request)] = &effects[..] else { panic!("{effects:?}") };
    assert!(a.dispatch_slash(parent, &mut Window::default()));
    assert!(a.take_effects().is_empty());
    let c = a.chats.get_mut(&parent).unwrap();
    c.editor.select_all();
    c.editor.insert("next draft", false);
    let id = SessionId::fresh();
    let meta = SessionMeta { id, external_id: None, pinned: false, ..c.meta.clone() };
    let session = StoredSession { meta, revision: 0, blocks: 1, workers: Default::default(), draft: Default::default(), view: Default::default() };
    a.forked(parent, request.revision, Some(Box::new(session)), false, None);
    assert_eq!(a.current(), Some(parent));
    assert_eq!(a.chats[&parent].editor.draft.text, "next draft");
    assert!(a.chats.contains_key(&id));
}

#[test]
fn claude_stop_carries_the_exact_turn_and_restart_requires_an_idle_session() {
    let mut a = scene(1);
    let id = a.current().unwrap();
    a.chats.get_mut(&id).unwrap().meta.provider = ProviderKind::Claude;
    let (connection, turn) = a.chats[&id].live().unwrap();
    a.take_effects();
    assert!(invoke(&mut a, "/restart").is_empty());
    assert_eq!(invoke(&mut a, "/stop"), [Effect::Agent(CommandEnvelope { session: id, connection, command: AgentCommand::Interrupt { turn } })]);
    assert!(invoke(&mut a, "/stop").is_empty());
    let mut a = idle(ProviderKind::Claude);
    let id = a.current().unwrap();
    let connection = a.chats[&id].status.connection.unwrap();
    assert_eq!(invoke(&mut a, "/restart"), [Effect::RestartClaude { session: id, connection }]);
}

#[test]
fn qwen_branch_command_accepts_the_latest_turn_when_a_notice_follows_it() {
    let mut a = idle(ProviderKind::Qwen);
    a.settings.acp.insert(AcpAgent::Qwen);
    let parent = a.current().unwrap();
    let c = a.chats.get_mut(&parent).unwrap();
    Arc::make_mut(&mut c.meta.history).qwen_native = true;
    c.blocks = 3;
    let ready = c.status.ready.as_mut().unwrap();
    ready.external_id = "test".into();
    ready.capabilities.fork_at_turn = true;
    let point = BranchPoint { parent, turn: "t1".into(), through: 2, messages: 2, native: true };
    let preview = TurnPreview { point, ordinal: 1, label: "answer".into(), context: String::new(), included: 0, completed: true };
    for latest in [true, false] {
        if latest {
            let effects = invoke(&mut a, "/branch");
            assert!(effects.iter().any(|effect| matches!(effect, Effect::InspectTurn { rewind: false, latest: true, .. })));
        } else {
            let review = a.review_turn(parent, BlockId(2)).unwrap();
            a.show(Panel::Turn(Arc::new(review)), Rect::default());
        }
        let field = a.popup.as_ref().unwrap().field;
        a.update(Update::TurnDetails { request: field, preview: Some(Box::new(preview.clone())) });
        a.drain();
        a.refresh_choices();
        assert_eq!(a.popup.as_ref().unwrap().entries.iter().any(|i| matches!(i.action, Action::CreateBranch(..))), latest);
    }
}
