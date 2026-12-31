#![allow(clippy::unwrap_used)]

use syntra_store::*;
use syntra_core::{ids::*, target::*, session::*, event::*, transcript::*, command::Attachment};
use std::{
    path::PathBuf,
    fs,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
};

const S: SessionId = SessionId(3);
const MAIN: Scope = Scope::Foreground;
const C: ConnectionId = ConnectionId(400);
static ID: AtomicUsize = AtomicUsize::new(0);

struct Temp(PathBuf);
impl Temp {
    fn new() -> Self {
        let dir = std::env::temp_dir().join(format!("syntra-store-{}-{}-{}", std::process::id(), ID.fetch_add(1, Ordering::Relaxed), SessionId::fresh().0));
        fs::create_dir(&dir).unwrap();
        Self(dir)
    }
    fn path(&self) -> PathBuf {
        self.0.join("db")
    }
    fn open(&self) -> Store {
        Store::open(self.path()).unwrap()
    }
    fn setup(&self) -> Store {
        let db = self.open();
        run(db.create_project(project()));
        run(db.create_session(meta()));
        db
    }
}
impl Drop for Temp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
fn run<T>(ticket: Result<Ticket<T>>) -> T {
    ticket.unwrap().wait().unwrap()
}
fn root() -> TargetPath {
    TargetPath { target: Target::Local, path: "dir".into() }
}
fn project() -> Project {
    Project { id: ProjectId(1), name: "Syntra".into(), workspaces: vec![Workspace { id: WorkspaceId(2), root: root() }], collapsed: false, archived: false, order: 1, icon_revision: 0, has_icon: false }
}
fn meta() -> SessionMeta {
    SessionMeta {
        history: Default::default(),
        id: S,
        project: ProjectId(1),
        workspace: WorkspaceId(2),
        root: root(),
        facts: None,
        provider: ProviderKind::Claude,
        external_id: None,
        title: "Русский title".into(),
        titled_by_user: false,
        settings: Default::default(),
        pinned: false,
        archived: false,
        created_ms: 1,
        active_ms: 1,
    }
}
fn state() -> SessionState {
    let mut s = SessionState::new(S, Resume::default());
    s.connecting(C);
    s
}
fn event(s: &mut SessionState, scope: Scope, event: AgentEvent) {
    assert!(s.apply(SessionEvent { session: S, connection: C, scope, at_ms: 20, event }))
}

fn item(name: &str) -> Arc<QueueItem> {
    Arc::new(QueueItem { answers: None, message: name.into(), draft: Draft { revision: 7, text: "@src/main.rs 🦀".into(), cursor: 4, attachments: vec![Attachment { source: root(), media_type: "text/plain".into(), image: false }], ..Default::default() } })
}

fn edit(db: &Store, edit: QueueEdit) -> Result<()> {
    db.edit_session(S, SessionEdit::Queue(edit))?.wait()
}

fn submit(s: &mut SessionState, i: &QueueItem) -> Batch {
    s.queue_message(10, i.message.clone(), i.draft.text.as_str().into(), i.draft.attachments.clone(), false);
    s.take_batch().unwrap()
}

#[test]
fn queue_editor_restarts_without_touching_composer_and_steering_is_atomic() {
    let tmp = Temp::new();
    let db = tmp.setup();
    let [a, b, c] = ["a", "b", "c"].map(item);
    for i in [&a, &b, &c] {
        edit(&db, QueueEdit::Add(i.clone())).unwrap();
    }
    let composer = Draft { revision: 12, text: "keep this".into(), cursor: 2, attachments: b.draft.attachments.clone(), ..Default::default() };
    run(db.save_draft(S, composer.clone()));
    edit(&db, QueueEdit::Reorder { message: a.message.clone(), target: c.message.clone() }).unwrap();
    edit(&db, QueueEdit::Remove(c.message.clone())).unwrap();
    edit(&db, QueueEdit::Restore { item: c.clone(), index: 1 }).unwrap();
    let staged = syntra_core::records::QueueDraft { message: c.message.clone(), text: "проверка".into(), cursor: 2 };
    edit(&db, QueueEdit::Draft(staged.clone())).unwrap();
    drop(db);
    let db = tmp.open();
    let mut loaded = run(db.load(S)).draft;
    assert_eq!(loaded.queued_edit.take(), Some(staged.clone()));
    assert_eq!(std::mem::take(&mut loaded.queued), [b.clone(), c.clone(), a.clone()]);
    assert_eq!(loaded, composer);
    let mut session = state();
    session.queue_message(10, c.message.clone(), c.draft.text.as_str().into(), c.draft.attachments.clone(), true);
    assert!(matches!(db.submit(session.take_batch().unwrap(), 0).unwrap().wait(), Err(Error::InvalidPatch)));
    let finish = |text: Arc<str>| QueueEdit::Finish { message: c.message.clone(), replacement: Some((text, 2)) };
    assert!(matches!(edit(&db, finish("z".repeat(MAX_QUEUE_TEXT).into())), Err(Error::TooLarge)));
    assert_eq!(run(db.load(S)).draft.queued_edit, Some(staged.clone()));
    edit(&db, finish(staged.text.clone())).unwrap();
    let after = run(db.load(S)).draft;
    assert_eq!(after.queued[1].draft.text, "проверка");
    assert_eq!(after.queued[1].draft.attachments, c.draft.attachments);
    assert!(after.queued_edit.is_none());
    let mut session = state();
    session.queue_message(10, c.message.clone(), staged.text, c.draft.attachments.clone(), true);
    run(db.submit(session.take_batch().unwrap(), 0));
    drop(db);
    let db = tmp.open();
    let mut loaded = run(db.load(S)).draft;
    assert_eq!(std::mem::take(&mut loaded.queued), [b, a]);
    assert_eq!(loaded, composer);
    assert!(matches!(edit(&db, QueueEdit::Restore { item: c, index: 1 }), Err(Error::DuplicateMessage)));
}

#[test]
fn migrate_three_order_take_preserve_newer_draft_and_trash() {
    let tmp = Temp::new();
    let db = tmp.setup();
    let one = item("one");
    let two = item("two");
    run(db.save_draft(S, one.draft.clone()));
    drop(db);
    let sql = rusqlite::Connection::open(tmp.path()).unwrap();
    sql.execute_batch("DROP TABLE finished_turns; DROP TABLE approval_receipts; DROP TABLE message_queue; UPDATE schema_version SET version=3").unwrap();
    drop(sql);
    let db = tmp.open();
    assert_eq!(run(db.load(S)).draft, one.draft);
    edit(&db, QueueEdit::Add(one.clone())).unwrap();
    edit(&db, QueueEdit::Add(two.clone())).unwrap();
    edit(&db, QueueEdit::Move { message: two.message.clone(), up: true }).unwrap();
    drop(db);
    let db = tmp.open();
    let d = run(db.load(S)).draft;
    assert!(d.text.is_empty() && d.attachments.is_empty());
    assert_eq!(d.queued, [two.clone(), one.clone()]);
    assert!(matches!(db.submit(submit(&mut state(), &one), 7).unwrap().wait(), Err(Error::InvalidPatch)));
    assert_eq!(run(db.load(S)).blocks, 0);
    edit(&db, QueueEdit::Take { message: two.message.clone(), revision: 8 }).unwrap();
    let mut expected = two.draft.clone();
    expected.revision = 8;
    expected.queued.push(one.clone());
    assert_eq!(run(db.load(S)).draft, expected);
    let mut s = state();
    run(db.submit(submit(&mut s, &one), 8));
    expected.queued.clear();
    assert_eq!(run(db.load(S)).draft, expected);
    assert!(matches!(db.submit(submit(&mut state(), &one), 8).unwrap().wait(), Err(Error::DuplicateMessage)));
    assert!(matches!(edit(&db, QueueEdit::Add(one)), Err(Error::DuplicateMessage)));
    edit(&db, QueueEdit::Add(two)).unwrap();
    run(db.delete_session(S, 100));
    assert!(matches!(db.load(S).unwrap().wait(), Err(Error::Trashed)));
    assert!(matches!(edit(&db, QueueEdit::Add(item("later"))), Err(Error::Trashed)));
    let sql = rusqlite::Connection::open(tmp.path()).unwrap();
    assert_eq!(sql.query_row("SELECT count(*) FROM message_queue", [], |r| r.get::<_, i64>(0)).unwrap(), 0);
}

#[test]
fn bounds_leave_refused_draft_intact() {
    let tmp = Temp::new();
    let db = tmp.setup();
    for n in 0..MAX_QUEUE_ITEMS {
        edit(&db, QueueEdit::Add(item(&n.to_string()))).unwrap();
    }
    let d = Draft { revision: 8, text: "unsent".into(), ..Default::default() };
    run(db.save_draft(S, d.clone()));
    assert!(matches!(edit(&db, QueueEdit::Add(item("overflow"))), Err(Error::TooLarge)));
    assert_eq!(run(db.load(S)).draft.text, d.text);
    for n in 0..MAX_QUEUE_ITEMS {
        edit(&db, QueueEdit::Remove(n.to_string().into())).unwrap();
    }
    let mut full = item("full");
    Arc::make_mut(&mut full).draft.text = "я".repeat(MAX_QUEUE_TEXT / 2);
    edit(&db, QueueEdit::Add(full)).unwrap();
    assert!(matches!(edit(&db, QueueEdit::Add(item("overflow"))), Err(Error::TooLarge)));
    let stored = run(db.load(S)).draft;
    assert_eq!(stored.queued.len(), 1);
    assert_eq!(stored.text, d.text);
}

#[test]
fn killed_between_delivery_steps() {
    const PATH: &str = "SYNTRA_QUEUE_CRASH";
    const STEP: &str = "SYNTRA_QUEUE_STEP";
    if let Some(path) = std::env::var_os(PATH) {
        let tmp = Temp(path.into());
        let step = std::env::var(STEP).unwrap();
        let db = tmp.setup();
        let i = item("one");
        run(db.save_draft(S, i.draft.clone()));
        if step == "draft" {
            std::process::exit(0)
        }
        edit(&db, QueueEdit::Add(i.clone())).unwrap();
        if step == "queue" {
            std::process::exit(0)
        }
        let mut s = state();
        let batch = submit(&mut s, &i);
        if step == "rollback" {
            let sql = rusqlite::Connection::open(tmp.path()).unwrap();
            sql.execute_batch("CREATE TRIGGER abort_submit AFTER DELETE ON message_queue BEGIN SELECT RAISE(ABORT,'rollback'); END;").unwrap();
            assert!(db.submit(batch, 7).unwrap().wait().is_err());
            std::process::exit(0)
        }
        let kill = step == "commit";
        run(db.submit_with(batch, 7, move |_, _| {
            if kill {
                std::process::exit(0)
            }
        }));
        if step == "ack" {
            std::process::exit(0)
        }
        event(&mut s, MAIN, AgentEvent::MessageSent { key: i.message.clone() });
        if step == "write" {
            std::process::exit(0)
        }
        if step == "accepted" {
            event(&mut s, MAIN, AgentEvent::MessageAccepted { key: i.message.clone() });
        }
        run(db.commit_buffered(vec![s.take_batch().unwrap()]));
        std::process::exit(0)
    }
    for step in ["draft", "queue", "rollback", "commit", "ack", "write", "sent", "accepted"] {
        let tmp = Temp::new();
        let child = std::process::Command::new(std::env::current_exe().unwrap()).env(PATH, &tmp.0).env(STEP, step).args(["--exact", "killed_between_delivery_steps", "--test-threads=1"]).status().unwrap();
        assert!(child.success(), "{step}");
        let db = tmp.open();
        let record = run(db.load(S));
        let queued = matches!(step, "queue" | "rollback");
        assert_eq!(record.draft.queued.len(), usize::from(queued), "{step}");
        if step == "draft" {
            assert_eq!(record.draft, item("one").draft);
        } else {
            assert!(record.draft.text.is_empty());
        }
        if step == "draft" || queued {
            assert_eq!(record.blocks, 0);
            continue;
        }
        assert_eq!(record.blocks, 1);
        let b = run(db.blocks(S, MAIN, 0..1));
        let expected = if step == "accepted" { Delivery::Accepted } else { Delivery::Unconfirmed };
        assert!(matches!(&b.blocks[0].body,Body::User{key,delivery,..} if key.as_str()=="one" && *delivery==expected), "{step}");
        assert!(matches!(db.submit(submit(&mut state(), &item("one")), 7).unwrap().wait(), Err(Error::DuplicateMessage)));
    }
}
