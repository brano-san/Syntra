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
    "CREATE TABLE IF NOT EXISTS qwen_cursors(session INTEGER PRIMARY KEY REFERENCES sessions ON DELETE CASCADE, revision INTEGER NOT NULL, data BLOB NOT NULL CHECK(length(data)<=4096));
     UPDATE schema_version SET version=14;",
];
pub const SCHEMA_VERSION: i64 = MIGRATIONS.len() as i64;

fn suffix(path: &Path, ext: &str) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(ext);
    name.into()
}

pub fn lock(path: &Path) -> Result<File> {
    let file = private_options().read(true).create(true).truncate(false).open(suffix(path, ".lock"))?;
    file.try_lock().map_err(|e| match e {
        TryLockError::WouldBlock => Error::Locked,
        TryLockError::Error(e) => e.into(),
    })?;
    Ok(file)
}

fn private_options() -> fs::OpenOptions {
    let mut options = File::options();
    options.write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options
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

pub fn recover(path: &Path, error: Error) -> Error {
    if matches!(&error, Error::Database(e) if matches!(e.sqlite_error_code(), Some(ErrorCode::DatabaseCorrupt | ErrorCode::NotADatabase))) {
        return set_aside(path).map_or_else(|error| error, Error::Damaged);
    }
    error
}

fn set_aside(path: &Path) -> Result<PathBuf> {
    let damaged = unique(path, "damaged")?;
    fs::rename(path, &damaged)?;
    for ext in ["-wal", "-shm", "-journal"] {
        let from = suffix(path, ext);
        if from.try_exists()? {
            fs::rename(from, suffix(&damaged, ext))?;
        }
    }
    Ok(damaged)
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

pub fn backups(database: &Path) -> Result<Vec<HistoryBackup>> {
    let path = std::path::absolute(database)?;
    let prefix = format!("{}.", path.file_name().and_then(|n| n.to_str()).ok_or(Error::InvalidData)?);
    let mut copies = Vec::new();
    for entry in fs::read_dir(path.parent().ok_or(Error::InvalidData)?)? {
        let entry = entry?;
        let name = entry.file_name();
        let Some((kind, suffix)) = name.to_str().and_then(|n| n.strip_prefix(&prefix)).and_then(|n| n.split_once('.')) else { continue };
        let damaged = match kind {
            "backup" => false,
            "damaged" => true,
            _ => continue,
        };
        let Ok(number) = suffix.parse::<u16>() else { continue };
        if number >= 1000 || number.to_string() != suffix || !entry.file_type()?.is_file() {
            continue;
        }
        let metadata = entry.metadata()?;
        let modified_ms = metadata.modified()?.duration_since(UNIX_EPOCH).map_or(0, |time| time.as_millis() as i64);
        copies.push(HistoryBackup { path: entry.path().to_str().ok_or(Error::InvalidData)?.to_owned(), number, damaged, size: metadata.len(), modified_ms });
    }
    copies.sort_by_key(|copy| std::cmp::Reverse((copy.modified_ms, copy.number)));
    Ok(copies)
}

fn discard_pending(database: &Path) -> Result<()> {
    let path = std::path::absolute(database)?;
    let prefix = format!("{}.pending.", path.file_name().and_then(|n| n.to_str()).ok_or(Error::InvalidData)?);
    for entry in fs::read_dir(path.parent().ok_or(Error::InvalidData)?)? {
        let entry = entry?;
        let name = entry.file_name();
        let Some(suffix) = name.to_str().and_then(|n| n.strip_prefix(&prefix)) else { continue };
        let id = ["-journal", "-wal", "-shm"].iter().find_map(|ext| suffix.strip_suffix(ext)).unwrap_or(suffix);
        if trash::generated_id(id) && entry.file_type()?.is_file() {
            fs::remove_file(entry.path())?;
        }
    }
    Ok(())
}

fn write_copy(path: &Path, tag: &str, write: impl FnOnce(&Path) -> Result<()>) -> Result<()> {
    let destination = unique(path, tag)?;
    let temporary = suffix(path, &format!(".pending.{}", syntra_core::ids::NativeId::unique().as_str()));
    private_options().create_new(true).open(&temporary)?;
    let result = (|| {
        write(&temporary)?;
        fs::rename(&temporary, destination)?;
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(temporary);
    }
    result
}

fn backup(db: &Connection, path: &Path) -> Result<()> {
    write_copy(path, "backup", |temporary| {
        db.execute("VACUUM INTO ?", [temporary.to_str().ok_or(Error::InvalidData)?])?;
        Ok(())
    })
}

pub fn preserve_catalog(db: &Connection, row: &rusqlite::Row<'_>, create: &str) -> Result<()> {
    let path = Path::new(db.path().filter(|path| !path.is_empty()).ok_or(Error::InvalidData)?);
    let fields = (0..row.as_ref().column_count()).map(|index| row.get_ref(index).map(rusqlite::types::ToSqlOutput::Borrowed)).collect::<rusqlite::Result<Vec<_>>>()?;
    write_copy(path, "catalog", |temporary| {
        let copy = Connection::open_with_flags(temporary, OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX)?;
        copy.pragma_update(None, "synchronous", "FULL")?;
        copy.execute(create, rusqlite::params_from_iter(fields))?;
        Ok(())
    })
}

pub fn preserve_settings(db: &Connection, data: &[u8]) -> Result<()> {
    use std::io::Write;
    let path = Path::new(db.path().ok_or(Error::InvalidData)?);
    let mut file = private_options().create_new(true).open(unique(path, "settings")?)?;
    file.write_all(data)?;
    file.sync_all()?;
    Ok(())
}

pub fn writer(path: &Path) -> Result<(Connection, u64)> {
    if let Err(error) = discard_pending(path) {
        eprintln!("Syntra: could not clean up interrupted history backups: {error}");
    }
    let existing = path.try_exists()? && path.metadata()?.len() > 0;
    #[cfg(unix)]
    if !existing {
        private_options().create(true).truncate(false).open(path)?;
    }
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
        backup(&db, path)?;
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
                let Ok(bytes) = row.get_ref(1)?.as_blob() else { continue };
                if let Ok(syntra_core::transcript::Body::User { key, .. }) = blocks::body(bytes) {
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
    tx.execute("UPDATE sessions SET interrupted=2,turn_open=0 WHERE turn_open=1 OR id IN (SELECT session FROM blocks WHERE pending=1 UNION SELECT session FROM workers WHERE running=1)", [])?;
    tx.execute("UPDATE blocks SET pending=2 WHERE pending=1", [])?;
    tx.execute("DELETE FROM session_images WHERE owner IS NULL", [])?;
    let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |t| t.as_millis() as i64);
    statistics::begin_coverage(&tx, now)?;
    {
        let mut stmt = tx.prepare("SELECT session,data FROM workers WHERE running=1")?;
        let mut rows = stmt.query([])?;
        while let Some(row) = rows.next()? {
            let Ok(bytes) = row.get_ref(1)?.as_blob() else { continue };
            let Ok(mut workers) = decode::<Workers>(bytes) else { continue };
            workers.lose(now, |_| true);
            tx.execute("UPDATE workers SET running=0,data=? WHERE session=?", (encode(&workers)?, row.get::<_, i64>(0)?))?;
        }
    }
    tx.commit()?;
    Ok((db, highest))
}

#[cfg(test)]
mod tests;
