#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod stage;
use stage::*;
use syntra_gfx::a11y::Role;

#[test]
fn draft_recovers_without_shutdown() {
    let message = "Не отправлять 🦀";
    if let Some(path) = std::env::var_os("SYNTRA_CRASH_WORKSHOP") {
        let shop = std::mem::ManuallyDrop::new(Workshop(path.into()));
        let mut s = shop.start(false, 1280, 720, 1.);
        s.text(message);
        s.wait("first autosave", |t| has(t, Role::TreeItem, "New chat"));
        s.ctrl('t');
        shop.add(&mut s, "Barrier");
        std::process::exit(0);
    }
    let shop = Workshop::new();
    let child = std::process::Command::new(std::env::current_exe().unwrap()).env("SYNTRA_CRASH_WORKSHOP", &shop.0).arg("--test-threads=1").status().unwrap();
    assert!(child.success());
    let mut s = Stage::open(false, 1280, 720, 1.);
    s.wait("initial tab", |t| has(t, Role::Edit, ""));
    s.ctrl('1');
    s.wait("restored unsent text", |t| nodes(t, Role::Edit).iter().any(|n| n.value.as_deref() == Some(message)));
    assert!(!has(&s.tree(), Role::Text, message));
    s.shot("audit-crash-draft");
    s.close()
}
