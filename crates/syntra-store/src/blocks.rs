use crate::*;
use syntra_core::{
    document::BlockMeta,
    event::{Scope, OperationStatus},
    session::{Batch, Change},
    transcript::{Block, BlockId, BlockKind, Body, Patch, Delivery, OperationRecord, OutputTail, settle_body},
};
use rusqlite::params;
use std::{collections::HashMap, ops::Range};
use OperationField::{Diff, Input, Output};

#[cfg(test)]
mod tests;
pub(super) mod turns;

const BODY_VERSION: u8 = 7;
const BASE: i64 = -1;
const KINDS: [BlockKind; 8] = [BlockKind::User, BlockKind::Assistant, BlockKind::Work, BlockKind::Plan, BlockKind::Approval, BlockKind::Image, BlockKind::Notice, BlockKind::Boundary];

pub(super) fn assistant(kind: usize) -> bool {
    KINDS.get(kind) == Some(&BlockKind::Assistant)
}

fn key(leaf: Leaf) -> i64 {
    match leaf {
        Leaf::Text => 0,
        Leaf::Operation { index, field, part } => (i64::from(index) << 20) | ((field as i64 + 1) << 16) | i64::from(part),
    }
}
fn op(index: u32, field: OperationField, part: u16) -> Leaf {
    Leaf::Operation { index, field, part }
}

#[derive(serde::Deserialize)]
struct LegacyOperation {
    key: syntra_core::ids::NativeId,
    kind: syntra_core::event::OperationKind,
    title: String,
    input: Option<Arc<str>>,
    cwd: Option<String>,
    paths: Vec<String>,
    background: bool,
    started_ms: i64,
    status: OperationStatus,
    exit_code: Option<i32>,
    duration_ms: Option<u64>,
    output: Option<Arc<str>>,
    changes: Vec<syntra_core::event::FileChange>,
    error: Option<String>,
    tail: OutputTail,
}

impl LegacyOperation {
    fn upgrade(self) -> Arc<OperationRecord> {
        let Self { key, kind, title, input, cwd, paths, background, started_ms, status, exit_code, duration_ms, output, changes, error, tail } = self;
        let operation = syntra_core::event::Operation { kind, title, input, cwd, paths, background, invocation: None };
        let result = syntra_core::event::OperationResult { status, exit_code, duration_ms, output, changes, error, streams: None };
        Arc::new(OperationRecord { key, operation, started_ms, result, output: tail })
    }
}

#[derive(serde::Deserialize)]
struct LegacySummary {
    started_ms: i64,
    ended_ms: i64,
    model: Option<String>,
    effort: Option<String>,
    usage: Option<LegacyUsage>,
    commands: u32,
    succeeded: u32,
    failed: u32,
    files: Option<u32>,
    added: u64,
    removed: u64,
    agents: Option<u32>,
}

#[derive(Default, serde::Deserialize, serde::Serialize)]
struct LegacyUsage {
    input: Option<u64>,
    output: Option<u64>,
    cached_input: Option<u64>,
    cache_write: Option<u64>,
    api_list_usd_micros: Option<u64>,
    partial: bool,
}

#[derive(Default, serde::Deserialize, serde::Serialize)]
pub(crate) struct UsageV5(LegacyUsage, Option<u64>, Option<u64>);

pub(crate) fn upgrade_summary(old: syntra_core::transcript::TurnSummary<UsageV5>) -> syntra_core::transcript::TurnSummary {
    use syntra_core::transcript::TurnSummary;
    let TurnSummary { started_ms, ended_ms, model, effort, usage, commands, succeeded, failed, files, added, removed, agents, fast, tools, images, tool_ms, wait_ms, reads, completed_agents, first_text_ms } = old;
    let usage = usage.map(|UsageV5(LegacyUsage { input, output, cached_input, cache_write, api_list_usd_micros, partial }, reasoning, total)| syntra_core::event::TurnUsage {
        input,
        output,
        cached_input,
        cache_write,
        api_list_usd_micros,
        partial,
        reasoning,
        total,
        ..Default::default()
    });
    TurnSummary { started_ms, ended_ms, model, effort, usage, commands, succeeded, failed, files, added, removed, agents, fast, tools, images, tool_ms, wait_ms, reads, completed_agents, first_text_ms }
}

impl LegacySummary {
    fn upgrade(self) -> Arc<syntra_core::transcript::TurnSummary> {
        let Self { started_ms, ended_ms, model, effort, usage, commands, succeeded, failed, files, added, removed, agents } = self;
        let usage = usage.map(|LegacyUsage { input, output, cached_input, cache_write, api_list_usd_micros, partial }| syntra_core::event::TurnUsage { input, output, cached_input, cache_write, api_list_usd_micros, partial, ..Default::default() });
        Arc::new(syntra_core::transcript::TurnSummary { started_ms, ended_ms, model, effort, usage, commands, succeeded, failed, files, added, removed, agents, ..Default::default() })
    }
}

pub fn historical_summary(db: &Connection, session: SessionId, turn: &syntra_core::session::TurnRecord) -> Result<Option<Arc<syntra_core::transcript::TurnSummary>>> {
    if turn.summary.is_some() || !turn.completed {
        return Ok(turn.summary.clone());
    }
    let mut query = db.prepare_cached("SELECT body FROM blocks WHERE session=? AND stream=? AND block>=? AND block<? AND kind=1 AND pending=0 ORDER BY block DESC LIMIT 4")?;
    let mut rows = query.query((session.0, encode(&Scope::Foreground)?, turn.first, turn.end))?;
    while let Some(row) = rows.next()? {
        if let Body::Assistant { summary: Some(summary), .. } = body(row.get_ref(0)?.as_blob().map_err(|_| Error::InvalidData)?)? {
            return Ok(Some(summary));
        }
    }
    Ok(None)
}

pub fn body(bytes: &[u8]) -> Result<Body> {
    let (&version, data) = bytes.split_first().ok_or(Error::InvalidData)?;
    if (1..=6).contains(&version) {
        let (kind, fields) = postcard::take_from_bytes::<u32>(data)?;
        match KINDS.get(kind as usize) {
            Some(BlockKind::User) if version < 6 => {
                let (key, text, attachments, steering, delivery) = decode(fields)?;
                return Ok(Body::User { key, text, attachments, steering, delivery, answers: None });
            }
            Some(BlockKind::Approval) if version < 6 => {
                let (request, worker, resolution) = decode(fields)?;
                return Ok(Body::Approval { request, worker, resolution, answers: None });
            }
            Some(BlockKind::Assistant) if version >= 5 => {
                let (key, text, complete, duration_ms, summary): (_, String, bool, Option<u64>, Option<syntra_core::transcript::TurnSummary<UsageV5>>) = decode(fields)?;
                return Ok(Body::Assistant { key, text, complete, duration_ms, summary: summary.map(upgrade_summary).map(Arc::new) });
            }
            _ if version >= 5 => return decode(data),
            _ => {}
        }
    }
    if version == 4 {
        let (kind, fields) = postcard::take_from_bytes::<u32>(data)?;
        if matches!(KINDS.get(kind as usize), Some(BlockKind::Assistant)) {
            let (key, text, complete, duration_ms, summary): (_, String, bool, Option<u64>, Option<LegacySummary>) = decode(fields)?;
            return Ok(Body::Assistant { key, text, complete, duration_ms, summary: summary.map(LegacySummary::upgrade) });
        }
        return decode(data);
    }
    if matches!(version, 1..=3) {
        let (kind, fields) = postcard::take_from_bytes::<u32>(data)?;
        return match KINDS.get(kind as usize) {
            Some(BlockKind::Work) => {
                let (operations, rest) = if version == 3 {
                    postcard::take_from_bytes(fields)?
                } else {
                    let (records, rest) = postcard::take_from_bytes::<Vec<LegacyOperation>>(fields)?;
                    (records.into_iter().map(LegacyOperation::upgrade).collect(), rest)
                };
                let (reasoning, agents, images) = if version == 1 { (decode(rest)?, Vec::new(), Vec::new()) } else { decode(rest)? };
                Ok(Body::Work(syntra_core::transcript::WorkGroup { operations, reasoning, agents, images, order: Vec::new() }))
            }
            Some(BlockKind::Assistant) if version == 3 => {
                let (key, text, complete, duration_ms) = decode(fields)?;
                Ok(Body::Assistant { key, text, complete, duration_ms, summary: None })
            }
            Some(BlockKind::Assistant) if version < 3 => {
                let (key, text, complete) = decode(fields)?;
                Ok(Body::Assistant { key, text, complete, summary: None, duration_ms: None })
            }
            Some(BlockKind::Boundary) if version == 1 => Ok(Body::Boundary { compacted: decode(fields)?, automatic: false }),
            _ => decode(data),
        };
    }
    if version != BODY_VERSION {
        return Err(Error::UnsupportedBody(version));
    }
    decode(data)
}

fn words(text: &str) -> u64 {
    text.split_whitespace().count() as u64
}
fn in_word(text: &str) -> bool {
    text.ends_with(|c: char| !c.is_whitespace())
}

pub fn queued(batch: &Batch) -> Option<&str> {
    let mut keys = batch.changes.iter().filter_map(|change| {
        let Change::Block { stream: Scope::Foreground, patch: Patch::Put { block, .. } } = change else { return None };
        let Body::User { delivery: Delivery::Queued, key, .. } = &block.body else { return None };
        Some(key.as_str())
    });
    let key = keys.next()?;
    (keys.next().is_none() && !key.is_empty()).then_some(key)
}

#[derive(Default)]
struct Updates<'a> {
    put: Option<(&'a Block, BlockMeta)>,
    text: Vec<&'a Patch>,
    reply: Option<&'a Patch>,
    delivery: Option<&'a Patch>,
    output: Vec<&'a Patch>,
}
pub fn apply<'a>(db: &Connection, batches: impl Iterator<Item = &'a Batch>) -> Result<()> {
    let mut dirty = HashMap::<(SessionId, &Scope, BlockId), Updates>::new();
    let mut workers = HashMap::new();
    let mut highest = 0;
    for batch in batches {
        let session = batch.session;
        let mut active = i64::MIN;
        let mut turn_open = None;
        for change in batch.changes.iter() {
            match change {
                Change::Question(_) => {}
                Change::Turn(turn) => {
                    turns::insert(db, session, turn)?;
                    crate::statistics::index(db, session, turn, false)?;
                }
                Change::TurnUsage { end, usage } => {
                    if let Some(turn) = turns::meter(db, session, *end, *usage)? {
                        crate::statistics::meter(db, session, &turn, *usage)?;
                    }
                }
                Change::Workers(w) => {
                    workers.insert(session, w);
                }
                Change::Status(s) => {
                    if let Some(cursor) = &s.qwen_cursor {
                        db.prepare_cached("INSERT INTO qwen_cursors VALUES(?,?,?) ON CONFLICT(session) DO UPDATE SET revision=excluded.revision,data=excluded.data WHERE excluded.revision>qwen_cursors.revision")?.execute((
                            session.0,
                            batch.through,
                            encode(cursor.as_ref())?,
                        ))?;
                    }
                    turn_open = Some(s.turn.is_some());
                    if let Some(failure) = s.failure {
                        db.prepare_cached("INSERT INTO session_failures VALUES(?,?) ON CONFLICT(session) DO UPDATE SET data=excluded.data")?.execute((session.0, encode(&failure)?))?;
                    } else {
                        db.prepare_cached("DELETE FROM session_failures WHERE session=?")?.execute([session.0])?;
                    }
                    if let Some(c) = s.connection {
                        highest = highest.max(c.0)
                    }
                }
                Change::Block { stream, patch } => {
                    let updates = dirty.entry((session, stream, patch.block())).or_default();
                    match patch {
                        Patch::Put { block, meta } => {
                            active = active.max(block.at_ms);
                            if let Body::Approval { request, .. } = &block.body {
                                highest = highest.max(request.id.connection.0)
                            }
                            if updates.put.is_none_or(|(b, _)| block.revision >= b.revision) {
                                updates.put = Some((block, *meta));
                                updates.text.retain(|p| matches!(p,Patch::AppendText{revision,..} if *revision>block.revision));
                            }
                        }
                        Patch::FinishReply { .. } => updates.reply = Some(patch),
                        Patch::ConfirmDelivery { .. } => updates.delivery = Some(patch),
                        Patch::AppendText { .. } => updates.text.push(patch),
                        Patch::Output { .. } => updates.output.push(patch),
                    }
                }
            }
        }
        db.prepare_cached("UPDATE sessions SET revision=?,active_ms=max(active_ms,?),turn_open=coalesce(?,turn_open) WHERE id=?")?.execute((batch.through, active, turn_open, session.0))?;
    }
    if highest > 0 {
        high(db, highest)?
    }
    for (s, w) in workers {
        db.execute("INSERT INTO workers VALUES(?,?,?) ON CONFLICT(session) DO UPDATE SET data=excluded.data,running=excluded.running", (s.0, w.active() != Default::default(), encode(w)?))?;
    }
    let mut sorted: Vec<_> = dirty.into_iter().collect();
    sorted.sort_unstable_by_key(|((s, _, b), _)| (*s, *b));
    for ((s, scope, block), updates) in sorted {
        let stream = encode(scope)?;
        let owner = if let Some((b, meta)) = updates.put {
            put(db, s, &stream, b, meta, &updates.output)?
        } else {
            db.prepare_cached("SELECT id FROM blocks WHERE session=? AND stream=? AND block=?")?.query_row((s.0, &stream, block.0), |r| r.get(0)).optional()?.ok_or(Error::InvalidPatch)?
        };
        for patch in updates.text {
            if let Patch::AppendText { revision, at, text, lines, .. } = patch {
                let (rev, bytes, joined): (u32, u64, bool) = db.prepare_cached("SELECT revision,bytes,in_word FROM blocks WHERE id=? AND kind=1")?.query_row([owner], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
                if *revision <= rev {
                    continue;
                }
                if bytes != *at || text.is_empty() {
                    return Err(Error::InvalidPatch);
                }
                let count = words(text) - u64::from(joined && text.starts_with(|c: char| !c.is_whitespace()));
                db.prepare_cached("UPDATE blocks SET revision=?,bytes=bytes+?,lines=max(lines,1)+?,words=words+?,in_word=? WHERE id=?")?.execute((*revision, text.len(), lines, count, in_word(text), owner))?;
                append(db, owner, Leaf::Text, 0, *at, text)?;
            }
        }
        if let Some(Patch::FinishReply { revision, duration, summary, .. }) = updates.reply {
            let (old, bytes): (u32, Vec<u8>) = db.prepare_cached("SELECT revision,body FROM blocks WHERE id=? AND kind=1")?.query_row([owner], |r| Ok((r.get(0)?, r.get(1)?)))?;
            if *revision > old {
                let mut reply = body(&bytes)?;
                let Body::Assistant { complete: true, duration_ms, summary: slot, .. } = &mut reply else { return Err(Error::InvalidPatch) };
                *duration_ms = Some(*duration);
                *slot = Some(summary.clone());
                db.prepare_cached("UPDATE blocks SET revision=?,body=? WHERE id=?")?.execute((*revision, encode(&(BODY_VERSION, reply))?, owner))?;
            }
        }
        if let Some(Patch::ConfirmDelivery { revision, key, .. }) = updates.delivery {
            let (old, bytes): (u32, Vec<u8>) = db.prepare_cached("SELECT revision,body FROM blocks WHERE id=? AND kind=0")?.query_row([owner], |r| Ok((r.get(0)?, r.get(1)?)))?;
            if *revision > old {
                let mut prompt = body(&bytes)?;
                if !prompt.confirm_delivery(key) {
                    return Err(Error::InvalidPatch);
                }
                db.prepare_cached("UPDATE blocks SET revision=?,body=? WHERE id=?")?.execute((*revision, encode(&(BODY_VERSION, prompt))?, owner))?;
            }
        }
        for patch in updates.output {
            if let Patch::Output { index, generation, at, text, .. } = patch {
                output(db, owner, *index, *generation, *at, text)?;
            }
        }
    }
    Ok(())
}

fn put(db: &Connection, s: SessionId, stream: &[u8], block: &Block, meta: BlockMeta, outputs: &[&Patch]) -> Result<i64> {
    let id = block.id.0;
    let known = db.prepare_cached("SELECT id,revision FROM blocks WHERE session=? AND stream=? AND block=?")?.query_row((s.0, stream, id), |r| Ok((r.get::<_, i64>(0)?, r.get::<_, u32>(1)?))).optional()?;
    if let Some((owner, rev)) = known {
        if rev >= block.revision {
            return Ok(owner);
        }
        db.prepare_cached("DELETE FROM parts WHERE owner=? AND (leaf<0 OR ((leaf>>16)&15)!=?)")?.execute((owner, Output as i64 + 1))?;
    } else {
        let next = id.checked_add(1).ok_or(Error::TooLarge)?;
        let changed = if id == 0 { db.prepare_cached("INSERT INTO streams VALUES(?,?,?)")?.execute((s.0, stream, next))? } else { db.prepare_cached("UPDATE streams SET next=? WHERE session=? AND stream=? AND next=?")?.execute((next, s.0, stream, id))? };
        if changed == 0 {
            return Err(Error::InvalidPatch);
        }
    }
    let mut slim;
    let mut spills = Vec::new();
    let compact = match &block.body {
        Body::Work(group) => {
            let mut work = group.clone();
            for viewed in &mut work.images {
                images::compact(db, s, &viewed.key, &mut viewed.image)?;
            }
            for (i, item) in work.operations.iter_mut().enumerate() {
                let index = i as u32;
                let original = &group.operations[i];
                let mut r = OperationRecord { key: original.key.clone(), operation: original.operation.clone(), started_ms: original.started_ms, result: original.result.clone(), output: OutputTail { generation: original.output.generation, ..Default::default() } };
                if let Some(input) = original.operation.input.as_deref().filter(|v| v.len() > CHUNK_SIZE) {
                    spills.push((op(index, Input, 0), input));
                    r.operation.input = Some(prefix(input).into());
                }
                for (j, change) in r.result.changes.iter_mut().enumerate() {
                    if let Some(diff) = original.result.changes[j].diff.as_deref().filter(|v| v.len() > CHUNK_SIZE) {
                        spills.push((op(index, Diff, u16::try_from(j).map_err(|_| Error::TooLarge)?), diff));
                        change.diff = Some(prefix(diff).into());
                    }
                }
                if let Some(error) = original.result.error.as_deref().filter(|v| v.len() > CHUNK_SIZE) {
                    spills.push((op(index, OperationField::Error, 0), error));
                    r.result.error = Some(prefix(error).to_owned());
                }
                *item = Arc::new(r);
            }
            slim = Body::Work(work);
            &slim
        }
        Body::Image { .. } => {
            slim = block.body.clone();
            if let Body::Image { key, image, .. } = &mut slim {
                images::compact(db, s, key, image)?;
            }
            &slim
        }
        Body::Assistant { key, text, complete, duration_ms, summary } if text.len() > CHUNK_SIZE => {
            spills.push((Leaf::Text, text.as_str()));
            slim = Body::Assistant { key: key.clone(), text: String::new(), complete: *complete, summary: summary.clone(), duration_ms: *duration_ms };
            &slim
        }
        Body::User { text, .. } if text.len() > CHUNK_SIZE => {
            spills.push((Leaf::Text, text.as_ref()));
            slim = block.body.clone();
            if let Body::User { text, .. } = &mut slim {
                *text = "".into()
            }
            &slim
        }
        other => other,
    };
    if let Body::User { attachments, .. } = compact {
        trash::remember(db, s, attachments)?;
    }
    let base = search::plain(compact);
    let text = match &block.body {
        Body::Assistant { text, .. } => text.as_str(),
        Body::User { text, .. } => text.as_ref(),
        _ => base.as_ref(),
    };
    let kind = KINDS.iter().position(|k| *k == meta.kind).ok_or(Error::InvalidPatch)?;
    let owner = db
        .prepare_cached(
            "INSERT INTO blocks(session,stream,block,revision,kind,bytes,lines,words,in_word,at_ms,body,pending) VALUES(?,?,?,?,?,?,?,?,?,?,?,?)
        ON CONFLICT(session,stream,block) DO UPDATE SET revision=excluded.revision,kind=excluded.kind,bytes=excluded.bytes,lines=excluded.lines,words=excluded.words,in_word=excluded.in_word,at_ms=excluded.at_ms,body=excluded.body,pending=excluded.pending RETURNING id",
        )?
        .query_row(params![s.0, stream, id, block.revision, kind, meta.bytes, meta.lines, words(text), in_word(text), block.at_ms, encode(&(BODY_VERSION, compact))?, !block.is_settled()], |r| r.get(0))?;
    images::bind(db, s, owner, compact)?;
    if !base.is_empty() {
        part(db, owner, BASE, 0, 0, None, &base)?;
    }
    for (leaf, text) in spills {
        append(db, owner, leaf, 0, 0, text)?
    }
    if let Body::Work(group) = &block.body {
        for (i, r) in group.operations.iter().enumerate() {
            let index = i as u32;
            if !outputs.iter().any(|p| matches!(p,Patch::Output{index:n,..} if *n==index)) && r.output.dropped == 0 && !r.output.text.is_empty() {
                output(db, owner, index, r.output.generation, 0, &r.output.text)?;
            }
        }
    }
    Ok(owner)
}
fn prefix(s: &str) -> &str {
    &s[..s.floor_char_boundary(CHUNK_SIZE)]
}

fn output(db: &Connection, owner: i64, index: u32, generation: u32, at: u64, text: &str) -> Result<()> {
    let leaf = op(index, Output, 0);
    let previous = last(db, owner, leaf)?;
    let (old, total) = previous.unwrap_or_default();
    if old > generation {
        return Ok(());
    }
    if old < generation || (previous.is_some() && total == 0 && !text.is_empty()) {
        db.prepare_cached("DELETE FROM parts WHERE owner=? AND leaf=?")?.execute((owner, key(leaf)))?;
    } else if previous.is_some() && at.saturating_add(text.len() as u64) <= total {
        return Ok(());
    }
    if at != if old == generation { total } else { 0 } {
        return Err(Error::InvalidPatch);
    }
    if text.is_empty() {
        part(db, owner, key(leaf), generation, at, Some(""), "")
    } else {
        append(db, owner, leaf, generation, at, text)
    }
}
fn last(db: &Connection, owner: i64, leaf: Leaf) -> Result<Option<(u32, u64)>> {
    Ok(db.prepare_cached("SELECT generation,pos+length(CAST(data AS BLOB)) FROM parts WHERE owner=? AND leaf=? ORDER BY generation DESC,pos DESC LIMIT 1")?.query_row((owner, key(leaf)), |r| Ok((r.get(0)?, r.get(1)?))).optional()?)
}
fn append(db: &Connection, owner: i64, leaf: Leaf, generation: u32, mut at: u64, mut text: &str) -> Result<()> {
    let mut carry = if at == 0 {
        String::new()
    } else {
        db.prepare_cached("SELECT carry FROM parts WHERE owner=? AND (leaf=? OR leaf=?) ORDER BY leaf DESC,pos DESC LIMIT 1")?.query_row((owner, key(leaf), if leaf == Leaf::Text { BASE } else { key(leaf) }), |r| r.get(0)).optional()?.unwrap_or_default()
    };
    while !text.is_empty() {
        let chunk = prefix(text);
        carry.push_str(chunk);
        part(db, owner, key(leaf), generation, at, Some(chunk), &carry)?;
        carry = tail(&carry).to_owned();
        at += chunk.len() as u64;
        text = &text[chunk.len()..];
    }
    Ok(())
}
fn tail(s: &str) -> &str {
    s.rsplit(|c: char| !c.is_alphanumeric()).next().filter(|t| t.len() <= 1024).unwrap_or_default()
}
fn part(db: &Connection, owner: i64, leaf: i64, generation: u32, at: u64, data: Option<&str>, indexed: &str) -> Result<()> {
    db.prepare_cached("INSERT INTO parts(owner,leaf,generation,pos,data,carry) VALUES(?,?,?,?,?,?)")?.execute((owner, leaf, generation, at, data, tail(indexed)))?;
    if !indexed.is_empty() {
        db.prepare_cached("INSERT INTO history(rowid,text) VALUES(?,?)")?.execute((db.last_insert_rowid(), indexed))?;
    }
    Ok(())
}

pub fn fork(db: &Connection, parent: SessionId, child: SessionId, count: u32) -> Result<()> {
    let stream = encode(&Scope::Foreground)?;
    let next: u32 = db.query_row("SELECT next FROM streams WHERE session=? AND stream=?", (parent.0, &stream), |r| r.get(0)).optional()?.unwrap_or_default();
    if next != count {
        return Err(Error::InvalidPatch);
    }
    if count == 0 {
        return Ok(());
    }
    db.execute("INSERT INTO finished_turns SELECT ?,first_block,next_block,data FROM finished_turns WHERE session=?", (child.0, parent.0))?;
    db.execute("INSERT INTO streams VALUES(?,?,?)", (child.0, &stream, count))?;
    let copied = db.execute(
        "INSERT INTO blocks(session,stream,block,revision,kind,bytes,lines,words,in_word,at_ms,body,pending)
        SELECT ?,stream,block,revision,kind,bytes,lines,words,in_word,at_ms,body,pending FROM blocks WHERE session=? AND stream=? AND pending=0 ORDER BY block",
        (child.0, parent.0, &stream),
    )?;
    if copied != count as usize {
        return Err(Error::InvalidPatch);
    }
    let mut blocks = db.prepare_cached(
        "SELECT src.id,dst.id,src.body FROM blocks src JOIN blocks dst ON dst.stream=src.stream AND dst.block=src.block
        WHERE src.session=? AND src.stream=? AND dst.session=? ORDER BY src.block",
    )?;
    let mut rows = blocks.query((parent.0, &stream, child.0))?;
    let mut parts = db.prepare_cached("SELECT leaf,generation,pos,data FROM parts WHERE owner=? ORDER BY leaf,generation,pos")?;
    while let Some(row) = rows.next()? {
        let owner = row.get(1)?;
        let content = body(&row.get::<_, Vec<u8>>(2)?)?;
        if matches!(content, Body::Image { .. } | Body::Work(_)) {
            db.prepare_cached(
                "INSERT INTO session_images(session,image,owner,digest,failure)
                SELECT ?1,CASE WHEN image LIKE 'legacy/%' THEN 'legacy/' || ?2 || substr(image,length('legacy/' || owner)+1) ELSE image END,
                ?2,digest,failure FROM session_images WHERE owner=?3 AND session=?4",
            )?
            .execute((child.0, owner, row.get::<_, i64>(0)?, parent.0))?;
        }
        if let Body::User { attachments, .. } = &content {
            trash::remember(db, child, attachments)?;
        }
        let mut pieces = parts.query([row.get::<_, i64>(0)?])?;
        let mut carry = String::new();
        while let Some(piece) = pieces.next()? {
            let leaf = piece.get(0)?;
            if leaf == BASE {
                let text = search::plain(&content);
                part(db, owner, BASE, 0, 0, None, &text)?;
                carry = tail(&text).to_owned();
            } else {
                let at = piece.get(2)?;
                if at == 0 {
                    carry.clear();
                }
                let data: String = piece.get(3)?;
                carry.push_str(&data);
                part(db, owner, leaf, piece.get(1)?, at, Some(&data), &carry)?;
                carry = tail(&carry).to_owned();
            }
        }
    }
    Ok(())
}

pub fn index(db: &Connection, s: SessionId, scope: &Scope) -> Result<Index> {
    let through = revision(db, s)?;
    let stream = encode(scope)?;
    let n: usize = db.query_row("SELECT next FROM streams WHERE session=? AND stream=?", (s.0, &stream), |r| r.get(0)).optional()?.unwrap_or_default();
    let mut metas = Vec::with_capacity(n.min(1 << 20));
    let mut stmt = db.prepare_cached("SELECT kind,bytes,lines FROM blocks INDEXED BY metadata WHERE session=? AND stream=? ORDER BY block")?;
    let mut rows = stmt.query((s.0, stream))?;
    while let Some(row) = rows.next()? {
        metas.push(BlockMeta { kind: *KINDS.get(row.get::<_, usize>(0)?).ok_or(Error::InvalidData)?, bytes: row.get(1)?, lines: row.get(2)? });
    }
    if metas.len() != n {
        return Err(Error::InvalidData);
    }
    Ok(Index { through, metas })
}

pub(super) fn range(db: &Connection, owner: i64, leaf: Leaf, from: u64, to: u64) -> Result<String> {
    if from >= to {
        return Ok(String::new());
    }
    let mut out = String::with_capacity((to - from).min(PAGE_LIMIT as u64) as usize);
    let mut stmt = db.prepare_cached("SELECT pos,data FROM parts WHERE owner=? AND leaf=? AND generation=(SELECT max(generation) FROM parts WHERE owner=? AND leaf=?) AND pos BETWEEN ? AND ? ORDER BY pos")?;
    let mut rows = stmt.query((owner, key(leaf), owner, key(leaf), from.saturating_sub(CHUNK_SIZE as u64), to - 1))?;
    while let Some(row) = rows.next()? {
        let at: u64 = row.get(0)?;
        let text = row.get_ref(1)?.as_str().map_err(|_| Error::InvalidData)?;
        let start = from.saturating_sub(at).min(text.len() as u64) as usize;
        let end = (to - at).min(text.len() as u64) as usize;
        let start = text.ceil_char_boundary(start);
        let end = text.floor_char_boundary(end);
        if start < end {
            out.push_str(&text[start..end]);
        }
    }
    Ok(out)
}

fn inline(b: &Body, leaf: Leaf) -> Option<&str> {
    match (b, leaf) {
        (Body::Work(group), Leaf::Operation { index, field, part }) => {
            let r = group.operations.get(index as usize)?;
            match field {
                Input => r.operation.input.as_deref(),
                Output => Some(&r.output.text),
                Diff => r.result.changes.get(part as usize)?.diff.as_deref(),
                OperationField::Title => Some(&r.operation.title),
                OperationField::Error => r.result.error.as_deref(),
            }
        }
        (Body::User { text, .. }, Leaf::Text) => Some(text),
        (Body::Assistant { text, .. } | Body::Notice { text, .. } | Body::Cybersecurity { text, .. }, Leaf::Text) => Some(text),
        (Body::Image { alt, .. }, Leaf::Text) => Some(alt),
        (Body::Plan { proposal: Some(text), .. }, Leaf::Text) => Some(text),
        _ => None,
    }
}

pub fn leaf(db: &Connection, s: SessionId, scope: &Scope, block: BlockId, leaf: Leaf, from: u64, limit: u32) -> Result<LeafPage> {
    let through = revision(db, s)?;
    let (owner, revision, bytes): (i64, u32, u64) =
        db.prepare_cached("SELECT id,revision,bytes FROM blocks WHERE session=? AND stream=? AND block=?")?.query_row((s.0, encode(scope)?, block.0), |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).optional()?.ok_or(Error::Missing)?;
    let last = last(db, owner, leaf)?;
    let mut total = last.map_or(bytes, |(_, n)| n);
    let limit = limit.min(PAGE_LIMIT as u32) as u64;
    let mut text = String::new();
    let mut start = from;
    let mut next = from;
    if last.is_none() || (leaf == Leaf::Text && from < CHUNK_SIZE as u64) {
        let data = db.prepare_cached("SELECT body FROM blocks WHERE id=?")?.query_row([owner], |r| r.get::<_, Vec<u8>>(0))?;
        let b = body(&data)?;
        let value = inline(&b, leaf).map(std::borrow::Cow::Borrowed).or_else(|| (leaf == Leaf::Text).then(|| search::plain(&b))).ok_or(Error::Missing)?;
        if last.is_none() {
            total = value.len() as u64;
        }
        if from < value.len() as u64 {
            start = value.ceil_char_boundary(from as usize) as u64;
            let end = value.floor_char_boundary((start + limit).min(value.len() as u64) as usize);
            text.push_str(&value[start as usize..end]);
            next = value.len() as u64;
        }
    }
    if last.is_some() && next < total && next < start.saturating_add(limit) {
        if next == from && from > 0 {
            let (pos, chunk): (u64, String) = db.prepare_cached("SELECT pos,data FROM parts WHERE owner=? AND leaf=? AND pos<=? ORDER BY generation DESC,pos DESC LIMIT 1")?.query_row((owner, key(leaf), from), |r| Ok((r.get(0)?, r.get(1)?)))?;
            start = pos + chunk.ceil_char_boundary((from - pos) as usize) as u64;
            next = start;
        }
        text.push_str(&range(db, owner, leaf, next, total.min(start.saturating_add(limit)))?);
    }
    Ok(LeafPage { through, revision, from: start, text: text.into(), total })
}

pub fn read(db: &Connection, s: SessionId, scope: &Scope, requested: Range<u32>) -> Result<Blocks> {
    let mut out = Blocks { through: revision(db, s)?, blocks: Vec::new(), previews: Vec::new(), incomplete: Vec::new() };
    let mut stmt = db.prepare_cached("SELECT id,block,revision,at_ms,bytes,pending,body FROM blocks WHERE session=? AND stream=? AND block>=? AND block<? ORDER BY block")?;
    let mut rows = stmt.query((s.0, encode(scope)?, requested.start, requested.end))?;
    let mut weight = 0;
    while let Some(row) = rows.next()? {
        let owner = row.get(0)?;
        let id = BlockId(row.get(1)?);
        let bytes: u64 = row.get(4)?;
        let recovered = row.get::<_, u8>(5)? == 2;
        let data = row.get_ref(6)?.as_blob().map_err(|_| Error::InvalidData)?;
        if weight > 0 && weight + data.len().max(bytes as usize) > PAGE_LIMIT {
            break;
        }
        let mut b = body(data)?;
        images::scope(s, owner, &mut b);
        let mut previews = Vec::new();
        match &mut b {
            Body::Assistant { text, .. } if (text.len() as u64) < bytes => {
                let ext = range(db, owner, Leaf::Text, text.len() as u64, bytes)?;
                if text.is_empty() {
                    *text = ext
                } else {
                    text.reserve_exact(ext.len());
                    text.push_str(&ext)
                }
                if text.len() as u64 != bytes {
                    return Err(Error::InvalidData);
                }
            }
            Body::User { text, .. } if text.is_empty() && bytes > 0 => {
                *text = range(db, owner, Leaf::Text, 0, bytes)?.into();
                if text.len() as u64 != bytes {
                    return Err(Error::InvalidData);
                }
            }
            Body::Work(group) => {
                for (i, item) in group.operations.iter_mut().enumerate() {
                    let r = Arc::make_mut(item);
                    let index = i as u32;
                    let leaf = op(index, Output, 0);
                    if let Some((generation, total)) = last(db, owner, leaf)? {
                        let tail = range(db, owner, leaf, total.saturating_sub(CHUNK_SIZE as u64), total)?;
                        r.output.generation = generation;
                        r.output.dropped = total - tail.len() as u64;
                        r.output.text = tail;
                        if total > CHUNK_SIZE as u64 {
                            previews.push(Preview { block: id, leaf, prefix: range(db, owner, leaf, 0, CHUNK_SIZE as u64)?.into(), total });
                        }
                    }
                    let mut preview = |leaf, value: Option<&str>| -> Result<()> {
                        if let Some(v) = value.filter(|v| v.len() >= CHUNK_SIZE - 3) {
                            if let Some((_, total)) = last(db, owner, leaf)? {
                                previews.push(Preview { block: id, leaf, prefix: v.into(), total })
                            }
                        }
                        Ok(())
                    };
                    preview(op(index, Input, 0), r.operation.input.as_deref())?;
                    preview(op(index, OperationField::Error, 0), r.result.error.as_deref())?;
                    for (j, change) in r.result.changes.iter().enumerate() {
                        preview(op(index, Diff, j as u16), change.diff.as_deref())?;
                    }
                }
            }
            _ => {}
        }
        let incomplete = recovered && matches!(b, Body::Assistant { complete: false, .. });
        if recovered {
            settle_body(&mut b, OperationStatus::Unknown, Some(OperationStatus::Unknown));
        }
        let block = Block { id, body: b, revision: row.get(2)?, at_ms: row.get(3)? };
        weight += block.weight().max(data.len()) + previews.iter().map(|p| p.prefix.len()).sum::<usize>();
        if !out.blocks.is_empty() && weight > PAGE_LIMIT {
            break;
        }
        if incomplete {
            out.incomplete.push(id)
        }
        out.previews.extend(previews);
        out.blocks.push(Arc::new(block));
        if weight >= PAGE_LIMIT {
            break;
        }
    }
    Ok(out)
}
