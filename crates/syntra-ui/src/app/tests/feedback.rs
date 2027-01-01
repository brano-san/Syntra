use super::*;

#[test]
fn paste_reports_a_failed_read_but_ignores_empty_and_stale_replies() {
    let mut a = scene(1);
    let mut cx = Window::default();
    for failed in [false, true] {
        key(&mut a, &mut cx, Key::Char('v'), Mods::CTRL);
        let content = ClipboardContent { failed, ..Default::default() };
        a.event(Event::Clipboard { token: cx.token, content }, &mut cx);
        assert_eq!(a.notification_host.toast.take().map(|t| t.0), failed.then(|| a.lang().t(L::ClipboardRead).to_owned()));
        a.event(Event::Clipboard { token: cx.token, content: ClipboardContent { failed: true, ..Default::default() } }, &mut cx);
        assert!(a.notification_host.toast.is_none());
    }
}
use syntra_core::document::BlockMeta;
use syntra_core::transcript::Block;

const PROMPT: &str = "  **Проверь** `пример`  \n";
const CODE: &str = "    println!(\"**Привет** &amp; $x$\");  \n\tlet n = 1;\n";

fn attachment() -> Attachment {
    Attachment { source: TargetPath { target: Target::Local, path: "D:/Projects/Syntra/file.txt".into() }, media_type: "text/plain".into(), image: false }
}

fn markdown() -> String {
    format!("**Ответ** [link](https://example.org)\n\n```rust\n{CODE}```\n")
}

fn conversation(delivery: Delivery, attachments: Vec<Attachment>, busy: bool) -> (App, SessionId) {
    let mut a = scene(1);
    let id = a.current().unwrap();
    let chat = a.chats.get_mut(&id).unwrap();
    if !busy {
        chat.status.turn = None;
    }
    let blocks = [
        Arc::new(Block { id: BlockId(0), revision: 1, at_ms: 1_709_251_140_000, body: Body::User { answers: None, key: "original".into(), text: PROMPT.into(), attachments, steering: false, delivery } }),
        Arc::new(Block { id: BlockId(1), revision: 1, at_ms: 1_709_251_200_000, body: Body::Assistant { key: "reply".into(), text: markdown(), complete: true, summary: None, duration_ms: None } }),
    ];
    let mut doc = Document::new(blocks.iter().map(|b| BlockMeta::of(b)).collect());
    doc.supply(blocks);
    chat.current_mut().unwrap().document = doc;
    chat.meta.settings.permissions = PermissionMode::Plan;
    chat.editor.insert(&format!("{PROMPT}draft"), true);
    chat.editor.draft.attachments.push(attachment());
    (a, id)
}

fn control(a: &App, name: &str) -> Node {
    a.surface.tree.nodes.iter().find(|n| n.name == name && n.focusable && a.doc_nodes.contains_key(&n.id)).unwrap().clone()
}

#[test]
fn editing_blocked_prompt_keeps_attachments_and_never_resubmits() {
    let (mut a, id) = conversation(Delivery::Accepted, vec![attachment()], false);
    let chat = a.chats.get_mut(&id).unwrap();
    chat.meta.provider = ProviderKind::Codex;
    let block = Arc::new(Block { id: BlockId(2), revision: 1, at_ms: 0, body: Body::Cybersecurity { severity: syntra_core::event::Severity::Error, text: syntra_core::failure::CYBER_BLOCKED.into(), detail: None, prompt: Some(BlockId(0)) } });
    chat.current_mut().unwrap().document.apply(syntra_core::transcript::Patch::Put { meta: BlockMeta::of(&block), block });
    a.take_effects();
    a.edit_blocked_prompt(id, BlockId(2));
    assert_eq!(a.chats[&id].editor.draft.text, format!("{PROMPT}draft"));
    let chat = a.chats.get_mut(&id).unwrap();
    chat.editor = Editor::default();
    let stream = chat.current_mut().unwrap();
    stream.loading = false;
    let doc = &mut stream.document;
    let original = doc.block(BlockId(0)).unwrap().clone();
    doc.shed(0, 2..3);
    assert!(doc.block(BlockId(0)).is_none());
    a.edit_blocked_prompt(id, BlockId(2));
    assert!(a.effects.iter().any(|e| matches!(e, Effect::LoadBlocks { blocks, .. } if *blocks == (0..1))));
    a.update(Update::Blocks { session: id, stream: Scope::Foreground, requested: 0..1, blocks: vec![original] });
    a.drain();
    let doc = &a.chats[&id].current().unwrap().document;
    assert!(doc.block(BlockId(0)).is_some());
    assert!(doc.block(BlockId(2)).is_some());
    let draft = &a.chats[&id].editor.draft;
    assert_eq!(draft.text, PROMPT);
    assert_eq!(draft.attachments, vec![attachment()]);
    assert!(!a.take_effects().iter().any(|e| matches!(e, Effect::Submit(_) | Effect::CheckAttachments { .. })));
}

#[test]
fn external_files_ignore_side_questions_and_worker_inspectors() {
    let (mut a, id) = conversation(Delivery::Accepted, vec![], false);
    let mut cx = Window::default();
    a.settings.reduce_motion = true;
    assert!(a.open_side(id, ""));
    frame(&mut a, 1500.);
    let side = a.sides[&id].bounds;
    assert!(side.w > 0.);
    let drop = |a: &mut App, x, y, cx: &mut Window| {
        a.take_effects();
        for phase in [DropPhase::Over, DropPhase::Drop] {
            a.event(Event::Files { x, y, phase, paths: vec!["side.png".into()] }, cx);
            assert!(a.drop.is_none());
        }
        assert!(!a.take_effects().iter().any(|e| matches!(e, Effect::AttachFiles { .. } | Effect::Submit(_))));
    };
    drop(&mut a, side.x + side.w / 2., side.y + side.h / 2., &mut cx);
    a.chats.get_mut(&id).unwrap().scope = Scope::Worker("builder".into());
    drop(&mut a, 510., 250., &mut cx);
}

#[test]
fn feedback19_copy_icon_is_visible_before_tab_focus_without_moving_the_message() {
    let (mut a, _) = conversation(Delivery::Accepted, vec![], false);
    let mut cx = Window::default();
    a.pointer = None;
    a.settings.reduce_motion = true;
    let before = frame(&mut a, 1280.);
    let copy = control(&a, "Копировать сообщение");
    let ink = |g: &Gfx<TestText>| g.dl.instances.iter().filter(|v| copy.bounds.contains(v.rect[0], v.rect[1]) && v.rect[2] < copy.bounds.w - 4.).count();
    for _ in 0..a.surface.actions.len() {
        key(&mut a, &mut cx, Key::Tab, Mods::NONE);
        if a.focus_node == Some(copy.id) {
            break;
        }
    }
    assert_eq!(a.focus_node, Some(copy.id));
    let after = frame(&mut a, 1280.);
    assert_eq!(control(&a, "Копировать сообщение").bounds, copy.bounds);
    assert!(ink(&before) > 0);
    assert!(ink(&after) >= ink(&before));
}

#[test]
fn rejected_steer_only_retries_as_a_new_message_after_confirmation() {
    let (mut a, id) = conversation(Delivery::Rejected, vec![], true);
    let block = Arc::new(Block { id: BlockId(0), revision: 2, at_ms: 1_709_251_140_000, body: Body::User { answers: None, key: "original".into(), text: PROMPT.into(), attachments: vec![], steering: true, delivery: Delivery::Rejected } });
    a.chats.get_mut(&id).unwrap().current_mut().unwrap().document.apply(syntra_core::transcript::Patch::Put { meta: BlockMeta::of(&block), block });
    let draft = a.chats[&id].editor.draft.clone();
    a.repeat_prompt(id, BlockId(0), None);
    assert!(a.take_effects().is_empty());
    a.run(Action::Resend(id, BlockId(0), true), Rect::default(), &mut Window::default());
    assert!(matches!(a.take_effects().as_slice(), [Effect::Enqueue{item,..}] if item.message.as_str()!="original" && item.draft.text==PROMPT));
    assert_eq!(a.chats[&id].editor.draft, draft);
}

#[test]
fn message_and_code_copy_keep_the_original_bytes_and_report_only_successful_writes() {
    for (language, message, code, copied) in [(Language::Russian, "Копировать сообщение", "Копировать", "Скопировано"), (Language::English, "Copy message", "Copy", "Copied")] {
        let (mut a, _) = conversation(Delivery::Accepted, vec![], false);
        a.settings.language = language;
        let mut cx = Window::default();
        let mut gfx = frame(&mut a, 1280.);
        let messages: Vec<_> = a.surface.tree.nodes.iter().filter(|n| n.name == message && n.focusable).cloned().collect();
        assert_eq!(messages.len(), 2);
        let source = control(&a, code);
        let markdown = markdown();
        for (button, expected) in [(&messages[0], PROMPT), (&messages[1], markdown.as_str()), (&source, CODE)] {
            a.event(Event::A11yInvoke(button.id), &mut cx);
            assert_eq!(cx.copied, expected);
            assert_eq!(cx.announcement, copied);
            assert_eq!(a.copied.unwrap().0, button.bounds);
        }
        let (_, start) = a.copied.unwrap();
        for elapsed in [1199, 1220, 1360, 1419, 1420] {
            a.frame(&mut gfx, FrameInfo { now: start + Duration::from_millis(elapsed), ..info(1280., 720.) });
            assert_eq!(a.copied.is_some(), elapsed < 1420);
        }
        a.event(Event::A11yInvoke(source.id), &mut cx);
        assert!(a.copied.is_some());
        cx.clipboard_failed = true;
        cx.announcement.clear();
        a.event(Event::A11yInvoke(messages[0].id), &mut cx);
        assert!(a.copied.is_none());
        assert_eq!(cx.copied, CODE);
        assert!(cx.announcement.is_empty());
        assert_eq!(a.notification_host.toast.as_ref().unwrap().0, a.lang().t(L::Clipboard));
    }
}

#[test]
fn keyboard_message_actions_keep_their_geometry_and_local_feedback() {
    let (mut a, id) = conversation(Delivery::Accepted, vec![], false);
    let mut cx = Window::default();
    frame(&mut a, 1280.);
    let copy = control(&a, "Копировать сообщение").bounds;
    let resend = control(&a, "Отправить снова").bounds;
    a.focused = Some(Action::Doc(id));
    a.focus = Region::Document;
    key(&mut a, &mut cx, Key::Down, Mods::NONE);
    key(&mut a, &mut cx, Key::Enter, Mods::NONE);
    assert_eq!(cx.copied, PROMPT);
    assert_eq!(a.copied.unwrap().0, copy);
    key(&mut a, &mut cx, Key::Down, Mods::NONE);
    frame(&mut a, 1280.);
    assert_eq!(control(&a, "Копировать сообщение").bounds, copy);
    assert_eq!(control(&a, "Отправить снова").bounds, resend);
    a.take_effects();
    key(&mut a, &mut cx, Key::Enter, Mods::NONE);
    assert!(matches!(a.take_effects().as_slice(), [Effect::Submit(_)]));
}

#[test]
fn failed_link_copy_clears_previous_path_feedback() {
    let (mut a, _) = conversation(Delivery::Accepted, vec![], false);
    let mut cx = Window::default();
    frame(&mut a, 1280.);
    let path = "D:/Projects/Syntra/file.txt";
    for (link, failed) in [(ResolvedLink::Missing { path: path.into() }, false), (ResolvedLink::Url("https://example.org".into()), true)] {
        a.show(Panel::Link(Target::Local, link), Rect::new(530., 300., 1., 1.));
        frame(&mut a, 1280.);
        let area = button(&a, &Action::CopyLocation);
        cx.clipboard_failed = failed;
        cx.announcement.clear();
        a.run(Action::CopyLocation, area, &mut cx);
        assert_eq!(cx.copied, path);
        assert_eq!(a.copied.map(|(rect, _)| rect), (!failed).then_some(area));
        assert_eq!(cx.announcement.is_empty(), failed);
    }
}

#[test]
fn times_show_local_day_and_zone_only_for_dated_prompts_and_finished_answers() {
    for (language, behind, expected) in
        [(Language::English, true, [("20:29", "2024-02-29 · 20:29 UTC-03:30"), ("20:30", "2024-02-29 · 20:30 UTC-03:30")]), (Language::Russian, false, [("03:29", "01.03.2024 · 03:29 UTC+03:30"), ("03:30", "01.03.2024 · 03:30 UTC+03:30")])]
    {
        let (mut a, id) = conversation(Delivery::Accepted, vec![], false);
        a.settings.language = language;
        let offset = (3 * 3600 + 30 * 60) * 1000;
        a.set_zone(crate::zone::Zone::fixed(if behind { -offset } else { offset }));
        let doc = &mut a.chats.get_mut(&id).unwrap().current_mut().unwrap().document;
        for (index, time, complete) in [(2, 0, true), (3, 1_709_251_300_000, false)] {
            let block = Arc::new(Block { id: BlockId(index), revision: 1, at_ms: time, body: Body::Assistant { key: index.to_string().into(), text: "more".into(), complete, summary: None, duration_ms: None } });
            doc.apply(Patch::Put { meta: BlockMeta::of(&block), block });
        }
        frame(&mut a, 1280.);
        let timestamps: Vec<_> = a
            .surface
            .tree
            .nodes
            .iter()
            .filter_map(|n| {
                let help = n.help.as_deref().filter(|h| h.contains(" UTC"))?;
                Some((n.name.as_str(), help))
            })
            .collect();
        assert_eq!(timestamps, expected);
    }
}

fn assert_draft(a: &App, id: SessionId, draft: &Draft) {
    let chat = &a.chats[&id];
    assert_eq!(&chat.editor.draft, draft);
    assert!(matches!(chat.save_draft(), Effect::SaveDraft { draft: saved, .. } if &saved == draft));
    let block = chat.current().unwrap().document.block(BlockId(0)).unwrap();
    assert!(matches!(&block.body, Body::User { key, text, .. } if key.as_str() == "original" && text.as_ref() == PROMPT));
}

#[test]
fn send_again_and_retry_make_one_fresh_submission_without_touching_the_draft() {
    for (delivery, name) in [(Delivery::Accepted, "Отправить снова"), (Delivery::Rejected, "Повторить")] {
        let (mut a, id) = conversation(delivery, vec![], false);
        let draft = a.chats[&id].editor.draft.clone();
        let mut cx = Window::default();
        frame(&mut a, 1280.);
        let button = control(&a, name);
        a.take_effects();
        for _ in 0..2 {
            a.event(Event::A11yInvoke(button.id), &mut cx);
        }
        let effects = a.take_effects();
        let [Effect::Submit(sub)] = effects.as_slice() else { panic!() };
        assert_eq!(sub.session, id);
        assert_ne!(sub.message.as_str(), "original");
        assert_eq!(sub.text.as_ref(), PROMPT);
        assert!(sub.attachments.is_empty() && sub.steer.is_none());
        assert_eq!(sub.settings, a.chats[&id].meta.settings);
        assert_eq!(sub.draft_revision, 0);
        assert_draft(&a, id, &draft);
        a.update(Update::SubmissionResult { session: id, message: sub.message.clone(), stored: true });
        a.drain();
        assert!(a.chats[&id].pending.is_none());
        assert_draft(&a, id, &draft);
    }
}

#[test]
fn rejected_resend_does_not_restore_history_into_an_empty_editor() {
    let (mut a, id) = conversation(Delivery::Accepted, vec![], false);
    a.chats.get_mut(&id).unwrap().editor = Editor::default();
    a.repeat_prompt(id, BlockId(0), None);
    let effects = a.take_effects();
    let [Effect::Submit(sub)] = effects.as_slice() else { panic!() };
    a.update(Update::SubmissionResult { session: id, message: sub.message.clone(), stored: true });
    let block = Arc::new(Block { id: BlockId(2), revision: 1, at_ms: 1_709_251_300_000, body: Body::User { answers: None, key: sub.message.clone(), text: sub.text.clone(), attachments: vec![], steering: false, delivery: Delivery::Rejected } });
    let patch = Patch::Put { meta: BlockMeta::of(&block), block };
    let from = a.chats[&id].revision;
    a.update(Update::Session(Batch { session: id, from, through: from + 1, changes: Arc::new(vec![Change::Block { stream: Scope::Foreground, patch }]) }));
    apply_all(&mut a);
    assert!(matches!(&a.chats[&id].current().unwrap().document.block(BlockId(2)).unwrap().body, Body::User { delivery: Delivery::Rejected, .. }));
    assert_draft(&a, id, &Draft::default());
}

#[test]
fn busy_resend_requires_confirmation_and_never_queues_the_editor_contents() {
    let (mut a, id) = conversation(Delivery::Accepted, vec![], true);
    let draft = a.chats[&id].editor.draft.clone();
    let mut cx = Window::default();
    a.repeat_prompt(id, BlockId(0), None);
    assert!(a.take_effects().is_empty());
    assert_eq!(a.popup.as_ref().unwrap().kind, Panel::Resend(id, BlockId(0), true));
    let confirm = Action::Resend(id, BlockId(0), true);
    a.run(Action::Dismiss, Rect::default(), &mut cx);
    a.run(confirm.clone(), Rect::default(), &mut cx);
    assert!(a.take_effects().is_empty());
    a.repeat_prompt(id, BlockId(0), None);
    for _ in 0..2 {
        a.run(confirm.clone(), Rect::default(), &mut cx);
    }
    let effects = a.take_effects();
    let [Effect::Enqueue { session, item, during, .. }] = effects.as_slice() else { panic!() };
    assert_eq!(*session, id);
    assert_eq!(*during, a.chats[&id].live());
    assert!(during.is_some());
    assert_eq!(item.draft.text, PROMPT);
    assert!(item.draft.attachments.is_empty());
    assert_eq!(item.draft.revision, 0);
    assert_draft(&a, id, &draft);
    a.update(Update::SubmissionResult { session: id, message: item.message.clone(), stored: true });
    a.drain();
    assert!(a.chats[&id].outbox.adding.is_none());
    assert_draft(&a, id, &draft);
}

fn check_request(a: &mut App, id: SessionId, busy: bool) -> u64 {
    a.repeat_prompt(id, BlockId(0), None);
    if busy {
        a.run(Action::Resend(id, BlockId(0), true), Rect::default(), &mut Window::default());
    }
    a.repeat_prompt(id, BlockId(0), None);
    let effects = a.take_effects();
    let [Effect::CheckAttachments { request, target, files }] = effects.as_slice() else { panic!() };
    assert_eq!(target, &Target::Local);
    assert_eq!(files, &[attachment().source]);
    *request
}

#[test]
fn attachment_checks_are_bound_to_one_request_and_never_resubmit_after_a_failure() {
    for available in [true, false] {
        let (mut a, id) = conversation(Delivery::Accepted, vec![attachment()], false);
        let request = check_request(&mut a, id, false);
        a.chats.get_mut(&id).unwrap().editor.insert("extra", true);
        let draft = a.chats[&id].editor.draft.clone();
        a.update(Update::AttachmentsChecked { request: request + 1, available: true });
        a.drain();
        assert!(a.take_effects().is_empty());
        a.update(Update::AttachmentsChecked { request, available });
        a.update(Update::AttachmentsChecked { request, available: true });
        apply_all(&mut a);
        let effects = a.take_effects();
        if available {
            let [Effect::Submit(sub)] = effects.as_slice() else { panic!() };
            assert_eq!(sub.attachments, [attachment()]);
            assert_eq!(sub.text.as_ref(), PROMPT);
        } else {
            assert!(effects.is_empty());
            assert!(a.notification_host.toast.as_ref().unwrap().0.contains("Вложение недоступно"));
        }
        assert_draft(&a, id, &draft);
    }
}

#[test]
fn resend_revalidates_the_session_after_attachment_checks() {
    for (busy, change) in [(false, "connection"), (false, "host"), (true, "turn"), (true, "model"), (true, "setup"), (true, "permissions")] {
        let (mut a, id) = conversation(Delivery::Accepted, vec![attachment()], busy);
        let draft = a.chats[&id].editor.draft.clone();
        let request = check_request(&mut a, id, busy);
        let chat = a.chats.get_mut(&id).unwrap();
        let scope = (chat.meta.provider, Target::Local, None);
        match change {
            "connection" => chat.status.connection = Some(ConnectionId::fresh()),
            "host" => chat.meta.root.target = Target::wsl("guid", "Ubuntu", "dev"),
            "turn" => chat.status.turn.as_mut().unwrap().id = "different".into(),
            "model" => {
                a.setup.insert(scope, model_setup("Other"));
            }
            "setup" => {
                a.setup.insert(scope, ProviderSetup::Missing { searched: "fixture".into(), tools: None });
            }
            "permissions" => chat.meta.settings.permissions = PermissionMode::Full,
            _ => unreachable!(),
        }
        a.update(Update::AttachmentsChecked { request, available: true });
        a.drain();
        assert!(!a.take_effects().iter().any(|e| matches!(e, Effect::Submit(_) | Effect::Enqueue { .. })), "{change}");
        assert_draft(&a, id, &draft);
    }
}

#[test]
fn unavailable_targets_and_unsettled_prompts_cannot_be_resent() {
    let (mut a, id) = conversation(Delivery::Accepted, vec![attachment()], false);
    let chat = a.chats.get_mut(&id).unwrap();
    chat.meta.provider = ProviderKind::Claude;
    chat.meta.settings.permissions = PermissionMode::ReadOnly;
    a.repeat_prompt(id, BlockId(0), None);
    assert!(a.take_effects().is_empty());
    assert_eq!(a.popup.as_ref().unwrap().kind, Panel::Select(id, Selector::Permission));
    let mut file = attachment();
    file.source.target = Target::wsl("guid", "Ubuntu", "dev");
    for (delivery, attachments) in [(Delivery::Accepted, vec![file]), (Delivery::Queued, vec![]), (Delivery::Sent, vec![])] {
        let (mut a, id) = conversation(delivery, attachments, false);
        a.repeat_prompt(id, BlockId(0), None);
        a.repeat_prompt(id, BlockId(1), None);
        assert!(a.take_effects().is_empty());
    }
    let (mut a, id) = conversation(Delivery::Unconfirmed, vec![], false);
    a.repeat_prompt(id, BlockId(0), None);
    assert!(a.take_effects().is_empty());
    assert_eq!(a.popup.as_ref().unwrap().kind, Panel::Resend(id, BlockId(0), false));
    a.run(Action::Resend(id, BlockId(0), false), Rect::default(), &mut Window::default());
    assert!(matches!(a.take_effects().as_slice(), [Effect::Submit(_)]));
}

#[test]
fn feedback25_clear_confirms_in_place_and_never_opens_an_extra_tab() {
    for (success, manual) in [(false, false), (true, false), (true, true)] {
        let (mut app, id) = conversation(Delivery::Accepted, vec![], false);
        let chat = app.chats.get_mut(&id).unwrap();
        chat.status = SessionStatus::default();
        chat.workers = Default::default();
        chat.meta.external_id = Some("old-remote".into());
        chat.meta.title = "Old topic".into();
        chat.meta.titled_by_user = manual;
        chat.opened = true;
        chat.title_request = Some((736, ConnectionId(15)));
        chat.editor.select_all();
        chat.editor.insert("/clear", false);
        chat.editor.draft.attachments.clear();
        let original = chat.meta.clone();
        let previous = chat.revision;
        let active = app.active();
        let mut cx = Window::default();
        app.take_effects();
        assert!(app.dispatch_slash(id, &mut cx));
        let popup = app.popup.as_ref().unwrap();
        assert!(matches!(popup.kind,Panel::Clear(s) if s==id));
        let confirmation = popup.entries.last().unwrap().action.clone();
        assert!(!app.take_effects().iter().any(|e| matches!(e, Effect::ClearSession { .. })));
        app.run(confirmation, Rect::default(), &mut cx);
        let effects = app.take_effects();
        assert!(effects.iter().any(|e| matches!(e,Effect::SideCancel{session,request:736} if *session==id)));
        assert!(effects.iter().any(|e| matches!(e,Effect::ClearSession{session,..} if *session==id)));
        app.update(Update::ClearResult { session: id, revision: success.then_some(previous + 1), released: success });
        app.drain();
        assert_eq!(app.active(), active);
        assert_eq!(app.current(), Some(id));
        let chat = &app.chats[&id];
        assert_eq!(chat.meta.root, original.root);
        assert_eq!(chat.meta.provider, original.provider);
        assert_eq!(chat.meta.external_id.is_none(), success);
        assert_eq!(chat.meta.title, if success && !manual { "" } else { "Old topic" });
        assert_eq!(chat.current().unwrap().document.is_empty(), success);
        assert!(chat.clearing.is_none());
        assert_eq!(chat.opened, !success);
        if success {
            assert!(chat.work_result.is_none() && chat.last_duration.is_none());
            assert!(!chat.opened);
        }
    }
}

#[test]
fn clear_rollback_keeps_followup_unsubmitted_until_a_new_context_or_explicit_choice() {
    for retry in [false, true] {
        let (mut app, id) = conversation(Delivery::Accepted, vec![], true);
        let mut cx = Window::default();
        let c = app.chats.get_mut(&id).unwrap();
        c.workers = Default::default();
        c.editor.select_all();
        c.editor.insert("/clear", false);
        c.editor.draft.attachments.clear();
        let revision = c.revision;
        let old = c.meta.external_id.clone();
        assert!(app.dispatch_slash(id, &mut cx));
        let confirm = app.popup.as_ref().unwrap().entries.last().unwrap().action.clone();
        app.take_effects();
        app.run(confirm.clone(), Rect::default(), &mut cx);
        app.run(confirm, Rect::default(), &mut cx);
        assert!(app.chats[&id].current().unwrap().document.is_empty());
        assert_eq!(app.take_effects().iter().filter(|e| matches!(e, Effect::ClearSession { turn: Some(_), .. })).count(), 1);
        assert_eq!(app.field(), Some(Field::Composer(id)));
        app.event(Event::Text("next".into()), &mut cx);
        app.run(Action::Submit(id, None), Rect::default(), &mut cx);
        assert!(app.chats[&id].pending.is_some());
        app.event(Event::Text(" draft".into()), &mut cx);
        assert!(matches!(app.chats[&id].save_draft(),Effect::SaveDraft{draft,..} if draft.text=="next draft"));
        let block = Arc::new(Block { id: BlockId(2), revision: 1, at_ms: 42, body: Body::Assistant { key: "late".into(), text: "late".into(), complete: true, summary: None, duration_ms: None } });
        let late = Batch { session: id, from: revision, through: revision + 1, changes: Arc::new(vec![Change::Block { stream: Scope::Foreground, patch: Patch::Put { meta: BlockMeta::of(&block), block } }, Change::Status(Box::default())]) };
        app.update(Update::Session(late.clone()));
        app.drain();
        assert!(app.chats[&id].current().unwrap().document.is_empty());
        app.update(Update::ClearResult { session: id, revision: None, released: true });
        app.drain();
        let c = &app.chats[&id];
        assert_eq!(c.meta.external_id, old);
        assert!(c.pending.is_none() && c.clear_failed && !c.opened);
        let restored = Chat::stored(StoredSession { meta: c.meta.clone(), draft: c.editor.draft.clone(), revision, blocks: c.blocks, workers: Default::default(), view: Default::default() });
        assert!(restored.clear_failed);
        assert!(restored.editor.draft.requires_fresh_context);
        assert_eq!(c.editor.draft.text, "next draft");
        assert_eq!(c.current().unwrap().document.len(), 3);
        frame(&mut app, 1280.);
        app.run(Action::Submit(id, None), Rect::default(), &mut cx);
        assert!(app.take_effects().iter().all(|e| !matches!(e, Effect::OpenSession { .. } | Effect::Submit(_))));
        if retry {
            let confirm = app.popup.as_ref().unwrap().entries.last().unwrap().action.clone();
            app.run(confirm, Rect::default(), &mut cx);
            app.run(Action::Submit(id, None), Rect::default(), &mut cx);
            for _ in 0..2 {
                app.update(Update::ClearResult { session: id, revision: Some(revision + 2), released: true });
            }
            app.update(Update::Session(late));
            apply_all(&mut app);
            assert!(app.chats[&id].current().unwrap().document.is_empty());
            let effects = app.take_effects();
            assert_eq!(effects.iter().filter(|e| matches!(e,Effect::Submit(p) if p.text.as_ref()=="next draft")).count(), 1);
            assert!(effects.iter().any(|e| matches!(e,Effect::OpenSession{meta,open:Open::New{..}} if meta.external_id.is_none())));
        } else {
            app.run(Action::Dismiss, Rect::default(), &mut cx);
            app.run(Action::KeepContext(id), Rect::default(), &mut cx);
            assert!(!app.chats[&id].editor.draft.requires_fresh_context);
            app.run(Action::Submit(id, None), Rect::default(), &mut cx);
            assert!(app.take_effects().iter().any(|e| matches!(e,Effect::OpenSession{open:Open::Resume(key),..} if Some(key)==old.as_ref())));
        }
    }
}

#[test]
fn feedback07_table_copy_feedback_requires_a_successful_clipboard_write_in_both_views() {
    let (mut app, id) = conversation(Delivery::Accepted, vec![], false);
    let literal = "| File  | Result |\r\n|:---|---:|\r\n| a\\|b |  `OK` |";
    let block = Arc::new(Block { id: BlockId(1), revision: 2, at_ms: 1_709_251_200_000, body: Body::Assistant { key: "reply".into(), text: literal.into(), complete: true, summary: None, duration_ms: None } });
    app.chats.get_mut(&id).unwrap().current_mut().unwrap().document.apply(syntra_core::transcript::Patch::Put { meta: BlockMeta::of(&block), block });
    let mut cx = Window::default();
    app.settings.reduce_motion = true;
    for expanded in [false, true] {
        frame(&mut app, 1280.);
        if expanded {
            let button = control(&app, "Развернуть таблицу");
            app.event(Event::A11yInvoke(button.id), &mut cx);
            frame(&mut app, 1280.);
        }
        let copy = app.surface.tree.nodes.iter().rev().find(|n| n.name == "Копировать Markdown" && n.focusable).unwrap().clone();
        for failed in [false, true] {
            cx.clipboard_failed = failed;
            app.event(Event::A11yInvoke(copy.id), &mut cx);
            assert_eq!(cx.copied, literal);
            assert_eq!(app.copied.map(|(r, _)| r), (!failed).then_some(copy.bounds));
            if failed {
                assert_eq!(app.notification_host.toast.as_ref().unwrap().0, app.lang().t(L::Clipboard));
            }
        }
        cx.clipboard_failed = false;
    }
}
