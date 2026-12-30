use crate::*;
use syntra_core::session::{Batch, Change};
use syntra_core::transcript::{Body, Patch};
use syntra_core::records::QueueDraft;

fn decode_item(bytes: &[u8]) -> Result<QueueItem> {
    let ((message, draft), rest) = postcard::take_from_bytes(bytes)?;
    let answers = if rest.is_empty() { None } else { decode(rest)? };
    Ok(QueueItem { message, draft, answers })
}

pub fn load_edit(db: &Connection, id: SessionId) -> Result<Option<QueueDraft>> {
    let data: Option<Vec<u8>> = db.prepare_cached("SELECT data FROM queue_edit WHERE session=?")?.query_row([id.0], |r| r.get(0)).optional()?;
    data.map(|bytes| decode(&bytes)).transpose()
}

fn reorder(db: &Connection, id: SessionId, message: &MessageId, target: Option<&MessageId>, index: usize) -> Result<()> {
    let mut statement = db.prepare_cached("SELECT message FROM message_queue WHERE session=? ORDER BY ordinal")?;
    let mut order = statement.query_map([id.0], |r| r.get::<_, String>(0))?.collect::<rusqlite::Result<Vec<_>>>()?;
    let from = order.iter().position(|key| key == message.as_str()).ok_or(Error::Missing)?;
    let to = match target {
        Some(key) => order.iter().position(|item| item == key.as_str()).ok_or(Error::Missing)?,
        None => index.min(order.len() - 1),
    };
    let key = order.remove(from);
    order.insert(to, key);
    db.execute("UPDATE message_queue SET ordinal=-ordinal WHERE session=?", [id.0])?;
    let mut update = db.prepare_cached("UPDATE message_queue SET ordinal=? WHERE session=? AND message=?")?;
    for (i, key) in order.iter().enumerate() {
        update.execute((i + 1, id.0, key))?;
    }
    Ok(())
}

pub fn load(db: &Connection, id: SessionId) -> Result<Vec<Arc<QueueItem>>> {
    let mut stmt = db.prepare_cached("SELECT data FROM message_queue WHERE session=? ORDER BY ordinal")?;
    let mut rows = stmt.query([id.0])?;
    let mut items = Vec::new();
    let mut bytes = 0;
    while let Some(row) = rows.next()? {
        let item: QueueItem = decode_item(row.get_ref(0)?.as_blob().map_err(|_| Error::InvalidData)?)?;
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
    let restore = if let QueueEdit::Restore { index, .. } = &edit { Some(*index) } else { None };
    match edit {
        QueueEdit::Add(item) | QueueEdit::Restore { item, .. } => {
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
            if let Some(index) = restore {
                reorder(db, id, &item.message, None, index)
            } else if d.revision == 0 {
                Ok(())
            } else {
                catalog::draft(db, id, Draft { revision: d.revision, ..Default::default() }, true)
            }
        }
        QueueEdit::Remove(message) => remove(&message),
        QueueEdit::Reorder { message, target } => reorder(db, id, &message, Some(&target), 0),
        QueueEdit::Draft(draft) => {
            if draft.text.len() > MAX_QUEUE_TEXT || !draft.text.is_char_boundary(draft.cursor) {
                return Err(Error::InvalidData);
            }
            if db.execute("INSERT INTO queue_edit VALUES(?,?,?) ON CONFLICT(session) DO UPDATE SET data=excluded.data WHERE queue_edit.message=excluded.message", (id.0, draft.message.as_str(), encode(&draft)?))? != 1 {
                return Err(Error::InvalidData);
            }
            Ok(())
        }
        QueueEdit::Finish { message, replacement } => {
            let key = (id.0, message.as_str());
            if db.execute("DELETE FROM queue_edit WHERE session=? AND message=?", key)? != 1
                && (!db.prepare_cached("SELECT 1 FROM message_queue WHERE session=? AND message=?")?.exists(key)? || db.prepare_cached("SELECT 1 FROM queue_edit WHERE session=?")?.exists([id.0])?)
            {
                return Err(Error::Missing);
            }
            if let Some((text, cursor)) = replacement {
                let data: Vec<u8> = db.query_row("SELECT data FROM message_queue WHERE session=? AND message=?", key, |r| r.get(0))?;
                let mut item: QueueItem = decode_item(&data)?;
                let other: usize = db.query_row("SELECT coalesce(sum(bytes),0) FROM message_queue WHERE session=? AND message<>?", key, |r| r.get(0))?;
                if other + text.len() > MAX_QUEUE_TEXT {
                    return Err(Error::TooLarge);
                }
                if !text.is_char_boundary(cursor) || text.trim().is_empty() && item.draft.attachments.is_empty() {
                    return Err(Error::InvalidData);
                }
                item.edit_text(&text, cursor);
                db.execute("UPDATE message_queue SET bytes=?,data=? WHERE session=? AND message=?", (text.len(), encode(&item)?, id.0, message.as_str()))?;
            }
            Ok(())
        }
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
            let mut draft = decode_item(&data)?.draft;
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
    let item: QueueItem = decode_item(&data)?;
    let steering = batch
        .changes
        .iter()
        .find_map(|c| {
            let Change::Block { patch: Patch::Put { block, .. }, .. } = c else { return None };
            let Body::User { key, text, attachments, steering, .. } = &block.body else { return None };
            (key == &item.message && **text == item.draft.text && attachments == &item.draft.attachments).then_some(*steering)
        })
        .ok_or(Error::InvalidPatch)?;
    if db.execute("DELETE FROM message_queue WHERE session=?1 AND message=?2 AND (?3 OR ordinal=(SELECT min(ordinal) FROM message_queue WHERE session=?1)) AND NOT EXISTS(SELECT 1 FROM queue_edit WHERE session=?1 AND message=?2)", (id, message, steering))? != 1 {
        return Err(Error::InvalidPatch);
    }
    Ok(true)
}
