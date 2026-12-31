#![cfg(windows)]
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod stage;
#[path = "perf/heap.rs"]
mod heap;
#[path = "perf/metrics.rs"]
mod metrics;
#[path = "perf/input.rs"]
mod input;
#[path = "perf/large.rs"]
mod large;

use syntra_core::{event::Scope, ids::SessionId, transcript::Body};
use syntra_gfx::a11y::{Node, Role, Tree};
use syntra_lab::seed::{MARKER, Seed};
use syntra_store::Store;
use metrics::{Report, Samples, Start};
use stage::Stage;
use std::{
    env, fs,
    path::{Path, PathBuf},
    sync::{Mutex, MutexGuard},
    time::{Duration, Instant},
};

struct Run {
    folder: PathBuf,
    words: usize,
    _environment: MutexGuard<'static, ()>,
}

impl Run {
    fn new() -> Self {
        if cfg!(debug_assertions) {
            panic!("use --profile measure");
        }
        static ENVIRONMENT: Mutex<()> = Mutex::new(());
        let environment = ENVIRONMENT.lock().unwrap();
        let source = PathBuf::from(env::var_os("SYNTRA_PERF_DATA").expect("set SYNTRA_PERF_DATA to a syntra-lab seed directory"));
        let seed: Seed = serde_json::from_slice(&fs::read(source.join(MARKER)).unwrap()).unwrap();
        assert_eq!(seed.sessions, 24);
        assert!(seed.large >= 4);
        assert!(seed.words >= 1_000_000 || env::var_os("SYNTRA_PERF_SCALE").is_some());
        let lock = fs::File::options().read(true).write(true).open(source.join("syntra.db.lock")).unwrap();
        lock.try_lock().expect("close Syntra before copying the seed");
        let folder = env::temp_dir().join(format!("syntra-perf-{}", std::process::id()));
        fs::create_dir(&folder).unwrap();
        for name in ["syntra.db", "syntra.db-wal"] {
            if source.join(name).try_exists().unwrap() {
                fs::copy(source.join(name), folder.join(name)).unwrap();
            }
        }
        let bin = folder.join("bin");
        stage::fake_providers(&bin);
        // SAFETY: This test runs alone and configures the environment before launching Syntra threads.
        unsafe {
            env::set_var("PATH", &bin);
            for name in ["HOME", "USERPROFILE", "APPDATA", "LOCALAPPDATA"] {
                env::set_var(name, &folder);
            }
            env::set_var("CODEX_HOME", folder.join(".codex"));
            env::set_var("CLAUDE_CONFIG_DIR", folder.join(".claude"));
            env::set_var("SYNTRA_DATA", &folder);
            env::set_var("SYNTRA_DISABLE_WSL_DISCOVERY", "1");
        }
        Self { folder, words: seed.words, _environment: environment }
    }
}

impl Drop for Run {
    fn drop(&mut self) {
        if let Err(error) = fs::remove_dir_all(&self.folder) {
            eprintln!("cleanup {:?}: {error}", self.folder);
            assert!(std::thread::panicking());
        }
    }
}

fn catalog(path: &Path, report: &mut Report) -> Vec<u32> {
    let mut opens = Samples::default();
    let mut indexes = Samples::default();
    let mut counts = vec![];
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
        counts = (100..124).map(|id| snapshot.sessions.iter().find(|s| s.meta.id == SessionId(id)).unwrap().blocks).collect();
        assert_eq!(counts[0], index.metas.len() as u32);
    }
    report.push("store.open", opens);
    report.push("store.index", indexes);
    counts
}

fn place(node: &Node) -> String {
    node.position.map_or_else(String::new, |p| format!("{} / {}", p.index + 1, p.size))
}

fn ready(tree: &Tree, title: &str, position: Option<&str>) -> bool {
    ready_with(tree, title, position, |t| !t.name.is_empty())
}

fn ready_with(tree: &Tree, title: &str, position: Option<&str>, accepts: impl Fn(&Node) -> bool) -> bool {
    let Some(list) = tree.nodes.iter().find(|n| n.role == Role::List && n.name == title) else { return false };
    tree.nodes.iter().any(|n| {
        n.parent == Some(list.id)
            && n.role == Role::ListItem
            && position.is_none_or(|s| s == place(n))
            && n.bounds.bottom() > list.bounds.y
            && n.bounds.y < list.bounds.bottom()
            && tree.nodes.iter().any(|t| t.parent == Some(n.id) && accepts(t) && t.bounds.bottom() > list.bounds.y && t.bounds.y < list.bounds.bottom())
    })
}

#[track_caller]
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
    let mut all = Samples::default();
    let mut open = || {
        let start = Start::now();
        let mut stage = Stage::open(false, 1600, 900, 1.);
        stage.screen.draw_and_wait().unwrap();
        frames.add(&start);
        frames.snapshot();
        until(&mut stage, |tree| ready(tree, "Chat 000", Some(last)));
        viewports.add(&start);
        until(&mut stage, |tree| (1..4).all(|p| ready(tree, &format!("Chat {p:03}"), None)));
        all.add(&start);
        viewports.snapshot();
        stage
    };
    for _ in 0..19 {
        open().close();
        released(path);
    }
    let mut stage = open();
    report.push("stage.first", frames);
    report.push("stage.restore", all);
    report.push("stage.viewport", viewports);
    until(&mut stage, |tree| (1..4).all(|p| ready(tree, &format!("Chat {p:03}"), None)));
    stage.shot("perf-four");
    stage
}

fn verify_corpus(path: &Path, counts: &[u32]) {
    use syntra_store::{Leaf, OperationField};
    let db = Store::open(path).unwrap();
    let (mut code, mut tools, mut images, mut large, mut tables, mut links, mut long) = (0, 0, 0, 0, 0, 0, 0);
    for (lane, &end) in counts.iter().take(4).enumerate() {
        let id = SessionId(100 + lane as u64);
        let mut words = 0;
        let mut offset = 0;
        while offset < end {
            let page = db.blocks(id, Scope::Foreground, offset..end).unwrap().wait().unwrap();
            assert!(!page.blocks.is_empty());
            for block in &page.blocks {
                assert_eq!(block.id.0, offset);
                offset += 1;
                match &block.body {
                    Body::Assistant { text, complete: true, .. } => {
                        words += text.split_whitespace().filter(|word| word.chars().any(char::is_alphabetic)).count();
                        let mut inside = false;
                        for line in text.lines() {
                            if line.starts_with("```") {
                                inside = !inside
                            } else if inside && !line.trim().is_empty() {
                                code += 1
                            }
                        }
                        assert!(!inside);
                        links += text.matches("](./report.md)").count();
                        tables += text.matches("|:---|---:|---:|").count();
                        long += usize::from(text.len() > 128 * 1024);
                    }
                    Body::Work(group) => tools += group.operations.len(),
                    Body::Image { .. } => images += 1,
                    _ => {}
                }
            }
            for preview in page.previews {
                if matches!(preview.leaf, Leaf::Operation { field: OperationField::Diff, .. }) {
                    let diff = db.read_leaf(id, Scope::Foreground, preview.block, preview.leaf, 0, 256 << 10).unwrap().wait().unwrap();
                    assert_eq!(diff.text.len() as u64, preview.total);
                    large += usize::from(diff.text.lines().filter(|s| s.starts_with(['+', '-'])).count() >= 20000);
                }
            }
        }
        println!("Chat {lane:03}: {words} words");
        assert!(words >= 1_000_000);
    }
    println!("stored code={code} tools={tools} large={large} images={images} links={links} tables={tables} long={long}");
    assert!(code >= 100000 && tools >= 5000 && large == 1 && images > 0 && links > 0 && tables > 0 && long >= 4);
}

fn verify_streams(path: &Path, counts: &[u32], commands: &[Vec<String>]) {
    let db = Store::open(path).unwrap();
    let snapshot = db.snapshot().unwrap().wait().unwrap();
    assert_eq!(snapshot.sessions.len(), 24);
    for (lane, &start) in counts.iter().enumerate() {
        let chat = snapshot.sessions.iter().find(|s| s.meta.id == SessionId(100 + lane as u64)).unwrap();
        let page = db.blocks(chat.meta.id, Scope::Foreground, start..chat.blocks).unwrap().wait().unwrap();
        let mut texts = page.blocks.iter().filter_map(|b| match &b.body {
            Body::User { text, .. } => Some((true, text.as_ref())),
            Body::Assistant { text, complete, .. } => {
                assert!(*complete);
                Some((false, text.as_str()))
            }
            _ => None,
        });
        for (i, total) in [10000, 15000].into_iter().enumerate() {
            assert_eq!(texts.next(), Some((true, commands[i][lane].as_str())));
            let expected = (lane..total).step_by(24).enumerate().map(|(n, _)| format!("c{lane:02}w{n:04}")).collect::<Vec<_>>().join(" ");
            assert_eq!(texts.next(), Some((false, expected.as_str())), "chat {lane}");
        }
        assert!(texts.next().is_none());
    }
}

#[test]
#[ignore = "cargo test --profile measure -p syntra --test perf -- --ignored --nocapture --test-threads=1"]
fn release_workload() {
    let run = Run::new();
    let path = run.folder.join("syntra.db");
    let mut report = Report::default();
    let counts = catalog(&path, &mut report);
    let blocks = counts[0];
    let last = format!("{blocks} / {blocks}");
    let mut stage = startup(&mut report, &last, &path);
    input::interact(&mut stage, &mut report, &format!("1 / {blocks}"), &last);
    if env::var_os("SYNTRA_PERF_SCALE").is_some() {
        stage.close();
        released(&path);
        input::indexed(&mut report, &last, &path);
        if run.words >= 1_000_000 {
            verify_corpus(&path, &counts);
        }
        report.print();
        return;
    }
    input::extra(&mut stage, &mut report);
    report.print();
    let mut report = Report::default();
    syntra::runtime::metrics::enable();
    let tx = syntra_store::write_stats().0;
    input::idle(&mut stage);
    input::memory("rest");
    let commands = [500, 5000].map(|rate| input::stream(&mut stage, &mut report, rate));
    input::idle(&mut stage);
    input::memory("after5s");
    report.print();
    let mut report = Report::default();
    stage.close();
    released(&path);
    let (writes, bytes) = syntra_store::write_stats();
    println!("load tx={} db={} peak_store={} peaks={:?}", writes - tx, fs::metadata(&path).unwrap().len(), bytes, syntra::runtime::metrics::peaks());
    assert!(bytes > 0 && bytes <= 32 << 20);
    for (peak, budget) in syntra::runtime::metrics::peaks().into_iter().zip([256, 256, 256, 8, 4 << 20, 256, 32 << 20, 1024, 64, 256, 64, 64, 64 << 20, 64 << 20]) {
        assert!(peak <= budget);
    }
    verify_streams(&path, &counts, &commands);
    verify_corpus(&path, &counts);
    input::indexed(&mut report, &format!("{} / {}", blocks + 4, blocks + 4), &path);
    let mut restored = Samples::default();
    for _ in 0..5 {
        let start = Start::now();
        let mut stage = Stage::open(false, 1600, 900, 1.);
        until(&mut stage, |tree| (0..4).all(|p| ready(tree, &format!("Chat {p:03}"), None)));
        restored.add(&start);
        stage.close();
        released(&path);
    }
    report.push("restart", restored);
    let mut stage = Stage::open(false, 1600, 900, 1.);
    until(&mut stage, |tree| ready(tree, "Chat 000", None));
    input::churn(&mut stage, &mut report);
    stage.close();
    released(&path);
    report.print();
}
