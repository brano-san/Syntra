use crate::*;
use rusqlite::{ErrorCode, OpenFlags};
use std::{
    fs::{self, File, TryLockError},
    path::Path,
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use syntra_core::workers::Workers;

const MIGRATIONS: &[&str] = &[
    include_str!("schema.sql"),
    "CREATE TABLE quota_observations(id INTEGER PRIMARY KEY CHECK(id=1), data BLOB NOT NULL); UPDATE schema_version SET version=2;",
    "CREATE TABLE submissions(session INTEGER REFERENCES sessions ON DELETE CASCADE, message TEXT, PRIMARY KEY(session,message)) WITHOUT ROWID; UPDATE schema_version SET version=3;",
    "CREATE TABLE IF NOT EXISTS message_queue(session INTEGER REFERENCES sessions ON DELETE CASCADE, message TEXT, ordinal INTEGER NOT NULL, bytes INTEGER NOT NULL, data BLOB NOT NULL, PRIMARY KEY(session,message), UNIQUE(session,ordinal)) WITHOUT ROWID; UPDATE schema_version SET version=4;",
    "CREATE TABLE IF NOT EXISTS local_pastes(name TEXT PRIMARY KEY COLLATE NOCASE, size INTEGER NOT NULL, modified INTEGER NOT NULL) WITHOUT ROWID;
     CREATE TABLE IF NOT EXISTS paste_sessions(session INTEGER REFERENCES sessions ON DELETE CASCADE, name TEXT COLLATE NOCASE REFERENCES local_pastes ON DELETE CASCADE, PRIMARY KEY(session,name)) WITHOUT ROWID;
     CREATE INDEX IF NOT EXISTS paste_name ON paste_sessions(name);
     CREATE TABLE IF NOT EXISTS removed_projects(project INTEGER PRIMARY KEY REFERENCES projects ON DELETE CASCADE);
     UPDATE schema_version SET version=5;",
    "CREATE TABLE approval_receipts(
       run TEXT NOT NULL, session INTEGER NOT NULL REFERENCES sessions ON DELETE CASCADE,
       connection INTEGER NOT NULL, serial INTEGER NOT NULL, action TEXT NOT NULL UNIQUE,
       decision INTEGER NOT NULL CHECK(decision BETWEEN 1 AND 3),
       stage INTEGER NOT NULL DEFAULT 0 CHECK(stage BETWEEN 0 AND 2),
       UNIQUE(run,session,connection,serial));
     UPDATE schema_version SET version=6;",
    "CREATE TABLE IF NOT EXISTS finished_turns(
       session INTEGER REFERENCES sessions ON DELETE CASCADE,
       first_block INTEGER NOT NULL, next_block INTEGER NOT NULL, data BLOB NOT NULL,
       PRIMARY KEY(session, next_block), CHECK(next_block > first_block)) WITHOUT ROWID;
     UPDATE schema_version SET version=7;",
    "CREATE TABLE IF NOT EXISTS queue_edit(
       session INTEGER PRIMARY KEY, message TEXT NOT NULL, data BLOB NOT NULL,
       FOREIGN KEY(session,message) REFERENCES message_queue(session,message) ON DELETE CASCADE);
     UPDATE schema_version SET version=8;",
    "CREATE TABLE IF NOT EXISTS image_blobs(
       digest BLOB PRIMARY KEY CHECK(length(digest)=32),
       original BLOB NOT NULL CHECK(length(original) BETWEEN 1 AND 67108864),
       preview BLOB CHECK(length(preview)<=4194304), width INTEGER, height INTEGER);
     CREATE TABLE IF NOT EXISTS session_images(
       session INTEGER REFERENCES sessions ON DELETE CASCADE,
       image TEXT, owner INTEGER REFERENCES blocks ON DELETE CASCADE,
       digest BLOB REFERENCES image_blobs, failure TEXT,
       PRIMARY KEY(session,image)) WITHOUT ROWID;
     CREATE INDEX IF NOT EXISTS image_owner ON session_images(owner);
     CREATE INDEX IF NOT EXISTS image_digest ON session_images(digest);
     CREATE TRIGGER IF NOT EXISTS remove_image AFTER DELETE ON session_images WHEN old.digest IS NOT NULL BEGIN
       DELETE FROM image_blobs WHERE digest=old.digest AND NOT EXISTS(SELECT 1 FROM session_images WHERE digest=old.digest);
     END;
     UPDATE schema_version SET version=9;",
    "CREATE TABLE IF NOT EXISTS icon_sources(
       project INTEGER PRIMARY KEY REFERENCES icons(project) ON DELETE CASCADE,
       source BLOB NOT NULL CHECK(length(source)<=131072));
     UPDATE schema_version SET version=10;",
    include_str!("statistics/schema.sql"),
    "CREATE TABLE IF NOT EXISTS session_failures(session INTEGER PRIMARY KEY REFERENCES sessions ON DELETE CASCADE, data BLOB NOT NULL);
     UPDATE schema_version SET version=12;",
    include_str!("membership.sql"),
];
pub const SCHEMA_VERSION: i64 = MIGRATIONS.len() as i64;

fn suffix(path: &Path, ext: &str) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(ext);
    name.into()
}

pub fn lock(path: &Path) -> Result<File> {
    let file = File::options().read(true).write(true).create(true).truncate(false).open(suffix(path, ".lock"))?;
    file.try_lock().map_err(|e| match e {
        TryLockError::WouldBlock => Error::Locked,
        TryLockError::Error(e) => e.into(),
    })?;
    Ok(file)
}

fn configure(db: &Connection) -> Result<()> {
    db.busy_timeout(Duration::from_millis(300))?;
    db.execute_batch("PRAGMA foreign_keys=ON; PRAGMA cache_size=-4096; PRAGMA mmap_size=0; PRAGMA trusted_schema=OFF;")?;
    db.set_prepared_statement_cache_capacity(64);
    Ok(())
}

pub fn reader(path: &Path) -> Result<Connection> {
    let db = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX)?;
    configure(&db)?;
    Ok(db)
}

pub fn writer(path: &Path) -> Result<(Connection, u64)> {
    match open(path) {
        Err(Error::Database(e)) if matches!(e.sqlite_error_code(), Some(ErrorCode::DatabaseCorrupt | ErrorCode::NotADatabase)) => {
            let damaged = unique(path, "damaged")?;
            fs::rename(path, &damaged)?;
            for ext in ["-wal", "-shm", "-journal"] {
                let from = suffix(path, ext);
                if from.try_exists()? {
                    fs::rename(from, suffix(&damaged, ext))?;
                }
            }
            Err(Error::Damaged(damaged))
        }
        other => other,
    }
}

pub fn compatible_backup(path: &Path) -> Option<PathBuf> {
    let prefix = format!("{}.backup.", path.file_name()?.to_str()?);
    let copies = fs::read_dir(path.parent()?).ok()?.flatten().filter(|entry| entry.file_name().to_str().and_then(|name| name.strip_prefix(&prefix)).is_some_and(|number| number.parse::<u16>().is_ok()));
    let mut dated: Vec<_> = copies.filter_map(|entry| Some((entry.metadata().ok().filter(|meta| meta.is_file())?.modified().ok()?, entry.path()))).collect();
    dated.sort_unstable();
    dated.into_iter().rev().map(|(_, copy)| copy).find(|copy| restorable(copy).unwrap_or(false))
}

fn restorable(copy: &Path) -> Result<bool> {
    let db = reader(copy)?;
    let version: i64 = db.query_row("SELECT version FROM schema_version", [], |row| row.get(0))?;
    if !(1..=SCHEMA_VERSION).contains(&version) {
        return Ok(false);
    }
    let state: String = db.query_row("PRAGMA quick_check(1)", [], |row| row.get(0))?;
    Ok(state == "ok")
}

fn unique(path: &Path, tag: &str) -> Result<PathBuf> {
    for n in 0..1000 {
        let candidate = suffix(path, &format!(".{tag}.{n}"));
        if !candidate.try_exists()? {
            return Ok(candidate);
        }
    }
    Err(Error::BackupNameExhausted)
}

fn open(path: &Path) -> Result<(Connection, u64)> {
    let existing = path.try_exists()? && path.metadata()?.len() > 0;
    let mut db = Connection::open(path)?;
    configure(&db)?;
    let table: bool = db.query_row("SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE name='schema_version')", [], |r| r.get(0))?;
    let version: i64 = if table { db.query_row("SELECT version FROM schema_version", [], |r| r.get(0))? } else { 0 };
    if version > SCHEMA_VERSION {
        return Err(Error::NewerSchema(version));
    }
    if version < 0 {
        return Err(Error::InvalidSchema);
    }
    if existing && version < SCHEMA_VERSION {
        let backup = unique(path, "backup")?;
        db.execute("VACUUM INTO ?", [backup.to_str().ok_or(Error::InvalidData)?])?;
    }
    let mode: String = db.query_row("PRAGMA journal_mode=WAL", [], |r| r.get(0))?;
    if mode != "wal" {
        return Err(Error::WalUnavailable);
    }
    db.execute_batch("PRAGMA synchronous=NORMAL;")?;
    for (i, migration) in MIGRATIONS.iter().enumerate().skip(version as usize) {
        if i == 12 {
            db.pragma_update(None, "foreign_keys", false)?;
        }
        let tx = db.transaction()?;
        tx.execute_batch(migration)?;
        if i == 12 {
            catalog::migrate_isolated(&tx)?;
            if tx.prepare("PRAGMA foreign_key_check")?.exists([])? {
                return Err(Error::InvalidSchema);
            }
        }
        if i == 11 {
            blocks::turns::restore_failures(&tx)?;
        }
        if i == 2 {
            let mut query = tx.prepare("SELECT session,body FROM blocks WHERE kind=0")?;
            let mut rows = query.query([])?;
            let mut insert = tx.prepare("INSERT OR IGNORE INTO submissions VALUES(?,?)")?;
            while let Some(row) = rows.next()? {
                if let syntra_core::transcript::Body::User { key, .. } = blocks::body(row.get_ref(1)?.as_blob().map_err(|_| Error::InvalidData)?)? {
                    insert.execute((row.get::<_, i64>(0)?, key.as_str()))?;
                }
            }
        }
        tx.commit()?;
        if i == 12 {
            db.pragma_update(None, "foreign_keys", true)?;
        }
    }
    let tx = db.transaction()?;
    let highest = tx.query_row("SELECT highest FROM schema_version", [], |r| r.get(0))?;
    tx.execute("UPDATE sessions SET interrupted=0 WHERE interrupted=1", [])?;
    tx.execute("UPDATE sessions SET interrupted=1,turn_open=0 WHERE turn_open=1 OR id IN (SELECT session FROM blocks WHERE pending=1 UNION SELECT session FROM workers WHERE running=1)", [])?;
    tx.execute("UPDATE blocks SET pending=2 WHERE pending=1", [])?;
    tx.execute("DELETE FROM session_images WHERE owner IS NULL", [])?;
    let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |t| t.as_millis() as i64);
    {
        let mut stmt = tx.prepare("SELECT session,data FROM workers WHERE running=1")?;
        let mut rows = stmt.query([])?;
        while let Some(row) = rows.next()? {
            let mut workers: Workers = decode(row.get_ref(1)?.as_blob().map_err(|_| Error::InvalidData)?)?;
            workers.lose(now, |_| true);
            tx.execute("UPDATE workers SET running=0,data=? WHERE session=?", (encode(&workers)?, row.get::<_, i64>(0)?))?;
        }
    }
    tx.commit()?;
    Ok((db, highest))
}
