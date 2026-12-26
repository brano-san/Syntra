use crate::*;
use syntra_core::session::{Batch, Change};
use syntra_core::transcript::{Body, Patch};

pub fn load(db: &Connection, id: SessionId) -> Result<Vec<Arc<QueueItem>>> {
    let mut stmt = db.prepare_cached("SELECT data FROM message_queue WHERE session=? ORDER BY ordinal")?;
    let mut rows = stmt.query([id.0])?;
    let mut items = Vec::new();
    let mut bytes = 0;
    while let Some(row) = rows.next()? {
        let item: QueueItem = decode(row.get_ref(0)?.as_blob().map_err(|_| Error::InvalidData)?)?;
        bytes += item.draft.text.len();
        if items.len() >= MAX_QUEUE_ITEMS || bytes > MAX_QUEUE_TEXT {
            return Err(Error::TooLarge);
        }
        items.push(Arc::new(item));
    }
    Ok(items)
}

pub fn edit(db: &Connection, meta: &SessionMeta, edit: QueueEdit) -> Result<()> {
    let id = meta.id;
    let remove = |message: &MessageId| {
        if db.execute("DELETE FROM message_queue WHERE session=? AND message=?", (id.0, message.as_str()))? != 1 {
            return Err(Error::Missing);
        }
        Ok(())
    };
    match edit {
        QueueEdit::Add(item) => {
            let d = &item.draft;
            if meta.archived || item.message.as_str().is_empty() || !d.queued.is_empty() || d.attachments.iter().any(|a| a.source.target != meta.root.target) || d.text.trim().is_empty() && d.attachments.is_empty() {
                return Err(Error::InvalidData);
            }
            if db.prepare_cached("SELECT 1 FROM submissions WHERE session=? AND message=? UNION ALL SELECT 1 FROM message_queue WHERE session=? AND message=?")?.exists((id.0, item.message.as_str(), id.0, item.message.as_str()))? {
                return Err(Error::DuplicateMessage);
            }
            let (count, bytes, next): (usize, usize, i64) = db.query_row("SELECT count(*),coalesce(sum(bytes),0),coalesce(max(ordinal),0)+1 FROM message_queue WHERE session=?", [id.0], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
            if count >= MAX_QUEUE_ITEMS || bytes + d.text.len() > MAX_QUEUE_TEXT || d.attachments.len() > 64 {
                return Err(Error::TooLarge);
            }
            db.execute("INSERT INTO message_queue VALUES(?,?,?,?,?)", (id.0, item.message.as_str(), next, d.text.len(), encode(&item)?))?;
            trash::remember(db, id, &d.attachments)?;
            if d.revision == 0 {
                Ok(())
            } else {
                catalog::draft(db, id, Draft { revision: d.revision, ..Default::default() }, true)
            }
        }
        QueueEdit::Remove(message) => remove(&message),
        QueueEdit::Move { message, up } => {
            let at: i64 = db.query_row("SELECT ordinal FROM message_queue WHERE session=? AND message=?", (id.0, message.as_str()), |r| r.get(0))?;
            let sql = if up { "SELECT max(ordinal) FROM message_queue WHERE session=? AND ordinal<?" } else { "SELECT min(ordinal) FROM message_queue WHERE session=? AND ordinal>?" };
            let other = db.query_row(sql, (id.0, at), |r| r.get::<_, Option<i64>>(0))?.ok_or(Error::InvalidData)?;
            for (from, to) in [(at, 0), (other, at), (0, other)] {
                db.execute("UPDATE message_queue SET ordinal=? WHERE session=? AND ordinal=?", (to, id.0, from))?;
            }
            Ok(())
        }
        QueueEdit::Take { message, revision } => {
            let data: Vec<u8> = db.query_row("SELECT data FROM message_queue WHERE session=? AND message=?", (id.0, message.as_str()), |r| r.get(0))?;
            let mut draft = decode::<QueueItem>(&data)?.draft;
            if db.prepare_cached("SELECT 1 FROM drafts WHERE session=? AND revision>=?")?.exists((id.0, revision))? {
                return Err(Error::InvalidData);
            }
            draft.revision = revision;
            catalog::draft(db, id, draft, false)?;
            remove(&message)
        }
    }
}

pub fn consume(db: &Connection, batch: &Batch) -> Result<bool> {
    let message = blocks::queued(batch).ok_or(Error::InvalidPatch)?;
    let id = batch.session.0;
    let data: Option<Vec<u8>> = db.query_row("SELECT data FROM message_queue WHERE session=? AND message=?", (id, message), |r| r.get(0)).optional()?;
    let Some(data) = data else { return Ok(false) };
    let item: QueueItem = decode(&data)?;
    let matches =
        batch.changes.iter().any(|c| matches!(c, Change::Block{patch:Patch::Put{block,..},..} if matches!(&block.body,Body::User{key,text,attachments,steering:false,..} if key==&item.message && **text==item.draft.text && attachments==&item.draft.attachments)));
    if !matches || db.execute("DELETE FROM message_queue WHERE session=? AND message=? AND ordinal=(SELECT min(ordinal) FROM message_queue WHERE session=?)", (id, message, id))? != 1 {
        return Err(Error::InvalidPatch);
    }
    Ok(true)
}
