#![allow(clippy::unwrap_used)]

use syntra_store::*;
use syntra_core::{ids::*, target::*, session::*, event::*, transcript::*, document::BlockMeta, layout::Layout};
use std::{
    path::PathBuf,
    fs,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::Instant,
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

#[test]
fn qwen_checkpoint_commits_with_transcript_and_rolls_back_on_invalid_batch() {
    let temp = Temp::new();
    let db = temp.open();
    run(db.create_project(project()));
    run(db.create_session(SessionMeta { provider: ProviderKind::Qwen, ..meta() }));
    let cursor = QwenCursor { workspace: "workspace".into(), external: "external".into(), generation: "managed".into(), epoch: Some("epoch".into()), id: "opaque".into() };
    let with_cursor = |mut batch: Batch, cursor: QwenCursor| {
        Arc::make_mut(&mut batch.changes).push(Change::Status(Box::new(SessionStatus { qwen_cursor: Some(Arc::new(cursor)), ..Default::default() })));
        batch
    };
    run(db.commit(vec![with_cursor(batch(0, 1, "first"), cursor.clone())], |_, _| {}));
    let next = with_cursor(batch(1, 1, "second"), QwenCursor { id: "next".into(), ..cursor.clone() });
    assert!(db.commit(vec![next.clone(), next], |_, _| panic!()).unwrap().wait().is_err());
    drop(db);
    let sql = rusqlite::Connection::open(temp.path()).unwrap();
    let (revision, bytes): (u64, Vec<u8>) = sql.query_row("SELECT revision,data FROM qwen_cursors WHERE session=3", [], |row| Ok((row.get(0)?, row.get(1)?))).unwrap();
    assert_eq!(revision, 1);
    assert_eq!(postcard::from_bytes::<QwenCursor>(&bytes).unwrap(), cursor);
    let db = temp.open();
    assert_eq!(run(db.load(S)).blocks, 1);
    run(db.clear_session(S, revision));
    assert_eq!(sql.query_row("SELECT count(*) FROM qwen_cursors WHERE session=3", [], |row| row.get::<_, u64>(0)).unwrap(), 0);
}

#[test]
fn clean_close_checkpoints_wal_and_a_backup_can_replace_the_main_file() {
    let temp = Temp::new();
    fs::write(temp.path(), include_bytes!("fixtures/v0.1.3.sqlite3")).unwrap();
    let db = temp.open();
    run(db.save_draft(S, Draft { revision: 50, text: "later".into(), ..Default::default() }));
    run(db.snapshot());
    drop(db);
    let wal = temp.0.join("db-wal");
    assert!(!wal.exists() || wal.metadata().unwrap().len() == 0);
    fs::copy(temp.0.join("db.backup.0"), temp.path()).unwrap();
    let sql = rusqlite::Connection::open(temp.path()).unwrap();
    assert_eq!(sql.query_row("PRAGMA integrity_check", [], |row| row.get::<_, String>(0)).unwrap(), "ok");
    assert_eq!(sql.query_row("SELECT version FROM schema_version", [], |row| row.get::<_, u32>(0)).unwrap(), 7);
    drop(sql);
    let (db, snapshot) = Store::open_catalog(&temp.path()).unwrap();
    assert_eq!(snapshot.sessions[0].draft.text, "unsent");
    drop(db);
    assert!(!temp.0.join("db.damaged.0").exists());
}

#[test]
fn malformed_session_records_do_not_replace_or_hide_healthy_chats() {
    let temp = Temp::new();
    let db = temp.setup();
    for id in 4..43 {
        run(db.create_session(SessionMeta { id: SessionId(id), ..meta() }));
    }
    drop(db);
    let sql = rusqlite::Connection::open(temp.path()).unwrap();
    sql.execute("INSERT INTO workers VALUES(3,1,x'FF')", []).unwrap();
    drop(sql);
    for _ in 0..2 {
        let (db, snapshot) = Store::open_catalog(&temp.path()).unwrap();
        assert_eq!(snapshot.sessions.len(), 39);
        assert_eq!(snapshot.unreadable_sessions, [S]);
        assert!(db.load(S).unwrap().wait().is_err());
    }
    let sql = rusqlite::Connection::open(temp.path()).unwrap();
    assert_eq!(sql.query_row("SELECT data FROM workers WHERE session=3", [], |r| r.get::<_, Vec<u8>>(0)).unwrap(), [255]);
    sql.execute_batch("INSERT INTO drafts VALUES(4,1,x'FF'); INSERT INTO message_queue VALUES(5,'broken',1,1,x'FF'); UPDATE sessions SET meta=x'FF' WHERE id=6").unwrap();
    drop(sql);
    let (_, mut snapshot) = Store::open_catalog(&temp.path()).unwrap();
    assert_eq!(snapshot.sessions.len(), 36);
    snapshot.unreadable_sessions.sort();
    assert_eq!(snapshot.unreadable_sessions, [S, SessionId(4), SessionId(5), SessionId(6)]);
}

#[test]
fn malformed_catalog_entries_leave_chats_and_original_bytes_intact() {
    let mut failures = Vec::new();
    for (field, damage, preserved) in [
        ("workspace", "UPDATE workspaces SET root=x'ff'", "SELECT root=x'ff' FROM workspaces"),
        ("project", "UPDATE projects SET name=x'ff'", "SELECT name=x'ff' FROM projects"),
        ("target", "INSERT INTO targets VALUES(x'01',x'ff',x'fe')", "SELECT target=x'ff' AND facts=x'fe' FROM targets"),
        ("layout", "INSERT INTO layouts VALUES(1,'broken')", "SELECT data='broken' FROM layouts"),
        ("quota", "INSERT INTO quota_observations VALUES(1,'broken')", "SELECT data='broken' FROM quota_observations"),
    ] {
        let temp = Temp::new();
        let store = temp.setup();
        run(store.create_session(SessionMeta { id: SessionId(4), ..meta() }));
        drop(store);
        rusqlite::Connection::open(temp.path()).unwrap().execute(damage, []).unwrap();
        for _ in 0..2 {
            match Store::open_catalog(&temp.path()) {
                Ok((_, snapshot)) => {
                    assert_eq!(snapshot.sessions.len(), 2);
                    assert!(snapshot.unreadable_sessions.is_empty());
                    assert_eq!(snapshot.unreadable_entries, 1);
                    assert_eq!(snapshot.projects.len(), 1);
                    assert_eq!(snapshot.projects[0].workspaces.len(), usize::from(field != "workspace"));
                }
                Err(error) => failures.push((field, error)),
            }
        }
        let sql = rusqlite::Connection::open(temp.path()).unwrap();
        assert!(sql.query_row(preserved, [], |row| row.get::<_, bool>(0)).unwrap());
    }
    assert!(failures.is_empty(), "{failures:?}");
}

#[test]
fn one_unreadable_quota_record_keeps_the_other_providers_and_the_original() {
    use syntra_core::quota::{QuotaCache, QuotaScope};
    let temp = Temp::new();
    let store = temp.setup();
    let mut quota = QuotaCache::default();
    for provider in [ProviderKind::Claude, ProviderKind::Codex] {
        let seen = QuotaObservation { account: Some("owner".into()), plan: None, availability: QuotaAvailability::Reported, blocked: None, buckets: Vec::new(), coverage: QuotaCoverage::Full { asked_ms: 1 } };
        quota.observe(QuotaScope { login: None, provider, target: Target::Local }, 2, seen);
    }
    run(store.save_quota(quota.clone()));
    drop(store);
    let sql = rusqlite::Connection::open(temp.path()).unwrap();
    let mut data: serde_json::Value = serde_json::from_slice(&sql.query_row("SELECT data FROM quota_observations", [], |row| row.get::<_, Vec<u8>>(0)).unwrap()).unwrap();
    let mut unknown = data["entries"][1].clone();
    unknown["scope"]["provider"] = "future_agent".into();
    data["entries"].as_array_mut().unwrap().insert(1, unknown);
    data["continuations"] = serde_json::json!([{"from": "the future"}]);
    let original = serde_json::to_vec(&data).unwrap();
    sql.execute("UPDATE quota_observations SET data=?", [&original]).unwrap();
    drop(sql);
    let (store, snapshot) = Store::open_catalog(&temp.path()).unwrap();
    assert_eq!(snapshot.unreadable_entries, 2);
    assert_eq!(snapshot.quota, quota);
    run(store.save_quota(snapshot.quota));
    drop(store);
    let copy = rusqlite::Connection::open(temp.0.join("db.catalog.0")).unwrap();
    assert_eq!(copy.query_row("SELECT data FROM quota_observations", [], |row| row.get::<_, Vec<u8>>(0)).unwrap(), original);
    let (_, snapshot) = Store::open_catalog(&temp.path()).unwrap();
    assert_eq!((snapshot.unreadable_entries, snapshot.quota), (0, quota));
}

#[test]
fn damaged_catalog_rows_are_copied_once_before_replacement() {
    let temp = Temp::new();
    drop(temp.setup());
    let sql = rusqlite::Connection::open(temp.path()).unwrap();
    sql.execute_batch(
        r#"UPDATE projects SET name=x'00ff',collapsed='bad',archived=x'fe',ordinal=31;
         INSERT INTO layouts VALUES(9,'broken');
         INSERT INTO layouts VALUES(10,CAST('{"version":999}' AS BLOB));
         INSERT INTO quota_observations VALUES(1,x'ff00');"#,
    )
    .unwrap();
    drop(sql);
    for pass in 0..2 {
        let (db, snapshot) = Store::open_catalog(&temp.path()).unwrap();
        let mut project = snapshot.projects[0].clone();
        assert_eq!(project.name, "#1");
        assert_eq!(project.order, 31);
        if pass == 0 {
            assert_eq!(snapshot.unreadable_entries, 4);
            assert!(!temp.0.join("db.catalog.0").exists());
        } else {
            assert_eq!(snapshot.unreadable_entries, 0);
            assert!(project.collapsed);
            assert_eq!(snapshot.layouts.len(), 2);
        }
        project.collapsed = true;
        run(db.edit_project(project));
        run(db.save_layout(WindowId(9), Layout::new()));
        run(db.save_layout(WindowId(10), Layout::new()));
        run(db.save_quota(Default::default()));
    }
    for (number, query) in [
        "SELECT id=1 AND name=x'00ff' AND collapsed='bad' AND archived=x'fe' AND ordinal=31 AND icon_revision=0 FROM projects",
        "SELECT window=9 AND data='broken' FROM layouts",
        r#"SELECT window=10 AND data=CAST('{"version":999}' AS BLOB) FROM layouts"#,
        "SELECT id=1 AND data=x'ff00' FROM quota_observations",
    ]
    .into_iter()
    .enumerate()
    {
        let path = temp.0.join(format!("db.catalog.{number}"));
        assert!(path.exists(), "missing copy {number}");
        let copy = rusqlite::Connection::open_with_flags(&path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
        assert!(copy.query_row(query, [], |row| row.get::<_, bool>(0)).unwrap());
        assert_eq!(copy.query_row("SELECT count(*) FROM sqlite_schema WHERE type='table'", [], |row| row.get::<_, usize>(0)).unwrap(), 1);
    }
    assert!(!temp.0.join("db.catalog.4").exists());
    assert!(backups(&temp.path()).unwrap().is_empty());
}

#[test]
fn damaged_catalog_order_is_copied_before_reordering_projects() {
    let temp = Temp::new();
    drop(temp.setup());
    rusqlite::Connection::open(temp.path()).unwrap().execute("UPDATE projects SET ordinal='bad'", []).unwrap();
    let db = temp.open();
    run(db.order_projects(vec![ProjectId(1)]));
    run(db.order_projects(vec![ProjectId(1)]));
    assert_eq!(run(db.snapshot()).projects[0].order, 1);
    let copy = rusqlite::Connection::open_with_flags(temp.0.join("db.catalog.0"), rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
    assert!(copy.query_row("SELECT id=1 AND ordinal='bad' FROM projects", [], |row| row.get::<_, bool>(0)).unwrap());
    assert!(!temp.0.join("db.catalog.1").exists());
}

fn local_facts() -> TargetFacts {
    TargetFacts { os: "linux".into(), registration: None, distro: None, user: "dev".into(), uid: Some(1), home: "/home/dev".into(), helper_version: "1".into() }
}

#[test]
fn damaged_catalog_facts_allow_contact_creation_and_binding_after_backup() {
    let mut failures = Vec::new();
    for action in ["contact", "create", "bind"] {
        let temp = Temp::new();
        let db = temp.setup();
        let facts = local_facts();
        run(db.contact(Target::Local, facts.clone()));
        drop(db);
        let damage = if action == "bind" { "'broken'" } else { "x'ff'" };
        rusqlite::Connection::open(temp.path()).unwrap().execute(&format!("UPDATE targets SET facts={damage}"), []).unwrap();
        for pass in 0..2 {
            let (db, snapshot) = Store::open_catalog(&temp.path()).unwrap();
            if pass == 0 {
                assert!(snapshot.targets.is_empty());
                assert!(!temp.0.join("db.catalog.0").exists());
            }
            let ticket = match action {
                "contact" => db.contact(Target::Local, facts.clone()),
                "create" => db.create_session(SessionMeta { id: SessionId(4 + pass), facts: Some(Arc::new(facts.clone())), ..meta() }),
                _ => db.bind_external(S, "external".into(), facts.clone()),
            };
            if let Err(error) = ticket.unwrap().wait() {
                failures.push((action, pass, error));
                continue;
            }
            let snapshot = run(db.snapshot());
            assert_eq!(snapshot.targets, [(Target::Local, facts.clone())]);
            assert_eq!(snapshot.unreadable_entries, 0);
            if action == "bind" {
                assert_eq!(run(db.load(S)).meta.external_id, Some("external".into()));
            }
            assert!(matches!(db.contact(Target::Local, TargetFacts { uid: Some(2), ..facts.clone() }).unwrap().wait(), Err(Error::TargetMismatch(TargetMismatch::User))));
            let copy = rusqlite::Connection::open_with_flags(temp.0.join("db.catalog.0"), rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
            assert!(copy.query_row(&format!("SELECT identity=x'' AND target=x'00' AND facts={damage} FROM targets"), [], |row| row.get::<_, bool>(0)).unwrap());
            assert!(!temp.0.join("db.catalog.1").exists());
        }
    }
    assert!(failures.is_empty(), "{failures:?}");
}

#[test]
fn damaged_catalog_facts_do_not_override_a_known_chat_binding() {
    let temp = Temp::new();
    let db = temp.setup();
    let facts = local_facts();
    run(db.bind_external(S, "existing".into(), facts.clone()));
    drop(db);
    rusqlite::Connection::open(temp.path()).unwrap().execute("UPDATE targets SET facts=x'ff'", []).unwrap();
    let db = temp.open();
    let changed = TargetFacts { uid: Some(2), ..facts.clone() };
    assert!(matches!(db.bind_external(S, "existing".into(), changed).unwrap().wait(), Err(Error::TargetMismatch(TargetMismatch::User))));
    assert!(!temp.0.join("db.catalog.0").exists());
    run(db.bind_external(S, "existing".into(), facts.clone()));
    assert_eq!(run(db.snapshot()).targets, [(Target::Local, facts)]);
}

#[test]
fn damaged_catalog_facts_still_require_the_requested_wsl_registration() {
    let temp = Temp::new();
    let target = Target::wsl("guid", "Example", "dev");
    let facts = TargetFacts { registration: Some("guid".into()), distro: Some("Example".into()), ..local_facts() };
    run(temp.open().contact(target.clone(), facts.clone()));
    rusqlite::Connection::open(temp.path()).unwrap().execute("UPDATE targets SET facts=x'ff'", []).unwrap();
    let db = temp.open();
    let wrong = TargetFacts { registration: Some("other".into()), ..facts.clone() };
    assert!(matches!(db.contact(target.clone(), wrong).unwrap().wait(), Err(Error::TargetMismatch(TargetMismatch::Registration))));
    assert!(!temp.0.join("db.catalog.0").exists());
    run(db.contact(target.clone(), facts.clone()));
    assert_eq!(run(db.snapshot()).targets, [(target, facts)]);
}

#[test]
fn damaged_catalog_target_preserves_readable_identity_checks() {
    let temp = Temp::new();
    let db = temp.setup();
    let facts = local_facts();
    run(db.contact(Target::Local, facts.clone()));
    drop(db);
    rusqlite::Connection::open(temp.path()).unwrap().execute("UPDATE targets SET target=x'ff'", []).unwrap();
    let db = temp.open();
    assert!(matches!(db.contact(Target::Local, TargetFacts { home: "/other".into(), ..facts.clone() }).unwrap().wait(), Err(Error::TargetMismatch(TargetMismatch::Home))));
    assert!(!temp.0.join("db.catalog.0").exists());
    run(db.contact(Target::Local, facts.clone()));
    assert_eq!(run(db.snapshot()).targets, [(Target::Local, facts)]);
    let copy = rusqlite::Connection::open_with_flags(temp.0.join("db.catalog.0"), rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
    assert!(copy.query_row("SELECT target=x'ff' FROM targets", [], |row| row.get::<_, bool>(0)).unwrap());
}

#[test]
fn malformed_legacy_records_do_not_block_migrations_or_repeat_backups() {
    let mut failures = Vec::new();
    for (field, damage, preserved) in [
        ("turn", "UPDATE finished_turns SET data=x'ff' WHERE session=3", "SELECT data=x'ff' FROM finished_turns WHERE session=3"),
        ("notice", "UPDATE blocks SET body=x'ff' WHERE kind=6 AND session=3", "SELECT body=x'ff' FROM blocks WHERE kind=6 AND session=3"),
        (
            "submission",
            "DROP TABLE submissions; DROP TABLE approval_receipts; UPDATE schema_version SET version=2;
        UPDATE blocks SET kind=0,body=x'ff' WHERE kind=6 AND session=3",
            "SELECT EXISTS(SELECT 1 FROM blocks WHERE kind=0 AND body=x'ff')",
        ),
    ] {
        let temp = Temp::new();
        fs::write(temp.path(), include_bytes!("fixtures/v0.1.3.sqlite3")).unwrap();
        let sql = rusqlite::Connection::open(temp.path()).unwrap();
        sql.execute_batch(
            "INSERT INTO sessions(id,project,workspace,target,provider,title,meta,active_ms)
             SELECT 4,project,workspace,target,provider,title,CAST(json_set(CAST(meta AS TEXT),'$.id',4) AS BLOB),active_ms FROM sessions WHERE id=3;
             INSERT INTO blocks(session,stream,block,revision,kind,bytes,lines,words,in_word,at_ms,body,pending)
             SELECT 4,stream,block,revision,kind,bytes,lines,words,in_word,at_ms,body,pending FROM blocks WHERE session=3;
             INSERT INTO finished_turns SELECT 4,first_block,next_block,data FROM finished_turns WHERE session=3;",
        )
        .unwrap();
        sql.execute_batch(damage).unwrap();
        drop(sql);
        for _ in 0..3 {
            match Store::open_catalog(&temp.path()) {
                Ok((db, snapshot)) => {
                    assert_eq!(snapshot.sessions.len(), 2);
                    let first = run(db.load(S));
                    assert_eq!(first.draft.text, "unsent");
                    assert_eq!(first.failure, None);
                    assert_eq!(run(db.load(SessionId(4))).failure, Some(syntra_core::failure::FailureKind::Quota));
                }
                Err(error) => failures.push(format!("{field}: {error:?}")),
            }
        }
        let copies = backups(&temp.path()).unwrap().len();
        if copies != 1 {
            failures.push(format!("{field}: {copies} backups"));
        }
        let sql = rusqlite::Connection::open(temp.path()).unwrap();
        assert!(sql.query_row(preserved, [], |row| row.get::<_, bool>(0)).unwrap());
    }
    assert!(failures.is_empty(), "{failures:?}");
}

#[test]
fn damaged_drafts_page_is_set_aside_before_reopening() {
    use std::io::{Seek, SeekFrom, Write};
    let temp = Temp::new();
    let db = temp.setup();
    for id in 4..43 {
        run(db.create_session(SessionMeta { id: SessionId(id), ..meta() }));
    }
    run(db.save_draft(S, Draft { revision: 1, text: "draft".into(), ..Default::default() }));
    drop(db);
    let sql = rusqlite::Connection::open(temp.path()).unwrap();
    let page: u64 = sql.query_row("SELECT rootpage FROM sqlite_schema WHERE name='drafts'", [], |row| row.get(0)).unwrap();
    let size: u64 = sql.query_row("PRAGMA page_size", [], |row| row.get(0)).unwrap();
    drop(sql);
    let mut file = fs::OpenOptions::new().write(true).open(temp.path()).unwrap();
    file.seek(SeekFrom::Start((page - 1) * size)).unwrap();
    file.write_all(&[0; 32]).unwrap();
    drop(file);
    let Err(error @ Error::Damaged(_)) = Store::open_catalog(&temp.path()) else { panic!() };
    for _ in 0..2 {
        assert!(Store::open_catalog(&temp.path()).unwrap().1.sessions.is_empty());
    }
    let copies = backups(&temp.path()).unwrap();
    assert_eq!(copies.len(), 1);
    assert!(copies[0].damaged);
    assert_eq!(PathBuf::from(&copies[0].path), temp.0.join("db.damaged.0"));
    let damaged = rusqlite::Connection::open_with_flags(&copies[0].path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
    assert_eq!(damaged.query_row("SELECT count(*) FROM sessions", [], |row| row.get::<_, usize>(0)).unwrap(), 40);
    for russian in [false, true] {
        assert!(syntra_core::phrase::pick(&error.to_string(), russian).contains("db.damaged.0"));
    }
}

#[test]
fn invalid_setting_preserves_valid_fields_and_original_before_overwrite() {
    let temp = Temp::new();
    drop(temp.setup());
    let sql = rusqlite::Connection::open(temp.path()).unwrap();
    let original = br#"{"preferred":"future_agent","codex":false,"auto_updates":false,"refresh_minutes":1000,"shortcuts":{"find":"Ctrl+H"}}"#;
    sql.execute("INSERT INTO settings VALUES(1,?)", [original.as_slice()]).unwrap();
    drop(sql);
    let (db, snapshot) = Store::open_catalog(&temp.path()).unwrap();
    assert!(snapshot.recovered_settings);
    let mut settings = snapshot.settings;
    assert!(!settings.codex && !settings.auto_updates);
    assert_eq!(settings.shortcuts["find"], "Ctrl+H");
    assert_eq!(settings.preferred, Settings::default().preferred);
    assert_eq!(settings.refresh_minutes, Settings::default().refresh_minutes);
    settings.sidebar_open = false;
    run(db.save_settings(settings.clone()));
    run(db.save_settings(settings.clone()));
    drop(db);
    assert_eq!(fs::read(temp.0.join("db.settings.0")).unwrap(), original);
    assert!(!temp.0.join("db.settings.1").exists());
    let restored = run(temp.open().snapshot());
    assert_eq!(restored.settings, settings);
    assert!(!restored.recovered_settings);
}

#[test]
fn databases_from_released_stores_keep_binary_records_and_last_failure() {
    for (version, fixture) in [(5, include_bytes!("fixtures/v0.1.0.sqlite3").as_slice()), (7, include_bytes!("fixtures/v0.1.3.sqlite3").as_slice()), (12, include_bytes!("fixtures/v0.2.0.sqlite3").as_slice())] {
        let temp = Temp::new();
        fs::write(temp.path(), fixture).unwrap();
        let (db, snapshot) = Store::open_catalog(&temp.path()).unwrap();
        assert!(snapshot.unreadable_sessions.is_empty());
        assert_eq!(snapshot.projects[0].workspaces[0].root, root());
        let (target, facts) = &snapshot.targets[0];
        assert_eq!(*target, Target::wsl("guid", "Example", "dev"));
        assert_eq!(facts.uid, Some(1000));
        assert_eq!(facts.home, "/home/dev");
        let chat = run(db.load(S));
        assert_eq!(chat.workers.all()[0].title, "Build");
        assert_eq!(chat.workers.all()[0].status, WorkerStatus::Completed);
        assert_eq!(chat.draft.text, "unsent");
        assert_eq!(chat.draft.queued.len(), 2);
        assert_eq!(chat.draft.queued[0].draft.text, "second");
        assert_eq!(chat.draft.queued[1].message.as_str(), "first");
        let file = &chat.draft.queued[0].draft.attachments[0];
        assert_eq!(file, &chat.draft.attachments[0]);
        assert_eq!(&*file.source.path, "dir/example.png");
        assert!(file.image);
        assert_eq!(file.media_type, "image/png");
        assert_eq!(chat.failure, (version >= 7).then_some(syntra_core::failure::FailureKind::Quota));
        let blocks = run(db.blocks(S, MAIN, 0..chat.blocks));
        assert!(blocks.blocks.iter().any(|b| matches!(&b.body, Body::Notice { text, .. } if text == "Usage limit reached")));
        let backup = rusqlite::Connection::open(temp.0.join("db.backup.0")).unwrap();
        assert_eq!(backup.query_row("SELECT version FROM schema_version", [], |row| row.get::<_, u32>(0)).unwrap(), version);
    }
}

#[test]
fn qwen_cursor_migration_preserves_answers_usage_warnings_and_statistics_and_backs_up_once() {
    use syntra_core::statistics::{Query, Range, Task};
    let temp = Temp::new();
    fs::write(temp.path(), include_bytes!("fixtures/v0.6.0.sqlite3")).unwrap();
    let (db, snapshot) = Store::open_catalog(&temp.path()).unwrap();
    assert!(snapshot.unreadable_sessions.is_empty() && !snapshot.recovered_settings);
    assert_eq!(snapshot.projects[0].workspaces[0].root, root());
    let (target, facts) = &snapshot.targets[0];
    assert_eq!(*target, Target::wsl("guid", "Example", "dev"));
    assert_eq!((facts.uid, facts.home.as_str()), (Some(1000), "/home/dev"));
    let chat = run(db.load(S));
    assert_eq!((chat.workers.all()[0].title.as_str(), chat.workers.all()[0].status), ("Build", WorkerStatus::Completed));
    assert_eq!(chat.failure, Some(syntra_core::failure::FailureKind::Quota));
    assert_eq!(chat.draft.text, "unsent");
    assert_eq!(chat.draft.queued.iter().map(|item| item.message.as_str()).collect::<Vec<_>>(), ["second", "first"]);
    assert_eq!(chat.draft.queued[0].answers, None);
    assert_eq!(chat.draft.queued[1].answers.as_ref().unwrap().pairs[0].answer, "Dark");
    let file = &chat.draft.queued[0].draft.attachments[0];
    assert_eq!((file, &*file.source.path), (&chat.draft.attachments[0], "dir/example.png"));
    let blocks = run(db.blocks(S, MAIN, 0..chat.blocks)).blocks;
    assert_eq!(blocks.len(), 6);
    assert!(matches!(&blocks[0].body, Body::User { text, answers: None, .. } if text.as_ref() == "Choose a colour"));
    assert!(matches!(&blocks[1].body, Body::Approval { answers: Some(reply), resolution: Some(ApprovalResolution::Answered), .. } if reply.pairs[0].answer == "Blue"));
    let usage = TurnUsage { input: Some(1200), output: Some(80), cached_input: Some(300), cache_write: Some(40), api_list_usd_micros: Some(500), reasoning: Some(20), total: Some(1280), ..Default::default() };
    assert!(matches!(&blocks[2].body, Body::Assistant { summary: Some(summary), complete: true, .. } if summary.usage == Some(usage)));
    assert!(matches!(&blocks[3].body, Body::User { answers: Some(reply), delivery: Delivery::Accepted, .. } if reply.delivery == Delivery::Accepted && reply.pairs[0].source == BlockId(2)));
    assert!(matches!(&blocks[4].body, Body::Cybersecurity { prompt: Some(BlockId(3)), detail: Some(detail), .. } if detail == "Example detail"));
    assert!(matches!(&blocks[5].body, Body::Notice { text, .. } if text == "Usage limit reached"));
    let total = db.statistics(&Query { range: Range::All, ..Default::default() }, &Task::Load, || false).unwrap().total;
    assert_eq!((total.turns, total.failures, total.tokens), (3, 1, Some(1280)));
    drop(db);
    assert_eq!(backups(&temp.path()).unwrap().len(), 1);
    let backup = rusqlite::Connection::open(temp.0.join("db.backup.0")).unwrap();
    assert_eq!(backup.query_row("SELECT version FROM schema_version", [], |row| row.get::<_, i64>(0)).unwrap(), 13);
    assert_eq!(backup.query_row("SELECT count(*) FROM sqlite_schema WHERE name='qwen_cursors'", [], |row| row.get::<_, i64>(0)).unwrap(), 0);
    drop(backup);
    drop(temp.open());
    assert_eq!(backups(&temp.path()).unwrap().len(), 1);
}

#[test]
fn damaged_settings_never_turn_on_title_generation() {
    for (data, codex, claude) in [("not json", false, false), (r#"{"preferred":"future_agent"}"#, true, true), (r#"{"model_titles":"off","claude_model_titles":true}"#, false, true), (r#"{"claude_model_titles":null,"refresh_minutes":[]}"#, true, false)] {
        let temp = Temp::new();
        drop(temp.setup());
        let sql = rusqlite::Connection::open(temp.path()).unwrap();
        sql.execute("INSERT OR REPLACE INTO settings VALUES(1,?)", [data.as_bytes()]).unwrap();
        drop(sql);
        let (_db, snapshot) = Store::open_catalog(&temp.path()).unwrap();
        assert!(snapshot.recovered_settings, "{data}");
        assert_eq!((snapshot.settings.model_titles, snapshot.settings.claude_model_titles), (codex, claude), "{data}");
    }
}

#[test]
fn a_late_confirmation_accepts_the_answers_of_an_evicted_prompt() {
    use syntra_core::records::{QuestionPair, QuestionReply};
    let temp = Temp::new();
    let db = temp.setup();
    let mut s = state();
    event(&mut s, MAIN, AgentEvent::TextFinished { key: "ask".into(), text: "Which shade?".into() });
    let key = NativeId::from("answer");
    let pair = QuestionPair { request: "reply".into(), source: BlockId(0), question: "shade".into(), order: 0, text: "Which shade?".into(), answer: "Dark".into() };
    let reply = Arc::new(QuestionReply { session: S, pairs: vec![pair], delivery: Delivery::Queued });
    s.queue_message(0, key.clone(), reply.follow_up().into(), vec![], false);
    s.question_message(&key, reply);
    event(&mut s, MAIN, AgentEvent::MessageSent { key: key.clone() });
    event(&mut s, MAIN, AgentEvent::MessageUnconfirmed { key: key.clone() });
    commit(&db, &mut s);
    for i in 0..32 {
        event(&mut s, MAIN, AgentEvent::TextFinished { key: format!("line{i}").into(), text: "progress".into() });
    }
    commit(&db, &mut s);
    assert!(s.transcript().block(BlockId(1)).is_none());
    event(&mut s, MAIN, AgentEvent::MessageAccepted { key });
    commit(&db, &mut s);
    drop(db);
    let blocks = run(temp.open().blocks(S, MAIN, 1..2)).blocks;
    assert!(matches!(&blocks[0].body, Body::User { answers: Some(reply), delivery: Delivery::Accepted, .. } if reply.delivery == Delivery::Accepted));
}

#[test]
fn the_previous_release_refuses_an_upgraded_database_and_a_backup_is_kept() {
    const PREVIOUS: i64 = 13;
    let temp = Temp::new();
    drop(temp.setup());
    let version = |path: PathBuf| rusqlite::Connection::open(path).unwrap().query_row("SELECT version FROM schema_version", [], |row| row.get::<_, i64>(0)).unwrap();
    rusqlite::Connection::open(temp.path()).unwrap().execute("UPDATE schema_version SET version=?", [PREVIOUS]).unwrap();
    drop(temp.open());
    assert_eq!(version(temp.path()), SCHEMA_VERSION);
    let copies = backups(&temp.path()).unwrap();
    assert_eq!(copies.len(), 1);
    assert_eq!(version(copies[0].path.clone().into()), PREVIOUS);
}

#[test]
fn backups_are_numbered_and_listed_only_after_successful_migrations() {
    let temp = Temp::new();
    for fixture in [include_bytes!("fixtures/v0.1.0.sqlite3").as_slice(), include_bytes!("fixtures/v0.1.3.sqlite3").as_slice(), include_bytes!("fixtures/v0.2.0.sqlite3").as_slice()] {
        fs::write(temp.path(), fixture).unwrap();
        drop(temp.open());
    }
    fs::write(temp.0.join("db.pending.example"), "partial").unwrap();
    fs::write(temp.0.join("db.backup.01"), "other").unwrap();
    drop(temp.open());
    let copies = backups(&temp.path()).unwrap();
    assert_eq!(copies.len(), 3);
    for copy in copies {
        assert!(copy.modified_ms > 0 && copy.size > 0);
        let path = temp.0.join(format!("db.backup.{}", copy.number));
        assert_eq!(copy.size, path.metadata().unwrap().len());
        assert_eq!(PathBuf::from(copy.path), path);
    }
}

#[test]
fn startup_cleans_only_interrupted_backups_under_the_profile_lock() {
    let temp = Temp::new();
    let db = temp.setup();
    let partial = temp.0.join(format!("db.pending.{}", NativeId::unique().as_str()));
    let journal = PathBuf::from(format!("{}-journal", partial.display()));
    let unrelated = temp.0.join("db.pending.example");
    fs::write(&partial, "partial history").unwrap();
    fs::write(&journal, "journal").unwrap();
    fs::write(&unrelated, "unrelated").unwrap();
    assert!(matches!(Store::open(temp.path()), Err(Error::Locked)));
    assert!(partial.exists());
    drop(db);
    drop(temp.open());
    assert!(!partial.exists());
    assert!(!journal.exists());
    assert!(unrelated.exists());
    assert!(backups(&temp.path()).unwrap().is_empty());
}

#[test]
fn legacy_stopped_turn_does_not_inherit_an_earlier_error() {
    let temp = Temp::new();
    let db = temp.setup();
    let mut state = state();
    event(&mut state, MAIN, AgentEvent::TurnStarted { turn: "old".into(), origin: TurnOrigin::Unknown });
    event(&mut state, MAIN, AgentEvent::TurnEnded { turn: "old".into(), outcome: TurnOutcome::Interrupted });
    commit(&db, &mut state);
    drop(db);
    let sql = rusqlite::Connection::open(temp.path()).unwrap();
    sql.execute_batch("UPDATE finished_turns SET data=CAST(json_remove(CAST(data AS TEXT),'$.failed','$.interrupted') AS BLOB); DROP TABLE session_failures; UPDATE schema_version SET version=11;").unwrap();
    drop(sql);
    assert_eq!(run(temp.open().load(S)).failure, None);
}
#[test]
fn old_settings_keep_preferences_and_new_controls_survive_reopening() {
    let tmp = Temp::new();
    drop(tmp.setup());
    {
        let db = rusqlite::Connection::open(tmp.path()).unwrap();
        let data = br#"{"theme":"light","language":"russian","claude":false,"codex":true,"sidebar_open":false,"sidebar_width":317.0,"enter_sends":false,"text_scale":1.1,"window_attention":false,"reduce_motion":true}"#;
        db.execute("INSERT OR REPLACE INTO settings VALUES(1,?)", [data.as_slice()]).unwrap();
    }
    let store = tmp.open();
    let mut s = run(store.snapshot()).settings;
    assert!(!s.claude && s.codex && !s.sidebar_open && !s.enter_sends && !s.window_attention && s.reduce_motion);
    assert_eq!(s.sidebar_width, 317.);
    assert!(s.model_titles && s.claude_model_titles && !s.statistics_straight);
    assert_eq!(s.table_zoom, 100);
    s.model_titles = false;
    s.claude_model_titles = false;
    s.statistics_straight = true;
    s.table_zoom = 150;
    assert_eq!(s.working_limit.maximum(), Some(6));
    s.working_limit = syntra_core::records::WorkingLimit::All;
    assert_eq!(s.theme, syntra_core::records::ThemeChoice::Light);
    assert!(s.git_stats && s.project_icons && s.shortcuts.is_empty() && !s.appearance.transparent);
    assert!(s.notifications.replies && s.notifications.approvals && !s.notifications.tasks);
    assert!(s.project_models.is_empty());
    s.project_models.push(syntra_core::records::ProjectModel { project: ProjectId(1), target: Target::wsl("guid", "Ubuntu", "dev"), provider: ProviderKind::Codex, model: "example".into(), effort: Some("high".into()) });
    s.notifications.tasks = true;
    s.notifications.replies = false;
    s.appearance.transparent = true;
    s.appearance.sidebar = 73;
    s.appearance.reading_font = 2;
    s.git_untracked = false;
    s.shortcuts.insert("new".into(), "Ctrl+N".into());
    run(store.save_settings(s.clone()));
    drop(store);
    let restored = run(tmp.open().snapshot());
    assert_eq!(restored.settings, s);
    assert_eq!(restored.sessions.len(), 1);
}

#[test]
fn working_limit_preserves_other_settings_when_missing_or_invalid() {
    use syntra_core::records::{Settings, WorkingLimit};
    for invalid in ["null", "0", "7", "-1", "12.5", "false", "{}", "[]", "999", r#""unknown""#] {
        let json = format!(r#"{{"working_limit":{invalid},"sidebar_width":317,"working_open":false}}"#);
        let s: Settings = serde_json::from_str(&json).unwrap();
        assert_eq!(s.working_limit.maximum(), Some(6));
        assert_eq!(s.sidebar_width, 317.);
        assert!(!s.working_open);
    }
    for value in WorkingLimit::OPTIONS {
        let json = serde_json::to_string(&value).unwrap();
        assert_eq!(serde_json::from_str::<WorkingLimit>(&json).unwrap(), value);
    }
}

#[test]
fn legacy_chat_settings_stay_safe_and_explicit_provider_modes_round_trip() {
    use syntra_core::command::{PermissionMode, ProviderSettings};
    let tmp = Temp::new();
    drop(tmp.setup());
    {
        let db = rusqlite::Connection::open(tmp.path()).unwrap();
        let mut old = serde_json::to_value(SessionMeta { provider: ProviderKind::Codex, ..meta() }).unwrap();
        old["settings"] = serde_json::json!({"model":"m","effort":null,"permissions":"ask"});
        db.execute("UPDATE sessions SET provider='Codex', meta=? WHERE id=?", (serde_json::to_vec(&old).unwrap(), S.0)).unwrap();
    }
    let db = tmp.open();
    let safe = ProviderSettings { model: Some("m".into()), ..Default::default() };
    assert_eq!(run(db.load(S)).meta.settings, safe);
    let full = ProviderSettings { permissions: PermissionMode::Full, fast: true, effort: Some("high".into()), ..safe.clone() };
    run(db.edit_session(S, SessionEdit::Settings(full.clone())));
    drop(db);
    let db = tmp.open();
    assert_eq!(run(db.load(S)).meta.settings, full);
    run(db.edit_session(S, SessionEdit::Settings(safe.clone())));
    drop(db);
    assert_eq!(run(tmp.open().load(S)).meta.settings, safe);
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
fn text(s: &mut SessionState, name: &str, value: &str) {
    event(s, MAIN, AgentEvent::TextDelta { key: name.into(), text: value.into() })
}
fn commit(db: &Store, s: &mut SessionState) {
    let t = db.commit(vec![s.take_batch().unwrap()], |_, _| {}).unwrap();
    db.flush().unwrap();
    t.wait().unwrap();
}

#[test]
fn parent_progress_and_fifty_child_streams_reopen_with_one_final_summary() {
    let tmp = Temp::new();
    let db = tmp.setup();
    let mut s = state();
    let turn = NativeId::from("review");
    event(&mut s, MAIN, AgentEvent::TurnStarted { turn: turn.clone(), origin: TurnOrigin::User { message: "prompt".into() } });
    for i in 0..50 {
        let w = Worker {
            id: format!("agent{i}").into(),
            run: 1,
            kind: WorkerKind::Agent,
            parent: None,
            operation: None,
            title: format!("Worker {i}"),
            role: None,
            status: WorkerStatus::Running,
            started_ms: Some(20),
            ended_ms: None,
            summary: None,
            output_path: None,
            can_stop: true,
            can_message: false,
        };
        event(&mut s, MAIN, AgentEvent::WorkerUpserted(w));
    }
    let workers = s.workers().all().to_vec();
    for (i, w) in workers.into_iter().enumerate() {
        event(&mut s, Scope::Worker(w.id.clone()), AgentEvent::TextFinished { key: "reply".into(), text: format!("Child result {i}").into() });
        event(&mut s, MAIN, AgentEvent::WorkerUpserted(Worker { status: WorkerStatus::Completed, ended_ms: Some(20), can_stop: false, ..w }));
        event(&mut s, MAIN, AgentEvent::TextFinished { key: format!("progress{i}").into(), text: format!("Progress {i}").into() });
        if i % 5 == 4 {
            commit(&db, &mut s);
        }
    }
    let usage = TurnUsage { input: Some(1234), output: Some(567), ..Default::default() };
    event(&mut s, MAIN, AgentEvent::TurnUsage { turn: turn.clone(), usage });
    event(&mut s, MAIN, AgentEvent::TextFinished { key: "final".into(), text: "Done".into() });
    assert!(s.apply(SessionEvent { session: S, connection: C, at_ms: 5000, scope: MAIN, event: AgentEvent::TurnEnded { turn, outcome: TurnOutcome::Completed } }));
    commit(&db, &mut s);
    let before = run(db.blocks(S, MAIN, 0..52)).blocks;
    assert_eq!(before.len(), 52);
    assert!(matches!(&before[0].body,Body::Work(group) if group.agents.len()==100));
    assert!(before[1..51].iter().all(|b| matches!(b.body, Body::Assistant { duration_ms: None, summary: None, .. })));
    assert!(matches!(&before[51].body, Body::Assistant {duration_ms:Some(4980),summary:Some(stats),..} if stats.usage==Some(usage) && stats.completed_agents==Some(50)));
    drop(db);
    let db = tmp.open();
    assert_eq!(before, run(db.blocks(S, MAIN, 0..52)).blocks);
    let saved = run(db.load(S));
    assert!(!saved.interrupted);
    assert_eq!(saved.workers.all().len(), 50);
    for i in 0..50 {
        let child = run(db.blocks(S, Scope::Worker(format!("agent{i}").into()), 0..1));
        assert!(matches!(&child.blocks[0].body,Body::Assistant {text,..} if text==&format!("Child result {i}")));
    }
}

#[test]
fn terminal_failure_persists_without_replaying_work_and_clears_on_new_turn() {
    let tmp = Temp::new();
    let db = tmp.setup();
    let mut s = state();
    event(&mut s, MAIN, AgentEvent::TurnStarted { turn: "old".into(), origin: TurnOrigin::Unknown });
    event(&mut s, MAIN, AgentEvent::TurnEnded { turn: "old".into(), outcome: TurnOutcome::Failed { message: "Лимит использования исчерпан.".into() } });
    commit(&db, &mut s);
    drop(db);
    let db = tmp.open();
    let stored = run(db.snapshot()).sessions.remove(0);
    assert_eq!(stored.failure, Some(syntra_core::failure::FailureKind::Quota));
    drop(db);
    let legacy = rusqlite::Connection::open(tmp.path()).unwrap();
    legacy.execute_batch("DROP TABLE session_failures; UPDATE schema_version SET version=11;").unwrap();
    drop(legacy);
    let db = tmp.open();
    let stored = run(db.snapshot()).sessions.remove(0);
    let mut s = SessionState::new(S, stored.resume());
    s.connecting(C);
    assert_eq!(s.status().failure, Some(syntra_core::failure::FailureKind::Quota));
    assert_eq!(s.status().activity_with(s.workers()), Activity::Quiet);
    event(&mut s, MAIN, AgentEvent::TurnStarted { turn: "new".into(), origin: TurnOrigin::Unknown });
    commit(&db, &mut s);
    assert_eq!(run(db.snapshot()).sessions[0].failure, None);
}
fn command(input: &str) -> AgentEvent {
    AgentEvent::OperationStarted { key: "op".into(), operation: Operation { invocation: None, kind: OperationKind::Command, title: "Execute".into(), input: Some(input.into()), cwd: None, paths: vec![], background: true } }
}
fn operation(field: OperationField) -> Leaf {
    Leaf::Operation { index: 0, field, part: 0 }
}

#[test]
fn followup_late_delivery_updates_evicted_prompt_in_place_and_survives_restart() {
    let tmp = Temp::new();
    let db = tmp.setup();
    let mut s = state();
    let key = NativeId::from("question");
    s.queue_message(0, key.clone(), "Original question".into(), vec![], false);
    event(&mut s, MAIN, AgentEvent::MessageSent { key: key.clone() });
    event(&mut s, MAIN, AgentEvent::MessageUnconfirmed { key: key.clone() });
    commit(&db, &mut s);
    let mut document = syntra_core::document::Document::new(run(db.index(S, MAIN)).metas);
    document.supply(run(db.blocks(S, MAIN, 0..1)).blocks);
    for i in 0..32 {
        event(&mut s, MAIN, AgentEvent::TextFinished { key: format!("line{i}").into(), text: "progress".into() });
    }
    commit(&db, &mut s);
    assert!(s.transcript().block(BlockId(0)).is_none());
    event(&mut s, MAIN, AgentEvent::MessageAccepted { key });
    let batch = s.take_batch().unwrap();
    for change in batch.changes.iter() {
        if let Change::Block { patch, .. } = change {
            document.apply(patch.clone());
        }
    }
    assert!(matches!(&document.block(BlockId(0)).unwrap().body, Body::User { delivery: Delivery::Accepted, .. }));
    let ticket = db.commit(vec![batch], |_, _| {}).unwrap();
    db.flush().unwrap();
    ticket.wait().unwrap();
    drop(db);
    let db = tmp.open();
    assert_eq!(run(db.index(S, MAIN)).metas.len(), 33);
    assert!(matches!(&run(db.blocks(S, MAIN, 0..1)).blocks[0].body, Body::User { text, delivery: Delivery::Accepted, .. } if text.as_ref() == "Original question"));
}

#[test]
fn evicted_answer_keeps_chunks_and_turn_metadata_after_restart() {
    let tmp = Temp::new();
    let db = tmp.setup();
    let mut s = state();
    let turn = NativeId::from("large");
    event(&mut s, MAIN, AgentEvent::TurnStarted { turn: turn.clone(), origin: TurnOrigin::Unknown });
    event(&mut s, MAIN, command("cargo check"));
    let text = "строка ".repeat(60000);
    event(&mut s, MAIN, AgentEvent::TextFinished { key: "answer".into(), text: text.clone().into() });
    commit(&db, &mut s);
    assert!(s.apply(SessionEvent { session: S, connection: C, scope: MAIN, at_ms: 2342020, event: AgentEvent::TurnEnded { turn, outcome: TurnOutcome::Completed } }));
    commit(&db, &mut s);
    drop(db);
    let db = tmp.open();
    let answer = run(db.blocks(S, MAIN, 1..2));
    assert!(matches!(&answer.blocks[0].body,Body::Assistant{complete:true,duration_ms:Some(2342000),summary:Some(stats),..} if stats.started_ms==20 && stats.commands==1 && stats.ended_ms==2342020));
    assert_eq!(run(db.index(S, MAIN)).metas[1].bytes as usize, text.len());
}

#[test]
fn fork_is_atomic_searchable_and_independent_of_the_original() {
    let tmp = Temp::new();
    let db = tmp.setup();
    run(db.bind_external(S, "source".into(), None));
    let mut s = state();
    let child = SessionId(12);
    let mut m = SessionMeta { id: child, ..meta() };
    Arc::make_mut(&mut m.history).forked_from = Some("source".into());
    let draft = Draft { text: "prompt".into(), cursor: 6, revision: 1, ..Default::default() };
    text(&mut s, "open", "pending");
    commit(&db, &mut s);
    assert!(matches!(db.fork_session(S, m.clone(), 1, draft.clone()).unwrap().wait(), Err(Error::InvalidPatch)));
    assert!(matches!(db.load(child).unwrap().wait(), Err(Error::Missing)));
    event(&mut s, MAIN, AgentEvent::TextFinished { key: "open".into(), text: "Original text".into() });
    let large = format!("{}клубника", "a ".repeat(CHUNK_SIZE - 2));
    event(&mut s, MAIN, AgentEvent::TextFinished { key: "second".into(), text: large.clone().into() });
    commit(&db, &mut s);
    let mut wrong = m.clone();
    Arc::make_mut(&mut wrong.history).forked_from = Some("other".into());
    assert!(matches!(db.fork_session(S, wrong, 2, draft.clone()).unwrap().wait(), Err(Error::InvalidPatch)));
    run(db.fork_session(S, m, 2, draft.clone()));
    assert_eq!(run(db.index(child, MAIN)).metas, run(db.index(S, MAIN)).metas);
    assert_eq!(run(db.blocks(child, MAIN, 0..2)).blocks, run(db.blocks(S, MAIN, 0..2)).blocks);
    run(db.bind_external(child, "independent".into(), None));
    run(db.delete_session(S, 1000));
    drop(db);
    let db = tmp.open();
    let saved = run(db.load(child));
    assert_eq!(saved.meta.history.forked_from, Some("source".into()));
    assert_eq!(saved.meta.external_id, Some("independent".into()));
    assert_eq!(saved.draft, draft);
    assert_eq!(run(db.find(child, MAIN, "original")), vec![BlockId(0)]);
    assert_eq!(run(db.find(child, MAIN, "клубника")), vec![BlockId(1)]);
    assert_eq!(run(db.read_leaf(child, MAIN, BlockId(1), Leaf::Text, 0, large.len() as u32)).text.as_ref(), large);
}

#[test]
fn turn_git_survives_reopen_and_never_uses_another_turn() {
    use syntra_core::git::{GitStats, TurnGit};
    let tmp = Temp::new();
    let db = tmp.setup();
    let mut s = state();
    for (n, head) in ["a", "b", "c", ""].into_iter().enumerate() {
        let turn: NativeId = format!("t-{n}").into();
        event(&mut s, MAIN, AgentEvent::TurnStarted { turn: turn.clone(), origin: TurnOrigin::Unknown });
        if !head.is_empty() {
            s.remember_turn_git(&GitStats { worktree: "/repo".into(), baseline: Some(head.repeat(40)), changed: u32::from(n == 1), ..Default::default() });
            s.remember_turn_git(&GitStats { worktree: "/repo".into(), baseline: Some("d".repeat(40)), ..Default::default() });
        }
        event(&mut s, MAIN, AgentEvent::TextFinished { key: format!("a-{n}").into(), text: "answer".into() });
        event(&mut s, MAIN, AgentEvent::TurnEnded { turn, outcome: TurnOutcome::Completed });
    }
    commit(&db, &mut s);
    drop(db);
    let db = tmp.open();
    for (n, head) in ["a", "b", "c"].into_iter().enumerate() {
        assert_eq!(run(db.turn_git(S, BlockId(n as u32))), Some(TurnGit { worktree: "/repo".into(), head: head.repeat(40), dirty: n == 1 }));
    }
    assert_eq!(run(db.turn_git(S, BlockId(3))), None);
}

#[test]
fn turn_usage_joins_the_prompt_and_answer_after_reopening_and_never_leaks_into_next_turn() {
    let tmp = Temp::new();
    let db = tmp.setup();
    let mut s = state();
    let usage = TurnUsage { input: Some(700), output: Some(20), total: Some(720), reasoning: Some(12), cached_input: Some(525), ..Default::default() };
    for n in 0..2 {
        let turn: NativeId = format!("t-{n}").into();
        let key: NativeId = format!("user-{n}").into();
        s.queue_message(0, key.clone(), "question".into(), vec![], false);
        event(&mut s, MAIN, AgentEvent::TurnStarted { turn: turn.clone(), origin: TurnOrigin::User { message: key } });
        event(&mut s, MAIN, AgentEvent::TextFinished { key: format!("answer-{n}").into(), text: "answer".into() });
        event(&mut s, MAIN, AgentEvent::TurnUsage { turn: "t-0".into(), usage });
        event(&mut s, Scope::Worker("child".into()), AgentEvent::TurnUsage { turn: turn.clone(), usage: TurnUsage::default() });
        event(&mut s, MAIN, AgentEvent::TurnEnded { turn, outcome: TurnOutcome::Completed });
    }
    commit(&db, &mut s);
    drop(db);
    let db = tmp.open();
    for index in 0..4 {
        assert_eq!(run(db.usage(S, BlockId(index))), (index < 2).then_some(usage));
    }
    let page = run(db.blocks(S, MAIN, 0..4));
    assert!(matches!(&page.blocks[1].body, Body::Assistant { summary: Some(stats), .. } if stats.usage == Some(usage)));
    assert!(matches!(&page.blocks[3].body, Body::Assistant { summary: Some(stats), .. } if stats.usage.is_none()));

    let tokens = |db: &Store| db.statistics(&syntra_core::statistics::Query { range: syntra_core::statistics::Range::All, ..Default::default() }, &syntra_core::statistics::Task::Load, || false).unwrap().total.tokens;
    assert_eq!(tokens(&db), Some(720));
    let late = TurnUsage { input: Some(30), output: Some(2), total: Some(32), ..Default::default() };
    assert!(s.late_usage(&"t-1".into(), late));
    commit(&db, &mut s);
    drop(db);
    let db = tmp.open();
    for index in 0..4 {
        assert_eq!(run(db.usage(S, BlockId(index))), Some(if index < 2 { usage } else { late }));
    }
    let page = run(db.blocks(S, MAIN, 0..4));
    assert!(matches!(&page.blocks[3].body, Body::Assistant { summary: Some(stats), .. } if stats.usage == Some(late)));
    assert_eq!(tokens(&db), Some(752));
}

#[test]
fn qwen_rewind_preserves_original_and_validates_the_first_turn_even_with_zero_messages() {
    let tmp = Temp::new();
    let db = tmp.open();
    run(db.create_project(project()));
    let source = SessionMeta { provider: ProviderKind::Qwen, ..meta() };
    run(db.create_session(source.clone()));
    run(db.bind_external(S, "origin".into(), None));
    let mut s = state();
    event(&mut s, MAIN, AgentEvent::Ready(SessionReady { external_id: "origin".into(), settings: Default::default(), cwd: "/".into(), executable: None, provider_version: None, capabilities: Default::default() }));
    for (n, prompt) in ["First question", "Second question", "/command"].into_iter().enumerate() {
        let key: NativeId = format!("u-{n}").into();
        let turn: NativeId = format!("turn-{n}").into();
        s.queue_message(3, key.clone(), prompt.into(), vec![], false);
        event(&mut s, MAIN, AgentEvent::MessageSent { key: key.clone() });
        event(&mut s, MAIN, AgentEvent::MessageAccepted { key: key.clone() });
        event(&mut s, MAIN, AgentEvent::TurnStarted { turn: turn.clone(), origin: TurnOrigin::User { message: key } });
        event(&mut s, MAIN, AgentEvent::TextFinished { key: format!("a-{n}").into(), text: format!("answer-{n}").into() });
        event(&mut s, MAIN, AgentEvent::TurnEnded { turn, outcome: TurnOutcome::Completed });
    }
    commit(&db, &mut s);
    let first = run(db.rewind_preview(S, BlockId(1))).unwrap();
    assert_eq!(first.context, "First question");
    assert_eq!((first.point.through, first.point.messages, first.point.native), (0, 0, false));
    let second = run(db.rewind_preview(S, BlockId(2))).unwrap();
    assert_eq!((second.point.through, second.point.messages, second.point.native), (2, 2, true));
    assert_eq!(second.context, "Second question");
    assert!(run(db.rewind_preview(S, BlockId(4))).is_none());
    let child = SessionId(13);
    let make = |point| SessionMeta { id: child, history: Arc::new(SessionHistory { forked_from: Some("origin".into()), branch: Some(point), ..Default::default() }), ..source.clone() };
    let mut stale = first.point.clone();
    stale.turn = "turn-1".into();
    assert!(matches!(db.fork_session(S, make(stale), 0, Draft::default()).unwrap().wait(), Err(Error::InvalidPatch)));
    run(db.fork_session(S, make(first.point), 0, Draft { text: first.context, ..Default::default() }));
    drop(db);
    let db = tmp.open();
    let saved = run(db.load(child));
    assert_eq!(saved.blocks, 0);
    assert_eq!(saved.draft.text, "First question");
    assert_eq!(run(db.load(S)).blocks, 6);
}

#[test]
fn branch_records_each_completed_turn_and_excludes_later_messages_and_live_work() {
    let tmp = Temp::new();
    let db = tmp.setup();
    run(db.bind_external(S, "origin".into(), None));
    let mut s = state();
    for (n, outcome) in [TurnOutcome::Completed, TurnOutcome::Completed, TurnOutcome::Interrupted].into_iter().enumerate() {
        let key: NativeId = format!("u-{n}").into();
        let turn: NativeId = format!("turn-{n}").into();
        s.queue_message(3, key.clone(), format!("question-{n}").into(), vec![], false);
        event(&mut s, MAIN, AgentEvent::TurnStarted { turn: turn.clone(), origin: TurnOrigin::User { message: key } });
        if n == 0 {
            event(&mut s, MAIN, command("running-task"));
        }
        event(&mut s, MAIN, AgentEvent::TextFinished { key: format!("a-{n}").into(), text: format!("answer-{n}").into() });
        event(&mut s, MAIN, AgentEvent::TurnEnded { turn, outcome });
    }
    commit(&db, &mut s);
    drop(db);
    let db = tmp.open();
    let info = run(db.turn(S, BlockId(0), true, false)).unwrap();
    assert_eq!(info.ordinal, 1);
    assert_eq!(info.included, 2);
    assert_eq!(info.point.through, 3);
    assert_eq!(info.point.messages, 2);
    assert!(!info.point.native);
    assert_eq!(info.context, "## You\n\nquestion-0\n\n## Claude\n\nanswer-0\n\n");
    assert_eq!(run(db.turn(S, BlockId(2), false, false)).unwrap().point, info.point);
    let child = SessionId(13);
    let make = |point| SessionMeta { id: child, history: Arc::new(SessionHistory { forked_from: Some("origin".into()), branch: Some(point), ..Default::default() }), ..meta() };
    let failed = run(db.turn(S, BlockId(5), false, false)).unwrap();
    assert!(!failed.completed);
    let mut wrong = info.point.clone();
    wrong.through = 5;
    for point in [wrong, failed.point] {
        assert!(matches!(db.fork_session(S, make(point.clone()), point.messages, Draft::default()).unwrap().wait(), Err(Error::InvalidPatch)));
        assert!(matches!(db.load(child).unwrap().wait(), Err(Error::Missing)));
    }
    run(db.fork_session(S, make(info.point), 2, Draft { text: info.context.clone(), ..Default::default() }));
    run(db.delete_session(S, 20));
    drop(db);
    let db = tmp.open();
    let saved = run(db.load(child));
    assert_eq!(saved.draft.text, info.context);
    assert_eq!(saved.blocks, 2);
    assert!(saved.workers.all().is_empty());
    assert_eq!(run(db.turn(child, BlockId(1), false, false)).unwrap().context, info.context);
    assert!(run(db.find(child, MAIN, "running")).is_empty());
    assert_eq!(run(db.blocks(child, MAIN, 0..10)).blocks.len(), 2);
}

#[test]
fn ordering_coalescing_and_unicode() {
    let tmp = Temp::new();
    let db = tmp.setup();
    let mut s = state();
    text(&mut s, "m", "Здрав");
    commit(&db, &mut s);
    text(&mut s, "m", "ствуйте\n🌍 ");
    let one = s.take_batch().unwrap();
    text(&mut s, "m", "Hello");
    let two = s.take_batch().unwrap();
    let through = two.through;
    let (a, b) = crossbeam_channel::bounded(2);
    let t = db.commit(vec![one.clone(), two.clone()], move |id, rev| a.send((id, rev)).unwrap()).unwrap();
    db.flush().unwrap();
    t.wait().unwrap();
    assert_eq!(b.recv().unwrap(), (S, one.through));
    assert_eq!(b.recv().unwrap(), (S, through));
    let idx = run(db.index(S, MAIN));
    assert_eq!(idx.through, through);
    assert_eq!(idx.metas[0].lines, 2);
    let page = run(db.blocks(S, MAIN, 0..10));
    assert_eq!(page.through, through);
    assert_eq!(page.blocks[0], *s.transcript().block(BlockId(0)).unwrap());
    assert_eq!(run(db.find(S, MAIN, "ЗДРАВСТ HEL")).as_slice(), [BlockId(0)]);
    assert!(run(db.search("здравств", 10))[0].excerpt.contains("Здравствуйте"));
    assert!(run(db.search("рус", 10))[0].block.is_none());
    let part = run(db.read_leaf(S, MAIN, BlockId(0), Leaf::Text, 8, 12));
    assert_eq!(&*part.text, "вствуй");
    let bad = db.commit(vec![two], |_, _| panic!()).unwrap();
    assert!(matches!(db.flush(), Err(Error::Revision { .. })));
    assert!(matches!(bad.wait(), Err(Error::Revision { .. })));
    event(&mut s, MAIN, AgentEvent::TextFinished { key: "m".into(), text: "другое".into() });
    commit(&db, &mut s);
    assert!(run(db.search("hel", 10)).is_empty());
    assert_eq!(run(db.find(S, MAIN, "др")), vec![BlockId(0)]);
    assert_eq!(run(db.index(S, MAIN)).metas[0].lines, 1);
}

#[test]
fn output_spill_and_replacement() {
    let tmp = Temp::new();
    let db = tmp.setup();
    let mut s = state();
    let input = "a".repeat(CHUNK_SIZE + 200);
    event(&mut s, MAIN, command(&input));
    let first = "Ж".repeat(90000);
    event(&mut s, MAIN, AgentEvent::OperationOutput { key: "op".into(), chunk: first.clone().into() });
    commit(&db, &mut s);
    event(&mut s, MAIN, AgentEvent::OperationOutput { key: "op".into(), chunk: " yesterday".into() });
    commit(&db, &mut s);
    let read = |field, from| run(db.read_leaf(S, MAIN, BlockId(0), operation(field), from, 100));
    assert_eq!(read(OperationField::Input, 65530).total, input.len() as u64);
    assert_eq!(read(OperationField::Output, 65535).from, 65536);
    assert_eq!(&*read(OperationField::Output, 180000).text, " yesterday");
    assert_eq!(run(db.blocks(S, MAIN, 0..1)).previews.len(), 2);
    let diff = "diff ".repeat(20000);
    let change = FileChange { path: "test".into(), moved_to: None, kind: ChangeKind::Modify, added: 0, removed: 1, diff: Some(diff.clone().into()) };
    event(
        &mut s,
        MAIN,
        AgentEvent::OperationFinished {
            key: "op".into(), result: OperationResult { streams: None, status: OperationStatus::Failed, exit_code: Some(1), duration_ms: Some(1), changes: vec![change], error: Some("wrong".into()), output: Some("новый результат".into()) }
        },
    );
    commit(&db, &mut s);
    assert!(run(db.search("yest", 10)).is_empty());
    assert_eq!(run(db.find(S, MAIN, "ноВ")), vec![BlockId(0)]);
    assert_eq!(&*read(OperationField::Output, 0).text, "новый результат");
    assert_eq!(&*read(OperationField::Error, 0).text, "wrong");
    assert_eq!(read(OperationField::Diff, 90000).total, diff.len() as u64);
    assert_eq!(&*read(OperationField::Title, 0).text, "Execute");
    let blocks = run(db.blocks(S, MAIN, 0..1));
    let Body::Work(group) = &blocks.blocks[0].body else { panic!() };
    assert_eq!(group.operations[0].output.generation, 1);
    assert_eq!(group.operations[0].output.text, "новый результат");
    assert_eq!(group.operations[0].operation.input.as_ref().unwrap().len(), CHUNK_SIZE);
    assert_eq!(blocks.previews.len(), 2);
}

#[test]
fn crash_at_committed_wal_boundary() {
    let tmp = Temp::new();
    let db = tmp.setup();
    let copy = Temp::new();
    let mut s = state();
    let worker =
        Worker { id: "child".into(), run: 1, kind: WorkerKind::Agent, parent: None, operation: None, title: "sub".into(), role: None, status: WorkerStatus::Running, started_ms: None, ended_ms: None, summary: None, output_path: None, can_stop: true, can_message: true };
    event(&mut s, MAIN, AgentEvent::WorkerUpserted(worker));
    s.queue_message(10, "q".into(), "queued".into(), vec![], false);
    run(db.submit(s.take_batch().unwrap(), 0));
    s.queue_message(11, "u".into(), "sent".into(), vec![], false);
    event(&mut s, MAIN, AgentEvent::MessageSent { key: "u".into() });
    event(&mut s, MAIN, command("arg"));
    event(&mut s, MAIN, AgentEvent::ApprovalRequested(ApprovalRequest { id: ApprovalId { connection: C, serial: 1 }, operation: None, blocking: true, subject: ApprovalSubject::Questions(vec![]), reason: None, options: vec![] }));
    event(&mut s, Scope::Worker("child".into()), AgentEvent::TextDelta { key: "w".into(), text: "child".into() });
    text(&mut s, "m", "saved");
    commit(&db, &mut s);
    text(&mut s, "m", " prefix");
    commit(&db, &mut s);
    let rev = s.revision();
    text(&mut s, "m", " lost");
    for name in ["db", "db-wal"] {
        fs::copy(tmp.0.join(name), copy.0.join(name)).unwrap();
    }
    let recovered = copy.open();
    assert_eq!(recovered.highest_id, C.0);
    let loaded = run(recovered.load(S));
    assert!(loaded.interrupted);
    assert_eq!(loaded.revision, rev);
    assert_eq!(loaded.workers.all()[0].status, WorkerStatus::Lost);
    assert_eq!(loaded.streams, vec![("child".into(), 1)]);
    assert_eq!(loaded.blocks, 6);
    let page = run(recovered.blocks(S, MAIN, 0..10));
    assert!(matches!(&page.blocks[0].body,Body::Work(w) if w.agents.len()==1 && w.agents[0].id.as_str()=="child" && w.agents[0].status==WorkerStatus::Running));
    for b in &page.blocks[1..3] {
        assert!(matches!(b.body, Body::User { delivery: Delivery::Unconfirmed, .. }))
    }
    assert!(matches!(&page.blocks[3].body,Body::Work(w) if w.operations[0].result.status==OperationStatus::Unknown));
    assert!(matches!(page.blocks[4].body, Body::Approval { resolution: Some(ApprovalResolution::Withdrawn), .. }));
    assert!(matches!(&page.blocks[5].body,Body::Assistant{text,complete:true,..} if text=="saved prefix"));
    assert_eq!(page.incomplete, vec![BlockId(5)]);
    let mut resumed = SessionState::new(S, loaded.resume());
    assert!(resumed.take_batch().is_none());
    resumed.queue_message(30, "fresh".into(), "fresh".into(), vec![], false);
    run(recovered.submit(resumed.take_batch().unwrap(), 0));
    assert_eq!(run(recovered.index(S, MAIN)).metas.len(), 7);
}

fn batch(start: u32, count: u32, value: &str) -> Batch {
    let changes = (start..start + count)
        .map(|id| {
            let block = Arc::new(Block { id: BlockId(id), at_ms: 1000, revision: 0, body: Body::Assistant { key: id.to_string().into(), text: value.into(), complete: true, summary: None, duration_ms: None } });
            Change::Block { stream: MAIN, patch: Patch::Put { meta: BlockMeta::of(&block), block } }
        })
        .collect();
    Batch { session: S, from: start as u64, through: (start + count) as u64, changes: Arc::new(changes) }
}
#[test]
#[ignore]
fn find_prefix_cost_by_catalog_size() {
    let tmp = Temp::new();
    let db = tmp.setup();
    for n in 1..=24 {
        let session = if n == 1 { S } else { SessionId(10 + n) };
        if n != 1 {
            run(db.create_session(SessionMeta { id: session, ..meta() }));
        }
        run(db.commit_buffered(vec![Batch { session, ..batch(0, 2000, "alpha two three four five six seven eight nine ten") }]));
        if n == 1 || n == 24 {
            for query in ["a", "alp", "alpha"] {
                let mut timings = Vec::new();
                for _ in 0..20 {
                    let start = Instant::now();
                    let hits = run(db.find(S, MAIN, query));
                    timings.push(start.elapsed());
                    assert_eq!(hits, (0..2000).map(BlockId).collect::<Vec<_>>());
                }
                timings.sort();
                println!("{query}, {n} chats, 2000 hits, p50 {:?}, p95 {:?}", timings[9], timings[18]);
            }
        }
    }
}

#[test]
#[ignore]
fn large_clear_and_neighbouring_drafts() {
    let tmp = Temp::new();
    let db = tmp.setup();
    let other = SessionId(4);
    run(db.create_session(SessionMeta { id: other, ..meta() }));
    for i in 0..100 {
        run(db.commit_buffered(vec![batch(i * 1000, 1000, "oldmarker two three four five six seven eight nine ten")]));
    }
    let start = Instant::now();
    let clear = db.clear_session(S, 100_000).unwrap();
    let mut timings = Vec::new();
    let save = |db: &Store, revision| {
        let start = Instant::now();
        run(db.save_draft(other, Draft { revision, text: format!("draft {revision}"), ..Draft::default() }));
        start.elapsed()
    };
    timings.push(save(&db, 1));
    clear.wait().unwrap();
    println!("clear and first draft {:?}", start.elapsed());
    assert!(run(db.search("oldmarker", 1)).is_empty());
    drop(db);
    let db = tmp.open();
    std::thread::sleep(std::time::Duration::from_secs(2));
    for revision in 2..=200 {
        timings.push(save(&db, revision));
        std::thread::sleep(std::time::Duration::from_millis(27));
    }
    timings.sort();
    println!("draft saves {}, p50 {:?}, p99 {:?}, max {:?}", timings.len(), timings[99], timings[197], timings[199]);
    assert_eq!(run(db.load(other)).draft.text, "draft 200");
    assert!(run(db.search("oldmarker", 1)).is_empty());
}

#[test]
#[ignore]
fn million_words() {
    let tmp = Temp::new();
    let db = tmp.setup();
    let start = Instant::now();
    for i in 0..100 {
        run(db.commit(vec![batch(i * 1000, 1000, "one two three four five six семь восемь девять десять")], |_, _| {}));
    }
    drop(db);
    let elapsed = start.elapsed();
    let size = tmp.path().metadata().unwrap().len();
    let start = Instant::now();
    let db = tmp.open();
    let open = start.elapsed();
    let idx = Instant::now();
    let loaded = run(db.index(S, MAIN));
    let index = idx.elapsed();
    let page = run(db.blocks(S, MAIN, 99970..100000));
    let first = start.elapsed();
    println!("1M words, 100k blocks, {size} bytes, write {elapsed:?}, open {open:?}, index {index:?}, total first viewport {first:?}");
    assert_eq!(loaded.metas.len(), 100000);
    assert_eq!(page.blocks.len(), 30);
    assert!(first.as_millis() < 500);
    assert!(index.as_millis() < 150);
    let view = db.view(1);
    let old = view.search("one", 1000).unwrap();
    let new = view.search("absent", 1).unwrap();
    assert_eq!(run(db.index(S, MAIN)).metas.len(), 100000);
    assert!(matches!(old.wait(), Err(Error::Cancelled)));
    assert!(new.wait().unwrap().is_empty());
    run(db.delete_session(S, 1));
    drop(view);
    drop(db);
    let db = tmp.open();
    let start = Instant::now();
    let mut waits = Vec::new();
    while !matches!(db.load(S).unwrap().wait(), Err(Error::Missing)) {
        let tick = Instant::now();
        db.flush().unwrap();
        waits.push(tick.elapsed());
        assert!(start.elapsed().as_secs() < 90);
        std::thread::sleep(std::time::Duration::from_millis(27));
    }
    waits.sort();
    println!("1M words, erased in {:?}, {} flushes, p50 {:?}, p99 {:?}, maximum {:?}", start.elapsed(), waits.len(), waits[waits.len() / 2], waits[waits.len() * 99 / 100], waits.last().unwrap());
}

#[test]
fn claude_reservation_survives_reopen_until_delivery() {
    let tmp = Temp::new();
    let db = tmp.setup();
    let external = NativeId::from("reserved");
    run(db.bind_external(S, external.clone(), None));
    drop(db);
    let db = tmp.open();
    let mut saved = run(db.load(S)).meta;
    assert!(saved.history.deferred_creation);
    Arc::make_mut(&mut saved.history).deferred_creation = false;
    run(db.set_history(saved, Some(external.clone()), None));
    run(db.bind_external(S, external, None));
    drop(db);
    let db = tmp.open();
    assert!(!run(db.load(S)).meta.history.deferred_creation);
}

#[test]
fn catalog_roundtrip_and_first_contact() {
    let tmp = Temp::new();
    let db = tmp.setup();
    assert!(matches!(Store::open(tmp.path()), Err(Error::Locked)));
    assert!(db.create_session(meta()).unwrap().wait().is_err());
    let facts = local_facts();
    run(db.bind_external(S, "external".into(), facts.clone()));
    let other = SessionMeta { id: SessionId(4), ..meta() };
    run(db.create_session(other));
    assert!(db.bind_external(SessionId(4), "external".into(), facts.clone()).unwrap().wait().is_err());
    assert!(matches!(db.contact(Target::Local, TargetFacts { uid: Some(2), ..facts.clone() }).unwrap().wait(), Err(Error::TargetMismatch(TargetMismatch::User))));
    assert!(matches!(db.bind_external(S, "changed".into(), None).unwrap().wait(), Err(Error::AlreadyBound)));
    run(db.edit_session(S, SessionEdit::Title("Заголовок".into())));
    run(db.edit_session(S, SessionEdit::SuggestedTitle("Ignore".into())));
    run(db.edit_session(S, SessionEdit::Pinned(true)));
    let view = ViewState { read_until: Some(BlockId(7)), bookmarks: [(None, BlockId(3)), (Some("worker".into()), BlockId(4))].into_iter().collect::<std::collections::BTreeSet<_>>().into(), ..Default::default() };
    run(db.save_view(S, 0, view.clone()));
    assert!(matches!(db.save_view(S, 1, ViewState::default()).unwrap().wait(), Err(Error::Revision { .. })));
    run(db.set_icon(ProjectId(1), 2, Some(vec![0, 255])));
    run(db.set_icon(ProjectId(1), 1, None));
    assert!(matches!(db.set_icon(ProjectId(1), 3, Some(vec![0; PAGE_LIMIT + 1])), Err(Error::TooLarge)));
    let mut l = Layout::new();
    let tab = l.open_tab(l.focused(), 0).unwrap();
    l.set_session(tab, Some(S)).unwrap();
    run(db.save_layout(WindowId(9), l.clone()));
    run(db.save_settings(Settings { enter_sends: false, ..Default::default() }));
    let mut quota = syntra_core::quota::QuotaCache::default();
    quota.observe(
        syntra_core::quota::QuotaScope { login: None, provider: ProviderKind::Claude, target: Target::Local },
        500,
        QuotaObservation { account: None, plan: None, availability: QuotaAvailability::Unlimited, buckets: Vec::new(), coverage: QuotaCoverage::Patch, blocked: Some(false) },
    );
    run(db.save_quota(quota.clone()));
    drop(db);
    let db = tmp.open();
    assert!(db.highest_id >= tab.0);
    let snapshot = run(db.snapshot());
    assert_eq!(snapshot.quota, quota);
    assert_eq!(snapshot.targets, vec![(Target::Local, facts.clone())]);
    assert_eq!(snapshot.layouts, vec![(WindowId(9), l)]);
    assert!(!snapshot.settings.enter_sends);
    assert!(snapshot.projects[0].has_icon);
    assert_eq!(run(db.icon(ProjectId(1))).unwrap().original, vec![0, 255]);
    let row = run(db.load(S));
    assert_eq!(row.view, view);
    assert_eq!(row.meta.external_id, Some("external".into()));
    assert_eq!(row.meta.facts.as_deref(), Some(&facts));
    assert_eq!(row.meta.title, "Заголовок");
    assert!(row.meta.pinned);
    assert!(run(db.search("рус", 5)).iter().all(|h| h.session != S));
    assert_eq!(run(db.search("ЗАГ", 5))[0].session, S);
}

#[test]
fn submit_draft_ack_and_rollback() {
    let tmp = Temp::new();
    let db = tmp.setup();
    let mut s = state();
    for (revision, sent) in [(1, 1), (3, 2)] {
        let d = Draft { revision, text: "payload".into(), ..Default::default() };
        run(db.save_draft(S, d.clone()));
        s.queue_message(10, sent.to_string().into(), "body".into(), vec![], false);
        let b = s.take_batch().unwrap();
        let reader = db.view(10);
        let (a, rx) = crossbeam_channel::bounded(1);
        run(db.submit_with(b, sent, move |s, r| {
            let loaded = run(reader.load(s));
            a.send((r, loaded)).unwrap();
        }));
        let (through, record) = rx.recv().unwrap();
        assert_eq!(through, record.revision);
        if sent == 1 {
            assert_eq!(record.draft.text, "");
            run(db.save_draft(S, d));
            assert_eq!(run(db.load(S)).draft.text, "");
        } else {
            assert_eq!(record.draft, d)
        }
    }
    let old = s.revision();
    text(&mut s, "m", "rollback");
    let b = s.take_batch().unwrap();
    let t = db.commit(vec![b.clone(), b], |_, _| panic!()).unwrap();
    assert!(db.flush().is_err());
    assert!(matches!(t.wait(), Err(Error::Revision { .. })));
    assert_eq!(run(db.index(S, MAIN)).through, old);
    assert!(run(db.search("rollback", 5)).is_empty());
}
#[test]
fn deleted_chat_refuses_late_work_and_is_erased_after_the_next_open() {
    let tmp = Temp::new();
    let folder = tmp.0.join("attachments");
    fs::create_dir(&folder).unwrap();
    let file = |path: PathBuf| syntra_core::command::Attachment { source: TargetPath { target: Target::Local, path: path.to_str().unwrap().into() }, media_type: "text/plain".into(), image: false };
    let paste = || format!("{}-paste.png", NativeId::unique().as_str());
    let (sent, drafted, queued) = (folder.join(paste()), folder.join(paste()), folder.join(paste()));
    let (own, plain, shared) = (tmp.0.join(paste()), folder.join("personal.png"), folder.join(paste()));
    let (manual, replaced) = (folder.join(paste()), folder.join(paste()));
    let db = tmp.setup();
    for path in [&sent, &drafted, &queued, &shared, &replaced] {
        fs::write(path, "x").unwrap();
        run(db.register_local_paste(path.clone()));
    }
    for path in [&manual, &plain, &own] {
        fs::write(path, "mine").unwrap();
    }
    fs::write(&replaced, "different contents").unwrap();
    let mut s = state();
    s.queue_message(1, "u".into(), "with files".into(), vec![file(sent.clone()), file(own.clone()), file(plain.clone()), file(shared.clone()), file(manual.clone()), file(replaced.clone())], false);
    text(&mut s, "m", &"keep ".repeat(200_000));
    commit(&db, &mut s);
    let other = SessionId(5);
    run(db.create_session(SessionMeta { id: other, ..meta() }));
    let alias = if cfg!(windows) { shared.to_str().unwrap().to_uppercase().into() } else { shared.clone() };
    run(db.save_draft(other, Draft { revision: 7, attachments: vec![file(alias)], ..Default::default() }));
    let item = QueueItem { answers: None, message: "next".into(), draft: Draft { revision: 80, attachments: vec![file(queued.clone())], ..Default::default() } };
    run(db.edit_session(S, SessionEdit::Queue(QueueEdit::Add(Arc::new(item)))));
    run(db.save_draft(S, Draft { revision: 90, attachments: vec![file(drafted.clone())], ..Default::default() }));
    let t = db.delete_session(S, 100).unwrap();
    text(&mut s, "m", " late");
    let late = db.commit(vec![s.take_batch().unwrap()], |_, _| panic!()).unwrap();
    t.wait().unwrap();
    assert!(matches!(db.flush(), Err(Error::Trashed)));
    assert!(matches!(late.wait(), Err(Error::Trashed)));
    assert_eq!(run(db.snapshot()).sessions.len(), 1);
    assert!(run(db.search("keep", 10)).is_empty());
    assert!(sent.exists());
    drop(db);
    let db = tmp.open();
    let deadline = Instant::now() + std::time::Duration::from_secs(20);
    while !matches!(db.load(S).unwrap().wait(), Err(Error::Missing)) || sent.exists() || drafted.exists() || queued.exists() {
        db.flush().unwrap();
        assert!(Instant::now() < deadline, "the deleted chat is still stored");
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    assert!(own.exists() && plain.exists() && shared.exists());
    assert_eq!(fs::read_to_string(manual).unwrap(), "mine");
    assert_eq!(fs::read_to_string(replaced).unwrap(), "different contents");
    assert_eq!(run(db.load(other)).draft.attachments.len(), 1);
    let sql = rusqlite::Connection::open(tmp.path()).unwrap();
    for table in ["blocks", "parts", "streams", "message_queue", "submissions"] {
        assert_eq!(sql.query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r.get::<_, usize>(0)).unwrap(), 0, "{table}");
    }
    for table in ["history", "drafts", "local_pastes"] {
        assert_eq!(sql.query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r.get::<_, usize>(0)).unwrap(), 1, "{table}");
    }
}

#[test]
fn v4_files_without_proof_of_ownership_are_retained_when_the_project_is_removed() {
    let tmp = Temp::new();
    let folder = tmp.0.join("attachments");
    fs::create_dir(&folder).unwrap();
    let paste = || {
        let path = folder.join(format!("{}-paste.png", NativeId::unique().as_str()));
        fs::write(&path, "image").unwrap();
        syntra_core::command::Attachment { source: TargetPath { target: Target::Local, path: path.to_str().unwrap().into() }, media_type: "image/png".into(), image: true }
    };
    let db = tmp.setup();
    let mut s = state();
    s.queue_message(1, "first".into(), "first".into(), vec![paste()], false);
    commit(&db, &mut s);
    let item = QueueItem { answers: None, message: "next".into(), draft: Draft { revision: 8, attachments: vec![paste()], ..Default::default() } };
    run(db.edit_session(S, SessionEdit::Queue(QueueEdit::Add(Arc::new(item)))));
    run(db.save_draft(S, Draft { revision: 9, attachments: vec![paste()], ..Default::default() }));
    drop(db);
    let sql = rusqlite::Connection::open(tmp.path()).unwrap();
    sql.execute_batch("DROP TABLE finished_turns; DROP TABLE approval_receipts; DROP TABLE paste_sessions; DROP TABLE local_pastes; DROP TABLE removed_projects; UPDATE schema_version SET version=4").unwrap();
    drop(sql);
    let db = tmp.open();
    assert_eq!(run(db.load(S)).draft.queued.len(), 1);
    let sql = rusqlite::Connection::open(tmp.path()).unwrap();
    assert_eq!(sql.query_row("SELECT count(*) FROM local_pastes", [], |r| r.get::<_, usize>(0)).unwrap(), 0);
    assert!(db.delete_project(ProjectId(1)).unwrap().wait().is_err());
    run(db.delete_session(S, 100));
    run(db.delete_project(ProjectId(1)));
    assert!(run(db.snapshot()).projects.is_empty());
    assert!(matches!(db.create_session(SessionMeta { id: SessionId(5), ..meta() }).unwrap().wait(), Err(Error::Missing)));
    assert_eq!(fs::read_dir(&folder).unwrap().count(), 3);
    assert_eq!(sql.query_row("SELECT count(*) FROM message_queue", [], |r| r.get::<_, usize>(0)).unwrap(), 0);
    drop(db);
    let db = tmp.open();
    let deadline = Instant::now() + std::time::Duration::from_secs(10);
    assert!(run(db.snapshot()).projects.is_empty());
    while !matches!(db.load(S).unwrap().wait(), Err(Error::Missing)) {
        assert!(Instant::now() < deadline);
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    assert_eq!(fs::read_dir(&folder).unwrap().count(), 3);
    for table in ["projects", "workspaces", "removed_projects"] {
        assert_eq!(sql.query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r.get::<_, usize>(0)).unwrap(), 0);
    }
}

#[test]
fn rejected_delete_preserves_the_queue_and_draft() {
    let tmp = Temp::new();
    let db = tmp.setup();
    let item = QueueItem { answers: None, message: "next".into(), draft: Draft { revision: 8, text: "queued".into(), ..Default::default() } };
    run(db.edit_session(S, SessionEdit::Queue(QueueEdit::Add(Arc::new(item)))));
    run(db.save_draft(S, Draft { revision: 9, text: "still editing".into(), ..Default::default() }));
    let before = run(db.load(S)).draft;
    let sql = rusqlite::Connection::open(tmp.path()).unwrap();
    sql.execute_batch("CREATE TRIGGER reject_delete BEFORE UPDATE OF deleted_ms ON sessions BEGIN SELECT RAISE(ABORT,'delete failed'); END;").unwrap();
    assert!(matches!(db.delete_session(S, 100).unwrap().wait(), Err(Error::Database(_))));
    drop(db);
    let db = tmp.open();
    assert_eq!(run(db.load(S)).draft, before);
}
#[test]
fn decisions_are_unique_bounded_and_do_not_replay_after_restart() {
    let tmp = Temp::new();
    let db = tmp.setup();
    let record = |serial| Decision { run: "one".into(), session: S, id: ApprovalId { connection: C, serial }, step: DecisionStep::Accepted { action: NativeId::unique(), resolution: ApprovalResolution::Allowed } };
    let mut measurements = Vec::new();
    for serial in 1..=128 {
        let start = Instant::now();
        run(db.decision(record(serial)));
        measurements.push(start.elapsed().as_micros());
    }
    measurements.sort_unstable();
    eprintln!("128 durable approval receipts, p95_us={}", measurements[121]);
    assert!(matches!(db.decision(record(1)).unwrap().wait(), Err(Error::DuplicateMessage)));
    run(db.decision(Decision { step: DecisionStep::Written, ..record(2) }));
    run(db.decision(Decision { step: DecisionStep::Withdrawn, ..record(3) }));
    drop(db);
    let db = tmp.open();
    assert!(matches!(db.decision(record(2)).unwrap().wait(), Err(Error::DuplicateMessage)));
    let sql = rusqlite::Connection::open(tmp.path()).unwrap();
    let stages = sql.prepare("SELECT stage FROM approval_receipts ORDER BY serial LIMIT 3").unwrap().query_map([], |r| r.get::<_, u8>(0)).unwrap().map(|r| r.unwrap()).collect::<Vec<_>>();
    assert_eq!(stages, [0, 1, 2]);
    sql.execute_batch("WITH RECURSIVE n(i) AS (SELECT 129 UNION ALL SELECT i+1 FROM n WHERE i<2048) INSERT INTO approval_receipts(run,session,connection,serial,action,decision) SELECT 'one',3,400,i,CAST(i AS TEXT),1 FROM n;").unwrap();
    run(db.decision(Decision { run: "two".into(), ..record(2) }));
    assert_eq!(sql.query_row("SELECT count(*) FROM approval_receipts", [], |r| r.get::<_, usize>(0)).unwrap(), 2048);
    assert_eq!(sql.query_row("SELECT count(*) FROM approval_receipts WHERE serial=1", [], |r| r.get::<_, usize>(0)).unwrap(), 0);
}

#[test]
fn the_latest_readable_backup_restores_a_profile_upgraded_by_a_newer_version() {
    let tmp = Temp::new();
    assert_eq!(compatible_backup(&tmp.path()), None);
    drop(tmp.setup());
    let upgrade = |to: i64, copy: &str| {
        let sql = rusqlite::Connection::open(tmp.path()).unwrap();
        sql.execute("VACUUM INTO ?", [tmp.0.join(copy).to_str().unwrap()]).unwrap();
        sql.execute("UPDATE schema_version SET version=?", [to]).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(30));
    };
    upgrade(SCHEMA_VERSION, "db.backup.4");
    upgrade(SCHEMA_VERSION + 1, "db.backup.0");
    upgrade(SCHEMA_VERSION + 2, "db.backup.1");
    fs::write(tmp.0.join("db.backup.2"), b"not a database").unwrap();
    fs::write(tmp.0.join("db.backup.old"), b"unrelated").unwrap();
    assert!(matches!(Store::open(tmp.path()), Err(Error::NewerSchema(_))));
    let backup = compatible_backup(&tmp.path()).unwrap();
    assert_eq!(backup, tmp.0.join("db.backup.0"));
    std::thread::sleep(std::time::Duration::from_millis(30));
    let broken = tmp.0.join("db.backup.5");
    fs::copy(&backup, &broken).unwrap();
    let sql = rusqlite::Connection::open(&broken).unwrap();
    let page: usize = sql.query_row("SELECT page_size FROM pragma_page_size", [], |r| r.get(0)).unwrap();
    let root: usize = sql.query_row("SELECT rootpage FROM sqlite_schema WHERE name='sessions'", [], |r| r.get(0)).unwrap();
    drop(sql);
    let mut damaged = fs::read(&broken).unwrap();
    damaged[(root - 1) * page..][..64].fill(0xA5);
    fs::write(&broken, damaged).unwrap();
    let sql = rusqlite::Connection::open(&broken).unwrap();
    assert_eq!(sql.query_row("SELECT version FROM schema_version", [], |r| r.get::<_, i64>(0)).unwrap(), SCHEMA_VERSION);
    drop(sql);
    assert_eq!(compatible_backup(&tmp.path()), Some(backup.clone()));
    let names = || {
        let mut names: Vec<_> = fs::read_dir(&tmp.0).unwrap().map(|entry| entry.unwrap().file_name()).collect();
        names.sort();
        names
    };
    let before = names();
    assert_eq!(compatible_backup(&tmp.path()), Some(backup.clone()));
    assert_eq!(names(), before);
    let aside = tmp.0.join("aside");
    fs::create_dir(&aside).unwrap();
    for name in ["db", "db-wal", "db-shm"] {
        if tmp.0.join(name).exists() {
            fs::rename(tmp.0.join(name), aside.join(name)).unwrap();
        }
    }
    fs::rename(backup, tmp.path()).unwrap();
    let db = tmp.open();
    let restored = run(db.snapshot());
    assert_eq!((restored.projects.len(), restored.sessions.len()), (1, 1));
}

#[test]
fn migrations_backup_newer_and_damage() {
    for version in 0..SCHEMA_VERSION {
        let tmp = Temp::new();
        if version >= 3 {
            drop(tmp.setup());
        }
        let sql = rusqlite::Connection::open(tmp.path()).unwrap();
        if version >= 3 {
            if version < 12 {
                sql.execute_batch("DROP TABLE session_failures").unwrap();
            }
            if version < 10 {
                sql.execute_batch("DROP TABLE icon_sources").unwrap();
            }
            if version < 9 {
                sql.execute_batch("DROP TABLE session_images; DROP TABLE image_blobs").unwrap();
            }
            if version < 8 {
                sql.execute_batch("DROP TABLE queue_edit").unwrap();
            }
            if version < 7 {
                sql.execute_batch("DROP TABLE finished_turns").unwrap();
            }
            if version < 6 {
                sql.execute_batch("DROP TABLE approval_receipts").unwrap();
            }
            if version < 5 {
                sql.execute_batch("DROP TABLE paste_sessions; DROP TABLE local_pastes; DROP TABLE removed_projects").unwrap();
            }
            if version < 4 {
                sql.execute_batch("DROP TABLE message_queue").unwrap();
            }
            sql.execute("UPDATE schema_version SET version=?", [version]).unwrap();
        } else if version >= 1 {
            sql.execute_batch(include_str!("../src/schema.sql")).unwrap();
        }
        if version == 2 {
            sql.execute_batch("CREATE TABLE quota_observations(id INTEGER PRIMARY KEY CHECK(id=1), data BLOB NOT NULL); UPDATE schema_version SET version=2;").unwrap();
        }
        sql.execute_batch("CREATE TABLE sample(n INTEGER);INSERT INTO sample VALUES(42);").unwrap();
        drop(sql);
        drop(tmp.open());
        let copy = rusqlite::Connection::open(tmp.0.join("db.backup.0")).unwrap();
        assert_eq!(copy.query_row("SELECT n FROM sample", [], |r| r.get::<_, i64>(0)).unwrap(), 42);
        assert_eq!(copy.prepare("SELECT data FROM quota_observations").is_ok(), version >= 2);
        if version > 0 {
            assert_eq!(copy.query_row("SELECT version FROM schema_version", [], |r| r.get::<_, i64>(0)).unwrap(), version);
        }
        assert_eq!(copy.prepare("SELECT stage FROM approval_receipts").is_ok(), version >= 6);
        assert_eq!(copy.prepare("SELECT data FROM finished_turns").is_ok(), version >= 7);
        assert_eq!(copy.prepare("SELECT data FROM queue_edit").is_ok(), version >= 8);
        assert_eq!(copy.prepare("SELECT digest FROM session_images").is_ok(), version >= 9);
        assert_eq!(copy.prepare("SELECT source FROM icon_sources").is_ok(), version >= 10);
        assert_eq!(copy.prepare("SELECT data FROM session_failures").is_ok(), version >= 12);
        let sql = rusqlite::Connection::open(tmp.path()).unwrap();
        assert_eq!(sql.query_row("SELECT version FROM schema_version", [], |r| r.get::<_, i64>(0)).unwrap(), SCHEMA_VERSION);
        assert_eq!(sql.query_row("SELECT count(*) FROM approval_receipts", [], |r| r.get::<_, i64>(0)).unwrap(), 0);
        assert_eq!(sql.query_row("SELECT count(*) FROM finished_turns", [], |r| r.get::<_, i64>(0)).unwrap(), 0);
        assert_eq!(sql.query_row("SELECT count(*) FROM session_images", [], |r| r.get::<_, i64>(0)).unwrap(), 0);
        assert_eq!(sql.query_row("SELECT count(*) FROM icon_sources", [], |r| r.get::<_, i64>(0)).unwrap(), 0);
        sql.execute("UPDATE schema_version SET version=99", []).unwrap();
        drop(sql);
        assert!(matches!(Store::open(tmp.path()), Err(Error::NewerSchema(99))));
        let backup = tmp.0.join("db.backup.0");
        assert_eq!(compatible_backup(&tmp.path()), (version > 0).then_some(backup));
    }
    let tmp = Temp::new();
    fs::write(tmp.path(), b"broken sqlite").unwrap();
    let Err(Error::Damaged(path)) = Store::open(tmp.path()) else { panic!() };
    assert_eq!(fs::read(path).unwrap(), b"broken sqlite");
    assert!(!tmp.path().exists());
    drop(tmp.open());
}

#[test]
fn failed_open_releases_profile_before_the_caller_can_retry() {
    let tmp = Temp::new();
    for _ in 0..16 {
        fs::write(tmp.path(), b"broken sqlite").unwrap();
        assert!(matches!(Store::open(tmp.path()), Err(Error::Damaged(_))));
        let lock = fs::File::options().read(true).write(true).open(tmp.0.join("db.lock")).unwrap();
        lock.try_lock().unwrap();
    }
}

#[test]
fn bounded_pages_and_idempotent_put() {
    let tmp = Temp::new();
    let db = tmp.setup();
    let value = "текст ".repeat(10000);
    let initial = batch(0, 40, &value);
    let same = Batch { from: 40, through: 41, ..initial.clone() };
    let t = db.commit(vec![initial, same], |_, _| {}).unwrap();
    db.flush().unwrap();
    t.wait().unwrap();
    let page = run(db.blocks(S, MAIN, 0..40));
    assert!(page.blocks.len() < 40);
    assert!(page.blocks.iter().map(|b| b.weight()).sum::<usize>() <= PAGE_LIMIT);
    assert_eq!(run(db.find(S, MAIN, "тек")), (0..40).map(BlockId).collect::<Vec<_>>());
    let first = run(db.read_leaf(S, MAIN, BlockId(0), Leaf::Text, 65536, 1000));
    assert_eq!(first.total, value.len() as u64);
    assert!(value[first.from as usize..].starts_with(&*first.text));
    assert!(first.text.len() > 990);
}

#[test]
fn independent_commands_and_wal_readers() {
    let tmp = Temp::new();
    let db = tmp.setup();
    let other = SessionId(9);
    run(db.create_session(SessionMeta { id: other, ..meta() }));
    run(db.delete_session(other, 100));
    let stale = db.commit(vec![Batch { session: other, ..batch(0, 1, "stale") }], |_, _| panic!()).unwrap();
    let ok = db.commit(vec![batch(0, 1, "keep")], |_, _| {}).unwrap();
    assert!(matches!(db.flush(), Err(Error::Trashed)));
    assert!(matches!(stale.wait(), Err(Error::Trashed)));
    ok.wait().unwrap();
    let locker = rusqlite::Connection::open(tmp.path()).unwrap();
    locker.execute_batch("BEGIN IMMEDIATE; UPDATE sessions SET revision=999;").unwrap();
    let pending = db.save_draft(S, Draft { revision: 5, ..Default::default() }).unwrap();
    let ticket = db.index(S, MAIN).unwrap();
    let idx = ticket.result.recv_timeout(std::time::Duration::from_secs(1)).unwrap().unwrap();
    assert_eq!(idx.through, 1);
    assert_eq!(idx.metas.len(), 1);
    locker.execute_batch("ROLLBACK").unwrap();
    pending.wait().unwrap();
    assert_eq!(run(db.load(S)).draft.revision, 5);
    assert_eq!(db.pending_bytes(), 0);
}

#[test]
fn invalid_offsets_roll_back_and_empty_output_replaces_every_chunk() {
    let tmp = Temp::new();
    let db = tmp.setup();
    let mut s = state();
    event(&mut s, MAIN, command("arg"));
    event(&mut s, MAIN, AgentEvent::OperationOutput { key: "op".into(), chunk: "obsolete".into() });
    commit(&db, &mut s);
    let from = s.revision();
    let invalid = Batch { session: S, from, through: from + 1, changes: Arc::new(vec![Change::Block { stream: MAIN, patch: Patch::Output { block: BlockId(0), index: 0, operation: "op".into(), generation: 1, at: 1, text: "bad".into() } }]) };
    let t = db.commit(vec![invalid], |_, _| panic!()).unwrap();
    assert!(matches!(db.flush(), Err(Error::InvalidPatch)));
    assert!(matches!(t.wait(), Err(Error::InvalidPatch)));
    assert_eq!(run(db.find(S, MAIN, "obsolete")), vec![BlockId(0)]);
    let result = OperationResult { status: OperationStatus::Succeeded, output: Some("".into()), ..OperationResult::running() };
    event(&mut s, MAIN, AgentEvent::OperationFinished { key: "op".into(), result });
    commit(&db, &mut s);
    assert!(run(db.find(S, MAIN, "obsolete")).is_empty());
    assert_eq!(run(db.read_leaf(S, MAIN, BlockId(0), operation(OperationField::Output), 0, 100)).total, 0);
    let block = run(db.blocks(S, MAIN, 0..1));
    assert!(matches!(&block.blocks[0].body,Body::Work(w) if w.operations[0].output.generation==1));
}
#[test]
fn worker_scopes_and_view_revision() {
    let tmp = Temp::new();
    let db = tmp.setup();
    let mut s = state();
    let child = Scope::Worker("".into());
    event(&mut s, child.clone(), AgentEvent::TextDelta { key: "x".into(), text: "первый".into() });
    text(&mut s, "x", "second");
    let first = s.take_batch().unwrap();
    text(&mut s, "x", " part");
    let next = s.take_batch().unwrap();
    let t = db.commit(vec![first.clone(), next.clone()], |_, _| {}).unwrap();
    db.flush().unwrap();
    t.wait().unwrap();
    let v = ViewState { stream: Some("".into()), ..Default::default() };
    run(db.save_view(S, next.through, v.clone()));
    run(db.save_view(S, first.through, ViewState::default()));
    assert_eq!(run(db.load(S)).view, v);
    assert_eq!(run(db.index(S, child.clone())).through, next.through);
    assert_eq!(run(db.find(S, child.clone(), "пер")), vec![BlockId(0)]);
    assert!(run(db.find(S, MAIN, "пер")).is_empty());
    assert_eq!(run(db.search("пер", 10))[0].stream, child);
    assert_eq!(&*run(db.read_leaf(S, MAIN, BlockId(0), Leaf::Text, 3, 200)).text, "ond part");
}

#[test]
fn timer_flush_large_single_block_and_rewrite() {
    let tmp = Temp::new();
    let db = tmp.setup();
    let value = "z ".repeat(PAGE_LIMIT / 2 + 1);
    let first = batch(0, 1, &value);
    let through = first.through;
    let t = db.commit(vec![first], |_, _| {}).unwrap();
    t.result.recv_timeout(std::time::Duration::from_secs(8)).unwrap().unwrap();
    let append = db.commit(vec![batch(1, 1, "last")], |_, _| {}).unwrap();
    append.result.recv_timeout(std::time::Duration::from_secs(3)).unwrap().unwrap();
    let page = run(db.blocks(S, MAIN, 0..2));
    assert_eq!(page.blocks.len(), 1);
    assert_eq!(page.through, through + 1);
    assert!(matches!(&page.blocks[0].body,Body::Assistant{text,..} if text==&value));
    let repeat = Batch { from: 2, through: 3, ..batch(1, 1, "wrong") };
    let t = db.commit(vec![repeat], |_, _| {}).unwrap();
    db.flush().unwrap();
    t.wait().unwrap();
    assert_eq!(&*run(db.read_leaf(S, MAIN, BlockId(1), Leaf::Text, 0, 20)).text, "last");
}
#[test]
fn migration_rolls_back_without_overwriting_existing_data() {
    let tmp = Temp::new();
    let sql = rusqlite::Connection::open(tmp.path()).unwrap();
    sql.execute_batch("CREATE TABLE workspaces(legacy TEXT);INSERT INTO workspaces VALUES('keep');").unwrap();
    drop(sql);
    assert!(matches!(Store::open(tmp.path()), Err(Error::Database(_))));
    let sql = rusqlite::Connection::open(tmp.path()).unwrap();
    assert!(sql.prepare("SELECT version FROM schema_version").is_err());
    assert_eq!(sql.query_row("SELECT legacy FROM workspaces", [], |row| row.get::<_, String>(0)).unwrap(), "keep");
}

#[test]
fn duplicate_message_after_restart_preserves_draft() {
    let tmp = Temp::new();
    let db = tmp.setup();
    let mut s = state();
    s.queue_message(10, "same".into(), "first".into(), vec![], false);
    run(db.submit(s.take_batch().unwrap(), 1));
    let through = s.revision();
    drop(db);
    let db = tmp.open();
    let draft = Draft { revision: 2, text: "keep".into(), ..Default::default() };
    run(db.save_draft(S, draft.clone()));
    let mut s = SessionState::new(S, run(db.load(S)).resume());
    s.queue_message(20, "same".into(), "second".into(), vec![], false);
    assert!(matches!(db.submit(s.take_batch().unwrap(), 2).unwrap().wait(), Err(Error::DuplicateMessage)));
    let record = run(db.load(S));
    assert_eq!(record.revision, through);
    assert_eq!(record.draft, draft);
}

#[test]
fn busy_database_rejects_submission_without_clearing_draft() {
    let tmp = Temp::new();
    let db = tmp.setup();
    let draft = Draft { revision: 2, text: "survives".into(), ..Default::default() };
    run(db.save_draft(S, draft.clone()));
    let locker = rusqlite::Connection::open(tmp.path()).unwrap();
    locker.execute_batch("BEGIN IMMEDIATE").unwrap();
    let mut s = state();
    s.queue_message(10, "locked".into(), "survives".into(), vec![], false);
    let submit = db.submit_with(s.take_batch().unwrap(), 2, |_, _| panic!()).unwrap();
    assert!(matches!(submit.result.recv_timeout(std::time::Duration::from_secs(2)), Ok(Err(Error::Database(_)))));
    locker.execute_batch("ROLLBACK").unwrap();
    let record = run(db.load(S));
    assert_eq!(record.draft, draft);
    assert_eq!(record.blocks, 0);
}

#[test]
fn upgraded_history_also_blocks_preexisting_message_keys() {
    let tmp = Temp::new();
    let db = tmp.setup();
    let mut s = state();
    s.queue_message(10, "legacy".into(), "payload".into(), vec![], false);
    run(db.submit(s.take_batch().unwrap(), 1));
    drop(db);
    let old = rusqlite::Connection::open(tmp.path()).unwrap();
    old.execute_batch("DROP TABLE finished_turns; DROP TABLE approval_receipts; DROP TABLE submissions; UPDATE schema_version SET version=2").unwrap();
    drop(old);
    let db = tmp.open();
    let mut resumed = SessionState::new(S, run(db.load(S)).resume());
    resumed.queue_message(12, "legacy".into(), "again".into(), vec![], false);
    assert!(matches!(db.submit(resumed.take_batch().unwrap(), 2).unwrap().wait(), Err(Error::DuplicateMessage)));
}

#[test]
fn review_restart_notice_is_a_committable_batch() {
    let tmp = Temp::new();
    let db = tmp.setup();
    let mut s = state();
    event(&mut s, MAIN, AgentEvent::TurnStarted { turn: "old".into(), origin: TurnOrigin::Unknown });
    commit(&db, &mut s);
    drop(db);
    let db = tmp.open();
    let stored = run(db.load(S));
    assert!(stored.interrupted);
    let mut resumed = SessionState::new(S, stored.resume());
    resumed.note(21, "Interrupted");
    run(db.save_interrupted(vec![(S, stored.revision, ViewState::default())], vec![resumed.take_batch().unwrap()]));
    let marked = run(db.load(S));
    assert!(marked.interrupted);
    assert_eq!(marked.revision, stored.revision + 1);
    drop(db);
    let db = tmp.open();
    assert!(!run(db.load(S)).interrupted);
    assert_eq!(run(db.load(S)).blocks, 1);
}

#[test]
fn interrupted_marks_and_notes_are_saved_together_or_not_at_all() {
    let tmp = Temp::new();
    let db = tmp.setup();
    let other = SessionId(4);
    run(db.create_session(SessionMeta { id: other, external_id: Some("other".into()), ..meta() }));
    for id in [S, other] {
        let mut chat = SessionState::new(id, Default::default());
        chat.connecting(C);
        chat.apply(SessionEvent { session: id, connection: C, scope: MAIN, event: AgentEvent::TurnStarted { turn: "open".into(), origin: TurnOrigin::Unknown }, at_ms: 2 });
        run(db.commit_buffered(chat.take_batch().into_iter().collect()));
    }
    drop(db);
    let trigger = |sql: &str| rusqlite::Connection::open(tmp.path()).unwrap().execute_batch(sql).unwrap();
    trigger("CREATE TRIGGER refused BEFORE INSERT ON views WHEN NEW.session=3 BEGIN SELECT RAISE(ABORT,'full'); END");
    let mark = |db: &Store| {
        let mut views = Vec::new();
        let mut notes = Vec::new();
        for id in [S, other] {
            let stored = run(db.load(id));
            views.push((id, stored.revision, ViewState { interrupted: true, ..Default::default() }));
            let mut state = SessionState::new(id, stored.resume());
            state.note(5, "Interrupted");
            notes.extend(state.take_batch());
        }
        db.save_interrupted(views, notes).unwrap().wait()
    };
    let saved = |db: &Store| [S, other].map(|id| run(db.load(id))).map(|s| (s.interrupted, s.view.interrupted, s.blocks));
    let db = tmp.open();
    assert!(mark(&db).is_err());
    assert_eq!(saved(&db), [(true, false, 0); 2]);
    drop(db);
    let db = tmp.open();
    assert_eq!(saved(&db), [(true, false, 0); 2]);
    drop(db);
    trigger("DROP TRIGGER refused");
    let db = tmp.open();
    mark(&db).unwrap();
    drop(db);
    assert_eq!(saved(&tmp.open()), [(false, true, 1); 2]);
}

#[test]
fn randomized_session_store_roundtrip() {
    for seed in [17_u64, 0x5eed, 0x1234abcd, 0xdecafbad] {
        let mut rng = seed;
        let mut next = || {
            rng ^= rng << 13;
            rng ^= rng >> 7;
            rng ^= rng << 17;
            rng
        };
        let tmp = Temp::new();
        let mut db = tmp.setup();
        let worker = Scope::Worker("child".into());
        let mut expected = [Vec::new(), Vec::new()];
        for epoch in 0..4 {
            let connection = ConnectionId(C.0 + epoch);
            let mut s = SessionState::new(S, run(db.load(S)).resume());
            s.connecting(connection);
            let mut batches = Vec::new();
            let turns = 16 + next() % 16;
            let crash = next() % 2 == 0;
            for step in 0..turns {
                let key = NativeId::from(format!("user-{epoch}-{step}"));
                let turn = NativeId::from(format!("turn-{epoch}-{step}"));
                let unfinished = step + 1 == turns && crash;
                let send = |s: &mut SessionState, scope, event| assert!(s.apply(SessionEvent { session: S, connection, scope, event, at_ms: 42 }));
                s.queue_message(41, key.clone(), "question".into(), vec![], false);
                let unconfirmed = unfinished && next() % 2 == 0;
                if !unconfirmed {
                    send(&mut s, MAIN, AgentEvent::TurnStarted { turn: turn.clone(), origin: TurnOrigin::User { message: key.clone() } });
                }
                expected[0].push(Body::User { answers: None, key, text: "question".into(), attachments: vec![], steering: false, delivery: if unconfirmed { Delivery::Unconfirmed } else { Delivery::Accepted } });
                if unconfirmed {
                    break;
                }
                let keys = [NativeId::from(format!("text-{epoch}-{step}")), NativeId::from(format!("child-{epoch}-{step}"))];
                let mut texts = [String::new(), String::new()];
                for _ in 0..(24 + next() % 40) {
                    let r = next();
                    let i = (r % 2) as usize;
                    let scope = if i == 0 { MAIN } else { worker.clone() };
                    let key = keys[i].clone();
                    match r % 11 {
                        0 | 1 => {
                            let before = s.revision();
                            let stale = SessionEvent { session: if i == 0 { S } else { SessionId(9) }, connection: if i == 0 { ConnectionId(connection.0 - 1) } else { connection }, scope, event: AgentEvent::TextDelta { key, text: "stale".into() }, at_ms: 40 };
                            assert!(!s.apply(stale));
                            assert_eq!(s.revision(), before);
                        }
                        2 => {
                            send(&mut s, MAIN, AgentEvent::TurnEnded { turn: "stale".into(), outcome: TurnOutcome::Completed });
                            assert_eq!(s.status().turn.as_ref().unwrap().id, turn);
                        }
                        _ => {
                            let chunk = ["ж", " 🌍", "a\n", "z"][((r >> 8) % 4) as usize];
                            send(&mut s, scope, AgentEvent::TextDelta { key, text: chunk.into() });
                            texts[i].push_str(chunk);
                        }
                    }
                    if next() % 6 == 0 {
                        batches.extend(s.take_batch());
                    }
                    if batches.len() >= 32 && next() % 4 == 0 {
                        run(db.commit_buffered(std::mem::take(&mut batches)));
                    }
                }
                for (i, key) in keys.into_iter().enumerate() {
                    let scope = if i == 0 { MAIN } else { worker.clone() };
                    if !unfinished {
                        if next() % 3 == 0 {
                            texts[i] = format!("snapshot {step}");
                            send(&mut s, scope, AgentEvent::TextFinished { key: key.clone(), text: texts[i].clone().into() });
                        } else {
                            send(&mut s, scope, AgentEvent::TextClosed { key: key.clone() });
                        }
                    }
                    expected[i].push(Body::Assistant {
                        key,
                        text: std::mem::take(&mut texts[i]),
                        complete: true,
                        summary: (i == 0 && !unfinished).then(|| Arc::new(syntra_core::transcript::TurnSummary { started_ms: 42, ended_ms: 179, first_text_ms: Some(0), ..Default::default() })),
                        duration_ms: (i == 0 && !unfinished).then_some(137),
                    });
                }
                if !unfinished {
                    assert!(s.apply(SessionEvent { session: S, connection, scope: MAIN, event: AgentEvent::TurnEnded { turn, outcome: TurnOutcome::Completed }, at_ms: 179 }));
                }
            }
            batches.extend(s.take_batch());
            let through = batches.last().unwrap().through;
            run(db.commit_buffered(batches));
            drop(db);
            db = tmp.open();
            let stored = run(db.load(S));
            assert_eq!(stored.interrupted, crash, "seed {seed} epoch {epoch}");
            if crash {
                run(db.save_interrupted(vec![(S, stored.revision, stored.view.clone())], Vec::new()));
            }
            assert_eq!(stored.revision, through);
            for (i, scope) in [MAIN, worker.clone()].into_iter().enumerate() {
                let page = run(db.blocks(S, scope, 0..u32::MAX));
                assert_eq!(page.through, through);
                assert_eq!(page.blocks.len(), expected[i].len());
                for (index, (block, body)) in page.blocks.iter().zip(&expected[i]).enumerate() {
                    assert_eq!(block.id, BlockId(index as u32));
                    assert_eq!(&block.body, body, "seed {seed} epoch {epoch} stream {i} block {index}");
                }
            }
        }
    }
}

#[test]
fn replacing_a_thread_commits_boundary_and_provenance_together_or_not_at_all() {
    let tmp = Temp::new();
    let db = tmp.setup();
    run(db.bind_external(S, "gone".into(), None));
    let mut m = run(db.load(S)).meta;
    Arc::make_mut(&mut m.history).issue = Some(DisconnectReason::MissingHistory);
    run(db.set_history(m.clone(), Some("gone".into()), None));
    let mut s = state();
    s.note(10, "New thread");
    let boundary = s.take_batch().unwrap();
    let other = SessionMeta { id: SessionId(5), external_id: Some("collision".into()), ..meta() };
    run(db.create_session(other));
    let h = Arc::make_mut(&mut m.history);
    h.issue = None;
    h.previous.push(("gone".into(), None));
    m.external_id = Some("collision".into());
    assert!(db.set_history(m.clone(), Some("gone".into()), Some(boundary.clone())).unwrap().wait().is_err());
    drop(db);
    let db = tmp.open();
    let previous = run(db.load(S));
    assert_eq!(previous.meta.external_id, Some("gone".into()));
    assert_eq!(previous.meta.history.issue, Some(DisconnectReason::MissingHistory));
    assert_eq!(previous.blocks, 0);
    m.external_id = Some("replacement".into());
    run(db.set_history(m.clone(), Some("gone".into()), Some(boundary.clone())));
    assert!(db.set_history(m, Some("gone".into()), Some(boundary)).unwrap().wait().is_err());
    drop(db);
    let db = tmp.open();
    let next = run(db.load(S));
    assert_eq!(next.meta.external_id, Some("replacement".into()));
    assert_eq!(next.meta.history.previous, vec![("gone".into(), None)]);
    assert!(next.meta.history.issue.is_none());
    assert_eq!(next.blocks, 1);
}

#[test]
fn review_metadata_requires_a_distinct_codex_thread_bound_to_the_source_workspace() {
    use syntra_core::records::{ReviewOrigin, SessionHistory};
    let tmp = Temp::new();
    let db = tmp.open();
    run(db.create_project(project()));
    let parent = SessionMeta { provider: ProviderKind::Codex, external_id: Some("main".into()), ..meta() };
    run(db.create_session(parent.clone()));
    let link = ReviewOrigin { parent: parent.id, thread: "main".into() };
    let mut child = SessionMeta { id: SessionId(5), history: Arc::new(SessionHistory { review: Some(link.clone()), ..Default::default() }), external_id: Some("review".into()), ..parent.clone() };
    child.settings.permissions = syntra_core::command::PermissionMode::ReadOnly;
    for invalid in [
        SessionMeta { external_id: parent.external_id.clone(), ..child.clone() },
        SessionMeta { settings: parent.settings.clone(), ..child.clone() },
        SessionMeta { project: ProjectId(99), ..child.clone() },
        SessionMeta { provider: ProviderKind::Claude, ..child.clone() },
    ] {
        assert!(db.create_session(invalid).unwrap().wait().is_err());
    }
    run(db.create_session(child.clone()));
    drop(db);
    let restored = run(tmp.open().snapshot());
    assert_eq!(restored.sessions.len(), 2);
    let review = restored.sessions.iter().find(|v| v.meta.id == child.id).unwrap();
    assert_eq!(review.meta.history.review.as_ref(), Some(&link));
    assert_eq!(review.meta.external_id, child.external_id);
}

#[test]
fn captured_images_are_immutable_deduplicated_and_live_until_the_last_fork_is_removed() {
    let tmp = Temp::new();
    let db = tmp.setup();
    run(db.bind_external(S, "source".into(), None));
    let mut s = state();
    let add = |s: &mut SessionState, key: &str| {
        let image = ImageSource::Stored { session: S, key: key.into(), path: Some("same.png".into()) };
        event(s, MAIN, AgentEvent::ImageViewed { key: key.into(), image, alt: String::new(), operation: None });
    };
    let data = |n: u8| Ok(ImageData { original: vec![n; 100000].into(), preview: Some(ImagePreview { bytes: vec![n; 16], original_size: (500, 300) }) });
    run(db.save_image(S, "first".into(), data(1)));
    add(&mut s, "first");
    add(&mut s, "duplicate");
    add(&mut s, "different");
    commit(&db, &mut s);
    run(db.save_image(S, "duplicate".into(), data(1)));
    run(db.save_image(S, "different".into(), data(2)));
    run(db.save_image(S, "first".into(), data(3)));
    run(db.save_image(S, "orphan".into(), data(4)));
    assert!(matches!(run(db.image(S,"first".into(),true)), StoredImage::Bytes { bytes, original_size: Some((500,300)) } if bytes == [1;16]));
    assert!(matches!(db.missing_image(S, "first".into()).unwrap().wait(), Err(Error::AlreadyBound)));
    let child = SessionId(12);
    let mut m = SessionMeta { id: child, ..meta() };
    Arc::make_mut(&mut m.history).forked_from = Some("source".into());
    run(db.fork_session(S, m, 1, Draft::default()));
    run(db.delete_session(S, 5));
    assert!(matches!(db.image(S, "first".into(), false).unwrap().wait(), Err(Error::Trashed)));
    drop(db);
    let db = tmp.open();
    let sql = rusqlite::Connection::open(tmp.path()).unwrap();
    let count = || sql.query_row("SELECT count(*) FROM image_blobs", [], |r| r.get::<_, usize>(0)).unwrap();
    assert_eq!(count(), 2);
    let blocks = run(db.blocks(child, MAIN, 0..1));
    assert!(matches!(&blocks.blocks[0].body, Body::Work(group) if group.images.len() == 3 && group.images.iter().all(|i|matches!(i.image,ImageSource::Stored{session,..} if session==child))));
    assert!(matches!(run(db.image(child,"first".into(),false)), StoredImage::Bytes { bytes, .. } if bytes == vec![1;100000]));
    assert!(matches!(run(db.image(child,"different".into(),false)), StoredImage::Bytes { bytes, .. } if bytes == vec![2;100000]));
    run(db.delete_session(child, 6));
    drop(db);
    let _db = tmp.open();
    let deadline = Instant::now() + std::time::Duration::from_secs(8);
    while count() != 0 {
        assert!(Instant::now() < deadline);
        std::thread::sleep(std::time::Duration::from_millis(25));
    }
}

#[test]
fn captured_images_keep_payloads_out_of_blocks_and_allow_only_their_own_legacy_recovery() {
    let tmp = Temp::new();
    let db = tmp.setup();
    let mut s = state();
    event(&mut s, MAIN, AgentEvent::Image { key: "inline".into(), image: ImageSource::Encoded { media_type: "image/png".into(), bytes: vec![7; 300000].into() }, alt: String::new() });
    event(&mut s, MAIN, AgentEvent::ImageViewed { key: "old".into(), image: ImageSource::Path("photo.png".into()), alt: String::new(), operation: None });
    commit(&db, &mut s);
    drop(db);
    let db = tmp.open();
    let blocks = run(db.blocks(S, MAIN, 0..2));
    assert!(blocks.blocks[0].weight() < 1024);
    assert!(matches!(run(db.image(S,"embedded/inline".into(),false)), StoredImage::Bytes { bytes, .. } if bytes.len() == 300000));
    let Body::Work(group) = &blocks.blocks[1].body else { unreachable!() };
    let ImageSource::Stored { key, .. } = &group.images[0].image else { unreachable!() };
    assert!(matches!(run(db.image(S,key.clone(),false)), StoredImage::Recover { path, at_ms:20, .. } if path=="photo.png"));
    let other = SessionId(65);
    run(db.create_session(SessionMeta { id: other, ..meta() }));
    assert!(matches!(db.missing_image(other, key.clone()).unwrap().wait(), Err(Error::Missing)));
    assert!(matches!(db.image(other, key.clone(), false).unwrap().wait(), Err(Error::Missing)));
    run(db.save_image(S, key.clone(), Err("missing".into())));
    assert!(matches!(run(db.image(S, key.clone(), false)), StoredImage::Failed(_)));
    assert_eq!(run(db.missing_image(S, key.clone())).at_ms, 20);
    run(db.save_image(S, key.clone(), Ok(ImageData { original: vec![9; 17].into(), preview: None })));
    assert!(matches!(run(db.image(S,key.clone(),false)), StoredImage::Bytes {bytes,..} if bytes==[9;17]));
}

#[test]
fn icon_source_follows_the_image_revision_and_project_lifetime() {
    let tmp = Temp::new();
    let id = project().id;
    let db = tmp.open();
    run(db.create_project(project()));
    run(db.set_icon_source(id, 2, Some(vec![11]), Some(vec![22])));
    run(db.set_icon_source(id, 1, Some(vec![12]), Some(vec![23])));
    drop(db);
    let db = tmp.open();
    assert_eq!(run(db.icon_source(id)), Some(vec![22]));
    run(db.set_icon(id, 3, Some(vec![21])));
    assert_eq!(run(db.icon_source(id)), None);
    run(db.set_icon_source(id, 4, Some(vec![11]), Some(vec![22])));
    run(db.delete_project(id));
    assert_eq!(run(db.icon_source(id)), None);
    assert!(run(db.icon(id)).is_none());
}

#[test]
fn statistics_backfill_skips_inherited_turns_and_clear_only_removes_index() {
    use syntra_core::statistics::{Query, Range, Task};
    let temp = Temp::new();
    let db = temp.setup();
    run(db.bind_external(S, "original".into(), None));
    let mut s = state();
    s.queue_message(0, "prompt".into(), "question".into(), vec![], false);
    event(&mut s, MAIN, AgentEvent::TurnStarted { turn: "id".into(), origin: TurnOrigin::User { message: "prompt".into() } });
    event(&mut s, MAIN, AgentEvent::TextFinished { key: "answer".into(), text: "answer".into() });
    event(&mut s, MAIN, AgentEvent::TurnEnded { turn: "id".into(), outcome: TurnOutcome::Completed });
    commit(&db, &mut s);
    for (parent, source, child, target) in [(S, "original", SessionId(8), "first"), (SessionId(8), "first", SessionId(9), "second")] {
        let mut m = SessionMeta { id: child, ..meta() };
        Arc::make_mut(&mut m.history).forked_from = Some(source.into());
        run(db.fork_session(parent, m, 2, Draft::default()));
        run(db.bind_external(child, target.into(), None));
    }
    drop(db);
    let q = Query { range: Range::All, ..Default::default() };
    for pass in 0..2 {
        let c = rusqlite::Connection::open(temp.path()).unwrap();
        if pass == 0 {
            c.execute("DELETE FROM statistics", []).unwrap();
            c.execute("UPDATE finished_turns SET data=CAST(json_set(data,'$.source','original') AS BLOB)", []).unwrap();
            assert_eq!(c.execute("INSERT INTO finished_turns SELECT session,0,1,x'ff' FROM finished_turns WHERE session=?", [S.0]).unwrap(), 1);
        }
        c.execute("INSERT OR REPLACE INTO statistics_cursor VALUES(1,0,0)", []).unwrap();
        drop(c);
        let db = temp.open();
        let mut r = db.statistics(&q, &Task::Load, || false).unwrap();
        for _ in 0..60 {
            if !r.indexing {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
            r = db.statistics(&q, &Task::Load, || false).unwrap();
        }
        assert!(!r.indexing);
        assert_eq!(r.total.turns, 1);
        assert_eq!(r.history[0].session, S.0);
    }
    let db = temp.open();
    let bad = Query { range: Range::Custom("invalid".into(), "date".into()), ..Default::default() };
    assert!(db.statistics(&bad, &Task::Clear, || false).is_err());
    assert_eq!(db.statistics(&q, &Task::Load, || false).unwrap().total.turns, 1);
    assert_eq!(db.statistics(&q, &Task::Clear, || false).unwrap().total.turns, 0);
    drop(db);
    let db = temp.open();
    assert_eq!(db.statistics(&q, &Task::Load, || false).unwrap().total.turns, 0);
    assert_eq!(run(db.blocks(S, MAIN, 0..2)).blocks.len(), 2);
}

#[test]
fn editor_feedback_projectless_session_restores_without_registering_a_visible_folder() {
    let tmp = Temp::new();
    let db = tmp.setup();
    let mut m = meta();
    for n in [41, 42] {
        m.id = SessionId(100 + n);
        m.workspace = WorkspaceId(n);
        m.project = ProjectId(n);
        m.root.path = tmp.0.join("chats").join(n.to_string()).to_string_lossy().to_string().into();
        assert!(m.projectless());
        run(db.create_session(m.clone()));
    }
    drop(db);
    let snapshot = run(tmp.open().snapshot());
    assert_eq!(snapshot.projects, vec![project()]);
    assert_eq!(snapshot.sessions.iter().filter(|s| s.meta.projectless()).count(), 2);
    assert!(snapshot.sessions.iter().any(|s| s.meta == m));
}

#[test]
fn clear_releases_only_pastes_unused_by_drafts_and_other_chats() {
    let temp = Temp::new();
    let folder = temp.0.join("attachments");
    fs::create_dir(&folder).unwrap();
    let db = temp.setup();
    let paste = || {
        let path = folder.join(format!("{}-paste.png", NativeId::unique().as_str()));
        fs::write(&path, "image").unwrap();
        run(db.register_local_paste(path.clone()));
        let file = syntra_core::command::Attachment { source: TargetPath { target: Target::Local, path: path.to_str().unwrap().into() }, media_type: "image/png".into(), image: true };
        (path, file)
    };
    let (sent, sent_file) = paste();
    let (draft, draft_file) = paste();
    let (shared, shared_file) = paste();
    let mut state = state();
    state.queue_message(1, "message".into(), "history".into(), vec![sent_file, shared_file.clone()], false);
    commit(&db, &mut state);
    let other = SessionId(5);
    run(db.create_session(SessionMeta { id: other, ..meta() }));
    run(db.save_draft(other, Draft { revision: 1, attachments: vec![shared_file], ..Default::default() }));
    run(db.save_draft(S, Draft { revision: 2, attachments: vec![draft_file.clone()], ..Default::default() }));
    run(db.clear_session(S, state.revision()));
    drop(db);
    let db = temp.open();
    let deadline = Instant::now() + std::time::Duration::from_secs(20);
    while sent.exists() {
        assert!(Instant::now() < deadline);
        std::thread::sleep(std::time::Duration::from_millis(25));
    }
    assert!(draft.exists() && shared.exists());
    assert_eq!(run(db.load(S)).draft.attachments, [draft_file]);
}

#[cfg(unix)]
#[test]
fn profile_symlink_allows_only_regular_pastes_in_attachments() {
    use std::os::unix::fs::symlink;
    let temp = Temp::new();
    let actual = temp.0.join("actual");
    let link = temp.0.join("profile");
    fs::create_dir_all(actual.join("attachments")).unwrap();
    symlink(&actual, &link).unwrap();
    let db = Store::open(link.join("db")).unwrap();
    let name = || format!("{}-paste.png", NativeId::unique().as_str());
    let valid = link.join("attachments").join(name());
    fs::write(&valid, "image").unwrap();
    run(db.register_local_paste(valid));
    let outside = temp.0.join(name());
    fs::write(&outside, "other").unwrap();
    let indirect = link.join("attachments").join(name());
    symlink(&outside, &indirect).unwrap();
    for file in [outside, indirect] {
        assert!(matches!(db.register_local_paste(file).unwrap().wait(), Err(Error::InvalidData)));
    }
}

#[test]
fn deferred_clear_is_atomic_and_cleanup_cannot_touch_the_new_history() {
    let temp = Temp::new();
    let db = temp.setup();
    run(db.commit_buffered(vec![batch(0, 600, "clearedterm")]));
    let sql = rusqlite::Connection::open(temp.path()).unwrap();
    sql.execute_batch("CREATE TRIGGER reject_clear BEFORE DELETE ON streams BEGIN SELECT RAISE(ABORT,'rollback'); END").unwrap();
    assert!(db.clear_session(S, 600).unwrap().wait().is_err());
    assert_eq!(run(db.find(S, MAIN, "clearedterm")).len(), 600);
    assert_eq!(run(db.load(S)).revision, 600);
    sql.execute_batch("DROP TRIGGER reject_clear").unwrap();
    run(db.clear_session(S, 600));
    assert_eq!(sql.query_row("SELECT count(*) FROM blocks b JOIN sessions s ON s.id=b.session WHERE s.deleted_ms IS NOT NULL", [], |row| row.get::<_, u32>(0)).unwrap(), 600);
    assert!(run(db.find(S, MAIN, "clearedterm")).is_empty());
    assert!(run(db.search("clearedterm", 1)).is_empty());
    run(db.commit_buffered(vec![Batch { from: 601, through: 602, ..batch(0, 1, "freshterm") }]));
    drop(sql);
    drop(db);
    let db = temp.open();
    let sql = rusqlite::Connection::open(temp.path()).unwrap();
    let deadline = Instant::now() + std::time::Duration::from_secs(20);
    while sql.prepare("SELECT 1 FROM sessions WHERE deleted_ms IS NOT NULL").unwrap().exists([]).unwrap() {
        assert!(Instant::now() < deadline);
        std::thread::sleep(std::time::Duration::from_millis(25));
    }
    assert_eq!(run(db.find(S, MAIN, "freshterm")), [BlockId(0)]);
    assert!(!sql.prepare("PRAGMA foreign_key_check").unwrap().exists([]).unwrap());
}

#[test]
fn clear_forgets_automatic_titles_and_preserves_manual_titles_in_search() {
    let temp = Temp::new();
    let db = temp.setup();
    run(db.edit_session(S, SessionEdit::SuggestedTitle("firsttopic".into())));
    assert_eq!(run(db.search("firsttopic", 10)).len(), 1);
    run(db.clear_session(S, 0));
    assert_eq!(run(db.load(S)).meta.title, "");
    assert!(run(db.search("firsttopic", 10)).is_empty());
    run(db.edit_session(S, SessionEdit::Title("manualtopic".into())));
    run(db.clear_session(S, 1));
    drop(db);
    let db = temp.open();
    assert_eq!(run(db.load(S)).meta.title, "manualtopic");
    assert_eq!(run(db.search("manualtopic", 10))[0].session, S);
}

#[test]
fn snapshot_groups_interleaved_workspaces_in_project_and_workspace_order() {
    let temp = Temp::new();
    let db = temp.setup();
    for id in (4..40).rev() {
        let workspace = |n| Workspace { id: WorkspaceId(n), root: TargetPath { target: Target::Local, path: format!("dir-{n}").into() } };
        run(db.create_project(Project { id: ProjectId(id), order: id as i64, workspaces: vec![workspace(100 + id), workspace(50 + id)], ..project() }));
    }
    let snapshot = run(db.snapshot());
    assert_eq!(snapshot.projects.len(), 37);
    for (id, project) in (4..40).zip(snapshot.projects.iter().skip(1)) {
        assert_eq!(project.id, ProjectId(id));
        assert_eq!(project.workspaces.iter().map(|w| w.id.0).collect::<Vec<_>>(), [50 + id, 100 + id]);
    }
}

#[test]
fn feedback25_clear_is_atomic_preserves_other_chats_and_advances_epoch_after_restart() {
    let tmp = Temp::new();
    let db = tmp.setup();
    let other = SessionId(4);
    run(db.create_session(SessionMeta { id: other, ..meta() }));
    run(db.bind_external(S, "old-thread".into(), None));
    run(db.commit(vec![batch(0, 1, "uniquemarkerxyz"), Batch { session: other, ..batch(0, 1, "keepme") }], |_, _| {}));
    let before = run(db.snapshot()).sessions.into_iter().find(|m| m.meta.id == S).unwrap();
    assert!(db.clear_session(S, 0).unwrap().wait().is_err());
    assert_eq!(run(db.search("uniquemarkerxyz", 10)).len(), 1);
    run(db.clear_session(S, before.revision));
    run(db.save_view(S, before.revision, ViewState { work_duration: Some(777), ..Default::default() }));
    drop(db);
    let db = tmp.open();
    let snapshot = run(db.snapshot());
    assert_eq!(snapshot.sessions.len(), 2);
    let cleared = snapshot.sessions.iter().find(|s| s.meta.id == S).unwrap();
    assert_eq!(cleared.blocks, 0);
    assert!(cleared.view.work_duration.is_none());
    assert_eq!(cleared.revision, before.revision + 1);
    assert!(cleared.meta.external_id.is_none());
    assert_eq!(cleared.meta.root, before.meta.root);
    assert_eq!(cleared.meta.provider, before.meta.provider);
    assert!(run(db.search("uniquemarkerxyz", 10)).is_empty());
    assert_eq!(run(db.search("keepme", 10)).len(), 1);
    run(db.bind_external(S, "new-thread".into(), None));
    run(db.commit(vec![Batch { from: cleared.revision, through: cleared.revision + 1, ..batch(0, 1, "newcontext") }], |_, _| {}));
    assert_eq!(run(db.search("newcontext", 10)).len(), 1);
}

#[test]
fn placements_commit_together_preserve_identity_and_rollback_on_write_error() {
    use syntra_core::records::ChatPlacement;
    let temp = Temp::new();
    let db = temp.setup();
    let second = Project { id: ProjectId(8), name: "Next".into(), workspaces: vec![Workspace { id: WorkspaceId(9), root: TargetPath { target: Target::Local, path: "other".into() } }], order: 2, ..project() };
    run(db.create_project(second.clone()));
    let ids = [S, SessionId(4), SessionId(5), SessionId(6)];
    for id in &ids[1..] {
        run(db.create_session(SessionMeta { id: *id, ..meta() }));
    }
    run(db.bind_external(S, "original".into(), None));
    run(db.save_draft(S, Draft { revision: 1, text: "unsent".into(), ..Default::default() }));
    let before = run(db.load(S));
    let place = |session, project, anchor| ChatPlacement { session, project, anchor };
    run(db.place_chat(place(ids[3], ProjectId(1), Some((S, false)))));
    run(db.place_chat(place(ids[2], second.id, None)));
    run(db.place_chat(place(S, second.id, Some((ids[2], false)))));
    run(db.place_chat(place(ids[1], ProjectId(0), None)));
    run(db.place_chat(place(ids[3], ProjectId(0), Some((ids[1], true)))));
    run(db.order_projects(vec![second.id, ProjectId(1)]));
    run(db.edit_session(S, SessionEdit::Title("renamed".into())));
    let sql = rusqlite::Connection::open(temp.path()).unwrap();
    sql.execute_batch("CREATE TRIGGER reject_move BEFORE UPDATE OF meta ON sessions BEGIN SELECT RAISE(ABORT,'test failure'); END").unwrap();
    let positions = || sql.prepare("SELECT id,project,position FROM sessions ORDER BY id").unwrap().query_map([], |r| Ok((r.get::<_, u64>(0)?, r.get::<_, Option<u64>>(1)?, r.get::<_, u64>(2)?))).unwrap().collect::<rusqlite::Result<Vec<_>>>().unwrap();
    let saved = positions();
    assert!(db.place_chat(place(S, ProjectId(0), Some((ids[1], false)))).unwrap().wait().is_err());
    assert_eq!(positions(), saved);
    sql.execute_batch("DROP TRIGGER reject_move").unwrap();
    assert!(db.place_chat(place(S, ProjectId(0), Some((ids[2], false)))).unwrap().wait().is_err());
    assert_eq!(sql.query_row("SELECT count(*) FROM sessions WHERE project IS NULL", [], |r| r.get::<_, u64>(0)).unwrap(), 2);
    drop(sql);
    drop(db);
    let db = temp.open();
    let after = run(db.load(S));
    assert_eq!(after.draft, before.draft);
    assert_eq!(after.meta, SessionMeta { project: second.id, title: "renamed".into(), titled_by_user: true, ..before.meta });
    let snapshot = run(db.snapshot());
    assert_eq!(snapshot.projects[0].id, second.id);
    let group = |id| snapshot.sessions.iter().filter(|s| s.meta.project == id).map(|s| s.meta.id).collect::<Vec<_>>();
    assert_eq!(group(second.id), [S, ids[2]]);
    assert_eq!(group(ProjectId(0)), [ids[1], ids[3]]);
    assert_eq!(snapshot.sessions.len(), 4);
}

#[test]
fn legacy_isolated_rows_migrate_without_changing_user_projects_or_creation_order() {
    let tmp = Temp::new();
    let db = rusqlite::Connection::open(tmp.path()).unwrap();
    db.execute_batch(include_str!("../src/schema.sql")).unwrap();
    db.execute_batch("INSERT INTO projects VALUES(1,'zapret-hub',0,0,1,0),(41,'',1,1,-9223372036854775808,0)").unwrap();
    let isolated = TargetPath { target: Target::Local, path: "/data/chats/41".into() };
    for (id, p, path) in [(2, 1, root()), (41, 41, isolated.clone())] {
        db.execute("INSERT INTO workspaces VALUES(?,?,?)", (id, p, postcard::to_stdvec(&path).unwrap())).unwrap();
    }
    for (id, created) in [(3, 100), (4, 400), (5, 300), (6, 400)] {
        let mut m = SessionMeta { id: SessionId(id), created_ms: created, ..meta() };
        if id == 5 {
            m.project = ProjectId(41);
            m.workspace = WorkspaceId(41);
            m.root = isolated.clone();
        }
        db.execute("INSERT INTO sessions(id,project,workspace,target,provider,title,meta,active_ms) VALUES(?,?,?,x'','Claude','title',?,?)", (id, m.project.0, m.workspace.0, serde_json::to_vec(&m).unwrap(), 1000 - created)).unwrap();
    }
    drop(db);
    let db = tmp.open();
    run(db.create_session(SessionMeta { id: SessionId(7), created_ms: 999, ..meta() }));
    let snapshot = run(db.snapshot());
    assert_eq!(snapshot.projects.len(), 1);
    assert_eq!(snapshot.projects[0].name, "zapret-hub");
    assert_eq!(snapshot.sessions.iter().filter(|s| !s.meta.projectless()).map(|s| s.meta.id.0).collect::<Vec<_>>(), [4, 6, 3, 7]);
    let isolated_chat = run(db.load(SessionId(5)));
    assert_eq!(isolated_chat.meta.project, ProjectId(0));
    assert_eq!(isolated_chat.meta.root, isolated);
    assert!(db.delete_project(ProjectId(1)).unwrap().wait().is_err());
    let sql = rusqlite::Connection::open(tmp.path()).unwrap();
    assert_eq!(sql.query_row("SELECT count(*) FROM projects", [], |r| r.get::<_, usize>(0)).unwrap(), 1);
    assert!(!sql.prepare("PRAGMA foreign_key_check").unwrap().exists([]).unwrap());
}

#[test]
fn fresh_context_guard_survives_restart_without_changing_the_existing_binary_queue_format() {
    let tmp = Temp::new();
    let db = tmp.setup();
    let draft = Draft { revision: 42, requires_fresh_context: true, text: "followup".into(), ..Default::default() };
    run(db.save_draft(S, draft.clone()));
    drop(db);
    let sql = rusqlite::Connection::open(tmp.path()).unwrap();
    let serialized = postcard::to_stdvec(&("test", 5u64, "previous", Vec::<u8>::new(), 8usize)).unwrap();
    sql.execute("INSERT INTO message_queue VALUES(3,'test',1,8,?)", [serialized]).unwrap();
    drop(sql);
    let mut loaded = run(tmp.open().load(S)).draft;
    let queue = std::mem::take(&mut loaded.queued);
    assert_eq!(loaded, draft);
    assert_eq!(queue.len(), 1);
    assert_eq!(queue[0].draft.revision, 5);
    assert_eq!(queue[0].draft.text, "previous");
    assert!(!queue[0].draft.requires_fresh_context);
}

#[test]
fn the_origin_of_the_model_choice_survives_restart_and_old_drafts_still_load() {
    let tmp = Temp::new();
    let mut db = tmp.setup();
    for (revision, automatic_model) in [(1, Some(true)), (2, Some(false)), (3, None)] {
        let draft = Draft { revision, automatic_model, text: "saved".into(), ..Default::default() };
        run(db.save_draft(S, draft.clone()));
        drop(db);
        db = tmp.open();
        assert_eq!(run(db.load(S)).draft, draft);
    }
    drop(db);
    let sql = rusqlite::Connection::open(tmp.path()).unwrap();
    let old = r#"{"revision":4,"text":"old","attachments":[],"cursor":0,"requires_fresh_context":false}"#;
    assert_eq!(sql.execute("UPDATE drafts SET revision=4,data=?", [old.as_bytes()]).unwrap(), 1);
    drop(sql);
    assert_eq!(run(tmp.open().load(S)).draft, Draft { revision: 4, text: "old".into(), ..Default::default() });
}

#[test]
fn membership_migration_preserves_related_records_and_search_index() {
    let temp = Temp::new();
    let db = temp.setup();
    run(db.bind_external(S, "original".into(), None));
    run(db.commit(vec![batch(0, 3, "migratedhistory")], |_, _| {}));
    let item = QueueItem { answers: None, message: "pending".into(), draft: Draft { revision: 5, text: "in queue".into(), ..Default::default() } };
    run(db.edit_session(S, SessionEdit::Queue(QueueEdit::Add(Arc::new(item)))));
    run(db.save_draft(S, Draft { revision: 6, text: "draft".into(), ..Default::default() }));
    let before = run(db.load(S));
    drop(db);
    let sql = rusqlite::Connection::open(temp.path()).unwrap();
    sql.execute_batch("DROP INDEX chat_position;ALTER TABLE sessions DROP COLUMN position; UPDATE schema_version SET version=12").unwrap();
    drop(sql);
    let db = temp.open();
    let after = run(db.load(S));
    assert_eq!(after.meta, before.meta);
    assert_eq!(after.blocks, 3);
    assert_eq!(after.draft, before.draft);
    assert!(!run(db.search("migratedhistory", 10)).is_empty());
}

#[test]
fn only_finished_kimi_turns_are_imported_and_they_stay_out_of_the_totals() {
    use syntra_core::{
        command::PermissionMode,
        event::TurnUsage,
        records::HistorySource,
        session::TurnRecord,
        statistics::{Query, Range, Task},
        transcript::TurnSummary,
    };
    let tmp = Temp::new();
    let db = tmp.setup();
    let source = HistorySource { session: "session_a".into(), directory: "/work".into(), profile: 1, agent: None };
    let usage = Some(TurnUsage { input: Some(10), output: Some(1), total: Some(11), ..Default::default() });
    let summary = Some(Arc::new(TurnSummary { started_ms: 1000, ended_ms: 2000, usage, ..Default::default() }));
    let turn = |id: &str| Change::Turn(TurnRecord { git: None, turn: id.into(), source: None, first: 0, end: 1, completed: true, usage, summary: summary.clone(), interrupted: false, failed: false, user_prompt: Some(true) });
    let chat = |id: u64, provider| {
        let mut meta = SessionMeta { id: SessionId(id), provider, ..meta() };
        meta.settings.permissions = PermissionMode::Ask;
        Arc::make_mut(&mut meta.history).source = Some(source.clone());
        meta
    };
    let import = |meta: &SessionMeta, turn: Change| {
        let mut batch = Batch { session: meta.id, ..batch(0, 1, "answer") };
        Arc::make_mut(&mut batch.changes).push(turn);
        db.import_session(meta.clone(), vec![batch]).unwrap().wait()
    };
    let kimi = chat(91, ProviderKind::Kimi);
    assert!(import(&chat(90, ProviderKind::Claude), turn("archive/turn/a")).is_err());
    assert!(import(&kimi, turn("live")).is_err());
    import(&kimi, turn("archive/turn/a")).unwrap();
    assert_eq!(db.usage(kimi.id, BlockId(0)).unwrap().wait().unwrap(), usage);
    let query = Query { range: Range::All, ..Default::default() };
    assert_eq!(db.statistics(&query, &Task::Load, || false).unwrap().history_count, 0);

    let linked = |external: Option<&str>, forked: Option<&str>| {
        let mut meta = kimi.clone();
        meta.external_id = external.map(Into::into);
        Arc::make_mut(&mut meta.history).forked_from = forked.map(Into::into);
        db.set_history(meta, None, None).unwrap().wait()
    };
    for (external, forked) in [(Some("session_b"), None), (None, Some("session_b")), (Some("session_a"), Some("session_a"))] {
        assert!(linked(external, forked).is_err());
    }
    linked(None, Some("session_a")).unwrap();
    assert!(linked(Some("session_a"), None).is_err());
}

#[test]
fn qwen_rewind_refuses_to_skip_messages_of_a_lost_turn_and_finds_the_latest_turn() {
    let build = |lost: Option<usize>, rejected: bool| {
        let tmp = Temp::new();
        let db = tmp.open();
        run(db.create_project(project()));
        run(db.create_session(SessionMeta { provider: ProviderKind::Qwen, ..meta() }));
        run(db.bind_external(S, "origin".into(), None));
        let mut s = state();
        let ready = || AgentEvent::Ready(SessionReady { external_id: "origin".into(), settings: Default::default(), cwd: "/".into(), executable: None, provider_version: None, capabilities: Default::default() });
        event(&mut s, MAIN, ready());
        for n in 0..3 {
            let key: NativeId = format!("u-{n}").into();
            let turn: NativeId = format!("turn-{n}").into();
            s.queue_message(3, key.clone(), format!("question {n}").into(), vec![], false);
            event(&mut s, MAIN, AgentEvent::MessageSent { key: key.clone() });
            if rejected && n == 1 {
                event(&mut s, MAIN, AgentEvent::CommandRejected { message: Some(key), reason: syntra_core::command::RejectReason::Refused, detail: None });
                continue;
            }
            event(&mut s, MAIN, AgentEvent::MessageAccepted { key: key.clone() });
            event(&mut s, MAIN, AgentEvent::TurnStarted { turn: turn.clone(), origin: TurnOrigin::User { message: key } });
            event(&mut s, MAIN, AgentEvent::TextFinished { key: format!("a-{n}").into(), text: format!("answer {n}").into() });
            if lost == Some(n) {
                event(&mut s, MAIN, AgentEvent::Disconnected { reason: DisconnectReason::ProcessExited, detail: "lost".into(), resumable: true });
                s.connecting(C);
                event(&mut s, MAIN, ready());
            } else {
                event(&mut s, MAIN, AgentEvent::TurnEnded { turn, outcome: TurnOutcome::Completed });
            }
        }
        event(&mut s, MAIN, AgentEvent::Notice { severity: Severity::Warning, text: "could not switch".into(), detail: None });
        commit(&db, &mut s);
        let blocks = run(db.load(S)).blocks;
        let page = run(db.blocks(S, MAIN, 0..blocks));
        let found: Vec<_> = (0..3)
            .map(|n| {
                let block = page.blocks.iter().find(|b| matches!(&b.body, Body::User { text, .. } if text.as_ref() == format!("question {n}"))).unwrap().id;
                run(db.rewind_preview(S, block)).map(|p| (p.point.through, p.point.messages))
            })
            .collect();
        let latest = run(db.latest_turn(S)).map(|block| {
            assert!(run(db.rewind_preview(S, BlockId(blocks - 1))).is_none());
            let turn = run(db.turn(S, block, true, false)).unwrap();
            (turn.ordinal, turn.completed)
        });
        (found, latest)
    };
    assert_eq!(build(None, false), (vec![Some((0, 0)), Some((2, 2)), Some((4, 4))], Some((3, true))));
    assert_eq!(build(Some(0), false), (vec![None, None, Some((5, 4))], Some((3, true))));
    assert_eq!(build(Some(1), false), (vec![Some((0, 0)), None, None], Some((3, true))));
    assert_eq!(build(Some(2), false), (vec![Some((0, 0)), Some((2, 2)), None], Some((3, false))));
    let (found, latest) = build(None, true);
    assert!(found[0].is_some() && found[2].is_some() && latest == Some((2, true)));
}

#[test]
fn continued_qwen_import_records_its_own_native_thread() {
    let tmp = Temp::new();
    let db = tmp.open();
    run(db.create_project(project()));
    let source = HistorySource { session: "archive".into(), directory: "/".into(), profile: 1, agent: None };
    run(db.create_session(SessionMeta { provider: ProviderKind::Qwen, history: Arc::new(SessionHistory { source: Some(source), ..Default::default() }), ..meta() }));
    assert!(!run(db.load(S)).meta.history.qwen_native);
    run(db.bind_external(S, "fresh".into(), None));
    drop(db);
    let saved = run(tmp.open().load(S)).meta;
    assert!(saved.history.qwen_native && saved.history.source.is_some() && saved.external_id == Some("fresh".into()));
}
