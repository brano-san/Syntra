#![allow(clippy::unwrap_used)]

use super::*;
use std::sync::atomic::{AtomicUsize, Ordering};

fn test_database() -> Connection {
    let db = Connection::open_in_memory().unwrap();
    for migration in MIGRATIONS {
        db.execute_batch(migration).unwrap();
    }
    db
}

fn query_steps(db: &Connection, query: impl FnOnce()) -> usize {
    let steps = Arc::new(AtomicUsize::new(0));
    let count = steps.clone();
    db.progress_handler(
        100,
        Some(move || {
            count.fetch_add(1, Ordering::Relaxed);
            false
        }),
    );
    query();
    db.progress_handler(0, None::<fn() -> bool>);
    steps.load(Ordering::Relaxed)
}

#[test]
fn damaged_catalog_copy_failure_keeps_the_original_row() {
    let db = test_database();
    db.execute("INSERT INTO layouts VALUES(1,x'ff')", []).unwrap();
    assert!(catalog::layout(&db, syntra_core::ids::WindowId(1), syntra_core::layout::Layout::new()).is_err());
    assert!(db.query_row("SELECT data=x'ff' FROM layouts", [], |row| row.get::<_, bool>(0)).unwrap());
}

#[test]
fn workspace_snapshot_does_not_rescan_all_folders_per_project() {
    let db = test_database();
    let root = encode(&syntra_core::target::TargetPath { target: syntra_core::target::Target::Local, path: "folder".into() }).unwrap();
    let measure = |start, end| {
        for id in start..=end {
            db.execute("INSERT INTO projects VALUES(?1,'project',0,0,?1,0)", [id]).unwrap();
            db.execute("INSERT INTO workspaces VALUES(?1,?1,?2)", (id, &root)).unwrap();
        }
        query_steps(&db, || assert_eq!(catalog::snapshot(&db).unwrap().projects.len(), end))
    };
    let small = measure(1, 100);
    let large = measure(101, 400);
    assert!(large < small * 8, "{small} -> {large}");
}

#[test]
fn prefix_search_groups_hits_only_in_the_requested_stream() {
    use syntra_core::event::Scope;
    let db = test_database();
    let add = |session: u64| {
        db.execute("INSERT INTO sessions(id,workspace,target,provider,title,meta,active_ms,position) VALUES(?,1,x'','Claude','',x'',0,1)", [session]).unwrap();
        db.execute(
            "WITH RECURSIVE n(i) AS (SELECT 0 UNION ALL SELECT i+1 FROM n WHERE i<199)
            INSERT INTO blocks(session,stream,block,revision,kind,bytes,lines,words,in_word,at_ms,body,pending) SELECT ?,?,i,0,1,5,1,1,1,0,x'',0 FROM n",
            (session, encode(&Scope::Foreground).unwrap()),
        )
        .unwrap();
        db.execute("INSERT INTO parts(id,owner,leaf,generation,pos) SELECT id,id,-1,0,0 FROM blocks WHERE session=?", [session]).unwrap();
        db.execute("INSERT INTO history(rowid,text) SELECT id,'alpha' FROM blocks WHERE session=?", [session]).unwrap();
    };
    let queries = ["a", "alp", "alpha"];
    let measure = || queries.map(|query| query_steps(&db, || assert_eq!(search::find(&db, SessionId(1), &Scope::Foreground, query).unwrap().len(), 200)));
    add(1);
    let single = measure();
    for id in 2..=24 {
        add(id);
    }
    let many = measure();
    for (small, large) in single.into_iter().zip(many) {
        assert!(large < small * 3, "{single:?} -> {many:?}");
    }
}

#[test]
fn interrupted_backup_never_publishes_a_partial_copy() {
    let path = std::env::temp_dir().join(format!("syntra-backup-{}", SessionId::fresh().0));
    let db = Connection::open(&path).unwrap();
    db.execute_batch("CREATE TABLE sample(data BLOB); INSERT INTO sample VALUES(zeroblob(131072))").unwrap();
    db.progress_handler(1, Some(|| true));
    assert!(backup(&db, &path).is_err());
    assert!(!suffix(&path, ".backup.0").exists());
    db.progress_handler(0, None::<fn() -> bool>);
    backup(&db, &path).unwrap();
    drop(db);
    fs::remove_file(suffix(&path, ".backup.0")).unwrap();
    fs::remove_file(path).unwrap();
}
