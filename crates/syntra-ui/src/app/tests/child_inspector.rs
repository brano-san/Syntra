use super::*;
use syntra_core::document::BlockMeta;
use syntra_core::transcript::Block;

fn open(a: &mut App, cx: &mut Window, child: &str) -> SessionId {
    let id = a.current().unwrap();
    a.run(Action::Stream(id, Some(child.into())), Rect::default(), cx);
    let stream = Scope::Worker(child.into());
    assert_eq!(a.chats[&id].scope, stream);
    a.update(Update::Index { session: id, stream, through: a.chats[&id].revision, metas: vec![] });
    frame(a, 1280.);
    id
}

#[test]
fn silent_child_is_read_only_scoped_and_preserves_parent_draft() {
    let mut a = scene(1);
    let mut cx = Window::default();
    let id = a.current().unwrap();
    let c = a.chats.get_mut(&id).unwrap();
    c.editor.insert("parent draft", false);
    c.editor.select(4, true);
    let draft = c.editor.draft.clone();
    let selection = c.editor.selection();
    let mut first = worker("builder", "idle_minute", WorkerKind::Agent, None);
    first.started_ms = Some(now_ms() - 8400);
    c.workers.upsert(first);
    c.workers.upsert(worker("linux", "idle_minute", WorkerKind::Agent, None));
    let (conn, turn) = c.live().unwrap();
    frame(&mut a, 1280.);
    let view = a.chats[&id].current().unwrap().view.state();
    open(&mut a, &mut cx, "builder");
    assert!(a.surface.tree.nodes.iter().any(|n| n.role == Role::Status && n.name.contains("Пока нет вывода") && n.name.contains("Активность")));
    assert!(a.surface.tree.nodes.iter().any(|n| n.role == Role::Text && n.name.contains("Задание") && n.name.contains("idle_minute")));
    assert!(!a.surface.actions.iter().any(|(_, action, _)| matches!(action, Action::Field(Field::Composer(_)) | Action::Stop(..) | Action::Submit(..))));
    let stop = a.surface.actions.iter().find(|(_, action, _)| matches!(action, Action::StopVisible(..))).unwrap().1.clone();
    a.take_effects();
    a.run(Action::Submit(id, None), Rect::default(), &mut cx);
    a.run(Action::Stop(id, conn, turn), Rect::default(), &mut cx);
    key(&mut a, &mut cx, Key::Enter, Mods::CTRL);
    assert!(!a.take_effects().iter().any(|e| matches!(e, Effect::Submit(_) | Effect::Enqueue { .. } | Effect::Agent(_))));
    a.run(stop.clone(), Rect::default(), &mut cx);
    assert!(matches!(&a.take_effects()[..], [Effect::Agent(CommandEnvelope { command: AgentCommand::StopWorkers { confirmed, .. }, .. })] if confirmed.len()==1 && confirmed[0].id.as_str()=="builder"));
    open(&mut a, &mut cx, "linux");
    a.take_effects();
    a.run(stop, Rect::default(), &mut cx);
    assert!(a.take_effects().is_empty());
    a.run(Action::Stream(id, None), Rect::default(), &mut cx);
    assert_eq!(a.chats[&id].current().unwrap().view.state(), view);
    assert_eq!(a.chats[&id].editor.draft, draft);
    assert_eq!(a.chats[&id].editor.selection(), selection);
    assert!(a.chats[&id].streams.len() == 1 && !a.chats[&id].current().unwrap().loading);
}

#[test]
fn held_child_deltas_do_not_cross_siblings_or_repeat_parent_history() {
    let mut a = scene(1);
    let mut cx = Window::default();
    let id = a.current().unwrap();
    a.chats.get_mut(&id).unwrap().meta.provider = ProviderKind::Codex;
    let from = a.chats[&id].revision;
    let parent_len = a.chats[&id].current().unwrap().document.len();
    let stream = Scope::Worker("builder".into());
    a.run(Action::Stream(id, Some("builder".into())), Rect::default(), &mut cx);
    let put = |stream, id, text: &str| {
        let block = Arc::new(Block { id: BlockId(id), at_ms: 1000, revision: 1, body: Body::Assistant { key: "block".into(), text: text.into(), complete: false, summary: None, duration_ms: None } });
        Change::Block { stream, patch: Patch::Put { meta: BlockMeta::of(&block), block } }
    };
    let changes = vec![put(Scope::Worker("linux".into()), 0, "private"), put(stream.clone(), 0, "answer"), put(Scope::Foreground, parent_len as u32, "parent")];
    a.update(Update::Session(Batch { session: id, from, through: from + 1, changes: Arc::new(changes) }));
    a.update(Update::Index { session: id, stream, through: from, metas: vec![] });
    for _ in 0..3 {
        frame(&mut a, 1280.);
    }
    let effects = a.take_effects();
    assert_eq!(effects.iter().filter(|e| matches!(e,Effect::Agent(CommandEnvelope{command:AgentCommand::ReadWorker{worker},..}) if worker.id.as_str()=="builder")).count(), 1);
    let c = &a.chats[&id];
    assert!(matches!(&c.current().unwrap().document.block(BlockId(0)).unwrap().body, Body::Assistant { text, .. } if text == "answer"));
    assert_eq!(c.streams[&Scope::Foreground].document.len(), parent_len + 1);
    assert!(a.surface.tree.nodes.iter().any(|n| n.role == Role::Text && n.name == "answer"));
    assert!(!a.surface.tree.nodes.iter().any(|n| n.name == "private" || n.name == "parent"));
    a.run(Action::Stream(id, None), Rect::default(), &mut cx);
    frame(&mut a, 1280.);
    assert!(a.surface.tree.nodes.iter().any(|n| n.role == Role::Text && n.name == "parent"));
}
