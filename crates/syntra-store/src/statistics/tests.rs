use super::*;
#[test]
fn calendar_boundaries() {
    let now = "2026-03-08T14:00-04:00[America/New_York]".parse::<Zoned>().unwrap();
    let q = Query { range: Range::Today, ..Query::default() };
    let w = dates::window(&q, now.clone(), 0).unwrap();
    assert_eq!(w.end - w.start, 23 * 3600000);
    assert_eq!(w.buckets().unwrap().len(), 23);
    let w = dates::window(&Query { range: Range::Month, shift: -1, ..q }, now, 0).unwrap();
    assert_eq!(w.from.to_string(), "2026-02-01");
    assert_eq!(w.to.to_string(), "2026-02-28");
}

use syntra_core::{
    event::{TurnUsage, ProviderKind},
    transcript::TurnSummary,
};

fn fixture(i: u64, at: i64) -> Entry {
    let provider = if i.is_multiple_of(2) { ProviderKind::Codex } else { ProviderKind::Claude };
    let tokens = TurnUsage { input: Some(1000 + i % 11), cached_input: Some(900), output: Some(100), reasoning: Some(45), ..Default::default() };
    Entry {
        prompt: Some(true),
        provider,
        project: i % 250 + 1,
        session: i % 1000 + 1,
        block: i as u32,
        environment: "Local".into(),
        account: None,
        status: "completed".into(),
        at,
        date: String::new(),
        activity_known: true,
        summary: TurnSummary { model: Some(format!("Model {}", i % 37)), effort: Some("high".into()), started_ms: at - 3600000, ended_ms: at, usage: Some(tokens), commands: 4, files: Some(2), ..Default::default() },
    }
}

#[test]
fn statistics_decode_legacy_and_model_totals_and_count_only_complete_turns() {
    let mut entry = fixture(1, 1500);
    for prompt in [None, Some(true), Some(false)] {
        let usage = (Some(8u64), Some(6u64), Some(2u64), Some(1u64), None::<u64>, false, None::<u64>, None::<u64>);
        let old = Entry {
            prompt,
            provider: entry.provider,
            session: entry.session,
            project: entry.project,
            block: entry.block,
            account: None,
            status: entry.status.clone(),
            environment: entry.environment.clone(),
            date: entry.date.clone(),
            at: entry.at,
            activity_known: true,
            summary: TurnSummary { usage: Some(usage), agents: Some(2), ..Default::default() },
        };
        let decoded = read_entry(&encode(&old).unwrap()).unwrap();
        assert_eq!(decoded.prompt, prompt);
        assert_eq!(decoded.summary.usage.unwrap().token_count(), Some(14));
        assert_eq!(decoded.summary.usage.unwrap().usage_source, None);
        assert_eq!(decoded.summary.agents, Some(2));
    }
    let mut totals = Totals::default();
    for complete in [true, false] {
        let usage = TurnUsage { input: Some(if complete { 28988 } else { 0 }), output: Some(if complete { 250 } else { 0 }), partial: !complete, main_agent_tokens: Some(0), usage_source: Some(syntra_core::event::UsageSource::ModelTotals), ..Default::default() };
        entry.summary.usage = Some(usage);
        let decoded = read_entry(&encode(&(ENTRY_VERSION, &entry)).unwrap()).unwrap();
        assert_eq!(decoded.summary.usage, Some(usage));
        aggregate::record(&mut totals, &decoded);
    }
    assert_eq!((totals.tokens, totals.measured, totals.partial), (Some(29238), 1, 1));
}

fn make(count: usize) -> Connection {
    make_at(count, &Zoned::now())
}

fn make_at(count: usize, present: &Zoned) -> Connection {
    let mut db = Connection::open_in_memory().unwrap();
    db.execute_batch("CREATE TABLE finished_turns(block INTEGER);CREATE TABLE schema_version(version INTEGER);CREATE TABLE sessions(id INTEGER PRIMARY KEY, title TEXT,project INTEGER,deleted_ms INTEGER);CREATE TABLE projects(id INTEGER PRIMARY KEY,name TEXT);")
        .unwrap();
    db.execute_batch(include_str!("schema.sql")).unwrap();
    let tx = db.transaction().unwrap();
    for i in 1..=250 {
        tx.execute("INSERT INTO projects VALUES(?,?)", (i, format!("Project {i}"))).unwrap();
    }
    for i in 1..=1000 {
        tx.execute("INSERT INTO sessions VALUES(?,?,?,NULL)", (i, format!("Chat {i}"), (i - 1) % 250 + 1)).unwrap();
    }
    let now = dates::day(&present.yesterday().unwrap().with().hour(12).build().unwrap());
    {
        let mut stmt = tx.prepare("INSERT INTO statistics(session,block,stamp,data) VALUES(?,?,?,?)").unwrap();
        for i in 0..count as u64 {
            let mut entry = fixture(i, now - (i / 4) as i64 * 3600000);
            if i % 31 == 30 {
                entry.summary.usage = None;
            }
            if i % 23 == 22 {
                if let Some(usage) = entry.summary.usage.as_mut() {
                    usage.partial = true;
                }
            }
            stmt.execute((entry.session, entry.block, entry.at, encode(&(ENTRY_VERSION, &entry)).unwrap())).unwrap();
        }
    }
    begin_coverage(&tx, dates::day(present)).unwrap();
    tx.commit().unwrap();
    db
}
#[test]
fn cache_is_weighted_and_parallel_intervals_are_merged() {
    let db = make(4);
    let q = Query { range: Range::All, ..Default::default() };
    let r = query(&db, &q, &Task::Load, || false).unwrap();
    assert_eq!(r.total.milliseconds, 14400000);
    assert_eq!(r.wall_ms, 3600000);
    assert_eq!(r.total.tokens, Some(4406));
    assert_eq!(r.total.cached, Some(3600));
    assert_eq!(r.total.value(Metric::Hit), Some(360000. / 4006.));
    assert_eq!(r.total.reasoning, Some(180));
    assert_eq!(r.providers.len(), 2);
    let mut filter = q.clone();
    filter.filters.insert(Dimension::Provider, BTreeSet::from(["Claude".into()]));
    let r = query(&db, &filter, &Task::Load, || false).unwrap();
    assert_eq!(r.total.turns, 2);
    assert_eq!(r.total.tokens, Some(2204));
    assert!(matches!(query(&db, &filter, &Task::Load, || true), Err(Error::Cancelled)));
    db.execute("UPDATE sessions SET deleted_ms=1 WHERE id=2", []).unwrap();
    assert_eq!(query(&db, &filter, &Task::Load, || false).unwrap().total.turns, 1);
}
#[test]
#[ignore = "isolated 100k aggregate workload"]
fn statistics_large() {
    let db = make(100000);
    let mut q = Query { range: Range::All, ..Default::default() };
    for mode in 0..4 {
        if mode == 1 {
            q.range = Range::Thirty;
        }
        if mode == 2 {
            q.range = Range::All;
            q.filters.insert(Dimension::Provider, BTreeSet::from(["Claude".into()]));
        }
        if mode == 3 {
            q.filters.insert(Dimension::Model, BTreeSet::from(["Model 3".into(), "Model 9".into()]));
        }
        let now = std::time::Instant::now();
        let r = query(&db, &q, &Task::Load, || false).unwrap();
        println!("mode={mode} elapsed_ms={:.2} turns={} bins={} models={} projects={} output_bytes={}", now.elapsed().as_secs_f64() * 1000., r.total.turns, r.chart.len(), r.models.len(), r.projects.len(), to_record(&r).unwrap().len());
        assert!(r.history.len() <= PAGE);
        assert_eq!(r.total.turns, r.chart.iter().map(|b| b.totals.turns).sum::<u64>());
        if mode == 0 {
            assert_eq!(r.total.turns, 100000);
            assert_eq!(r.projects.len(), 250);
        }
        if mode == 2 {
            assert_eq!(r.total.turns, 50000);
        }
    }
}

#[test]
fn partial_coverage_and_time_windows() {
    let now = "2026-11-01T14:00-05:00[America/New_York]".parse::<Zoned>().unwrap();
    let q = Query { range: Range::Today, ..Default::default() };
    let w = dates::window(&q, now.clone(), 0).unwrap();
    assert_eq!(w.buckets().unwrap().len(), 25);
    let w = dates::window(&Query { range: Range::Hours, ..q.clone() }, now.clone(), 0).unwrap();
    assert_eq!(w.buckets().unwrap().len(), 24);
    let w = dates::window(&Query { range: Range::Custom("1927-01-01".into(), "2026-12-31".into()), ..q }, now, 0).unwrap();
    assert_eq!(w.buckets().unwrap().len(), 1200);
    let mut t = Totals::default();
    let mut e = fixture(0, 0);
    aggregate::record(&mut t, &e);
    e.summary.usage.as_mut().unwrap().cached_input = None;
    aggregate::record(&mut t, &e);
    assert_eq!(t.value(Metric::Hit), Some(90.));
    assert_eq!(t.input, Some(2000));
    assert_eq!(t.cache_base, Some(1000));
}

#[test]
fn independent_year_range_includes_leap_day_and_keeps_scope() {
    let now = "2024-02-29T00:01+03:00[Europe/Moscow]".parse::<Zoned>().unwrap();
    let (a, b) = dates::year(&now, 0).unwrap();
    assert_eq!((a.to_string(), b.to_string()), ("2024-01-01".into(), "2025-01-01".into()));
    assert_eq!(dates::year(&now, -1).unwrap().1, a);
    assert_eq!(a.duration_until(b).as_secs() / 86400, 366);
    for (current, earlier, year) in
        [("2027-01-01T10:59:59.999+00:00[UTC]", 0, "2026"), ("2027-01-01T11:02:30.125+00:00[UTC]", 0, "2026"), ("2027-01-01T12:02:30.125+00:00[UTC]", 2, "2026"), ("2027-01-01T14:16:00+00:00[UTC]", 4, "2026"), ("2024-07-10T14:16:00+00:00[UTC]", 4, "2024")]
    {
        let current = current.parse::<Zoned>().unwrap();
        let db = make_at(8, &current);
        let calendar_shift = i32::from(current.yesterday().unwrap().year()) - i32::from(current.year());
        let mut q = Query { range: Range::Today, calendar_shift, ..Default::default() };
        q.filters.insert(Dimension::Provider, BTreeSet::from(["Claude".into()]));
        let report = query_at(&db, &q, &Task::Load, current.clone(), || false).unwrap();
        assert_eq!(report.total.turns, 0);
        assert_eq!(report.previous.turns, earlier, "{current}");
        assert_eq!(report.days.values().map(|t| t.turns).sum::<u64>(), 4);
        assert_eq!(report.days.len(), if year == "2024" { 366 } else { 365 });
        assert_eq!(report.days.first_key_value().unwrap().0, &format!("{year}-01-01"));
        assert_eq!(report.days.last_key_value().unwrap().0, &format!("{year}-12-31"));
        q.calendar_shift -= 1;
        let previous = query_at(&db, &q, &Task::Load, current, || false).unwrap();
        assert!(previous.days.values().all(|t| t.turns == 0));
        assert_eq!(previous.previous, report.previous);
    }
}

#[test]
fn unreadable_turns_are_skipped_and_counted() {
    let now = "2027-01-01T14:16:00+00:00[UTC]".parse::<Zoned>().unwrap();
    let db = make_at(8, &now);
    db.execute("UPDATE statistics SET data=x'02ffffff' WHERE session=2", []).unwrap();
    db.execute("UPDATE statistics SET data='text' WHERE session=3", []).unwrap();
    db.execute("UPDATE statistics SET data=x'09' WHERE session=4", []).unwrap();
    let report = |range| query_at(&db, &Query { range, ..Default::default() }, &Task::Load, now.clone(), || false).unwrap();
    let all = report(Range::All);
    assert_eq!((all.total.turns, all.unreadable), (5, 3));
    let today = report(Range::Today);
    assert_eq!((today.total.turns, today.previous.turns, today.unreadable), (0, 5, 0));
    db.execute("INSERT INTO statistics(session,block,stamp,data) VALUES(1,900,?,x'ff')", [dates::day(&now)]).unwrap();
    let path = std::env::temp_dir().join(format!("syntra-statistics-{}.json", SessionId::fresh().0));
    query_at(&db, &Query { range: Range::All, ..Default::default() }, &Task::Export(path.clone(), Dataset::Turns), now.clone(), || false).unwrap();
    let exported: serde_json::Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    std::fs::remove_file(path).unwrap();
    assert_eq!((exported["rows"].as_array().unwrap().len(), &exported["unreadable_turns"]), (5, &serde_json::json!(4)));
}

#[test]
fn chat_history_has_bounded_stable_pages_and_filtered_drill_down() {
    let db = make(2100);
    let mut q = Query { range: Range::All, page: 49, page_size: 8, ..Default::default() };
    let report = query(&db, &q, &Task::Load, || false).unwrap();
    assert_eq!(report.history_count, 1000);
    assert_eq!(report.chats.len(), 8);
    assert_eq!(report.chats[0].session, 393);
    assert_eq!(report.chats[0].turns, 2);
    q.page = 0;
    q.history_chat = Some(393);
    let turns = query(&db, &q, &Task::Load, || false).unwrap();
    assert_eq!(turns.history_count, 2);
    assert_eq!(turns.history.len(), 2);
    assert!(turns.history.iter().all(|e| e.session == 393));
    assert_eq!(turns.history[0].block, 392);
    assert_eq!(turns.total, report.total);
    q.history_chat = None;
    q.search = "Chat 1000".into();
    let filtered = query(&db, &q, &Task::Load, || false).unwrap();
    assert_eq!(filtered.history_count, 1);
    assert_eq!(filtered.chats[0].session, 1000);
    q.search = "missing".into();
    let empty = query(&db, &q, &Task::Load, || false).unwrap();
    assert_eq!(empty.history_count, 0);
    assert!(empty.chats.is_empty());
}

#[test]
fn chart_coverage_splits_coarse_edges_and_survives_empty_filters() {
    let db = make(1);
    db.execute("DELETE FROM statistics_cursor", []).unwrap();
    let now = Zoned::now();
    let from = now.date().checked_sub(10.days()).unwrap().to_string();
    let to = now.date().tomorrow().unwrap().to_string();
    for interval in [Interval::Day, Interval::Week, Interval::Month] {
        let q = Query { range: Range::Custom(from.clone(), to.clone()), interval, search: "no such match".into(), ..Default::default() };
        let r = query(&db, &q, &Task::Load, || false).unwrap();
        assert_eq!(r.total.turns, 0);
        assert!(r.chart.iter().any(|b| b.tracked));
        assert!(!r.chart.first().unwrap().tracked);
        assert!(!r.chart.last().unwrap().tracked);
    }
}

#[test]
fn coverage_outlives_the_first_chat_and_restarts_on_clear() {
    let db = make(5);
    let q = Query { range: Range::All, ..Default::default() };
    let read = || query(&db, &q, &Task::Load, || false).unwrap();
    let first = read().first;
    db.execute("DELETE FROM statistics", []).unwrap();
    begin_coverage(&db, Timestamp::now().as_millisecond()).unwrap();
    let empty = read();
    assert_eq!(empty.first, first);
    assert_eq!(empty.total.turns, 0);
    assert!(empty.chart.iter().all(|b| b.tracked));
    clear(&db).unwrap();
    assert_eq!(read().first, Zoned::now().date().to_string());
}
