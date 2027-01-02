#![allow(clippy::unwrap_used)]
use super::*;
use syntra_core::session::PendingApproval;
use syntra_gfx::shell::Placement;
use syntra_gfx::testing::TestText;
use std::path::Path;

#[derive(Default)]
struct Counter {
    requests: usize,
    redraws: usize,
}

impl WindowCx for Counter {
    fn attention(&mut self) {
        self.requests += 1;
    }
    fn request_frame(&mut self) {
        self.redraws += 1;
    }
    fn set_cursor(&mut self, _: CursorIcon) {}
    fn capture_pointer(&mut self, _: bool) {}
    fn set_title(&mut self, _: &str) {}
    fn hide(&mut self) {}
    fn minimize(&mut self) {}
    fn toggle_maximize(&mut self) {}
    fn placement(&self) -> Option<Placement> {
        None
    }
    fn drag_threshold(&self) -> f32 {
        4.
    }
    fn request_clipboard(&mut self, _: u64) {}
    fn set_clipboard_text(&mut self, _: &str) -> bool {
        false
    }
    fn set_clipboard_png(&mut self, _: &[u8]) -> bool {
        false
    }
    fn open_url(&mut self, _: &str) -> bool {
        false
    }
    fn open_path(&mut self, _: &Path) -> bool {
        false
    }
    fn reveal_path(&mut self, _: &Path) -> bool {
        false
    }
    fn pick_files(&mut self, _: u64, _: &str, _: bool) {}
    fn pick_save(&mut self, _: u64, _: &str, _: &str) {}
    fn announce(&mut self, _: &str, _: bool) {}
    fn quit(&mut self) {}
}

fn outcome(app: &mut App, session: SessionId, finished_turns: u32, result: TurnOutcome) {
    let status = SessionStatus { finished_turns, last_outcome: Some(result), ..Default::default() };
    let from = app.chats[&session].revision;
    app.update(Update::Session(Batch { session, from, through: from + 1, changes: Arc::new(vec![Change::Status(Box::new(status))]) }));
}

#[test]
fn new_questions_take_priority_and_withdrawal_preserves_the_unseen_result() {
    let question = |serial: u32| PendingApproval {
        request: ApprovalRequest {
            id: ApprovalId { connection: ConnectionId(5), serial },
            operation: None,
            blocking: true,
            subject: ApprovalSubject::Command { command: "cargo test".into(), cwd: None, kind: CommandRequest::Run, extra: vec![] },
            reason: None,
            options: vec![],
        },
        block: BlockId(serial),
        worker: None,
        answered: false,
        failures: 0,
    };
    let before = SessionStatus { approvals: vec![question(1)], ..Default::default() };
    let mut notice = Notice::default();
    let prefs = Notifications::default();
    assert!(notice.status(&SessionStatus::default(), &before, prefs));
    assert_eq!(notice.mark(), Some(Mark::Answer));
    let mut notice = Notice::default();
    assert!(!notice.status(&before, &before, prefs));
    assert_eq!(notice.mark(), None);
    let after = SessionStatus { approvals: vec![question(1), question(2)], finished_turns: 1, last_outcome: Some(TurnOutcome::Completed), ..Default::default() };
    assert!(notice.status(&before, &after, prefs));
    assert_eq!(notice.answer, Some(BlockId(2)));
    let withdrawn = SessionStatus { approvals: vec![question(1)], ..after.clone() };
    assert!(!notice.status(&after, &withdrawn, prefs));
    assert_eq!(notice.mark(), Some(Mark::Finished));
    let mut muted = Notice::default();
    assert!(!muted.status(&SessionStatus::default(), &after, Notifications { approvals: false, replies: false, ..prefs }));
    assert_eq!(muted.mark(), Some(Mark::Answer));
    assert!(Notice::default().status(&SessionStatus::default(), &after, Notifications { approvals: false, ..prefs }));
}

#[test]
fn muting_a_result_keeps_its_indicator_and_other_window_events() {
    let mut app = App::new(false);
    let mut window = Counter::default();
    let id = app.current().unwrap();
    app.settings.notifications.replies = false;
    app.event(Event::Focus(false), &mut window);
    outcome(&mut app, id, 1, TurnOutcome::Completed);
    app.drain_background();
    app.flush_window(&mut window);
    assert_eq!(window.requests, 0);
    assert_eq!(app.chats[&id].notice.mark(), Some(Mark::Finished));
    outcome(&mut app, id, 2, TurnOutcome::Failed { message: "failed".into() });
    app.drain_background();
    app.flush_window(&mut window);
    assert_eq!(window.requests, 1);
}

#[test]
fn minimized_requests_once_without_a_frame_and_marks_do_not_schedule_work() {
    let mut app = App::new(false);
    let mut window = Counter::default();
    let mut gfx = Gfx::new(TestText, 1024);
    let info = FrameInfo { width: 1280., height: 720., scale: 1., now: Instant::now(), maximized: false, focused: true };
    let id = app.current().unwrap();
    app.event(Event::Focus(false), &mut window);
    app.event(Event::Visible(false), &mut window);
    let redraws = window.redraws;
    for turn in 1..=3 {
        outcome(&mut app, id, turn, TurnOutcome::Completed);
        assert!(!app.drain_background());
        app.flush_window(&mut window);
        assert_eq!(window.requests, 1);
        assert_eq!(window.redraws, redraws);
    }
    app.event(Event::Visible(true), &mut window);
    for _ in 0..3 {
        assert!(app.frame(&mut gfx, info).next.is_none());
        assert_eq!(app.next_attention(), Some((id, None)));
    }
    app.event(Event::Focus(true), &mut window);
    assert!(app.next_attention().is_some());
    app.frame(&mut gfx, info);
    assert!(app.next_attention().is_none());
    app.event(Event::Focus(false), &mut window);
    outcome(&mut app, id, 3, TurnOutcome::Completed);
    app.drain_background();
    app.flush_window(&mut window);
    assert_eq!(window.requests, 1);
    assert!(app.next_attention().is_none());
    outcome(&mut app, id, 4, TurnOutcome::Failed { message: "failed".into() });
    app.drain_background();
    app.flush_window(&mut window);
    assert_eq!(window.requests, 2);
    app.event(Event::Focus(true), &mut window);
    app.frame(&mut gfx, info);
    app.settings.window_attention = false;
    app.event(Event::Focus(false), &mut window);
    outcome(&mut app, id, 5, TurnOutcome::Completed);
    app.drain_background();
    app.flush_window(&mut window);
    assert_eq!(window.requests, 2);
    assert_eq!(app.chats[&id].notice.mark(), Some(Mark::Finished));
}

#[test]
fn closed_background_chat_is_reachable_without_flashing_the_focused_window() {
    let mut app = App::new(false);
    let mut window = Counter::default();
    let mut gfx = Gfx::new(TestText, 1024);
    let info = FrameInfo { width: 1280., height: 720., scale: 1., now: Instant::now(), maximized: false, focused: true };
    let id = app.current().unwrap();
    app.chats.get_mut(&id).unwrap().meta.root.path = "project".into();
    assert!(app.persist(id));
    app.event(Event::Focus(true), &mut window);
    app.run(Action::Close(app.active().unwrap()), Rect::default(), &mut window);
    outcome(&mut app, id, 1, TurnOutcome::Completed);
    assert!(app.frame(&mut gfx, info).next.is_none());
    app.flush_window(&mut window);
    assert_eq!(window.requests, 0);
    assert_eq!(app.next_attention(), Some((id, None)));
    assert_eq!(app.navigation.working, vec![id]);
    assert!(app.navigation.counts.is_empty());
    assert!(app.surface.actions.iter().any(|(_, action, _)| *action == Action::Working(id)));
    app.event(Event::Key { key: Key::F(8), mods: Mods::NONE, pressed: true, repeat: false }, &mut window);
    assert_eq!(app.current(), Some(id));
    assert_eq!(app.chats[&id].notice.mark(), Some(Mark::Finished));
    app.frame(&mut gfx, info);
    assert!(app.next_attention().is_none());
    assert!(app.navigation.working.is_empty());
    assert!(app.navigation.counts.is_empty());
    assert!(app.chats[&id].notice.mark().is_none());
}

#[test]
fn a_connection_lost_together_with_a_replayed_result_is_reported_once() {
    for errors in [true, false] {
        let mut app = crate::app::tests::scene(0);
        app.settings.notifications.errors = errors;
        let session = app.chats.values().find(|c| Some(c.meta.id) != app.current()).unwrap().meta.id;
        let finished = SessionStatus { finished_turns: 1, last_finished_turn: Some("first".into()), last_outcome: Some(TurnOutcome::Completed), ..Default::default() };
        let send = |app: &mut App, status: SessionStatus| {
            let from = app.chats[&session].revision;
            app.update(Update::Session(Batch { session, from, through: from + 1, changes: Arc::new(vec![Change::Status(Box::new(status))]) }));
            app.drain();
        };
        send(&mut app, finished.clone());
        app.chats.get_mut(&session).unwrap().dismiss_work(true);
        let chat = &app.chats[&session];
        let mut view = chat.saved.clone();
        (view.work_result, view.completed_turn, view.unread_result) = (chat.work_result, chat.completed_turn.clone(), chat.notice.unread());
        assert_eq!((view.work_result, view.unread_result), (Some(WorkResult::Dismissed), None));
        let stored = StoredSession { meta: chat.meta.clone(), revision: chat.revision, blocks: chat.blocks, workers: Default::default(), draft: Default::default(), view };
        app.chats.insert(session, Chat::stored(stored));
        app.event(Event::Focus(false), &mut Counter::default());
        app.attention.pending = false;
        assert!(app.chats[&session].replays_completion(&finished));
        let lost = SessionStatus { link: Link::Lost { reason: DisconnectReason::ProcessExited, detail: "exit".into(), resumable: true }, failure: Some(syntra_core::failure::FailureKind::Other), ..finished };
        send(&mut app, lost.clone());
        let chat = &app.chats[&session];
        assert_eq!(chat.notice.mark(), Some(Mark::Failed));
        assert_eq!(chat.work_result, Some(WorkResult::Failed));
        assert_eq!(app.attention.pending, errors);
        app.attention.pending = false;
        send(&mut app, lost);
        assert!(!app.attention.pending);
    }
}
