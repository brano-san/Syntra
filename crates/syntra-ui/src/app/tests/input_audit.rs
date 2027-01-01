use super::*;

fn sized(a: &mut App, w: f32, h: f32) {
    let mut g = Gfx::new(TestText, 1024);
    a.frame(&mut g, info(w, h));
}
pub(super) fn press(a: &mut App, cx: &mut Window, (x, y): (f32, f32), button: MouseButton, clicks: u8) {
    a.event(Event::MouseDown { x, y, button, clicks, mods: Mods::NONE }, cx);
}
pub(super) fn release(a: &mut App, cx: &mut Window, (x, y): (f32, f32), button: MouseButton) {
    a.event(Event::MouseUp { x, y, button, mods: Mods::NONE }, cx);
}
pub(super) fn middle(r: Rect) -> (f32, f32) {
    (r.x + r.w / 2., r.y + r.h / 2.)
}
#[track_caller]
pub(super) fn button(a: &App, action: &Action) -> Rect {
    a.surface.hits.iter().find(|h| a.surface.actions[h.action].1 == *action).unwrap_or_else(|| panic!("{action:?}")).area
}
pub(super) fn write(a: &mut App, cx: &mut Window, text: &str) {
    for c in text.chars() {
        a.event(Event::Text(c.to_string()), cx);
    }
}
pub(super) fn pasted(a: &mut App, cx: &mut Window, text: Option<&str>) {
    let token = cx.token;
    a.event(Event::Clipboard { token, content: ClipboardContent { text: text.map(Into::into), ..Default::default() } }, cx);
}
pub(super) fn sent(a: &mut App) -> Vec<(SessionId, String)> {
    a.take_effects().into_iter().filter_map(|e| if let Effect::Submit(s) = e { Some((s.session, s.text.to_string())) } else { None }).collect()
}
fn interrupts(a: &mut App) -> Vec<CommandEnvelope> {
    a.take_effects().into_iter().filter_map(|e| if let Effect::Agent(c) = e { Some(c) } else { None }).collect()
}
fn queue_text(a: &mut App, id: SessionId) -> String {
    let Some(Field::Queue(_, generation)) = a.field() else { panic!("no queue edit has focus") };
    a.chats.get_mut(&id).unwrap().outbox.editor(generation).unwrap().draft.text.clone()
}
fn saves(a: &mut App) -> Vec<String> {
    a.take_effects().into_iter().filter_map(|e| if let Effect::Queue { action: QueueAction::Finish(Some((text, _))), .. } = e { Some(text.to_string()) } else { None }).collect()
}
fn refused(a: &mut App) -> bool {
    let notice = a.lang().t(L::PastePending);
    a.notification_host.toast.take().is_some_and(|t| t.0 == notice)
}
pub(super) fn answers(a: &mut App) -> Vec<Vec<String>> {
    let resolved = |c: CommandEnvelope| if let AgentCommand::ResolveApproval { answers, .. } = c.command { Some(answers.0.into_values().flatten().collect()) } else { None };
    interrupts(a).into_iter().filter_map(resolved).collect()
}
pub(super) fn ask(a: &mut App, id: SessionId, texts: &[&str]) {
    ask_with(a, id, texts, false);
}
pub(super) fn ask_with(a: &mut App, id: SessionId, texts: &[&str], secret: bool) {
    let mut state = SessionState::new(id, Resume { through: a.chats[&id].revision, next_block: a.chats[&id].blocks, ..Default::default() });
    let connection = ConnectionId::fresh();
    state.connecting(connection);
    let questions = texts.iter().map(|t| Question { id: (*t).into(), header: String::new(), text: (*t).into(), choices: vec![], multiple: false, free_text: true, secret, optional: false }).collect();
    let request = ApprovalRequest {
        id: ApprovalId { connection, serial: 7 },
        operation: None,
        blocking: true,
        subject: ApprovalSubject::Questions(questions),
        reason: None,
        options: vec![ApprovalOption { id: "submit".into(), kind: ApprovalChoice::Answer, detail: None }, ApprovalOption { id: "skip".into(), kind: ApprovalChoice::Deny, detail: None }],
    };
    for event in [AgentEvent::TurnStarted { turn: "asking".into(), origin: TurnOrigin::Unknown }, AgentEvent::ApprovalRequested(request)] {
        state.apply(SessionEvent { session: id, connection, at_ms: 1000, scope: Scope::Foreground, event });
    }
    a.update(Update::Session(state.take_batch().unwrap()));
    while !a.queue.is_empty() {
        a.drain();
    }
    for _ in 0..3 {
        frame(a, 1280.);
    }
    a.take_effects();
}
pub(super) fn answer_fields(a: &App, id: SessionId) -> Vec<(f32, f32)> {
    let area = button(a, &Action::Doc(id));
    let stream = a.chats[&id].current().unwrap();
    let mut found: Vec<(u64, (f32, f32))> = vec![];
    for y in 0..area.h as usize / 4 {
        let at = (area.x + area.w / 2., area.y + y as f32 * 4. + 2.);
        if let Some((node, _)) = stream.view.edit_at(at.0 - stream.shift, at.1) {
            if found.iter().all(|(n, _)| *n != node) {
                found.push((node, at));
            }
        }
    }
    found.into_iter().map(|(_, at)| at).collect()
}
fn side_ready(a: &mut App, id: SessionId) {
    let chat = a.chats.get_mut(&id).unwrap();
    chat.meta.provider = ProviderKind::Claude;
    chat.status.link = Link::Ready;
}
fn side_requests(a: &mut App) -> usize {
    a.take_effects().iter().filter(|e| matches!(e, Effect::SideAsk { .. })).count()
}
fn next_turn(a: &mut App, id: SessionId, turn: &str) {
    a.chats.get_mut(&id).unwrap().status.turn.as_mut().unwrap().id = turn.into();
}
pub(super) fn compose(a: &mut App, cx: &mut Window, text: &str) {
    a.event(Event::CompositionStart, cx);
    a.event(Event::Preedit(Preedit { text: text.into(), cursor: None }), cx);
}
fn commit(a: &mut App, cx: &mut Window, text: &str) {
    a.event(Event::Preedit(Preedit::default()), cx);
    a.event(Event::Commit(text.into()), cx);
}
pub(super) fn text(a: &App, id: SessionId) -> &str {
    &a.chats[&id].editor.draft.text
}
fn queued(a: &mut App, id: SessionId) -> Arc<QueueItem> {
    let item = Arc::new(QueueItem { message: "one".into(), draft: Draft { text: "queued".into(), cursor: 6, ..Default::default() }, answers: None });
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
    for panel in [Panel::Rename(id), Panel::Transfer(id, a.chats[&id].meta.quota_scope())] {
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
    enum Pane {
        Entering,
        Shrinking,
        Growing,
    }
    let selectors = [Selector::Effort, Selector::Model, Selector::Permission];
    for (selector, pane) in selectors.into_iter().flat_map(|s| [(s, Pane::Entering), (s, Pane::Shrinking)]).chain([(Selector::Effort, Pane::Growing)]) {
        let mut a = scene(0);
        let mut cx = Window::default();
        a.setup.insert((ProviderKind::Claude, Target::Local, None), model_setup("Opus"));
        a.setup.insert((ProviderKind::Codex, Target::Local, None), model_setup("GPT"));
        let mut g = Gfx::new(TestText, 1024);
        let start = Instant::now();
        let mut draw = |a: &mut App, ms| a.frame(&mut g, FrameInfo { now: start + Duration::from_millis(ms), ..info(1800., 900.) });
        draw(&mut a, 0);
        let old = a.current().unwrap();
        key(&mut a, &mut cx, Key::Char('\\'), Mods::CTRL);
        draw(&mut a, 1000);
        if matches!(pane, Pane::Growing) {
            draw(&mut a, 2000);
            key(&mut a, &mut cx, Key::Char('w'), Mods::CTRL);
            draw(&mut a, 2001);
            draw(&mut a, 2060);
        } else {
            draw(&mut a, 1060);
        }
        let id = if matches!(pane, Pane::Shrinking) { old } else { a.current().unwrap() };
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
        assert_eq!(moving.x == settled.x, matches!(pane, Pane::Entering), "{selector:?}");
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
        a.chats.get_mut(&id).unwrap().editor.push(-100000., Feel::Direct);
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
    a.chats.get_mut(&id).unwrap().editor.push(100000., Feel::Direct);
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
            a.chats.get_mut(&id).unwrap().editor.push(-100000., Feel::Direct);
            a.chats.get_mut(&id).unwrap().editor.push(offset as f64, Feel::Direct);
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
        request.subject = ApprovalSubject::Command { command: "cargo test".into(), cwd: None, kind: CommandRequest::Run, extra: (0..4).map(|i| format!("path {i}")).collect() };
        request.reason = Some("why".into());
        request.options = [("yes", ApprovalChoice::AllowOnce), ("no", ApprovalChoice::Deny)].map(|(id, kind)| ApprovalOption { id: id.into(), kind, detail: None }).into();
        sized(&mut a, 1280., h);
        a.show(Panel::Approval(id, approval), Rect::new(300., h * 0.55, 100., 28.));
        sized(&mut a, 1280., h);
        let popup = a.popup.as_ref().unwrap();
        assert_eq!(popup.entries.iter().any(|r| matches!(r.action, Action::Answer(..))), visible, "{h}");
        assert!(popup.entries.iter().any(|r| matches!(r.action, Action::Reveal(..))));
        if visible {
            a.popup.as_mut().unwrap().scroll.jump(1000.);
            sized(&mut a, 1280., h);
            assert_eq!(a.popup.as_ref().unwrap().scroll.offset(), 0.);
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
            let save = finish_edit(&a, id, true);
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
    let item = Arc::new(QueueItem { message: "one".into(), draft: Draft { text: "queued".into(), cursor: 6, ..Default::default() }, answers: None });
    a.update(Update::Queue { session: id, state: QueueView { items: vec![item.clone()], ..Default::default() } });
    a.update(Update::QueueEditStarted { session: id, item });
    frame(&mut a, 1280.);
    a.event(Event::Timer, &mut cx);
    assert_eq!(text(&a, id), "abc\nxdef");
    assert_eq!(queue_text(&mut a, id), "queued");
}

#[test]
fn escape_after_an_arrow_releases_the_field_and_never_stops_a_turn() {
    let mut a = scene(1);
    let mut cx = Window::default();
    let id = a.current().unwrap();
    assert!(a.chats[&id].live().is_some());
    a.event(Event::Text("abc\ndef".into()), &mut cx);
    key(&mut a, &mut cx, Key::Up, Mods::NONE);
    a.take_effects();
    key(&mut a, &mut cx, Key::Escape, Mods::NONE);
    assert_eq!(a.field(), None);
    next_turn(&mut a, id, "turn-2");
    frame(&mut a, 1280.);
    a.event(Event::Timer, &mut cx);
    assert!(interrupts(&mut a).is_empty());
    assert_eq!(text(&a, id), "abc\ndef");
}

#[test]
fn enter_during_a_paste_is_refused_and_nothing_is_sent_later() {
    let mut a = scene(0);
    let mut cx = Window::default();
    let id = a.current().unwrap();
    write(&mut a, &mut cx, "see: ");
    key(&mut a, &mut cx, Key::Char('v'), Mods::CTRL);
    key(&mut a, &mut cx, Key::Enter, Mods::NONE);
    assert_eq!(a.notification_host.toast.take().unwrap().0, a.lang().t(L::PastePending));
    assert_eq!(text(&a, id), "see: ");
    pasted(&mut a, &mut cx, Some("link"));
    assert!(sent(&mut a).is_empty());
    assert_eq!(text(&a, id), "see: link");
    key(&mut a, &mut cx, Key::Enter, Mods::NONE);
    assert_eq!(sent(&mut a), [(id, "see: link".into())]);
}

#[test]
fn a_command_waits_until_the_paste_is_finished() {
    let mut a = scene(1);
    let mut cx = Window::default();
    let id = a.current().unwrap();
    a.chats.get_mut(&id).unwrap().meta.provider = ProviderKind::Claude;
    write(&mut a, &mut cx, "/rename");
    key(&mut a, &mut cx, Key::Char('v'), Mods::CTRL);
    a.run(Action::Submit(id, None), Rect::default(), &mut cx);
    assert!(refused(&mut a) && a.suggestions.is_some());
    key(&mut a, &mut cx, Key::Enter, Mods::NONE);
    assert!(refused(&mut a) && a.popup.is_none());
    assert_eq!(text(&a, id), "/rename");
    pasted(&mut a, &mut cx, None);
    key(&mut a, &mut cx, Key::Enter, Mods::NONE);
    assert!(a.popup.as_ref().is_some_and(|p| p.kind == Panel::Rename(id)));
}

#[test]
fn a_typed_stop_works_during_a_paste() {
    for (draft, listed) in [("/stop", false), ("/stop", true), ("/sto", true)] {
        let mut a = scene(1);
        let mut cx = Window::default();
        let id = a.current().unwrap();
        a.chats.get_mut(&id).unwrap().meta.provider = ProviderKind::Claude;
        let (connection, turn) = a.chats[&id].live().unwrap();
        write(&mut a, &mut cx, draft);
        key(&mut a, &mut cx, Key::Char('v'), Mods::CTRL);
        a.take_effects();
        if listed {
            key(&mut a, &mut cx, Key::Down, Mods::NONE);
            assert!(a.suggestions.is_some());
            key(&mut a, &mut cx, Key::Enter, Mods::NONE);
        } else {
            a.suggestions = None;
            a.run(Action::Submit(id, None), Rect::default(), &mut cx);
        }
        assert!(!refused(&mut a));
        assert_eq!(interrupts(&mut a), [CommandEnvelope { session: id, connection, command: AgentCommand::Interrupt { turn } }]);
        pasted(&mut a, &mut cx, Some("next"));
        assert_eq!(text(&a, id), "next");
        assert!(a.take_effects().iter().all(|e| !matches!(e, Effect::Submit(_) | Effect::Enqueue { .. })));
    }
}

#[test]
fn a_failed_paste_is_reported_and_keeps_the_text() {
    for primary in [false, true] {
        let mut a = scene(0);
        let mut cx = Window::default();
        let id = a.current().unwrap();
        write(&mut a, &mut cx, "see");
        frame(&mut a, 1280.);
        if primary {
            let area = button(&a, &Action::Field(Field::Composer(id)));
            press(&mut a, &mut cx, (area.right() - 2., area.y + 5.), MouseButton::Middle, 1);
        } else {
            key(&mut a, &mut cx, Key::Char('v'), Mods::CTRL);
        }
        key(&mut a, &mut cx, Key::Enter, Mods::NONE);
        assert!(refused(&mut a));
        let token = cx.token;
        a.event(Event::Clipboard { token, content: ClipboardContent { failed: true, ..Default::default() } }, &mut cx);
        assert_eq!(a.notification_host.toast.take().unwrap().0, a.lang().t(L::ClipboardRead));
        assert!(sent(&mut a).is_empty());
        assert_eq!(text(&a, id), "see");
        key(&mut a, &mut cx, Key::Enter, Mods::NONE);
        assert_eq!(sent(&mut a), [(id, "see".into())]);
    }
}

#[test]
fn an_empty_paste_keeps_the_selection_and_the_field_usable() {
    for content in [Some(""), None] {
        let mut a = scene(0);
        let mut cx = Window::default();
        let id = a.current().unwrap();
        write(&mut a, &mut cx, "abc");
        key(&mut a, &mut cx, Key::Left, Mods::SHIFT);
        key(&mut a, &mut cx, Key::Char('v'), Mods::CTRL);
        key(&mut a, &mut cx, Key::Enter, Mods::NONE);
        pasted(&mut a, &mut cx, content);
        assert_eq!(text(&a, id), "abc");
        assert_eq!(a.chats[&id].editor.selection(), 2..3);
        assert!(sent(&mut a).is_empty());
        key(&mut a, &mut cx, Key::Enter, Mods::NONE);
        assert_eq!(sent(&mut a), [(id, "abc".into())]);
    }
}

#[test]
fn a_paste_answered_behind_the_gallery_reaches_its_field() {
    let mut a = scene(0);
    let mut cx = Window::default();
    let id = a.current().unwrap();
    key(&mut a, &mut cx, Key::Char('v'), Mods::CTRL);
    a.open_gallery(gallery::entry(0), None);
    assert!(a.gallery.visible());
    pasted(&mut a, &mut cx, Some("p"));
    assert!(a.gallery.visible());
    assert_eq!(text(&a, id), "p");
    a.close_gallery(&mut cx);
    a.focus_field(Field::Composer(id));
    write(&mut a, &mut cx, "x");
    key(&mut a, &mut cx, Key::Enter, Mods::NONE);
    assert_eq!(sent(&mut a), [(id, "px".into())]);
}

#[test]
fn a_paste_answered_behind_a_dialog_reaches_its_field() {
    let mut a = scene(0);
    let mut cx = Window::default();
    let id = a.current().unwrap();
    key(&mut a, &mut cx, Key::Char('v'), Mods::CTRL);
    a.show(Panel::Palette, Rect::default());
    pasted(&mut a, &mut cx, Some("p"));
    assert_eq!(text(&a, id), "p");
    assert!(a.popup.as_ref().unwrap().editor.draft.text.is_empty());
    assert!(a.requests.is_empty());
}

#[test]
fn the_queue_does_not_continue_until_the_paste_arrives() {
    let mut a = scene(1);
    let mut cx = Window::default();
    let id = a.current().unwrap();
    let continued = |a: &mut App| a.take_effects().iter().filter(|e| matches!(e, Effect::Queue { action: QueueAction::Continue, .. })).count();
    a.chats.get_mut(&id).unwrap().outbox.state.items.push(Arc::new(QueueItem { message: "one".into(), draft: Draft::default(), answers: None }));
    key(&mut a, &mut cx, Key::Char('v'), Mods::CTRL);
    a.take_effects();
    a.queue_action(id, "one".into(), QueueAction::Continue);
    assert_eq!(continued(&mut a), 0);
    assert!(a.notification_host.toast.is_some());
    pasted(&mut a, &mut cx, None);
    assert_eq!(continued(&mut a), 0);
    a.queue_action(id, "one".into(), QueueAction::Continue);
    assert_eq!(continued(&mut a), 1);
}

#[test]
fn a_queue_edit_is_not_saved_until_its_paste_arrives() {
    for content in [Some("new "), None] {
        let mut a = scene(1);
        let mut cx = Window::default();
        let id = a.current().unwrap();
        queued(&mut a, id);
        frame(&mut a, 1280.);
        key(&mut a, &mut cx, Key::Home, Mods::NONE);
        key(&mut a, &mut cx, Key::Char('v'), Mods::CTRL);
        key(&mut a, &mut cx, Key::Enter, Mods::NONE);
        assert!(a.notification_host.toast.is_some());
        write(&mut a, &mut cx, "next ");
        let save = finish_edit(&a, id, true);
        a.run(save, Rect::default(), &mut cx);
        assert!(saves(&mut a).is_empty());
        let files = if content.is_none() { vec!["D:/a.txt".into()] } else { vec![] };
        let token = cx.token;
        a.event(Event::Clipboard { token, content: ClipboardContent { text: content.map(Into::into), files, ..Default::default() } }, &mut cx);
        assert!(saves(&mut a).is_empty());
        let expected = format!("next {}queued", content.unwrap_or_default());
        assert_eq!(queue_text(&mut a, id), expected);
        assert_eq!(text(&a, id), "");
        key(&mut a, &mut cx, Key::Enter, Mods::NONE);
        assert_eq!(saves(&mut a), [expected]);
    }
}

#[test]
fn a_side_question_is_not_sent_until_its_paste_arrives() {
    let mut a = scene(1);
    let mut cx = Window::default();
    let id = a.current().unwrap();
    side_ready(&mut a, id);
    assert!(a.open_side(id, ""));
    write(&mut a, &mut cx, "why ");
    a.take_effects();
    key(&mut a, &mut cx, Key::Char('v'), Mods::CTRL);
    key(&mut a, &mut cx, Key::Enter, Mods::NONE);
    assert!(a.notification_host.toast.is_some());
    assert_eq!(side_requests(&mut a), 0);
    pasted(&mut a, &mut cx, Some("this"));
    assert_eq!(side_requests(&mut a), 0);
    assert_eq!(a.sides[&id].editor.draft.text, "why this");
    key(&mut a, &mut cx, Key::Enter, Mods::NONE);
    assert_eq!(side_requests(&mut a), 1);
}

#[test]
fn a_paste_never_reaches_another_side_discussion() {
    let mut a = scene(1);
    let mut cx = Window::default();
    let id = a.current().unwrap();
    side_ready(&mut a, id);
    assert!(a.open_side(id, ""));
    write(&mut a, &mut cx, "main");
    let scope = Scope::Worker("agent".into());
    let chat = a.chats.get_mut(&id).unwrap();
    chat.workers.upsert(worker("agent", "Agent", WorkerKind::Agent, None));
    chat.scope = scope;
    assert!(a.open_side(id, ""));
    key(&mut a, &mut cx, Key::Char('v'), Mods::CTRL);
    key(&mut a, &mut cx, Key::Enter, Mods::NONE);
    a.chats.get_mut(&id).unwrap().scope = Scope::Foreground;
    assert!(a.open_side(id, ""));
    a.take_effects();
    pasted(&mut a, &mut cx, Some("worker"));
    assert_eq!(a.sides[&id].editor.draft.text, "main");
    assert_eq!(side_requests(&mut a), 0);
    key(&mut a, &mut cx, Key::Enter, Mods::NONE);
    assert_eq!(side_requests(&mut a), 1);
}

#[test]
fn enter_after_a_pasted_file_mention_sends_when_no_file_matches() {
    let mut a = scene(0);
    let mut cx = Window::default();
    let id = a.current().unwrap();
    key(&mut a, &mut cx, Key::Char('v'), Mods::CTRL);
    key(&mut a, &mut cx, Key::Enter, Mods::NONE);
    assert!(a.notification_host.toast.is_some());
    pasted(&mut a, &mut cx, Some("ask @alice"));
    let requests: Vec<_> = a.take_effects().into_iter().filter_map(|e| if let Effect::FileSuggestions { request, .. } = e { Some(request) } else { None }).collect();
    a.update(Update::FileSuggestions { request: *requests.last().unwrap(), paths: Some(vec![]), truncated: false });
    a.drain();
    assert!(sent(&mut a).is_empty());
    key(&mut a, &mut cx, Key::Enter, Mods::NONE);
    assert_eq!(sent(&mut a), [(id, "ask @alice".into())]);
}

#[test]
fn a_dialog_is_not_confirmed_until_its_paste_arrives() {
    let mut a = scene(0);
    let mut cx = Window::default();
    let id = a.current().unwrap();
    a.show(Panel::Rename(id), Rect::default());
    let before = a.chats[&id].meta.title.clone();
    write(&mut a, &mut cx, "old");
    frame(&mut a, 1280.);
    key(&mut a, &mut cx, Key::Char('a'), Mods::CTRL);
    key(&mut a, &mut cx, Key::Char('v'), Mods::CTRL);
    key(&mut a, &mut cx, Key::Enter, Mods::NONE);
    assert!(a.popup.is_some() && a.notification_host.toast.is_some());
    assert_eq!(a.chats[&id].meta.title, before);
    pasted(&mut a, &mut cx, Some("name"));
    assert_eq!(a.chats[&id].meta.title, before);
    frame(&mut a, 1280.);
    key(&mut a, &mut cx, Key::Enter, Mods::NONE);
    assert_eq!(a.chats[&id].meta.title, "name");
}

#[test]
fn escape_while_a_paste_is_pending_releases_the_field_and_keeps_the_paste() {
    let mut a = scene(1);
    let mut cx = Window::default();
    let id = a.current().unwrap();
    assert!(a.chats[&id].live().is_some());
    key(&mut a, &mut cx, Key::Char('v'), Mods::CTRL);
    a.take_effects();
    key(&mut a, &mut cx, Key::Escape, Mods::NONE);
    assert!(interrupts(&mut a).is_empty());
    assert_eq!(a.field(), None);
    next_turn(&mut a, id, "turn-2");
    pasted(&mut a, &mut cx, Some("p"));
    assert!(interrupts(&mut a).is_empty());
    assert_eq!(text(&a, id), "p");
}

#[test]
fn a_paste_blocks_only_the_chat_it_goes_into() {
    let mut a = scene(2);
    let mut cx = Window::default();
    frame(&mut a, 1600.);
    let first = a.current().unwrap();
    let second = a.visible_session_ids().find(|&id| id != first).unwrap();
    for id in [first, second] {
        let chat = a.chats.get_mut(&id).unwrap();
        chat.status.turn = None;
        chat.editor.insert("draft", false);
    }
    key(&mut a, &mut cx, Key::Char('v'), Mods::CTRL);
    a.take_effects();
    a.focus_field(Field::Composer(second));
    key(&mut a, &mut cx, Key::Enter, Mods::NONE);
    assert!(!refused(&mut a));
    assert_eq!(sent(&mut a), [(second, "draft".into())]);
    a.focus_field(Field::Composer(first));
    key(&mut a, &mut cx, Key::Enter, Mods::NONE);
    assert!(refused(&mut a));
    assert!(sent(&mut a).is_empty());
    pasted(&mut a, &mut cx, Some(" text"));
    key(&mut a, &mut cx, Key::Enter, Mods::NONE);
    assert_eq!(sent(&mut a), [(first, "draft text".into())]);
}

#[test]
fn a_paste_in_a_chat_and_a_paste_in_a_dialog_do_not_block_each_other() {
    let mut a = scene(0);
    let mut cx = Window::default();
    let id = a.current().unwrap();
    write(&mut a, &mut cx, "draft");
    key(&mut a, &mut cx, Key::Char('v'), Mods::CTRL);
    a.show(Panel::Rename(id), Rect::default());
    write(&mut a, &mut cx, "title");
    frame(&mut a, 1280.);
    key(&mut a, &mut cx, Key::Enter, Mods::NONE);
    assert!(!refused(&mut a));
    assert_eq!(a.chats[&id].meta.title, "title");
    pasted(&mut a, &mut cx, None);
    a.show(Panel::Rename(id), Rect::default());
    key(&mut a, &mut cx, Key::Char('v'), Mods::CTRL);
    a.run(Action::Save, Rect::default(), &mut cx);
    assert!(refused(&mut a));
    a.take_effects();
    a.run(Action::Submit(id, None), Rect::default(), &mut cx);
    assert_eq!(sent(&mut a), [(id, "draft".into())]);
}

#[test]
fn a_paste_never_blocks_permission_answers_or_stop() {
    let mut a = scene(3);
    let mut cx = Window::default();
    let id = a.chats.iter().find(|(_, c)| !c.status.approvals.is_empty()).map(|(id, _)| *id).unwrap();
    let approval = a.chats[&id].status.approvals[0].request.id;
    let (connection, turn) = a.chats[&id].live().unwrap();
    a.focus_field(Field::Composer(id));
    key(&mut a, &mut cx, Key::Char('v'), Mods::CTRL);
    assert_eq!(a.requests.len(), 1);
    a.take_effects();
    a.run(Action::Answer(id, approval, "allow".into()), Rect::default(), &mut cx);
    assert!(!refused(&mut a));
    assert_eq!(answers(&mut a).len(), 1);
    a.run(Action::Stop(id, connection, turn.clone()), Rect::default(), &mut cx);
    assert!(!refused(&mut a));
    assert_eq!(interrupts(&mut a), [CommandEnvelope { session: id, connection, command: AgentCommand::Interrupt { turn } }]);
}

#[test]
fn a_paste_in_the_composer_does_not_block_the_answer_to_a_question() {
    let mut a = scene(1);
    let mut cx = Window::default();
    let id = a.current().unwrap();
    ask(&mut a, id, &["Name"]);
    key(&mut a, &mut cx, Key::Char('v'), Mods::CTRL);
    let field = answer_fields(&a, id)[0];
    press(&mut a, &mut cx, field, MouseButton::Left, 1);
    release(&mut a, &mut cx, field, MouseButton::Left);
    write(&mut a, &mut cx, "Ada");
    frame(&mut a, 1280.);
    a.take_effects();
    key(&mut a, &mut cx, Key::Enter, Mods::NONE);
    assert!(!refused(&mut a));
    assert_eq!(answers(&mut a), [["Ada"]]);
    pasted(&mut a, &mut cx, Some("p"));
    assert_eq!(text(&a, id), "p");
}

#[test]
fn an_answer_waits_for_a_middle_click_paste_into_its_own_field() {
    let mut a = scene(1);
    let mut cx = Window::default();
    let id = a.current().unwrap();
    ask(&mut a, id, &["First", "Second"]);
    let fields = answer_fields(&a, id);
    assert_eq!(fields.len(), 2);
    press(&mut a, &mut cx, fields[0], MouseButton::Middle, 1);
    assert_eq!(a.requests.len(), 1);
    write(&mut a, &mut cx, "one ");
    press(&mut a, &mut cx, fields[1], MouseButton::Left, 1);
    release(&mut a, &mut cx, fields[1], MouseButton::Left);
    write(&mut a, &mut cx, "two");
    frame(&mut a, 1280.);
    a.take_effects();
    key(&mut a, &mut cx, Key::Enter, Mods::NONE);
    assert!(refused(&mut a));
    assert!(answers(&mut a).is_empty());
    a.run(Action::Submit(id, None), Rect::default(), &mut cx);
    assert!(!refused(&mut a));
    pasted(&mut a, &mut cx, Some("picked"));
    assert!(answers(&mut a).is_empty());
    key(&mut a, &mut cx, Key::Enter, Mods::NONE);
    assert_eq!(answers(&mut a), [["one picked", "two"]]);
}

#[test]
fn a_question_can_be_skipped_during_a_paste_into_its_field() {
    let mut a = scene(1);
    let mut cx = Window::default();
    let id = a.current().unwrap();
    ask(&mut a, id, &["Name"]);
    let field = answer_fields(&a, id)[0];
    press(&mut a, &mut cx, field, MouseButton::Middle, 1);
    frame(&mut a, 1280.);
    a.take_effects();
    key(&mut a, &mut cx, Key::Char('d'), Mods { alt: true, ..Mods::NONE });
    assert!(!refused(&mut a));
    assert_eq!(answers(&mut a), [Vec::<String>::new()]);
}

#[test]
fn a_message_waits_for_a_middle_click_paste() {
    for click in [false, true] {
        let mut a = scene(0);
        let mut cx = Window::default();
        let id = a.current().unwrap();
        write(&mut a, &mut cx, "see ");
        frame(&mut a, 1280.);
        let area = button(&a, &Action::Field(Field::Composer(id)));
        press(&mut a, &mut cx, (area.right() - 2., area.y + 5.), MouseButton::Middle, 1);
        assert_eq!(a.requests.len(), 1);
        let send = middle(button(&a, &Action::Submit(id, None)));
        a.take_effects();
        if click {
            press(&mut a, &mut cx, send, MouseButton::Left, 1);
            release(&mut a, &mut cx, send, MouseButton::Left);
        } else {
            key(&mut a, &mut cx, Key::Enter, Mods::NONE);
        }
        assert!(refused(&mut a));
        pasted(&mut a, &mut cx, Some("link"));
        assert!(sent(&mut a).is_empty());
        assert_eq!(text(&a, id), "see link");
        key(&mut a, &mut cx, Key::Enter, Mods::NONE);
        assert_eq!(sent(&mut a), [(id, "see link".into())]);
    }
}

#[test]
fn a_middle_click_paste_arrives_after_the_window_loses_focus() {
    let mut a = scene(0);
    let mut cx = Window::default();
    let id = a.current().unwrap();
    write(&mut a, &mut cx, "see");
    frame(&mut a, 1280.);
    let area = button(&a, &Action::Field(Field::Composer(id)));
    press(&mut a, &mut cx, (area.right() - 2., area.y + 5.), MouseButton::Middle, 1);
    a.event(Event::Focus(false), &mut cx);
    pasted(&mut a, &mut cx, Some(" it"));
    a.event(Event::Focus(true), &mut cx);
    a.take_effects();
    key(&mut a, &mut cx, Key::Enter, Mods::NONE);
    assert_eq!(sent(&mut a), [(id, "see it".into())]);
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Kind {
    Main,
    Queue,
    Side,
    WorkerSide,
    Rename,
    Settings,
    Answer(usize),
}
#[derive(Clone, Copy, Debug, PartialEq)]
enum Way {
    Keys,
    MiddleClick,
    Composition,
}
#[derive(Clone, Copy, Debug, PartialEq)]
enum Before {
    Nothing,
    Tab,
    OtherField,
    OtherScope,
    OtherTab,
    Dialog,
    Closed,
}
#[derive(Clone, Copy, Debug, PartialEq)]
enum Place {
    Editor(EditorId),
    Answer(BlockId, usize),
}

fn places(a: &mut App) -> Vec<(Place, String)> {
    let mut found = vec![];
    let mut editor = |e: &Editor| found.push((Place::Editor(e.id), e.draft.text.clone()));
    for side in a.sides.values().chain(a.parked.values()) {
        editor(&side.editor);
    }
    let mut popups: Vec<_> = a.popup.iter().chain(a.preferences.suspended.as_deref()).collect();
    while let Some(popup) = popups.pop() {
        editor(&popup.editor);
        popups.extend(popup.worker_list.parent.as_deref().into_iter().chain(popup.link_parent.as_deref()));
    }
    if a.popup.as_ref().is_some_and(|p| p.kind == Panel::Settings) {
        a.preferences.covered().for_each(&mut editor);
    }
    for chat in a.chats.values_mut() {
        editor(&chat.editor);
        if let Some(edit) = chat.outbox.edited() {
            editor(edit);
        }
    }
    for stream in a.chats.values().flat_map(|c| c.streams.values()) {
        found.extend(stream.view.typed_answers().map(|((block, index), text)| (Place::Answer(block, index), text.to_owned())));
    }
    found
}

fn prepared(kind: Kind) -> (App, Window, SessionId) {
    let mut a = scene(1);
    let mut cx = Window::default();
    let id = a.current().unwrap();
    side_ready(&mut a, id);
    a.chats.get_mut(&id).unwrap().workers.upsert(worker("agent", "Agent", WorkerKind::Agent, None));
    match kind {
        Kind::Main => {}
        Kind::Queue => {
            queued(&mut a, id);
        }
        Kind::Side => assert!(a.open_side(id, "")),
        Kind::WorkerSide => {
            a.run(Action::Stream(id, Some("agent".into())), Rect::default(), &mut cx);
            assert!(a.open_side(id, ""));
        }
        Kind::Rename => a.show(Panel::Rename(id), Rect::default()),
        Kind::Settings => a.show(Panel::Settings, Rect::default()),
        Kind::Answer(index) => {
            ask(&mut a, id, &["First", "Second"]);
            for field in [1 - index, index] {
                let at = answer_fields(&a, id)[field];
                press(&mut a, &mut cx, at, MouseButton::Left, 1);
                release(&mut a, &mut cx, at, MouseButton::Left);
                write(&mut a, &mut cx, "ab");
                frame(&mut a, 1280.);
            }
            return (a, cx, id);
        }
    }
    write(&mut a, &mut cx, "ab");
    for _ in 0..3 {
        frame(&mut a, 1280.);
    }
    (a, cx, id)
}

fn request(a: &mut App, cx: &mut Window, id: SessionId, kind: Kind, way: Way) -> Place {
    match (way, kind) {
        (Way::Keys, _) => key(a, cx, Key::Char('v'), Mods::CTRL),
        (Way::Composition, _) => compose(a, cx, "ni"),
        (Way::MiddleClick, Kind::Answer(index)) => {
            let at = answer_fields(a, id)[index];
            press(a, cx, at, MouseButton::Middle, 1);
        }
        (Way::MiddleClick, _) => {
            let at = middle(button(a, &Action::Field(a.field().unwrap())));
            press(a, cx, at, MouseButton::Middle, 1);
        }
    }
    if let Kind::Answer(index) = kind {
        let block = a.chats[&id].status.approvals.last().unwrap().block;
        return Place::Answer(block, index);
    }
    let editor = match kind {
        Kind::Main => &a.chats[&id].editor,
        Kind::Queue => a.chats[&id].outbox.edited().unwrap(),
        Kind::Side | Kind::WorkerSide => &a.sides[&id].editor,
        _ => &a.popup.as_ref().unwrap().editor,
    };
    Place::Editor(editor.id)
}

fn interrupted(a: &mut App, cx: &mut Window, id: SessionId, kind: Kind, before: Before) {
    match before {
        Before::Nothing => {}
        Before::Tab => key(a, cx, Key::Tab, Mods::NONE),
        Before::OtherField => match kind {
            Kind::Main => assert!(a.open_side(id, "")),
            Kind::Queue | Kind::Side => a.focus_field(Field::Composer(id)),
            Kind::Answer(index) => {
                let at = answer_fields(a, id)[1 - index];
                press(a, cx, at, MouseButton::Left, 1);
                release(a, cx, at, MouseButton::Left);
            }
            Kind::Settings => a.run(Action::Open(Panel::Accounts(None)), Rect::default(), cx),
            Kind::WorkerSide | Kind::Rename => {}
        },
        Before::OtherScope => {
            let worker = (kind != Kind::WorkerSide).then(|| "agent".into());
            a.run(Action::Stream(id, worker), Rect::default(), cx);
            assert!(a.open_side(id, ""));
        }
        Before::OtherTab => a.run(Action::New(a.layout.focused()), Rect::default(), cx),
        Before::Dialog => a.show(Panel::Palette, Rect::default()),
        Before::Closed => match kind {
            Kind::Main => a.run(Action::Close(a.active().unwrap()), Rect::default(), cx),
            Kind::Queue => {
                let cancel = finish_edit(a, id, false);
                a.run(cancel, Rect::default(), cx);
                a.chats.get_mut(&id).unwrap().outbox.finish(&"one".into(), true);
            }
            Kind::Side | Kind::WorkerSide => a.run(Action::Side(id, side::Op::Clear), Rect::default(), cx),
            Kind::Rename | Kind::Settings => a.popup = None,
            Kind::Answer(_) => key(a, cx, Key::Char('d'), Mods { alt: true, ..Mods::NONE }),
        },
    }
    a.event(Event::Timer, cx);
}

fn try_to_send(a: &mut App, cx: &mut Window, id: SessionId, kind: Kind) -> Vec<Effect> {
    a.take_effects();
    match kind {
        Kind::Main | Kind::Queue | Kind::Side | Kind::WorkerSide => {
            for action in [Action::Submit(id, None), finish_edit(a, id, true), Action::Side(id, side::Op::Send)] {
                a.run(action, Rect::default(), cx);
            }
        }
        Kind::Rename | Kind::Settings => a.run(Action::Save, Rect::default(), cx),
        Kind::Answer(_) => {
            frame(a, 1280.);
            key(a, cx, Key::Enter, Mods::NONE);
            key(a, cx, Key::Char('a'), Mods { alt: true, ..Mods::NONE });
        }
    }
    let leaves = |e: &Effect| match e {
        Effect::Submit(_) | Effect::Enqueue { .. } | Effect::SideAsk { .. } | Effect::EditSession { .. } => true,
        Effect::Queue { action, .. } => matches!(action, QueueAction::Finish(Some(_))),
        Effect::Agent(c) => matches!(c.command, AgentCommand::ResolveApproval { .. }),
        _ => false,
    };
    a.take_effects().into_iter().filter(leaves).collect()
}

fn gone(kind: Kind, before: Before) -> bool {
    match kind {
        Kind::Main => false,
        Kind::Queue | Kind::Side | Kind::WorkerSide => before == Before::Closed,
        Kind::Rename | Kind::Settings => !matches!(before, Before::Nothing | Before::Tab | Before::OtherField),
        Kind::Answer(_) => matches!(before, Before::Closed | Before::OtherTab),
    }
}

#[test]
fn late_text_lands_only_in_the_editor_it_was_requested_for() {
    let mut failures = vec![];
    for kind in [Kind::Main, Kind::Queue, Kind::Side, Kind::WorkerSide, Kind::Rename, Kind::Settings, Kind::Answer(0), Kind::Answer(1)] {
        for way in [Way::Keys, Way::MiddleClick, Way::Composition] {
            let all = [Before::Nothing, Before::Tab, Before::OtherField, Before::OtherScope, Before::OtherTab, Before::Dialog, Before::Closed];
            for (before, sending) in all.into_iter().flat_map(|before| [(before, false), (before, true)]) {
                let (mut a, mut cx, id) = prepared(kind);
                let own = request(&mut a, &mut cx, id, kind, way);
                if way != Way::Composition {
                    assert_eq!(a.requests.len(), 1, "{kind:?} {way:?}");
                }
                interrupted(&mut a, &mut cx, id, kind, before);
                let mut problems = vec![];
                let covered = matches!(kind, Kind::Answer(_)) && before == Before::Dialog;
                if sending && (way != Way::Composition || before == Before::Nothing) && !gone(kind, before) && !covered {
                    let left = try_to_send(&mut a, &mut cx, id, kind);
                    if !left.is_empty() {
                        problems.push(format!("sent without the text: {left:?}"));
                    }
                }
                let old = places(&mut a);
                if old.iter().any(|(place, _)| *place == own) == gone(kind, before) && !matches!(kind, Kind::Answer(_)) {
                    problems.push("unexpected editor state".into());
                }
                a.notification_host.toast = None;
                match way {
                    Way::Composition => commit(&mut a, &mut cx, "late"),
                    _ => pasted(&mut a, &mut cx, Some("late")),
                }
                let new = places(&mut a);
                let changed: Vec<_> = new.iter().filter(|v| !old.contains(v)).collect();
                let lost = a.notification_host.toast.take().is_some_and(|t| t.0 == a.lang().t(L::PasteLost));
                if gone(kind, before) {
                    if !changed.is_empty() || lost != (way != Way::Composition) {
                        problems.push(format!("closed editor: {changed:?}, notice {lost}"));
                    }
                } else if lost || changed.len() != 1 || changed[0].0 != own || !changed[0].1.contains("late") {
                    problems.push(format!("open editor {own:?}: {changed:?}, notice {lost}"));
                }
                if !a.requests.is_empty() {
                    problems.push("request left".into());
                }
                failures.extend(problems.into_iter().map(|p| format!("{kind:?} {way:?} {before:?} {sending}: {p}")));
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn two_middle_click_pastes_reach_their_own_answers() {
    for reversed in [false, true] {
        let mut a = scene(1);
        let mut cx = Window::default();
        let id = a.current().unwrap();
        ask(&mut a, id, &["First", "Second"]);
        let fields = answer_fields(&a, id);
        let mut tokens = vec![];
        for (at, typed) in fields.into_iter().zip(["1 ", "2 "]) {
            press(&mut a, &mut cx, at, MouseButton::Middle, 1);
            tokens.push((cx.token, if typed == "1 " { "one" } else { "two" }));
            write(&mut a, &mut cx, typed);
        }
        if reversed {
            tokens.reverse();
        }
        frame(&mut a, 1280.);
        a.take_effects();
        for (token, text) in tokens {
            key(&mut a, &mut cx, Key::Enter, Mods::NONE);
            assert!(refused(&mut a));
            assert!(answers(&mut a).is_empty());
            a.event(Event::Clipboard { token, content: ClipboardContent { text: Some(text.into()), ..Default::default() } }, &mut cx);
        }
        key(&mut a, &mut cx, Key::Enter, Mods::NONE);
        assert_eq!(answers(&mut a), [["1 one", "2 two"]]);
    }
}

#[test]
fn a_middle_click_paste_reaches_the_queue_edit_after_tab_moves_to_save() {
    let mut a = scene(1);
    let mut cx = Window::default();
    let id = a.current().unwrap();
    queued(&mut a, id);
    frame(&mut a, 1280.);
    let at = middle(button(&a, &Action::Field(a.field().unwrap())));
    press(&mut a, &mut cx, at, MouseButton::Middle, 1);
    while a.focused != Some(finish_edit(&a, id, true)) {
        key(&mut a, &mut cx, Key::Tab, Mods::NONE);
    }
    a.take_effects();
    key(&mut a, &mut cx, Key::Enter, Mods::NONE);
    assert!(refused(&mut a));
    assert!(saves(&mut a).is_empty());
    pasted(&mut a, &mut cx, Some("picked"));
    assert_eq!(a.focused, Some(finish_edit(&a, id, true)));
    key(&mut a, &mut cx, Key::Enter, Mods::NONE);
    let saved = saves(&mut a);
    assert!(saved.len() == 1 && saved[0].contains("picked"), "{saved:?}");
    assert_eq!(text(&a, id), "");
}

#[test]
fn a_typed_stop_works_while_attachments_are_prepared_or_ready() {
    for (ready, listed) in [(false, false), (false, true), (true, false), (true, true)] {
        let mut a = scene(1);
        let mut cx = Window::default();
        let id = a.current().unwrap();
        a.chats.get_mut(&id).unwrap().meta.provider = ProviderKind::Claude;
        let (connection, turn) = a.chats[&id].live().unwrap();
        key(&mut a, &mut cx, Key::Char('v'), Mods::CTRL);
        let token = cx.token;
        a.event(Event::Clipboard { token, content: ClipboardContent { png: Some(vec![1]), ..Default::default() } }, &mut cx);
        assert_eq!(a.chats[&id].attaching, 1);
        if ready {
            let target = a.chats[&id].meta.root.target.clone();
            let file = Attachment { media_type: "image/png".into(), source: TargetPath { target, path: "D:/a.png".into() }, image: true };
            a.update(Update::Attached { session: id, attachments: vec![file] });
            a.drain();
        }
        write(&mut a, &mut cx, "/stop");
        a.take_effects();
        if listed {
            assert!(a.suggestions.is_some());
            key(&mut a, &mut cx, Key::Enter, Mods::NONE);
        } else {
            a.suggestions = None;
            a.run(Action::Submit(id, None), Rect::default(), &mut cx);
        }
        assert_eq!(interrupts(&mut a), [CommandEnvelope { session: id, connection, command: AgentCommand::Interrupt { turn } }]);
        assert_eq!(a.chats[&id].editor.draft.attachments.len(), usize::from(ready));
    }
}

#[test]
fn an_unfinished_composition_blocks_sending_from_its_own_editor() {
    let mut a = scene(0);
    let mut cx = Window::default();
    let id = a.current().unwrap();
    write(&mut a, &mut cx, "see ");
    frame(&mut a, 1280.);
    compose(&mut a, &mut cx, "ni");
    let send = middle(button(&a, &Action::Submit(id, None)));
    press(&mut a, &mut cx, send, MouseButton::Left, 1);
    release(&mut a, &mut cx, send, MouseButton::Left);
    assert_eq!(a.notification_host.toast.take().unwrap().0, a.lang().t(L::Composing));
    assert!(sent(&mut a).is_empty());
    assert_eq!(cx.compositions_cancelled, 0);
    commit(&mut a, &mut cx, "你");
    key(&mut a, &mut cx, Key::Enter, Mods::NONE);
    assert_eq!(sent(&mut a), [(id, "see 你".into())]);
}

#[test]
fn clicking_reply_during_a_composition_keeps_the_answer_open() {
    let mut a = scene(1);
    let mut cx = Window::default();
    let id = a.current().unwrap();
    ask(&mut a, id, &["Name"]);
    let field = answer_fields(&a, id)[0];
    press(&mut a, &mut cx, field, MouseButton::Left, 1);
    release(&mut a, &mut cx, field, MouseButton::Left);
    write(&mut a, &mut cx, "Ada ");
    frame(&mut a, 1280.);
    let mut nodes = vec![];
    a.chats[&id].current().unwrap().view.accessibility(33, &mut nodes);
    let reply = nodes.iter().find(|n| n.name == "Ответить").map(|n| middle(n.bounds)).unwrap();
    a.take_effects();
    compose(&mut a, &mut cx, "ni");
    press(&mut a, &mut cx, reply, MouseButton::Left, 1);
    release(&mut a, &mut cx, reply, MouseButton::Left);
    assert_eq!(a.notification_host.toast.take().unwrap().0, a.lang().t(L::Composing));
    assert!(answers(&mut a).is_empty());
    assert_eq!(cx.compositions_cancelled, 0);
    commit(&mut a, &mut cx, "你");
    press(&mut a, &mut cx, reply, MouseButton::Left, 1);
    release(&mut a, &mut cx, reply, MouseButton::Left);
    assert_eq!(answers(&mut a), [["Ada 你"]]);
}

#[test]
fn a_pasted_image_reaches_its_chat_while_a_worker_is_shown() {
    let mut a = scene(1);
    let mut cx = Window::default();
    let id = a.current().unwrap();
    side_ready(&mut a, id);
    a.chats.get_mut(&id).unwrap().workers.upsert(worker("agent", "Agent", WorkerKind::Agent, None));
    key(&mut a, &mut cx, Key::Char('v'), Mods::CTRL);
    a.run(Action::Stream(id, Some("agent".into())), Rect::default(), &mut cx);
    a.take_effects();
    let token = cx.token;
    a.event(Event::Clipboard { token, content: ClipboardContent { png: Some(vec![1]), ..Default::default() } }, &mut cx);
    assert_eq!(a.chats[&id].attaching, 1);
    assert!(a.take_effects().iter().any(|e| matches!(e, Effect::StorePastedImage { session, .. } if *session == id)));
}

#[test]
fn a_paste_follows_the_draft_when_a_provider_change_opens_a_new_chat() {
    let mut a = scene(0);
    let mut cx = Window::default();
    let old = a.current().unwrap();
    write(&mut a, &mut cx, "draft ");
    a.chats.get_mut(&old).unwrap().meta.provider = ProviderKind::Claude;
    a.persist(old);
    assert!(a.chats[&old].persisted && !a.chats[&old].started);
    key(&mut a, &mut cx, Key::Char('v'), Mods::CTRL);
    a.choose(old, Choice::Model(ProviderKind::Codex, None));
    let new = a.current().unwrap();
    assert_ne!(new, old);
    key(&mut a, &mut cx, Key::Enter, Mods::NONE);
    assert!(refused(&mut a));
    pasted(&mut a, &mut cx, Some("link"));
    assert_eq!((text(&a, old), text(&a, new)), ("", "draft link"));
}

#[test]
fn a_composition_without_an_end_event_never_blocks_sending_for_good() {
    for queue in [false, true] {
        for visible in [false, true] {
            for escape in [false, true] {
                let mut a = scene(0);
                let mut cx = Window::default();
                let id = a.current().unwrap();
                if queue {
                    queued(&mut a, id);
                } else {
                    write(&mut a, &mut cx, "queued");
                }
                a.take_effects();
                let case = (queue, visible, escape);
                a.event(Event::CompositionStart, &mut cx);
                if visible {
                    a.event(Event::Preedit(Preedit { text: "ni".into(), cursor: None }), &mut cx);
                }
                if escape && (visible || !queue) {
                    key(&mut a, &mut cx, Key::Escape, Mods::NONE);
                    assert!(interrupts(&mut a).is_empty(), "{case:?}");
                } else {
                    a.event(Event::Text("!".into()), &mut cx);
                }
                assert!(a.composing.is_none(), "{case:?}");
                assert_eq!(cx.compositions_cancelled, 1, "{case:?}");
                let expected = if escape && (visible || !queue) { "queued" } else { "queued!" };
                if escape && !visible && !queue {
                    assert_eq!(a.field(), None);
                    a.focus_field(Field::Composer(id));
                }
                key(&mut a, &mut cx, Key::Enter, Mods::NONE);
                if queue {
                    assert_eq!(saves(&mut a), [expected], "{case:?}");
                } else {
                    assert_eq!(sent(&mut a), [(id, expected.into())], "{case:?}");
                }
                assert!(a.notification_host.toast.is_none(), "{case:?}");
            }
        }
    }
}
