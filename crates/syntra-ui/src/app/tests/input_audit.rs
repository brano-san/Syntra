use super::*;

fn sized(a: &mut App, w: f32, h: f32) {
    let mut g = Gfx::new(TestText, 1024);
    a.frame(&mut g, info(w, h));
}
fn press(a: &mut App, cx: &mut Window, (x, y): (f32, f32), button: MouseButton, clicks: u8) {
    a.event(Event::MouseDown { x, y, button, clicks, mods: Mods::NONE }, cx);
}
fn release(a: &mut App, cx: &mut Window, (x, y): (f32, f32), button: MouseButton) {
    a.event(Event::MouseUp { x, y, button, mods: Mods::NONE }, cx);
}
fn middle(r: Rect) -> (f32, f32) {
    (r.x + r.w / 2., r.y + r.h / 2.)
}
#[track_caller]
fn button(a: &App, action: &Action) -> Rect {
    a.surface.hits.iter().find(|h| a.surface.actions[h.action].1 == *action).unwrap_or_else(|| panic!("{action:?}")).area
}
fn write(a: &mut App, cx: &mut Window, text: &str) {
    for c in text.chars() {
        a.event(Event::Text(c.to_string()), cx);
    }
}
fn pasted(a: &mut App, cx: &mut Window, text: Option<&str>) {
    let token = cx.token;
    a.event(Event::Clipboard { token, content: ClipboardContent { text: text.map(Into::into), ..Default::default() } }, cx);
}
fn sent(a: &mut App) -> Vec<(SessionId, String)> {
    a.take_effects().into_iter().filter_map(|e| if let Effect::Submit(s) = e { Some((s.session, s.text.to_string())) } else { None }).collect()
}
fn interrupts(a: &mut App) -> Vec<CommandEnvelope> {
    a.take_effects().into_iter().filter_map(|e| if let Effect::Agent(c) = e { Some(c) } else { None }).collect()
}
fn next_turn(a: &mut App, id: SessionId, turn: &str) {
    a.chats.get_mut(&id).unwrap().status.turn.as_mut().unwrap().id = turn.into();
}
fn compose(a: &mut App, cx: &mut Window, text: &str) {
    a.event(Event::CompositionStart, cx);
    a.event(Event::Preedit(Preedit { text: text.into(), cursor: None }), cx);
}
fn commit(a: &mut App, cx: &mut Window, text: &str) {
    a.event(Event::Preedit(Preedit::default()), cx);
    a.event(Event::Commit(text.into()), cx);
}
fn text(a: &App, id: SessionId) -> &str {
    &a.chats[&id].editor.draft.text
}
fn queued(a: &mut App, id: SessionId) -> Arc<QueueItem> {
    let item = Arc::new(QueueItem { message: "one".into(), draft: Draft { text: "queued".into(), cursor: 6, ..Default::default() } });
    a.update(Update::Queue { session: id, state: QueueView { items: vec![item.clone()], ..Default::default() } });
    a.update(Update::QueueEditStarted { session: id, item: item.clone() });
    a.drain();
    item
}

#[test]
fn approval_menu_answers_only_when_the_whole_request_is_visible() {
    let long = format!("cargo test {}", "--workspace ".repeat(40));
    for (command, cwd, reason, visible) in [("cargo test", None, None, true), (long.as_str(), None, None, false), ("one\ntwo", None, None, false), ("cargo test", Some("D:/a/".repeat(40)), None, false), ("cargo test", None, Some("why ".repeat(60)), false)] {
        let mut a = scene(3);
        let id = *a.chats.iter().find(|(_, c)| !c.status.approvals.is_empty()).unwrap().0;
        let request = &mut a.chats.get_mut(&id).unwrap().status.approvals[0].request;
        let approval = request.id;
        request.subject = ApprovalSubject::Command { command: command.into(), cwd, kind: CommandRequest::Run, extra: vec![] };
        request.reason = reason;
        a.show(Panel::Approval(id, approval), Rect::default());
        let answers = |a: &App| a.popup.as_ref().unwrap().entries.iter().filter(|r| matches!(r.action, Action::Answer(..))).count();
        assert_eq!(answers(&a), 0);
        frame(&mut a, 1280.);
        assert_eq!(answers(&a), if visible { 2 } else { 0 }, "{command}");
        assert!(a.popup.as_ref().unwrap().entries.iter().any(|r| matches!(r.action, Action::Reveal(..))));
        if visible {
            frame(&mut a, 260.);
            a.chats.get_mut(&id).unwrap().status.approvals[0].request.subject = ApprovalSubject::Tool { name: "Tool".into(), input: long.clone() };
            frame(&mut a, 1280.);
            assert_eq!(answers(&a), 0);
        }
    }
}

#[test]
fn dialogs_leave_the_caption_buttons_uncovered() {
    for (w, h) in [(1280., 720.), (1366., 768.), (1536., 816.), (960., 540.), (640., 480.)] {
        for usage in [true, false] {
            for panel in [Panel::Settings, Panel::Palette, Panel::Shortcuts, Panel::FullDefault] {
                let mut a = scene(0);
                a.settings.show_process_usage = usage;
                sized(&mut a, w, h);
                a.show(panel.clone(), Rect::default());
                sized(&mut a, w, h);
                let close = button(&a, &Action::Window(HitArea::Close));
                let field = a.popup.as_ref().unwrap().field;
                let dialog = a.surface.tree.nodes.iter().find(|n| n.id == field).unwrap().bounds;
                assert!(dialog.y >= close.bottom(), "{panel:?} {w}x{h}: {dialog:?}");
                assert!(dialog.bottom() <= h, "{panel:?} {w}x{h}: {dialog:?}");
                for hit in a.surface.hits.iter().filter(|hit| a.surface.actions[hit.action].1 == Action::Dismiss && hit.area.w < 100.) {
                    let r = hit.area;
                    for (x, y) in [(r.x + 0.5, r.y + 0.5), (r.right() - 0.5, r.y + 0.5), (r.x + 0.5, r.bottom() - 0.5), (r.right() - 0.5, r.bottom() - 0.5), middle(r)] {
                        assert_eq!(a.hit_area(x, y), HitArea::Client, "{panel:?} {w}x{h}");
                    }
                }
            }
        }
    }
}

#[test]
fn a_double_click_never_confirms_full_access() {
    let mut a = scene(0);
    let mut cx = Window::default();
    let id = a.current().unwrap();
    a.show(Panel::FullAccess(id), Rect::default());
    frame(&mut a, 1280.);
    let confirm = Action::Pick(id, Choice::Permission(PermissionMode::Full));
    let at = middle(button(&a, &confirm));
    press(&mut a, &mut cx, at, MouseButton::Left, 2);
    release(&mut a, &mut cx, at, MouseButton::Left);
    assert_eq!(a.popup.as_ref().unwrap().kind, Panel::FullAccess(id));
    press(&mut a, &mut cx, at, MouseButton::Left, 1);
    assert_eq!(a.chats[&id].meta.settings.permissions, PermissionMode::Ask);
    release(&mut a, &mut cx, (5., 300.), MouseButton::Left);
    assert_eq!(a.chats[&id].meta.settings.permissions, PermissionMode::Ask);
    press(&mut a, &mut cx, at, MouseButton::Left, 1);
    release(&mut a, &mut cx, at, MouseButton::Left);
    assert_eq!(a.chats[&id].meta.settings.permissions, PermissionMode::Full);
}

#[test]
fn a_double_click_never_confirms_live_or_default_full_access() {
    let mut a = scene(1);
    let mut cx = Window::default();
    let id = a.current().unwrap();
    a.chats.get_mut(&id).unwrap().meta.provider = ProviderKind::Claude;
    let (connection, turn) = a.chats[&id].live().unwrap();
    for (panel, confirm) in [(Panel::FullAccess(id), Action::LiveMode(id, connection, turn, PermissionMode::Full)), (Panel::FullDefault, Action::ConfirmDefaultAccess)] {
        if panel == Panel::FullDefault {
            a.show(Panel::Settings, Rect::default());
        }
        a.show(panel.clone(), Rect::default());
        frame(&mut a, 1280.);
        a.take_effects();
        let at = middle(button(&a, &confirm));
        press(&mut a, &mut cx, at, MouseButton::Left, 2);
        release(&mut a, &mut cx, at, MouseButton::Left);
        assert_eq!(a.popup.as_ref().unwrap().kind, panel);
        assert!(!a.take_effects().iter().any(|e| matches!(e, Effect::Agent(_) | Effect::SaveSettings(_))));
        press(&mut a, &mut cx, at, MouseButton::Left, 1);
        release(&mut a, &mut cx, at, MouseButton::Left);
        assert!(a.take_effects().iter().any(|e| matches!(e, Effect::Agent(_) | Effect::SaveSettings(_))));
    }
}

#[test]
fn right_click_in_a_dialog_field_opens_working_edit_commands_over_the_dialog() {
    let mut a = scene(1);
    let mut cx = Window::default();
    let id = a.current().unwrap();
    for panel in [Panel::Rename(id), Panel::Transfer(id)] {
        a.show(panel.clone(), Rect::default());
        a.popup.as_mut().unwrap().editor.select_all();
        a.event(Event::Text("новое имя".into()), &mut cx);
        frame(&mut a, 1280.);
        let field = Field::Dialog(a.popup.as_ref().unwrap().field);
        let at = middle(button(&a, &Action::Field(field)));
        let open = |a: &mut App, cx: &mut Window| {
            frame(a, 1280.);
            press(a, cx, at, MouseButton::Right, 1);
            release(a, cx, at, MouseButton::Right);
            a.event(Event::CaptureLost, cx);
            frame(a, 1280.);
            assert_eq!(a.popup.as_ref().unwrap().kind, panel);
            assert_eq!(a.popup.as_ref().unwrap().editor.draft.text, "новое имя");
        };
        open(&mut a, &mut cx);
        let all = middle(button(&a, &Action::Edit(field, Key::Char('a'))));
        press(&mut a, &mut cx, all, MouseButton::Left, 1);
        release(&mut a, &mut cx, all, MouseButton::Left);
        assert!(a.edit_menu.is_none());
        open(&mut a, &mut cx);
        let copy = middle(button(&a, &Action::Edit(field, Key::Char('c'))));
        press(&mut a, &mut cx, copy, MouseButton::Left, 1);
        assert_eq!(cx.copied, "новое имя");
        open(&mut a, &mut cx);
        press(&mut a, &mut cx, (3., 500.), MouseButton::Left, 1);
        assert!(a.edit_menu.is_none() && a.popup.is_some());
        open(&mut a, &mut cx);
        key(&mut a, &mut cx, Key::Escape, Mods::NONE);
        assert!(a.edit_menu.is_none() && a.popup.is_some());
        open(&mut a, &mut cx);
        for _ in 0..6 {
            if a.edit_menu.is_some() && a.surface.tree.nodes.iter().any(|n| n.role == Role::MenuItem && n.selected == Some(true) && n.name == a.lang().t(L::Paste)) {
                break;
            }
            key(&mut a, &mut cx, Key::Down, Mods::NONE);
            frame(&mut a, 1280.);
        }
        key(&mut a, &mut cx, Key::Enter, Mods::NONE);
        let token = cx.token;
        a.event(Event::Clipboard { token, content: ClipboardContent { text: Some("вставка".into()), ..Default::default() } }, &mut cx);
        assert_eq!(a.popup.as_ref().unwrap().editor.draft.text, "вставка");
        a.popup = None;
    }
}

#[test]
fn right_click_in_the_side_question_offers_paste() {
    let mut a = scene(1);
    let mut cx = Window::default();
    let id = a.current().unwrap();
    assert!(a.open_side(id, ""));
    write(&mut a, &mut cx, "вопрос");
    frame(&mut a, 1280.);
    let field = Field::Side(id);
    let at = middle(button(&a, &Action::Field(field)));
    press(&mut a, &mut cx, at, MouseButton::Right, 1);
    frame(&mut a, 1280.);
    let paste = middle(button(&a, &Action::Edit(field, Key::Char('v'))));
    press(&mut a, &mut cx, paste, MouseButton::Left, 1);
    let token = cx.token;
    a.event(Event::Clipboard { token, content: ClipboardContent { text: Some("!".into()), ..Default::default() } }, &mut cx);
    assert_eq!(a.sides[&id].editor.draft.text, "вопрос!");
}

#[test]
fn right_click_outside_a_context_menu_opens_the_menu_under_the_pointer() {
    let mut a = scene(2);
    let mut cx = Window::default();
    frame(&mut a, 1630.);
    let tabs: Vec<_> = a.solved.panes.iter().map(|(pane, _)| a.layout.pane(*pane).unwrap().active.unwrap()).collect();
    let points: Vec<_> = tabs.iter().map(|tab| button(&a, &Action::Tab(*tab))).map(|r| (r.x + 30., r.y + r.h / 2.)).collect();
    for i in [0, 1, 0] {
        press(&mut a, &mut cx, points[i], MouseButton::Right, 1);
        frame(&mut a, 1630.);
        assert_eq!(a.popup.as_ref().unwrap().kind, Panel::Chat(a.session(tabs[i]).unwrap()));
    }
    let id = a.current().unwrap();
    a.show(Panel::Rename(id), Rect::default());
    frame(&mut a, 1630.);
    press(&mut a, &mut cx, points[1], MouseButton::Right, 1);
    assert_eq!(a.popup.as_ref().unwrap().kind, Panel::Rename(id));
}

#[test]
fn model_menu_follows_its_button_until_the_split_settles() {
    for (selector, close) in [(Selector::Effort, false), (Selector::Model, false), (Selector::Permission, false), (Selector::Effort, true)] {
        let mut a = scene(0);
        let mut cx = Window::default();
        a.setup.insert((ProviderKind::Claude, Target::Local, None), model_setup("Opus"));
        a.setup.insert((ProviderKind::Codex, Target::Local, None), model_setup("GPT"));
        let mut g = Gfx::new(TestText, 1024);
        let start = Instant::now();
        let mut draw = |a: &mut App, ms| a.frame(&mut g, FrameInfo { now: start + Duration::from_millis(ms), ..info(1800., 900.) });
        draw(&mut a, 0);
        key(&mut a, &mut cx, Key::Char('\\'), Mods::CTRL);
        draw(&mut a, 1000);
        if close {
            draw(&mut a, 2000);
            key(&mut a, &mut cx, Key::Char('w'), Mods::CTRL);
            draw(&mut a, 2001);
            draw(&mut a, 2060);
        } else {
            draw(&mut a, 1060);
        }
        let id = a.current().unwrap();
        let origin = if selector == Selector::Permission { selector } else { Selector::Effort };
        let moving = button(&a, &Action::Open(Panel::Select(id, origin)));
        a.show(Panel::Select(id, selector), moving);
        let bounds = |a: &App| {
            let field = a.popup.as_ref().unwrap().field;
            a.surface.tree.nodes.iter().find(|n| n.id == field).unwrap().bounds
        };
        for ms in [2100, 2600] {
            draw(&mut a, ms);
        }
        let settled = button(&a, &Action::Open(Panel::Select(id, origin)));
        assert_ne!(moving.x, settled.x, "{selector:?}");
        let menu = bounds(&a);
        assert_eq!(menu.x, settled.x.min(1794. - menu.w), "{selector:?}");
    }
}

#[test]
fn bulk_stop_confirmation_selects_cancel() {
    let mut a = scene(1);
    let mut cx = Window::default();
    let id = a.current().unwrap();
    frame(&mut a, 1280.);
    a.show(Panel::Workers(id, None), Rect::default());
    let open = |a: &App| a.popup.as_ref().unwrap().entries.iter().find(|r| matches!(r.action, Action::Open(Panel::Confirm(..)))).unwrap().action.clone();
    let action = open(&a);
    a.run(action.clone(), Rect::default(), &mut cx);
    frame(&mut a, 1280.);
    let stop = a.popup.as_ref().unwrap().entries.iter().find(|r| matches!(r.action, Action::StopGroup(..))).unwrap().action.clone();
    a.take_effects();
    let at = middle(button(&a, &stop));
    press(&mut a, &mut cx, at, MouseButton::Left, 2);
    release(&mut a, &mut cx, at, MouseButton::Left);
    assert!(matches!(a.popup.as_ref().unwrap().kind, Panel::Confirm(..)));
    key(&mut a, &mut cx, Key::Enter, Mods::NONE);
    assert!(!a.take_effects().iter().any(|e| matches!(e, Effect::Agent(_))));
    a.show(Panel::Workers(id, None), Rect::default());
    a.run(action, Rect::default(), &mut cx);
    frame(&mut a, 1280.);
    let at = middle(button(&a, &stop));
    press(&mut a, &mut cx, at, MouseButton::Left, 1);
    release(&mut a, &mut cx, at, MouseButton::Left);
    assert_eq!(a.take_effects().iter().filter(|e| matches!(e, Effect::Agent(CommandEnvelope { command: AgentCommand::StopWorkers { .. }, .. }))).count(), 1);
}

#[test]
fn model_window_arrows_step_through_every_provider() {
    let mut a = scene(0);
    let mut cx = Window::default();
    let extra = AcpAgent::ALL[0];
    a.settings.acp.insert(extra);
    let id = a.current().unwrap();
    assert_eq!(a.chats[&id].meta.provider, ProviderKind::Claude);
    a.show(Panel::Select(id, Selector::Model), Rect::default());
    for (arrow, expected) in [(Key::Right, ProviderKind::Codex), (Key::Right, ProviderKind::Acp(extra)), (Key::Right, ProviderKind::Acp(extra)), (Key::Left, ProviderKind::Codex), (Key::Left, ProviderKind::Claude), (Key::Left, ProviderKind::Claude)] {
        key(&mut a, &mut cx, arrow, Mods::NONE);
        let id = a.current().unwrap();
        assert_eq!(a.chats[&id].meta.provider, expected);
        assert_eq!(a.popup.as_ref().unwrap().kind, Panel::Select(id, Selector::Model));
    }
}

#[test]
fn typing_while_a_queue_edit_is_saved_reaches_the_composer() {
    for (typed, success) in [(true, true), (true, false), (false, false)] {
        let mut a = scene(1);
        let mut cx = Window::default();
        let id = a.current().unwrap();
        let item = queued(&mut a, id);
        let edit = a.focused.clone();
        assert!(matches!(edit, Some(Action::Field(Field::Queue(..)))));
        write(&mut a, &mut cx, "!");
        key(&mut a, &mut cx, Key::Enter, Mods::NONE);
        if typed {
            write(&mut a, &mut cx, "next");
            assert_eq!(text(&a, id), "next");
        }
        a.update(Update::QueueEditFinished { session: id, message: item.message.clone(), success });
        a.drain();
        write(&mut a, &mut cx, "?");
        if typed {
            assert_eq!(text(&a, id), "next?");
        } else {
            assert_eq!(a.focused, edit);
            assert_eq!(text(&a, id), "");
        }
        if !success {
            a.focused = edit;
            a.take_effects();
            key(&mut a, &mut cx, Key::Enter, Mods::NONE);
            let expected = if typed { "queued!" } else { "queued!?" };
            assert!(a.take_effects().iter().any(|e| matches!(e, Effect::Queue { action: QueueAction::Finish(Some((text, _))), .. } if text.as_ref() == expected)));
        }
    }
}

#[test]
fn slash_menu_returns_after_a_typo_and_stays_closed_after_escape() {
    let mut a = scene(0);
    let mut cx = Window::default();
    let id = a.current().unwrap();
    let offers = |a: &mut App| {
        frame(a, 1280.);
        a.surface.tree.nodes.iter().any(|n| n.role == Role::ListItem && n.name.starts_with("/model · "))
    };
    write(&mut a, &mut cx, "/mod");
    assert!(offers(&mut a));
    write(&mut a, &mut cx, "x");
    assert!(a.suggestions.is_none());
    a.take_effects();
    key(&mut a, &mut cx, Key::Backspace, Mods::NONE);
    assert!(offers(&mut a));
    assert!(a.take_effects().is_empty());
    write(&mut a, &mut cx, "el ");
    assert!(a.suggestions.is_none());
    key(&mut a, &mut cx, Key::Backspace, Mods::NONE);
    assert!(offers(&mut a));
    key(&mut a, &mut cx, Key::Escape, Mods::NONE);
    for step in ["", "l", " ", ""] {
        if step.is_empty() {
            key(&mut a, &mut cx, Key::Backspace, Mods::NONE);
        } else {
            write(&mut a, &mut cx, step);
        }
        assert!(a.suggestions.is_none());
    }
    a.chats.get_mut(&id).unwrap().editor.select_all();
    write(&mut a, &mut cx, "/mod");
    assert!(offers(&mut a));
}

#[test]
fn enter_sends_when_the_finished_file_list_is_empty() {
    let mut a = scene(0);
    let mut cx = Window::default();
    write(&mut a, &mut cx, "ask @alice about it");
    let mut answered = 0;
    loop {
        let requests: Vec<_> = a.take_effects().into_iter().filter_map(|e| if let Effect::FileSuggestions { request, .. } = e { Some(request) } else { None }).collect();
        let Some(request) = requests.last() else { break };
        if answered == 0 {
            key(&mut a, &mut cx, Key::Enter, Mods::NONE);
            assert!(a.suggestions.is_some());
        }
        answered += 1;
        a.update(Update::FileSuggestions { request: *request, paths: Some(vec![]), truncated: false });
        a.drain();
    }
    assert!(answered > 0 && a.suggestions.is_some());
    key(&mut a, &mut cx, Key::Enter, Mods::NONE);
    let effects = a.take_effects();
    let sent: Vec<_> = effects.iter().filter_map(|e| if let Effect::Submit(s) = e { Some(s.text.as_ref()) } else { None }).collect();
    assert_eq!(sent, ["ask @alice about it"]);
}

#[test]
fn line_keys_find_a_caret_scrolled_out_of_view() {
    let lines: Vec<_> = (0..61).map(|i| format!("line {i:03}")).collect();
    let body = lines.join("\n");
    let last = body.len() - 8;
    let fresh = || {
        let mut a = scene(0);
        let mut cx = Window::default();
        let id = a.current().unwrap();
        a.event(Event::Text(body.clone()), &mut cx);
        frame(&mut a, 1280.);
        a.chats.get_mut(&id).unwrap().editor.scroll(-100000.);
        frame(&mut a, 1280.);
        (a, cx, id)
    };
    let caret = |a: &mut App, cx: &mut Window, id, k, m| {
        key(a, cx, k, m);
        frame(a, 1280.);
        a.chats[&id].editor.draft.cursor
    };
    let (mut a, mut cx, id) = fresh();
    caret(&mut a, &mut cx, id, Key::Home, Mods::SHIFT);
    assert_eq!(a.chats[&id].editor.selection(), last..body.len());
    let (mut a, mut cx, id) = fresh();
    key(&mut a, &mut cx, Key::Up, Mods::NONE);
    assert_eq!(caret(&mut a, &mut cx, id, Key::Up, Mods::NONE), body.len() - 18);
    assert_eq!(caret(&mut a, &mut cx, id, Key::Home, Mods::NONE), last - 18);
    let (mut a, mut cx, id) = fresh();
    write(&mut a, &mut cx, "x");
    assert_eq!(caret(&mut a, &mut cx, id, Key::Home, Mods::NONE), last);
    assert_eq!(caret(&mut a, &mut cx, id, Key::End, Mods::NONE), body.len() + 1);
    assert_eq!(caret(&mut a, &mut cx, id, Key::Home, Mods::CTRL), 0);
    a.chats.get_mut(&id).unwrap().editor.scroll(100000.);
    frame(&mut a, 1280.);
    assert_eq!(caret(&mut a, &mut cx, id, Key::Down, Mods::NONE), 9);
    assert_eq!(caret(&mut a, &mut cx, id, Key::End, Mods::NONE), 17);
}

#[test]
fn arrows_and_text_between_frames_keep_their_order() {
    let mut a = scene(0);
    let mut cx = Window::default();
    let id = a.current().unwrap();
    a.event(Event::Text("abc\ndef".into()), &mut cx);
    key(&mut a, &mut cx, Key::Up, Mods::SHIFT);
    write(&mut a, &mut cx, "x");
    frame(&mut a, 1280.);
    assert_eq!(text(&a, id), "abcx");
    a.event(Event::Text("\ny".into()), &mut cx);
    key(&mut a, &mut cx, Key::Up, Mods::NONE);
    key(&mut a, &mut cx, Key::Char('a'), Mods::CTRL);
    frame(&mut a, 1280.);
    assert_eq!(a.chats[&id].editor.selection(), 0..6);
    let wrapped = "word ".repeat(200);
    write(&mut a, &mut cx, &wrapped);
    frame(&mut a, 1280.);
    let (mut b, mut other) = (scene(0), Window::default());
    let peer = b.current().unwrap();
    write(&mut b, &mut other, &wrapped);
    frame(&mut b, 1280.);
    for (k, typed) in [(Key::Up, "1"), (Key::Up, "2"), (Key::Home, "3"), (Key::Down, "4"), (Key::PageUp, "5"), (Key::End, "6"), (Key::PageDown, "7")] {
        key(&mut a, &mut cx, k, Mods::NONE);
        write(&mut a, &mut cx, typed);
        key(&mut b, &mut other, k, Mods::NONE);
        frame(&mut b, 1280.);
        write(&mut b, &mut other, typed);
        frame(&mut b, 1280.);
    }
    assert_eq!(text(&a, id), text(&b, peer));
}

#[test]
fn enter_after_a_pending_arrow_sends_the_edited_text() {
    let mut a = scene(0);
    let mut cx = Window::default();
    a.event(Event::Text("abc\ndef".into()), &mut cx);
    key(&mut a, &mut cx, Key::Up, Mods::NONE);
    write(&mut a, &mut cx, "x");
    key(&mut a, &mut cx, Key::Enter, Mods::NONE);
    frame(&mut a, 1280.);
    let sent: Vec<_> = a.take_effects().into_iter().filter_map(|e| if let Effect::Submit(s) = e { Some(s.text.to_string()) } else { None }).collect();
    assert_eq!(sent, ["abcx\ndef"]);
}

#[test]
fn vim_motions_and_text_between_frames_keep_their_order() {
    let mut a = scene(1);
    let mut cx = Window::default();
    let id = a.current().unwrap();
    a.settings.codex_ui.vim = true;
    let chat = a.chats.get_mut(&id).unwrap();
    chat.meta.provider = ProviderKind::Codex;
    chat.vim_normal = false;
    a.event(Event::Text("abc\ndef".into()), &mut cx);
    a.chats.get_mut(&id).unwrap().vim_normal = true;
    write(&mut a, &mut cx, "kix");
    frame(&mut a, 1280.);
    assert_eq!(text(&a, id), "abcx\ndef");
}

#[test]
fn arrow_up_works_at_every_scroll_position() {
    let lines: Vec<_> = (0..61).map(|_| "line").collect();
    let body = lines.join("\n");
    for offset in (0..1400).step_by(10) {
        for (k, expected) in [(Key::Up, 70), (Key::Down, 80)] {
            let mut a = scene(0);
            let mut cx = Window::default();
            let id = a.current().unwrap();
            a.event(Event::Text(body.clone()), &mut cx);
            a.chats.get_mut(&id).unwrap().editor.select(75, false);
            frame(&mut a, 1280.);
            a.chats.get_mut(&id).unwrap().editor.scroll(-100000.);
            a.chats.get_mut(&id).unwrap().editor.scroll(offset as f32);
            frame(&mut a, 1280.);
            key(&mut a, &mut cx, k, Mods::NONE);
            frame(&mut a, 1280.);
            assert_eq!(a.chats[&id].editor.draft.cursor, expected, "{offset}");
        }
    }
}

#[test]
fn arrow_up_leaves_the_top_visible_row_of_a_long_draft() {
    let mut a = scene(0);
    let mut cx = Window::default();
    let id = a.current().unwrap();
    let body = vec!["line"; 61].join("\n");
    a.event(Event::Text(body.clone()), &mut cx);
    frame(&mut a, 1280.);
    for row in 1..=60 {
        key(&mut a, &mut cx, Key::Up, Mods::NONE);
        frame(&mut a, 1280.);
        assert_eq!(a.chats[&id].editor.draft.cursor, body.len() - row * 5);
    }
}

#[test]
fn switching_tabs_cancels_an_unfinished_composition() {
    let mut a = scene(0);
    let mut cx = Window::default();
    let id = a.current().unwrap();
    write(&mut a, &mut cx, "hello ");
    a.event(Event::Preedit(Preedit { text: "ni".into(), cursor: None }), &mut cx);
    assert_eq!(cx.compositions_cancelled, 0);
    key(&mut a, &mut cx, Key::Char('t'), Mods::CTRL);
    assert_eq!(cx.compositions_cancelled, 1);
    a.event(Event::Preedit(Preedit::default()), &mut cx);
    let other = a.current().unwrap();
    assert_ne!(other, id);
    assert_eq!(text(&a, other), "");
    key(&mut a, &mut cx, Key::Tab, Mods::CTRL_SHIFT);
    assert_eq!(a.current(), Some(id));
    a.take_effects();
    key(&mut a, &mut cx, Key::Enter, Mods::NONE);
    assert_eq!(a.take_effects().iter().filter(|e| matches!(e, Effect::Submit(_))).count(), 1);
    assert_eq!(cx.compositions_cancelled, 1);
}

#[test]
fn opening_a_dialog_cancels_an_unfinished_composition() {
    let mut a = scene(0);
    let mut cx = Window::default();
    let id = a.current().unwrap();
    a.event(Event::Preedit(Preedit { text: "ni".into(), cursor: None }), &mut cx);
    key(&mut a, &mut cx, Key::Char('k'), Mods::CTRL);
    assert_eq!(a.popup.as_ref().unwrap().kind, Panel::Palette);
    assert_eq!(cx.compositions_cancelled, 1);
    assert!(a.chats[&id].editor.preedit.text.is_empty());
}

#[test]
fn late_composition_text_returns_to_its_own_chat() {
    let mut a = scene(0);
    let mut cx = Window::default();
    let id = a.current().unwrap();
    write(&mut a, &mut cx, "hello ");
    compose(&mut a, &mut cx, "ni");
    key(&mut a, &mut cx, Key::Char('t'), Mods::CTRL);
    let other = a.current().unwrap();
    assert_ne!(other, id);
    a.event(Event::Preedit(Preedit { text: "nih".into(), cursor: None }), &mut cx);
    assert!(a.chats[&other].editor.preedit.text.is_empty());
    commit(&mut a, &mut cx, "你");
    a.event(Event::Preedit(Preedit::default()), &mut cx);
    assert_eq!((text(&a, id), text(&a, other)), ("hello 你", ""));
    write(&mut a, &mut cx, "typed ");
    compose(&mut a, &mut cx, "hao");
    assert_eq!(a.chats[&other].editor.preedit.text, "hao");
    commit(&mut a, &mut cx, "好");
    assert_eq!((text(&a, id), text(&a, other)), ("hello 你", "typed 好"));
    assert_eq!(cx.compositions_cancelled, 1);
}

#[test]
fn composition_text_that_arrives_after_its_end_returns_to_its_own_chat() {
    let mut a = scene(0);
    let mut cx = Window::default();
    let id = a.current().unwrap();
    compose(&mut a, &mut cx, "ni");
    a.event(Event::Preedit(Preedit::default()), &mut cx);
    key(&mut a, &mut cx, Key::Char('t'), Mods::CTRL);
    let other = a.current().unwrap();
    commit(&mut a, &mut cx, "你");
    assert_eq!((text(&a, id), text(&a, other)), ("你", ""));
}

#[test]
fn late_composition_text_from_a_closed_dialog_is_dropped() {
    let mut a = scene(0);
    let mut cx = Window::default();
    let id = a.current().unwrap();
    a.show(Panel::Rename(id), Rect::default());
    compose(&mut a, &mut cx, "ni");
    key(&mut a, &mut cx, Key::Escape, Mods::NONE);
    a.popup = None;
    commit(&mut a, &mut cx, "你");
    assert_eq!(text(&a, id), "");
}

#[test]
fn bulk_stop_confirmation_clears_the_composition_in_worker_search() {
    let mut a = scene(1);
    let mut cx = Window::default();
    let id = a.current().unwrap();
    frame(&mut a, 1280.);
    a.show(Panel::Workers(id, None), Rect::default());
    frame(&mut a, 1280.);
    let field = Field::Dialog(a.popup.as_ref().unwrap().field);
    a.focus_field(field);
    assert_eq!(a.field(), Some(field));
    let open = a.popup.as_ref().unwrap().entries.iter().find(|r| matches!(r.action, Action::Open(Panel::Confirm(..)))).unwrap().action.clone();
    compose(&mut a, &mut cx, "ni");
    assert_eq!(a.popup.as_ref().unwrap().editor.preedit.text, "ni");
    a.run(open, Rect::default(), &mut cx);
    a.event(Event::Timer, &mut cx);
    assert!(matches!(a.popup.as_ref().unwrap().kind, Panel::Confirm(..)));
    key(&mut a, &mut cx, Key::Escape, Mods::NONE);
    let popup = a.popup.as_ref().unwrap();
    assert!(matches!(popup.kind, Panel::Workers(..)));
    assert!(popup.editor.preedit.text.is_empty());
}

#[test]
fn approval_menu_hides_answers_when_its_rows_do_not_fit() {
    for (h, visible) in [(720., true), (480., false), (300., false)] {
        let mut a = scene(3);
        let id = *a.chats.iter().find(|(_, c)| !c.status.approvals.is_empty()).unwrap().0;
        let request = &mut a.chats.get_mut(&id).unwrap().status.approvals[0].request;
        let approval = request.id;
        request.subject = ApprovalSubject::Command { command: "cargo test".into(), cwd: None, kind: CommandRequest::Run, extra: vec![] };
        request.reason = Some("why".into());
        request.options = (0..6).map(|i| ApprovalOption { id: format!("rule-{i}"), kind: ApprovalChoice::AllowRule { rule: format!("rule {i}") }, detail: None }).collect();
        sized(&mut a, 1280., h);
        a.show(Panel::Approval(id, approval), Rect::new(300., h * 0.55, 100., 28.));
        sized(&mut a, 1280., h);
        let popup = a.popup.as_ref().unwrap();
        assert_eq!(popup.entries.iter().any(|r| matches!(r.action, Action::Answer(..))), visible, "{h}");
        assert!(popup.entries.iter().any(|r| matches!(r.action, Action::Reveal(..))));
        if visible {
            a.popup.as_mut().unwrap().scroll = 1000.;
            sized(&mut a, 1280., h);
            assert_eq!(a.popup.as_ref().unwrap().scroll, 0.);
            assert!(a.surface.tree.nodes.iter().any(|n| n.name.contains("cargo test") && n.role == Role::MenuItem));
        }
    }
}

#[test]
fn approval_menu_answers_a_request_with_translated_details() {
    let mut a = scene(3);
    let id = *a.chats.iter().find(|(_, c)| !c.status.approvals.is_empty()).unwrap().0;
    let request = &mut a.chats.get_mut(&id).unwrap().status.approvals[0].request;
    let approval = request.id;
    let shell = format!("{} bash", syntra_core::phrase!("Shell:", "Оболочка:"));
    request.subject = ApprovalSubject::Command { command: "ls".into(), cwd: None, kind: CommandRequest::Run, extra: vec![shell] };
    a.show(Panel::Approval(id, approval), Rect::default());
    frame(&mut a, 1280.);
    assert!(a.popup.as_ref().unwrap().entries.iter().any(|r| matches!(r.action, Action::Answer(..))));
}

#[test]
fn typing_after_saving_a_queue_edit_with_its_button_reaches_the_composer() {
    for again in [false, true] {
        let mut a = scene(1);
        let mut cx = Window::default();
        let id = a.current().unwrap();
        let item = queued(&mut a, id);
        frame(&mut a, 1280.);
        let field = a.focused.clone().unwrap();
        let at = middle(button(&a, &field));
        if again {
            key(&mut a, &mut cx, Key::Enter, Mods::NONE);
            for _ in 0..2 {
                press(&mut a, &mut cx, at, MouseButton::Left, 1);
                release(&mut a, &mut cx, at, MouseButton::Left);
                write(&mut a, &mut cx, "n");
                frame(&mut a, 1280.);
            }
        } else {
            let save = Action::QueueFinish(id, true);
            for _ in 0..200 {
                if a.focused.as_ref() == Some(&save) {
                    break;
                }
                key(&mut a, &mut cx, Key::Tab, Mods::NONE);
            }
            assert_eq!(a.focused, Some(save));
            key(&mut a, &mut cx, Key::Enter, Mods::NONE);
            write(&mut a, &mut cx, "nn");
        }
        assert_eq!(text(&a, id), "nn");
        a.update(Update::QueueEditFinished { session: id, message: item.message.clone(), success: true });
        a.drain();
        write(&mut a, &mut cx, "!");
        assert_eq!(text(&a, id), "nn!");
    }
}

#[test]
fn only_the_left_button_runs_edit_menu_commands() {
    let mut a = scene(1);
    let mut cx = Window::default();
    let id = a.current().unwrap();
    a.show(Panel::Rename(id), Rect::default());
    a.popup.as_mut().unwrap().editor.select_all();
    write(&mut a, &mut cx, "name");
    a.popup.as_mut().unwrap().editor.select_all();
    frame(&mut a, 1280.);
    let field = Field::Dialog(a.popup.as_ref().unwrap().field);
    let at = middle(button(&a, &Action::Field(field)));
    press(&mut a, &mut cx, at, MouseButton::Right, 1);
    frame(&mut a, 1280.);
    let cut = middle(button(&a, &Action::Edit(field, Key::Char('x'))));
    for other in [MouseButton::Back, MouseButton::Forward, MouseButton::Middle, MouseButton::Right] {
        press(&mut a, &mut cx, cut, other, 1);
        release(&mut a, &mut cx, cut, other);
        assert_eq!(a.popup.as_ref().unwrap().editor.draft.text, "name");
        assert!(a.edit_menu.is_some());
    }
    press(&mut a, &mut cx, cut, MouseButton::Left, 1);
    assert_eq!(a.popup.as_ref().unwrap().editor.draft.text, "");
}

#[test]
fn edit_menu_moves_focus_to_its_field() {
    let mut a = scene(1);
    let mut cx = Window::default();
    let id = a.current().unwrap();
    assert!(a.open_side(id, ""));
    write(&mut a, &mut cx, "вопрос");
    a.focus_field(Field::Composer(id));
    frame(&mut a, 1280.);
    let field = Field::Side(id);
    let at = middle(button(&a, &Action::Field(field)));
    press(&mut a, &mut cx, at, MouseButton::Right, 1);
    frame(&mut a, 1280.);
    let all = middle(button(&a, &Action::Edit(field, Key::Char('a'))));
    press(&mut a, &mut cx, all, MouseButton::Left, 1);
    release(&mut a, &mut cx, all, MouseButton::Left);
    assert_eq!(a.field(), Some(field));
    key(&mut a, &mut cx, Key::Char('c'), Mods::CTRL);
    assert_eq!(cx.copied, "вопрос");
}

#[test]
fn escape_closes_the_slash_menu_separately_in_each_chat() {
    let mut a = scene(0);
    let mut cx = Window::default();
    let first = a.current().unwrap();
    write(&mut a, &mut cx, "/mod");
    key(&mut a, &mut cx, Key::Escape, Mods::NONE);
    key(&mut a, &mut cx, Key::Char('t'), Mods::CTRL);
    assert_ne!(a.current(), Some(first));
    write(&mut a, &mut cx, "/mod");
    assert!(a.suggestions.is_some());
    key(&mut a, &mut cx, Key::Escape, Mods::NONE);
    key(&mut a, &mut cx, Key::Tab, Mods::CTRL_SHIFT);
    assert_eq!(a.current(), Some(first));
    key(&mut a, &mut cx, Key::Backspace, Mods::NONE);
    assert!(a.suggestions.is_none());
}

#[test]
fn ctrl_end_in_an_empty_composer_follows_the_transcript() {
    for draft in ["", "draft"] {
        let mut a = scene(1);
        let mut cx = Window::default();
        let id = a.current().unwrap();
        frame(&mut a, 1280.);
        write(&mut a, &mut cx, draft);
        a.chats.get_mut(&id).unwrap().current_mut().unwrap().view.reveal(BlockId(0));
        assert!(!a.chats[&id].current().unwrap().view.following());
        key(&mut a, &mut cx, Key::End, Mods::CTRL_SHIFT);
        assert!(!a.chats[&id].current().unwrap().view.following());
        key(&mut a, &mut cx, Key::End, Mods::CTRL);
        assert_eq!(a.chats[&id].current().unwrap().view.following(), draft.is_empty());
    }
}

#[test]
fn keys_after_a_command_stay_in_the_chat_they_were_typed_in() {
    let mut a = scene(1);
    let mut cx = Window::default();
    let parent = a.current().unwrap();
    let chat = a.chats.get_mut(&parent).unwrap();
    chat.meta.provider = ProviderKind::Claude;
    chat.meta.external_id = Some("test".into());
    chat.status.turn = None;
    chat.status.ready.as_mut().unwrap().capabilities.fork = true;
    chat.workers = Workers::default();
    a.event(Event::Text("/branch Alternative".into()), &mut cx);
    assert!(a.dispatch_slash(parent, &mut cx));
    let effects = a.take_effects();
    let revision = effects.iter().find_map(|e| if let Effect::ForkSession(r) = e { Some(r.revision) } else { None }).unwrap();
    let id = SessionId::fresh();
    let meta = SessionMeta { id, external_id: None, pinned: false, ..a.chats[&parent].meta.clone() };
    let created = StoredSession { meta, revision: 0, blocks: 1, workers: Default::default(), draft: Default::default(), view: Default::default() };
    key(&mut a, &mut cx, Key::Home, Mods::NONE);
    key(&mut a, &mut cx, Key::Char('a'), Mods::CTRL);
    write(&mut a, &mut cx, "next");
    key(&mut a, &mut cx, Key::Enter, Mods::NONE);
    a.update(Update::Forked { parent, revision, created: Some(Box::new(created)), background: false, prompt: None });
    frame(&mut a, 1280.);
    a.event(Event::Timer, &mut cx);
    assert_eq!(sent(&mut a), [(parent, "next".into())]);
    assert_eq!(text(&a, id), "");
}

#[test]
fn keys_typed_before_a_queue_edit_opens_stay_in_the_composer() {
    let mut a = scene(1);
    let mut cx = Window::default();
    let id = a.current().unwrap();
    a.event(Event::Text("abc\ndef".into()), &mut cx);
    key(&mut a, &mut cx, Key::Home, Mods::NONE);
    write(&mut a, &mut cx, "x");
    let item = Arc::new(QueueItem { message: "one".into(), draft: Draft { text: "queued".into(), cursor: 6, ..Default::default() } });
    a.update(Update::Queue { session: id, state: QueueView { items: vec![item.clone()], ..Default::default() } });
    a.update(Update::QueueEditStarted { session: id, item });
    frame(&mut a, 1280.);
    a.event(Event::Timer, &mut cx);
    assert_eq!(text(&a, id), "abc\nxdef");
    let field = a.field().unwrap();
    assert!(matches!(field, Field::Queue(..)));
    assert_eq!(a.editor(field).unwrap().draft.text, "queued");
}

#[test]
fn escape_after_an_arrow_stops_only_the_turn_it_was_pressed_in() {
    let mut a = scene(1);
    let mut cx = Window::default();
    let id = a.current().unwrap();
    let (connection, turn) = a.chats[&id].live().unwrap();
    a.event(Event::Text("abc\ndef".into()), &mut cx);
    key(&mut a, &mut cx, Key::Up, Mods::NONE);
    a.take_effects();
    key(&mut a, &mut cx, Key::Escape, Mods::NONE);
    next_turn(&mut a, id, "turn-2");
    frame(&mut a, 1280.);
    a.event(Event::Timer, &mut cx);
    assert_eq!(interrupts(&mut a), [CommandEnvelope { session: id, connection, command: AgentCommand::Interrupt { turn } }]);
}

#[test]
fn input_after_a_paste_waits_for_its_text() {
    let mut a = scene(0);
    let mut cx = Window::default();
    let id = a.current().unwrap();
    a.event(Event::Text("abc\ndef".into()), &mut cx);
    key(&mut a, &mut cx, Key::Up, Mods::NONE);
    key(&mut a, &mut cx, Key::Char('v'), Mods::CTRL);
    write(&mut a, &mut cx, "xy");
    key(&mut a, &mut cx, Key::Backspace, Mods::NONE);
    key(&mut a, &mut cx, Key::Up, Mods::NONE);
    write(&mut a, &mut cx, "z");
    key(&mut a, &mut cx, Key::Enter, Mods::NONE);
    assert_eq!(text(&a, id), "abc\ndef");
    assert!(sent(&mut a).is_empty());
    pasted(&mut a, &mut cx, Some("1\n23"));
    assert_eq!(sent(&mut a), [(id, "abcz1\n23x\ndef".into())]);
}

#[test]
fn a_second_paste_waits_for_the_first() {
    let mut a = scene(0);
    let mut cx = Window::default();
    let id = a.current().unwrap();
    key(&mut a, &mut cx, Key::Char('v'), Mods::CTRL);
    let first = cx.token;
    write(&mut a, &mut cx, "-");
    key(&mut a, &mut cx, Key::Char('v'), Mods::CTRL);
    write(&mut a, &mut cx, "+");
    key(&mut a, &mut cx, Key::Enter, Mods::NONE);
    assert_eq!(cx.token, first);
    pasted(&mut a, &mut cx, Some("one"));
    assert_ne!(cx.token, first);
    assert_eq!(text(&a, id), "one-");
    assert!(sent(&mut a).is_empty());
    pasted(&mut a, &mut cx, Some("two"));
    assert_eq!(sent(&mut a), [(id, "one-two+".into())]);
}

#[test]
fn a_failed_paste_keeps_the_text_and_never_sends_or_saves() {
    let mut a = scene(0);
    let mut cx = Window::default();
    let id = a.current().unwrap();
    write(&mut a, &mut cx, "see: ");
    key(&mut a, &mut cx, Key::Char('v'), Mods::CTRL);
    write(&mut a, &mut cx, "x");
    key(&mut a, &mut cx, Key::Enter, Mods::NONE);
    pasted(&mut a, &mut cx, None);
    assert!(sent(&mut a).is_empty());
    assert_eq!(text(&a, id), "see: x");
    assert!(a.toast.is_some());
    let mut a = scene(1);
    let id = a.current().unwrap();
    queued(&mut a, id);
    key(&mut a, &mut cx, Key::Char('v'), Mods::CTRL);
    key(&mut a, &mut cx, Key::Enter, Mods::NONE);
    a.take_effects();
    pasted(&mut a, &mut cx, None);
    assert!(!a.take_effects().iter().any(|e| matches!(e, Effect::Queue { action: QueueAction::Finish(_), .. })));
    assert!(matches!(a.field(), Some(Field::Queue(..))));
}

#[test]
fn enter_after_a_paste_saves_the_whole_queue_edit() {
    let mut a = scene(1);
    let mut cx = Window::default();
    let id = a.current().unwrap();
    queued(&mut a, id);
    frame(&mut a, 1280.);
    key(&mut a, &mut cx, Key::Home, Mods::NONE);
    key(&mut a, &mut cx, Key::Char('v'), Mods::CTRL);
    key(&mut a, &mut cx, Key::Enter, Mods::NONE);
    a.finish_queue_edit(id, true);
    let saved = |a: &mut App| a.take_effects().into_iter().find_map(|e| if let Effect::Queue { action: QueueAction::Finish(Some((text, _))), .. } = e { Some(text.to_string()) } else { None });
    assert_eq!(saved(&mut a), None);
    pasted(&mut a, &mut cx, Some("new "));
    assert_eq!(saved(&mut a).as_deref(), Some("new queued"));
}

#[test]
fn input_held_for_a_paste_never_moves_to_another_editor() {
    let mut a = scene(2);
    let mut cx = Window::default();
    frame(&mut a, 1280.);
    let id = a.current().unwrap();
    a.chats.get_mut(&id).unwrap().status.turn = None;
    key(&mut a, &mut cx, Key::Char('v'), Mods::CTRL);
    write(&mut a, &mut cx, "x");
    key(&mut a, &mut cx, Key::Enter, Mods::NONE);
    let other = a.visible_session_ids().find(|s| *s != id).unwrap();
    a.focus_field(Field::Composer(other));
    write(&mut a, &mut cx, "o");
    a.take_effects();
    pasted(&mut a, &mut cx, Some("p"));
    assert_eq!(sent(&mut a), [(id, "px".into())]);
    assert_eq!(text(&a, other), "o");
    let mut a = scene(1);
    let id = a.current().unwrap();
    queued(&mut a, id);
    key(&mut a, &mut cx, Key::Char('v'), Mods::CTRL);
    write(&mut a, &mut cx, "x");
    key(&mut a, &mut cx, Key::Enter, Mods::NONE);
    key(&mut a, &mut cx, Key::Escape, Mods::NONE);
    a.take_effects();
    pasted(&mut a, &mut cx, Some("p"));
    assert_eq!(text(&a, id), "");
    assert!(a.take_effects().is_empty());
}

#[test]
fn enter_held_for_a_paste_is_rejected_when_the_turn_changed() {
    for mods in [Mods::NONE, Mods::CTRL] {
        for changed in [true, false] {
            let mut a = scene(1);
            let mut cx = Window::default();
            let id = a.current().unwrap();
            a.chats.get_mut(&id).unwrap().meta.provider = ProviderKind::Codex;
            key(&mut a, &mut cx, Key::Char('v'), Mods::CTRL);
            key(&mut a, &mut cx, Key::Enter, mods);
            if changed {
                next_turn(&mut a, id, "turn-2");
            }
            a.take_effects();
            pasted(&mut a, &mut cx, Some("p"));
            let commands = a.take_effects().iter().filter(|e| matches!(e, Effect::Submit(_) | Effect::Enqueue { .. })).count();
            assert_eq!(commands, usize::from(!changed), "{mods:?}");
            assert_eq!(text(&a, id), "p");
            assert_eq!(a.toast.is_some(), changed);
        }
    }
}

#[test]
fn enter_held_for_a_paste_is_rejected_after_a_reconnection() {
    for (before, after, accepted) in [(Some(1), Some(2), false), (Some(1), Some(1), true), (None, Some(1), true)] {
        let mut a = scene(1);
        let mut cx = Window::default();
        let id = a.current().unwrap();
        a.chats.get_mut(&id).unwrap().status.turn = None;
        a.chats.get_mut(&id).unwrap().status.connection = before.map(ConnectionId);
        key(&mut a, &mut cx, Key::Char('v'), Mods::CTRL);
        key(&mut a, &mut cx, Key::Enter, Mods::NONE);
        a.chats.get_mut(&id).unwrap().status.connection = after.map(ConnectionId);
        a.take_effects();
        pasted(&mut a, &mut cx, Some("p"));
        assert_eq!(sent(&mut a).len(), usize::from(accepted), "{before:?} {after:?}");
        assert_eq!(text(&a, id), "p");
    }
}

#[test]
fn escape_while_a_paste_is_pending_stops_the_current_turn_at_once() {
    let mut a = scene(1);
    let mut cx = Window::default();
    let id = a.current().unwrap();
    let (connection, turn) = a.chats[&id].live().unwrap();
    key(&mut a, &mut cx, Key::Char('v'), Mods::CTRL);
    write(&mut a, &mut cx, "x");
    a.take_effects();
    key(&mut a, &mut cx, Key::Escape, Mods::NONE);
    assert_eq!(interrupts(&mut a), [CommandEnvelope { session: id, connection, command: AgentCommand::Interrupt { turn } }]);
    next_turn(&mut a, id, "turn-2");
    pasted(&mut a, &mut cx, Some("p"));
    assert!(interrupts(&mut a).is_empty());
    assert_eq!(text(&a, id), "px");
}

#[test]
fn enter_after_a_paste_in_a_dialog_uses_the_pasted_name() {
    for closed in [false, true] {
        let mut a = scene(0);
        let mut cx = Window::default();
        let id = a.current().unwrap();
        a.show(Panel::Rename(id), Rect::default());
        frame(&mut a, 1280.);
        key(&mut a, &mut cx, Key::Char('a'), Mods::CTRL);
        key(&mut a, &mut cx, Key::Char('v'), Mods::CTRL);
        write(&mut a, &mut cx, "!");
        key(&mut a, &mut cx, Key::Enter, Mods::NONE);
        assert!(a.popup.is_some());
        if closed {
            key(&mut a, &mut cx, Key::Escape, Mods::NONE);
        }
        pasted(&mut a, &mut cx, Some("name"));
        assert_eq!(a.chats[&id].meta.title == "name!", !closed);
        assert_eq!(text(&a, id), "");
    }
}

#[test]
fn input_held_for_a_paste_is_bounded_and_survives_closing() {
    let mut a = scene(0);
    let mut cx = Window::default();
    let id = a.current().unwrap();
    key(&mut a, &mut cx, Key::Char('v'), Mods::CTRL);
    let typed = "k".repeat(400);
    write(&mut a, &mut cx, &typed);
    key(&mut a, &mut cx, Key::Enter, Mods::NONE);
    assert!(a.pastes.is_empty());
    assert_eq!(sent(&mut a), [(id, typed)]);
    pasted(&mut a, &mut cx, Some("late"));
    assert!(!text(&a, id).contains("late"));
    let mut a = scene(0);
    let id = a.current().unwrap();
    key(&mut a, &mut cx, Key::Char('v'), Mods::CTRL);
    write(&mut a, &mut cx, "kept");
    key(&mut a, &mut cx, Key::Enter, Mods::NONE);
    a.event(Event::CloseRequested, &mut cx);
    assert_eq!(text(&a, id), "kept");
    assert!(sent(&mut a).is_empty());
}

#[test]
fn vim_input_after_a_paste_keeps_its_order() {
    let mut a = scene(1);
    let mut cx = Window::default();
    let id = a.current().unwrap();
    a.settings.codex_ui.vim = true;
    let chat = a.chats.get_mut(&id).unwrap();
    chat.meta.provider = ProviderKind::Codex;
    chat.vim_normal = false;
    key(&mut a, &mut cx, Key::Char('v'), Mods::CTRL);
    write(&mut a, &mut cx, "x");
    key(&mut a, &mut cx, Key::Escape, Mods::NONE);
    write(&mut a, &mut cx, "kiy");
    a.take_effects();
    pasted(&mut a, &mut cx, Some("ab\ncd"));
    assert_eq!(text(&a, id), "aby\ncdx");
    assert!(interrupts(&mut a).is_empty());
}
