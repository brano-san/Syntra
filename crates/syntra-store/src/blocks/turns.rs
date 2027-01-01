use super::*;
use syntra_core::{event::ProviderKind, session::TurnRecord};

pub(crate) fn restore_failures(db: &Connection) -> Result<()> {
    use syntra_core::{event::Severity, failure::FailureKind};
    let stream = encode(&Scope::Foreground)?;
    let mut latest = db.prepare(
        "SELECT s.id,t.data FROM sessions s JOIN finished_turns t ON t.session=s.id
         AND t.next_block=(SELECT max(next_block) FROM finished_turns WHERE session=s.id)
         WHERE s.turn_open=0 AND NOT EXISTS(SELECT 1 FROM blocks WHERE session=s.id AND stream=? AND block>=t.next_block AND kind=0)",
    )?;
    let mut rows = latest.query([&stream])?;
    let mut notices = db.prepare("SELECT body FROM blocks WHERE session=? AND stream=? AND block>=? AND block<? AND kind=6 ORDER BY block DESC LIMIT 16")?;
    let mut save = db.prepare("INSERT OR IGNORE INTO session_failures VALUES(?,?)")?;
    while let Some(row) = rows.next()? {
        let session = row.get::<_, u64>(0)?;
        let Ok(data) = row.get_ref(1)?.as_blob() else { continue };
        let Ok(turn) = from_record::<TurnRecord>(data) else { continue };
        let legacy = !turn.failed && !turn.completed && !turn.interrupted && from_record::<serde_json::Value>(data).is_ok_and(|record| record.get("failed").is_none());
        if !turn.failed && !legacy {
            continue;
        }
        let mut failure = turn.failed.then_some(FailureKind::Other);
        let mut blocks = notices.query((session, &stream, turn.first, turn.end))?;
        while let Some(block) = blocks.next()? {
            let Ok(bytes) = block.get_ref(0)?.as_blob() else { break };
            let Ok(notice) = body(bytes) else { break };
            if let Body::Notice { severity: Severity::Error, text, .. } | Body::Cybersecurity { severity: Severity::Error, text, .. } = notice {
                let kind = FailureKind::classify(&text);
                failure = Some(kind);
                if !matches!(kind, FailureKind::Other | FailureKind::Provider) {
                    break;
                }
            }
            if legacy {
                break;
            }
        }
        if let Some(failure) = failure {
            save.execute((session, encode(&failure)?))?;
        }
    }
    Ok(())
}

pub(crate) fn insert(db: &Connection, session: SessionId, turn: &TurnRecord) -> Result<()> {
    db.prepare_cached("INSERT INTO finished_turns VALUES(?,?,?,?)")?.execute((session.0, turn.first, turn.end, to_record(turn)?))?;
    Ok(())
}

pub(crate) fn at(db: &Connection, session: SessionId, block: BlockId) -> Result<Option<TurnRecord>> {
    let found =
        db.prepare_cached("SELECT first_block,next_block,data FROM finished_turns WHERE session=? AND next_block>? ORDER BY next_block LIMIT 1")?.query_row((session.0, block.0), |r| Ok((r.get::<_, u32>(0)?, r.get::<_, u32>(1)?, r.get::<_, Vec<u8>>(2)?))).optional()?;
    let Some((first, end, data)) = found else { return Ok(None) };
    let record: TurnRecord = from_record(&data)?;
    if record.first != first || record.end != end {
        return Err(Error::InvalidData);
    }
    Ok((block.0 >= first).then_some(record))
}

pub(crate) fn preview(db: &Connection, parent: SessionId, block: BlockId, native: bool, russian: bool) -> Result<Option<TurnPreview>> {
    let Some(record) = at(db, parent, block)? else { return Ok(None) };
    let meta = catalog::metadata(db, parent)?;
    let native = native && (matches!(meta.provider, ProviderKind::Codex | ProviderKind::Qwen) || meta.provider.is_opencode()) && meta.external_id.is_some() && meta.external_id == record.source;
    let stream = encode(&Scope::Foreground)?;
    let ordinal = db.query_row("SELECT count(*) FROM finished_turns WHERE session=? AND next_block<=?", (parent.0, record.end), |r| r.get(0))?;
    let messages = db.query_row("SELECT count(*) FROM blocks WHERE session=? AND stream=? AND block<? AND kind IN (0,1) AND pending=0", (parent.0, &stream, record.end), |r| r.get(0))?;
    let label = leaf(db, parent, &Scope::Foreground, block, Leaf::Text, 0, 256)?.text.replace(['\n', '\r'], " ");
    let mut preview = TurnPreview { point: BranchPoint { parent, turn: record.turn, through: record.end, messages, native }, ordinal, label, included: 0, context: String::new(), completed: record.completed };
    if native || !record.completed {
        return Ok(Some(preview));
    }
    let mut query = db.prepare_cached("SELECT block,bytes FROM blocks WHERE session=? AND stream=? AND block<? AND kind IN (0,1) AND pending=0 ORDER BY block DESC LIMIT 512")?;
    let mut rows = query.query((parent.0, &stream, record.end))?;
    let mut remaining = 64 << 10;
    let mut texts = Vec::new();
    while let Some(row) = rows.next()? {
        let n = row.get::<_, u32>(0)?;
        if row.get::<_, usize>(1)? > remaining {
            break;
        }
        let page = read(db, parent, &Scope::Foreground, n..n + 1)?;
        let (author, text) = match &page.blocks.first().ok_or(Error::InvalidData)?.body {
            Body::User { text, delivery: Delivery::Accepted, .. } => (if russian { "Вы" } else { "You" }, text.as_ref()),
            Body::Assistant { text, complete: true, .. } => (meta.provider.label(), text.as_str()),
            _ => continue,
        };
        let message = format!("## {author}\n\n{text}\n\n");
        if message.len() > remaining {
            break;
        }
        remaining -= message.len();
        texts.push(message);
    }
    preview.included = texts.len() as u32;
    preview.context = texts.into_iter().rev().collect();
    Ok(Some(preview))
}

pub(crate) fn copy(db: &Connection, parent: SessionId, child: SessionId, count: u32, point: &BranchPoint) -> Result<()> {
    let record = at(db, parent, BlockId(point.through.checked_sub(1).ok_or(Error::InvalidPatch)?))?.ok_or(Error::InvalidPatch)?;
    let meta = catalog::metadata(db, parent)?;
    if !record.completed
        || record.end != point.through
        || point.turn != record.turn
        || point.parent != parent
        || count == 0
        || count != point.messages
        || point.native && (!meta.provider.is_opencode() && !matches!(meta.provider, ProviderKind::Codex | ProviderKind::Qwen) || record.source != meta.external_id)
    {
        return Err(Error::InvalidPatch);
    }
    let stream = encode(&Scope::Foreground)?;
    let mut query = db.prepare_cached("SELECT block FROM blocks WHERE session=? AND stream=? AND block<? AND kind IN (0,1) AND pending=0 ORDER BY block")?;
    let mut rows = query.query((parent.0, &stream, point.through))?;
    let mut copied = 0;
    let mut turn: Option<TurnRecord> = None;
    while let Some(row) = rows.next()? {
        let n = row.get::<_, u32>(0)?;
        if turn.as_ref().is_some_and(|t| t.end <= n) {
            finish(db, child, turn.take(), copied)?;
        }
        if turn.is_none() {
            turn = at(db, parent, BlockId(n))?;
            if let Some(record) = &mut turn {
                record.first = copied;
                record.source = None;
            }
        }
        let mut page = read(db, parent, &Scope::Foreground, n..n + 1)?;
        let mut block = Arc::unwrap_or_clone(page.blocks.pop().ok_or(Error::InvalidData)?);
        if let Body::User { attachments, .. } = &mut block.body {
            attachments.clear();
        }
        block.id = BlockId(copied);
        put(db, child, &stream, &block, BlockMeta::of(&block), &[])?;
        copied += 1;
    }
    if copied != count {
        return Err(Error::InvalidPatch);
    }
    finish(db, child, turn, copied)
}

fn finish(db: &Connection, session: SessionId, turn: Option<TurnRecord>, end: u32) -> Result<()> {
    if let Some(mut turn) = turn {
        turn.end = end;
        insert(db, session, &turn)?;
    }
    Ok(())
}
