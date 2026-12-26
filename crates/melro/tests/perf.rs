#![cfg(windows)]
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod stage;
#[path = "perf/metrics.rs"]
mod metrics;
#[path = "perf/input.rs"]
mod input;

use melro_core::{event::Scope, ids::SessionId, transcript::Body};
use melro_gfx::a11y::{Role, Tree};
use melro_lab::seed::{MARKER, Seed};
use melro_store::Store;
use metrics::{Report, Samples, Start};
use stage::Stage;
use std::{
    env, fs,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

struct Run(PathBuf);

impl Run {
    fn new() -> Self {
        let source = PathBuf::from(env::var_os("MELRO_PERF_DATA").expect("set MELRO_PERF_DATA to a melro-lab seed directory"));
        let seed: Seed = serde_json::from_slice(&fs::read(source.join(MARKER)).unwrap()).unwrap();
        assert_eq!(seed.sessions, 24);
        let lock = fs::File::options().read(true).write(true).open(source.join("melro.db.lock")).unwrap();
        lock.try_lock().expect("close Melro before copying the seed");
        let folder = env::temp_dir().join(format!("melro-perf-{}", std::process::id()));
        fs::create_dir(&folder).unwrap();
        for name in ["melro.db", "melro.db-wal"] {
            if source.join(name).try_exists().unwrap() {
                fs::copy(source.join(name), folder.join(name)).unwrap();
            }
        }
        let bin = folder.join("bin");
        stage::fake_providers(&bin);
        // SAFETY: This test runs alone and configures the environment before launching Melro threads.
        unsafe {
            env::set_var("PATH", &bin);
            env::set_var("MELRO_DATA", &folder);
            env::set_var("MELRO_DISABLE_WSL_DISCOVERY", "1");
        }
        Self(folder)
    }
}

impl Drop for Run {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

fn catalog(path: &Path, report: &mut Report) -> u32 {
    let mut opens = Samples::default();
    let mut indexes = Samples::default();
    let mut count = 0;
    for _ in 0..20 {
        let start = Start::now();
        let db = Store::open(path).unwrap();
        opens.add(&start);
        opens.snapshot();
        let snapshot = db.snapshot().unwrap().wait().unwrap();
        assert_eq!(snapshot.sessions.len(), 24);
        assert!(snapshot.sessions.iter().all(|s| s.blocks > 0 && s.draft.text.is_empty()));
        let start = Start::now();
        let index = db.index(SessionId(100), Scope::Foreground).unwrap().wait().unwrap();
        indexes.add(&start);
        indexes.snapshot();
        count = index.metas.len() as u32;
    }
    report.push("store.open", opens);
    report.push("store.index", indexes);
    count
}

fn ready(tree: &Tree, title: &str, position: Option<&str>) -> bool {
    let Some(list) = tree.nodes.iter().find(|n| n.role == Role::List && n.name == title) else { return false };
    tree.nodes.iter().any(|n| {
        n.parent == Some(list.id)
            && n.role == Role::ListItem
            && position.is_none_or(|s| s == n.name)
            && n.bounds.bottom() > list.bounds.y
            && n.bounds.y < list.bounds.bottom()
            && tree.nodes.iter().any(|t| t.parent == Some(n.id) && !t.name.is_empty() && t.bounds.bottom() > list.bounds.y && t.bounds.y < list.bounds.bottom())
    })
}

fn until(stage: &mut Stage, mut done: impl FnMut(&Tree) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while !done(&stage.tree()) {
        assert!(Instant::now() < deadline, "{}", stage::describe(&stage.tree()));
        stage.step(Duration::from_millis(1));
        stage.screen.draw_and_wait().unwrap();
    }
}

fn released(path: &Path) {
    let lock = fs::File::options().read(true).write(true).open(path.with_extension("db.lock")).unwrap();
    lock.lock().unwrap();
}

fn startup(report: &mut Report, last: &str, path: &Path) -> Stage {
    let mut frames = Samples::default();
    let mut viewports = Samples::default();
    let mut open = || {
        let start = Start::now();
        let mut stage = Stage::open(false, 1600, 900, 1.);
        stage.screen.draw_and_wait().unwrap();
        frames.add(&start);
        frames.snapshot();
        until(&mut stage, |tree| ready(tree, "Chat 000", Some(last)));
        viewports.add(&start);
        viewports.snapshot();
        stage
    };
    for _ in 0..9 {
        open().close();
        released(path);
    }
    let mut stage = open();
    report.push("stage.first", frames);
    report.push("stage.viewport", viewports);
    until(&mut stage, |tree| (1..4).all(|p| ready(tree, &format!("Chat {p:03}"), None)));
    stage.shot("perf-four");
    stage
}

fn verify_streams(path: &Path) {
    let db = Store::open(path).unwrap();
    let snapshot = db.snapshot().unwrap().wait().unwrap();
    for id in 100..104 {
        let chat = snapshot.sessions.iter().find(|s| s.meta.id == SessionId(id)).unwrap();
        let page = db.blocks(chat.meta.id, Scope::Foreground, chat.blocks - 4..chat.blocks).unwrap().wait().unwrap();
        let lengths: Vec<_> = page
            .blocks
            .iter()
            .filter_map(|b| match &b.body {
                Body::Assistant { text, complete: true, .. } if text.starts_with("start ") && text.ends_with(" done") => Some(text.split_whitespace().count()),
                _ => None,
            })
            .collect();
        assert_eq!(lengths, [1500, 3750], "chat {id} needs both full responses");
    }
}

#[test]
#[ignore = "cargo test --profile measure -p melro --test perf -- --ignored --nocapture --test-threads=1"]
fn release_workload() {
    if cfg!(debug_assertions) {
        panic!("use --profile measure");
    }
    let run = Run::new();
    let path = run.0.join("melro.db");
    let mut report = Report::default();
    let blocks = catalog(&path, &mut report);
    let last = format!("{blocks} / {blocks}");
    let mut stage = startup(&mut report, &last, &path);
    input::interact(&mut stage, &mut report, &format!("1 / {blocks}"), &last);
    input::stream(&mut stage, &mut report, "stream");
    input::stream(&mut stage, &mut report, "burst");
    input::churn(&mut stage, &mut report);
    stage.close();
    released(&path);
    verify_streams(&path);
    report.print();
}
