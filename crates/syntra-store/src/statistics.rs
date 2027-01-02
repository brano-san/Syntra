use crate::*;
use syntra_core::{statistics::*, session::TurnRecord, target::Target, event::Scope};
use jiff::{Timestamp, Zoned, ToSpan, tz::TimeZone};
use std::collections::{BTreeMap, BTreeSet, HashSet};

mod dates;
mod aggregate;
mod export;
#[cfg(test)]
mod tests;

const ENTRY_VERSION: u8 = 2;

fn read_entry(bytes: &[u8]) -> Result<Entry> {
    match bytes.split_first() {
        Some((&ENTRY_VERSION, rest)) => decode(rest),
        Some((0 | 1, _)) => {
            let Entry { prompt, session, project, block, provider, environment, account, status, date, at, summary, activity_known } = decode::<Entry<blocks::UsageV5>>(bytes)?;
            Ok(Entry { prompt, session, project, block, provider, environment, account, status, date, at, summary: blocks::upgrade_summary(summary), activity_known })
        }
        _ => Err(Error::InvalidData),
    }
}

pub(crate) fn begin_coverage(db: &Connection, now: i64) -> Result<()> {
    db.execute_batch("CREATE TABLE IF NOT EXISTS statistics_coverage(id INTEGER PRIMARY KEY CHECK(id=1),started INTEGER NOT NULL)")?;
    db.execute("INSERT INTO statistics_coverage(id,started) VALUES(1,min(?,coalesce((SELECT min(stamp) FROM statistics),?))) ON CONFLICT(id) DO UPDATE SET started=min(started,excluded.started) WHERE started>excluded.started", (now, now))?;
    Ok(())
}

pub(crate) fn imported(turn: &TurnRecord) -> bool {
    turn.turn.as_str().starts_with("archive/turn/")
}

pub(crate) fn meter(db: &Connection, session: SessionId, turn: &TurnRecord, usage: syntra_core::event::TurnUsage) -> Result<()> {
    let block = turn.end.saturating_sub(1);
    let data: Option<Vec<u8>> = db.prepare_cached("SELECT data FROM statistics WHERE session=? AND block=?")?.query_row((session.0, block), |r| r.get(0)).optional()?;
    let Some(data) = data else { return Ok(()) };
    let mut entry = read_entry(&data)?;
    if entry.summary.usage.is_none() {
        entry.summary.usage = Some(usage);
        db.prepare_cached("UPDATE statistics SET data=? WHERE session=? AND block=?")?.execute((encode(&(ENTRY_VERSION, &entry))?, session.0, block))?;
    }
    Ok(())
}

pub(crate) fn index(db: &Connection, session: SessionId, turn: &TurnRecord, history: bool) -> Result<()> {
    if imported(turn) {
        return Ok(());
    }
    let meta = catalog::metadata(db, session)?;
    let copied = match &meta.history.branch {
        Some(branch) => turn.end <= branch.messages,
        None => meta.history.forked_from.is_some() && !turn.source.as_ref().is_some_and(|id| meta.external_id.as_ref() == Some(id) || meta.history.previous.iter().any(|(old, _)| old == id)),
    };
    if history && copied {
        return Ok(());
    }
    let saved = if history { blocks::historical_summary(db, session, turn)? } else { turn.summary.clone() };
    let known = saved.is_some();
    let mut summary = saved.map(Arc::unwrap_or_clone).unwrap_or_default();
    if summary.usage.is_none() {
        summary.usage = turn.usage;
    }
    let mut at = summary.ended_ms;
    if at <= 0 && history {
        at = db.prepare_cached("SELECT at_ms FROM blocks WHERE session=? AND stream=? AND block>=? AND block<? ORDER BY block DESC LIMIT 1")?.query_row((session.0, encode(&Scope::Foreground)?, turn.first, turn.end), |row| row.get(0)).optional()?.unwrap_or(0);
    }
    if at <= 0 || Timestamp::from_millisecond(at).is_err() {
        return Ok(());
    }
    let environment = match &meta.root.target {
        Target::Local => "Local".into(),
        Target::Wsl(w) => format!("WSL · {}", w.distro),
    };
    let account = if history && !meta.history.previous.is_empty() { None } else { meta.history.account };
    let status = if turn.completed {
        "completed"
    } else if turn.failed {
        "failed"
    } else if turn.interrupted {
        "interrupted"
    } else {
        "unknown"
    }
    .to_owned();
    let entry = Entry { prompt: turn.user_prompt, session: session.0, project: meta.project.0, block: turn.end.saturating_sub(1), provider: meta.provider, account, environment, status, at, date: String::new(), summary, activity_known: known };
    db.prepare_cached("UPDATE statistics_coverage SET started=?1 WHERE id=1 AND started>?1")?.execute([at])?;
    db.prepare_cached("INSERT OR IGNORE INTO statistics(session,block,stamp,data) VALUES(?,?,?,?)")?.execute((session.0, entry.block, at, encode(&(ENTRY_VERSION, &entry))?))?;
    Ok(())
}

pub(crate) fn backfill(db: &mut Connection) -> Result<bool> {
    let Some(cursor) = db.query_row("SELECT session,through FROM statistics_cursor WHERE id=1", [], |row| Ok((row.get::<_, u64>(0)?, row.get::<_, u32>(1)?))).optional()? else { return Ok(false) };
    let tx = db.transaction()?;
    let mut next = cursor;
    {
        let mut stmt = tx.prepare_cached("SELECT session,next_block,data FROM finished_turns WHERE (session,next_block)>(?,?) ORDER BY session,next_block LIMIT 96")?;
        let mut rows = stmt.query(cursor)?;
        while let Some(row) = rows.next()? {
            next = (row.get(0)?, row.get(1)?);
            let Some(record) = row.get_ref(2)?.as_blob().ok().and_then(|data| from_record::<TurnRecord>(data).ok()) else { continue };
            match index(&tx, SessionId(next.0), &record, true) {
                Ok(()) | Err(Error::Trashed) => {}
                Err(e) => return Err(e),
            }
        }
    }
    if next == cursor {
        tx.execute("DELETE FROM statistics_cursor", [])?;
    } else {
        tx.execute("UPDATE statistics_cursor SET session=?,through=? WHERE id=1", next)?;
    }
    tx.commit()?;
    Ok(next != cursor)
}
pub(crate) fn validate_range(q: &Query) -> Result<()> {
    let now = Zoned::now();
    dates::window(q, now.clone(), dates::day(&now))?.buckets()?;
    Ok(())
}
pub(crate) fn clear(db: &Connection) -> Result<()> {
    db.execute_batch("DELETE FROM statistics_cursor;DELETE FROM statistics;DELETE FROM statistics_coverage;")?;
    begin_coverage(db, Timestamp::now().as_millisecond())?;
    Ok(())
}

pub(crate) fn query(db: &Connection, q: &Query, task: &Task, cancelled: impl Fn() -> bool) -> Result<Report> {
    query_at(db, q, task, Zoned::now(), cancelled)
}

fn query_at(db: &Connection, q: &Query, task: &Task, now: Zoned, cancelled: impl Fn() -> bool) -> Result<Report> {
    let first: Option<i64> = db.query_row("SELECT started FROM statistics_coverage WHERE id=1", [], |row| row.get(0)).optional()?;
    let window = dates::window(q, now.clone(), first.unwrap_or(dates::day(&now)))?;
    let zone = &window.zone;
    let (mut cursor, until) = dates::year(&now, q.calendar_shift)?;
    let year_start = dates::midnight(cursor, zone)?;
    let year_end = dates::midnight(until, zone)?;
    let tomorrow = now.date().tomorrow().map_err(|_| Error::InvalidData)?;
    let mut r = Report {
        today: now.date().to_string(),
        midnight_ms: dates::midnight(tomorrow, zone)?.saturating_sub(dates::day(&now)).max(1) as u64,
        from: window.from.to_string(),
        to: window.to.to_string(),
        zone: zone.iana_name().unwrap_or("local").to_string(),
        interval: window.interval,
        indexing: db.query_row("SELECT EXISTS(SELECT 1 FROM statistics_cursor)", [], |row| row.get(0))?,
        first: first.and_then(|t| Timestamp::from_millisecond(t).ok()).map(|t| t.to_zoned(zone.clone()).date().to_string()).unwrap_or_default(),
        ..Report::default()
    };
    let mut buckets = window.buckets()?;
    if let Some(first) = first.filter(|_| matches!(window.interval, Interval::Week | Interval::Month)) {
        let start = Timestamp::from_millisecond(first).map_err(|_| Error::InvalidData)?.to_zoned(zone.clone()).date();
        for date in [start, tomorrow] {
            let at = dates::midnight(date, zone)?;
            if at > window.start && at < window.end {
                if let Err(i) = buckets.binary_search_by_key(&at, |b| b.0) {
                    buckets.insert(i, (at, date.to_string()));
                }
            }
        }
    }
    for (i, (start, label)) in buckets.iter().enumerate() {
        let end = buckets.get(i + 1).map_or(window.end, |v| v.0);
        let tracked = first.is_some_and(|earliest| earliest < end && *start <= dates::day(&now));
        let format = |ms| -> Result<String> { Ok(Timestamp::from_millisecond(ms).map_err(|_| Error::InvalidData)?.to_zoned(zone.clone()).strftime("%Y-%m-%d %H:%M:%S %:z").to_string()) };
        r.chart.push(Bucket { label: label.clone(), timestamp: format!("{}\n{}", format(*start)?, format(end - 1)?), tracked, ..Bucket::default() });
    }
    let mut agg = aggregate::Rollup::default();
    let mut out = export::Output::open(task, q, &r, &window)?;
    let mut stmt =
        db.prepare("SELECT a.data,s.title,coalesce(p.name,''),coalesce(s.project,0),a.stamp FROM statistics a INDEXED BY statistics_date JOIN sessions s ON s.id=a.session LEFT JOIN projects p ON p.id=s.project WHERE ((a.stamp>=? AND a.stamp<?) OR (a.stamp>=? AND a.stamp<?)) AND s.deleted_ms IS NULL ORDER BY a.stamp DESC,a.session,a.block DESC")?;
    let mut rows = stmt.query((window.prior, window.end, year_start, year_end))?;
    let search = q.search.trim().to_lowercase();
    let mut n = 0usize;
    let mut series = BTreeSet::<String>::new();
    let mut chat_index = std::collections::HashMap::<u64, usize>::new();
    let start = q.page.saturating_mul(q.limit());
    let visible_range = start..start.saturating_add(q.limit());
    r.weekday = cursor.weekday().to_monday_zero_offset() as usize;
    while cursor < until {
        r.days.insert(cursor.to_string(), Totals::default());
        cursor = cursor.tomorrow().map_err(|_| Error::InvalidData)?;
    }
    while let Some(row) = rows.next()? {
        if n.is_multiple_of(256) && cancelled() {
            return Err(Error::Cancelled);
        }
        n += 1;
        let read = || {
            let e = read_entry(row.get_ref(0)?.as_blob().map_err(|_| Error::InvalidData)?)?;
            let at = Timestamp::from_millisecond(e.at).map_err(|_| Error::InvalidData)?.to_zoned(zone.clone());
            Ok((e, at))
        };
        let Some((mut e, at)) = catalog::readable(read())? else {
            r.unreadable += usize::from((window.start..window.end).contains(&row.get(4)?));
            continue;
        };
        e.project = row.get(3)?;
        e.summary.model = e.summary.model.as_deref().map(str::trim).filter(|m| !matches!(*m, "" | "—" | "-")).map(str::to_owned);
        let current = (window.start..window.end).contains(&e.at);
        if current {
            for d in Dimension::ALL {
                let choices = r.choices.entry(d).or_default();
                if choices.len() < 8192 {
                    choices.insert(e.key(d));
                }
            }
        }
        if q.filters.iter().any(|(d, values)| !values.is_empty() && !values.contains(&e.key(*d))) {
            continue;
        }
        if !search.is_empty() && ![row.get::<_, String>(1)?, row.get(2)?, e.key(Dimension::Provider), e.key(Dimension::Model), e.key(Dimension::Effort)].iter().any(|v| v.to_lowercase().contains(&search)) {
            continue;
        }
        if (year_start..year_end).contains(&e.at) {
            if let Some(day) = r.days.get_mut(&at.date().to_string()) {
                aggregate::record(day, &e);
            }
        }
        if !current {
            if (window.prior..window.prior_end).contains(&e.at) {
                aggregate::record(&mut r.previous, &e);
            }
            continue;
        }
        let model = e.key(Dimension::Model);
        if r.distribution.len() < 2048 || r.distribution.contains_key(&model) {
            let group = r.distribution.entry(model.clone()).or_default();
            if group.totals.turns == 0 {
                group.provider = e.provider.label().to_owned();
            } else if group.provider != e.provider.label() {
                group.provider.clear();
            }
            aggregate::record(&mut group.totals, &e);
        } else {
            r.incomplete = true;
        }
        let mut name = if model.is_empty() { "—".to_owned() } else { model };
        if q.split_models {
            if let Some(effort) = &e.summary.effort {
                name.push_str(&format!(" · {effort}"));
            }
            if let Some(fast) = e.summary.fast {
                name.push_str(if fast { " · Fast" } else { " · Standard" });
            }
        }
        agg.add(format!("{} / {}", e.provider.label(), name), &e, &mut r, &window);
        let bucket = buckets.partition_point(|(start, _)| *start <= e.at).saturating_sub(1);
        if let Some(b) = r.chart.get_mut(bucket) {
            aggregate::record(&mut b.totals, &e);
            let mut key = e.key(q.group);
            if series.len() < 16 {
                series.insert(key.clone());
            }
            if !series.contains(&key) {
                key = "…".into();
            }
            aggregate::record(b.series.entry(key).or_default(), &e);
        }
        let next = chat_index.len();
        if next < 200_000 || chat_index.contains_key(&e.session) {
            let idx = *chat_index.entry(e.session).or_insert(next);
            if q.history_chat.is_none() && visible_range.contains(&idx) {
                if idx == next {
                    r.chats.push(ChatUsage { session: e.session, date: at.strftime("%Y-%m-%d %H:%M:%S %:z").to_string(), ..ChatUsage::default() });
                }
                let chat = &mut r.chats[idx - start];
                chat.turns += 1;
                if let Some(tokens) = e.summary.usage.filter(|u| !u.partial).and_then(|u| u.token_count()) {
                    chat.tokens = Some(chat.tokens.unwrap_or_default().saturating_add(tokens));
                    chat.measured += 1;
                }
            }
        } else {
            r.incomplete = true;
        }
        let visible = if let Some(id) = q.history_chat {
            if id == e.session {
                let show = visible_range.contains(&r.history_count);
                r.history_count += 1;
                show
            } else {
                false
            }
        } else {
            visible_range.contains(&(r.total.turns as usize))
        };
        aggregate::record(&mut r.total, &e);
        if visible || out.is_some() {
            e.date = at.strftime("%Y-%m-%d %H:%M:%S %:z").to_string();
            if let Some(o) = &mut out {
                o.entry(&e)?;
            }
            if visible {
                r.history.push(e);
            }
        }
    }
    if q.history_chat.is_none() {
        r.history_count = chat_index.len();
    }
    agg.finish(&mut r);
    if let Some(out) = out {
        out.finish(&r)?;
    }
    Ok(r)
}
