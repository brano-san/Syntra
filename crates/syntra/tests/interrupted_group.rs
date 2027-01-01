#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod stage;
use stage::*;
use syntra_gfx::a11y::Role;

#[test]
fn chats_stopped_by_a_crash_are_listed_once_until_viewed() {
    if let Some(path) = std::env::var_os("SYNTRA_INTERRUPTED_WORKSHOP") {
        let shop = std::mem::ManuallyDrop::new(Workshop(path.into()));
        let mut s = shop.start(false, 1600, 900, 1.);
        s.pair();
        for i in [0, 1] {
            s.say(i, "slow 20");
            s.wait("active turn", |t| count(t, Role::Button, "Stop") == i + 1);
        }
        s.ctrl('t');
        s.say(1, "text complete");
        s.wait("finished turn", |t| nodes(t, Role::Text).iter().any(|n| n.name == "complete") && nodes(t, Role::ToggleButton).iter().any(|n| n.name.starts_with("Worked for")));
        std::thread::sleep(std::time::Duration::from_millis(400));
        s.settle();
        std::process::exit(0);
    }
    let shop = Workshop::new();
    let child = std::process::Command::new(std::env::current_exe().unwrap()).env("SYNTRA_INTERRUPTED_WORKSHOP", &shop.0).arg("--test-threads=1").status().unwrap();
    assert!(child.success());
    let marked = || {
        let db = syntra_store::Store::open(shop.0.join("data/syntra.db")).unwrap();
        let sessions = db.snapshot().unwrap().wait().unwrap().sessions;
        assert_eq!(sessions.len(), 3);
        sessions.iter().filter(|s| s.view.interrupted).count()
    };
    let mut s = Stage::open(false, 1600, 900, 1.);
    let interrupted = |t: &syntra_gfx::a11y::Tree| nodes(t, Role::Button).iter().filter(|n| n.name.ends_with(" · Stopped when Syntra closed")).count();
    let tree = s.wait("two interrupted chats", |t| interrupted(t) == 2);
    assert!(!has(&tree, Role::Button, "Interrupted · 2"));
    assert!(count(&tree, Role::Button, "Stop") == 0);
    s.shot("interrupted-group");
    s.close();
    assert_eq!(marked(), 2);
    let mut s = Stage::open(false, 1600, 900, 1.);
    s.wait("both chats after a normal restart", |t| interrupted(t) == 2);
    let r = s.in_pane(0, Role::Edit, "").bounds;
    s.hit(r);
    s.wait("one viewed", |t| interrupted(t) == 1);
    assert!(count(&s.tree(), Role::Button, "Stop") == 0);
    s.close();
    assert_eq!(marked(), 1);
    let mut s = Stage::open(false, 1600, 900, 1.);
    s.wait("restored chats", |t| count(t, Role::Text, "slow 20") > 0);
    s.settle();
    assert_eq!(interrupted(&s.tree()), 1);
    s.close();
}
