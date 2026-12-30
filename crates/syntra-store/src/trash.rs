use crate::*;
use syntra_core::command::Attachment;
use std::{
    fs,
    io::ErrorKind,
    path::Path,
    time::{Duration, Instant},
};

const BLOCKS: usize = 256;
const PARTS: usize = BLOCKS + 1;
const FILES: usize = 16;

fn folder(db: &Connection) -> Result<PathBuf> {
    Ok(std::path::absolute(Path::new(db.path().ok_or(Error::InvalidData)?).with_file_name("attachments"))?)
}

fn paste_name(name: &str) -> bool {
    name.strip_suffix("-paste.png").is_some_and(generated_id)
}

pub(crate) fn generated_id(id: &str) -> bool {
    id.len() == 36
        && id.bytes().enumerate().all(|(i, b)| match i {
            8 | 13 | 18 | 23 => b == b'-',
            14 => b == b'4',
            19 => matches!(b, b'8' | b'9' | b'a' | b'b'),
            _ => b.is_ascii_hexdigit() && !b.is_ascii_uppercase(),
        })
}

fn stamp(file: &Path) -> Result<(u64, i64)> {
    let metadata = file.symlink_metadata()?;
    if !metadata.is_file() {
        return Err(Error::InvalidData);
    }
    let modified = metadata.modified()?.duration_since(std::time::UNIX_EPOCH).map_err(|_| Error::InvalidData)?;
    Ok((metadata.len(), i64::try_from(modified.as_nanos()).map_err(|_| Error::InvalidData)?))
}

pub fn register(db: &Connection, file: &Path) -> Result<()> {
    let name = file.file_name().and_then(|n| n.to_str()).filter(|n| paste_name(n)).ok_or(Error::InvalidData)?;
    let expected = folder(db)?;
    let parent = file.parent().ok_or(Error::InvalidData)?;
    if parent != expected && parent.canonicalize()? != expected.canonicalize()? {
        return Err(Error::InvalidData);
    }
    let (size, modified) = stamp(file)?;
    db.execute("INSERT INTO local_pastes VALUES(?,?,?)", (name, size, modified))?;
    Ok(())
}

pub fn clear(db: &Connection, session: SessionId) -> Result<()> {
    let draft = catalog::load_draft(db, session)?;
    db.execute("DELETE FROM paste_sessions WHERE session=?", [session.0])?;
    remember(db, session, &draft.attachments)?;
    let large = db.prepare_cached("SELECT 1 FROM blocks b LEFT JOIN parts p ON p.owner=b.id WHERE b.session=? LIMIT 1 OFFSET ?")?.exists((session.0, BLOCKS))?;
    if large {
        let removed = SessionId::fresh();
        db.execute(
            "INSERT INTO sessions(id,workspace,target,provider,title,meta,active_ms,position,deleted_ms)
             SELECT ?,workspace,target,provider,'',meta,active_ms,position,active_ms FROM sessions WHERE id=?",
            (removed.0, session.0),
        )?;
        high(db, removed.0)?;
        db.execute("UPDATE blocks SET session=? WHERE session=?", (removed.0, session.0))?;
        db.execute("UPDATE session_images SET session=? WHERE session=?", (removed.0, session.0))?;
    } else {
        db.execute("DELETE FROM blocks WHERE session=?", [session.0])?;
        db.execute("DELETE FROM session_images WHERE session=?", [session.0])?;
    }
    Ok(())
}

pub fn remember(db: &Connection, session: SessionId, files: &[Attachment]) -> Result<()> {
    for file in files.iter().filter(|a| a.source.target.is_local()) {
        let path = Path::new(file.source.path.as_ref());
        if let Some(name) = path.file_name().and_then(|n| n.to_str()) {
            db.prepare_cached("INSERT OR IGNORE INTO paste_sessions SELECT ?,name FROM local_pastes WHERE name=?")?.execute((session.0, name))?;
        }
    }
    Ok(())
}

pub struct Trash {
    pub deadline: Instant,
    bulk_delete: bool,
}

impl Trash {
    pub fn found(db: &Connection) -> Result<Option<Self>> {
        db.execute_batch(
            "CREATE TEMP TABLE trash(id INTEGER PRIMARY KEY);
             INSERT INTO trash SELECT id FROM sessions WHERE deleted_ms IS NOT NULL;
             CREATE TEMP TABLE trash_files(name TEXT PRIMARY KEY COLLATE NOCASE) WITHOUT ROWID;
             INSERT INTO trash_files SELECT name FROM local_pastes p WHERE NOT EXISTS(
                SELECT 1 FROM paste_sessions r JOIN sessions s ON s.id=r.session WHERE r.name=p.name AND s.deleted_ms IS NULL
             );",
        )?;
        let history = db.prepare("SELECT 1 FROM trash")?.exists([])?;
        if !history && !db.prepare("SELECT 1 FROM trash_files")?.exists([])? {
            return Ok(None);
        }
        Ok(Some(Self { deadline: Instant::now() + Duration::from_secs(2), bulk_delete: false }))
    }

    pub fn erase_some(&mut self, db: &mut Connection) -> Result<bool> {
        db.pragma_update(None, "synchronous", "NORMAL")?;
        let tx = match db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate) {
            Ok(tx) => tx,
            Err(error) if matches!(error.sqlite_error_code(), Some(rusqlite::ErrorCode::DatabaseBusy | rusqlite::ErrorCode::DatabaseLocked)) => {
                self.deadline = Instant::now() + Duration::from_secs(2);
                return Ok(true);
            }
            Err(error) => return Err(error.into()),
        };
        let session = tx.query_row("SELECT id FROM trash LIMIT 1", [], |r| r.get::<_, u64>(0)).optional()?;
        let more = if let Some(session) = session {
            if !self.bulk_delete {
                tx.execute("INSERT INTO history(history,rank) VALUES('deletemerge',100)", [])?;
                self.bulk_delete = true;
            }
            erase_history(&tx, session)?;
            if !tx.prepare_cached("SELECT 1 FROM trash")?.exists([])? {
                tx.execute("INSERT INTO history(history,rank) VALUES('deletemerge',10)", [])?;
            }
            true
        } else {
            erase_files(&tx)?
        };
        tx.commit()?;
        self.deadline = Instant::now() + Duration::from_millis(6);
        Ok(more)
    }
}

fn erase_files(db: &Connection) -> Result<bool> {
    let mut query = db.prepare_cached("SELECT t.name,p.size,p.modified FROM trash_files t JOIN local_pastes p ON p.name=t.name LIMIT ?")?;
    let files = query.query_map([FILES], |r| Ok((r.get::<_, String>(0)?, r.get::<_, u64>(1)?, r.get::<_, i64>(2)?)))?.collect::<rusqlite::Result<Vec<_>>>()?;
    let folder = folder(db)?;
    for (name, size, modified) in &files {
        db.execute("DELETE FROM trash_files WHERE name=?", [name])?;
        if db.prepare_cached("SELECT 1 FROM paste_sessions WHERE name=?")?.exists([name])? {
            continue;
        }
        match remove_paste(&folder, name, (*size, *modified)) {
            Ok(()) => {}
            Err(Error::Io(error)) if error.kind() == ErrorKind::NotFound => {}
            Err(error) => {
                eprintln!("Syntra: local paste cleanup deferred: {error}");
                continue;
            }
        }
        db.execute("DELETE FROM local_pastes WHERE name=?", [name])?;
    }
    Ok(files.len() == FILES)
}

fn erase_history(db: &Connection, session: u64) -> Result<()> {
    let parts = db.prepare_cached("DELETE FROM parts WHERE id IN (SELECT p.id FROM (SELECT id FROM blocks WHERE session=? ORDER BY stream,block LIMIT ?) b CROSS JOIN parts p ON p.owner=b.id LIMIT ?)")?.execute((session, BLOCKS, PARTS))?;
    if parts == PARTS {
        return Ok(());
    }
    let blocks = db.prepare_cached("DELETE FROM blocks WHERE id IN (SELECT id FROM blocks WHERE session=? ORDER BY stream,block LIMIT ?)")?.execute((session, BLOCKS))?;
    if blocks == BLOCKS {
        return Ok(());
    }
    let keys = db.prepare_cached("DELETE FROM submissions WHERE session=?1 AND message IN (SELECT message FROM submissions WHERE session=?1 LIMIT ?2)")?.execute((session, BLOCKS))?;
    if keys < BLOCKS {
        let project = db.query_row("DELETE FROM sessions WHERE id=? AND deleted_ms IS NOT NULL RETURNING project", [session], |row| row.get::<_, Option<u64>>(0))?;
        db.execute("DELETE FROM projects WHERE id=?1 AND id IN removed_projects AND NOT EXISTS(SELECT 1 FROM sessions WHERE project=?1)", [project])?;
        db.execute("DELETE FROM trash WHERE id=?", [session])?;
    }
    Ok(())
}

fn remove_paste(folder: &Path, name: &str, expected: (u64, i64)) -> Result<()> {
    if !paste_name(name) {
        return Err(Error::InvalidData);
    }
    let dir = folder.symlink_metadata()?;
    if !dir.is_dir() {
        return Err(Error::InvalidData);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
        if dir.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return Err(Error::InvalidData);
        }
    }
    let path = folder.join(name);
    if stamp(&path)? == expected {
        fs::remove_file(path)?;
    }
    Ok(())
}
