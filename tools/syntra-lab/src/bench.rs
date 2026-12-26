use syntra_core::{
    document::Document,
    event::{Scope, SessionEvent},
    ids::{SessionId, ConnectionId},
    layout::{Area, Layout, MinSize, Side, Solved},
    session::{Change, SessionState},
};
use syntra_lab::{corpus, Style};
use std::{
    hint::black_box,
    io::{self, Write},
    time::Instant,
};

const RUNS: usize = 1000;
#[derive(serde::Serialize)]
struct Metric {
    name: &'static str,
    iterations: usize,
    units: usize,
    median_ns: u128,
    p95_ns: u128,
    worst_ns: u128,
    units_per_second: f64,
}

fn measure<T>(name: &'static str, units: usize, mut prepare: impl FnMut() -> T, mut measured: impl FnMut(&mut T)) -> Metric {
    let mut samples = Vec::with_capacity(RUNS);
    for pass in 0..RUNS + 20 {
        let mut data = prepare();
        let start = Instant::now();
        measured(black_box(&mut data));
        let ns = start.elapsed().as_nanos();
        black_box(&data);
        if pass >= 20 {
            samples.push(ns);
        }
    }
    samples.sort_unstable();
    let median_ns = (samples[RUNS / 2 - 1] + samples[RUNS / 2]) / 2;
    Metric { name, iterations: RUNS, units, median_ns, p95_ns: samples[RUNS * 95 / 100 - 1], worst_ns: samples[RUNS - 1], units_per_second: units as f64 * 1e9 / median_ns.max(1) as f64 }
}

fn core() -> Vec<Metric> {
    let session = SessionId(1);
    let connection = ConnectionId(1);
    let events: Vec<_> = corpus(600, Style::Mixed, 13).enumerate().map(|(i, event)| SessionEvent { session, connection, at_ms: i as i64, scope: Scope::Foreground, event }).collect();
    let new_session = || {
        let mut state = SessionState::new(session, Default::default());
        state.connecting(connection);
        state
    };
    let reducer = measure(
        "reducer",
        events.len(),
        || (new_session(), events.clone()),
        |(state, events)| {
            for event in events.drain(..) {
                black_box(state.apply(event));
            }
        },
    );
    let mut state = new_session();
    let mut patches = vec![];
    for event in events {
        state.apply(event);
        for change in state.take_batch().iter().flat_map(|batch| batch.changes.iter()) {
            if let Change::Block { patch, .. } = change {
                patches.push(patch.clone());
            }
        }
    }
    let apply = measure(
        "patch",
        patches.len(),
        || (Document::default(), patches.clone()),
        |(doc, patches)| {
            for patch in patches.drain(..) {
                black_box(doc.apply(patch));
            }
        },
    );
    let mut state = new_session();
    for (i, event) in corpus(6000, Style::Mixed, 23).enumerate() {
        state.apply(SessionEvent { session, connection, at_ms: i as i64, scope: Scope::Foreground, event });
    }
    let blocks = state.take_batch().map(|batch| batch.changes).unwrap_or_default();
    let load = || {
        let mut doc = Document::default();
        for change in blocks.iter() {
            if let Change::Block { patch, .. } = change {
                doc.apply(patch.clone());
            }
        }
        doc
    };
    let doc = load();
    let budget = doc.loaded_bytes() / 3;
    let end = doc.len() as u32;
    let shed = measure("shed", doc.len(), load, |doc| doc.shed(budget, end.saturating_sub(5)..end));
    vec![reducer, apply, shed]
}

fn layout() -> io::Result<Vec<Metric>> {
    let mut metrics = vec![];
    let mut layout = Layout::new();
    for (name, count) in [("layout_4", 4), ("layout_16", 16)] {
        let area = Area { x: 0., y: 0., w: 1920., h: 1080. };
        let minimum = MinSize { w: 100., h: 90. };
        loop {
            let solved = layout.solve(area, minimum, 4.);
            if solved.panes.len() >= count {
                break;
            }
            let (id, rect) = solved.panes.iter().max_by(|a, b| (a.1.w * a.1.h).total_cmp(&(b.1.w * b.1.h))).ok_or_else(|| io::Error::other("empty layout"))?;
            layout.split_with_new(*id, if rect.w > rect.h { Side::Right } else { Side::Bottom }).map_err(|e| io::Error::other(format!("{e:?}")))?;
        }
        let mut solved = Solved::default();
        let batch = 32;
        metrics.push(measure(
            name,
            batch,
            || (),
            |_| {
                for step in 0..batch {
                    let resized = Area { w: area.w - step as f32, ..area };
                    layout.solve_into(black_box(resized), minimum, 4., &mut solved);
                    black_box(&solved);
                }
            },
        ));
    }
    Ok(metrics)
}

pub fn run(suite: &str) -> io::Result<()> {
    let metrics = match suite {
        "core" => core(),
        "layout" => layout()?,
        _ => return Err(super::invalid("expected core or layout")),
    };
    let mut out = io::stdout().lock();
    writeln!(out, "benchmark     iterations   units   median(ns)      p95(ns)    worst(ns)      units/s")?;
    for m in &metrics {
        writeln!(out, "{:<13} {:>10} {:>7} {:>12} {:>12} {:>12} {:>12.0}", m.name, m.iterations, m.units, m.median_ns, m.p95_ns, m.worst_ns, m.units_per_second)?;
    }
    for m in metrics {
        serde_json::to_writer(&mut out, &m)?;
        writeln!(out)?;
    }
    Ok(())
}
