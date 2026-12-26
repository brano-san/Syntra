#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod stage;
use stage::*;
use syntra_gfx::a11y::Role;

#[test]
fn crash_after_enqueue_and_after_delivery() {
    const FOLDER: &str = "SYNTRA_QUEUE_WORKSHOP";
    const MESSAGE: &str = "text durable-queue-item";
    if let Some(path) = std::env::var_os(FOLDER) {
        let shop = std::mem::ManuallyDrop::new(Workshop(path.into()));
        if std::env::var_os("SYNTRA_QUEUE_RESUME").is_some() {
            let mut s = Stage::open(false, 1280, 720, 1.);
            let tree = s.wait("restart requires consent", |t| has(t, Role::Button, "Continue") && has(t, Role::Text, "Paused · restart"));
            assert_eq!(count(&tree, Role::Text, MESSAGE), 0);
            s.click(Role::Button, "Continue");
            s.answer("durable-queue-item");
            assert_eq!(count(&s.tree(), Role::Text, MESSAGE), 1);
            std::process::exit(0)
        }
        let mut s = shop.start(false, 1280, 720, 1.);
        s.say(0, "approve");
        s.wait("approval", |t| has(t, Role::Button, "Allow once"));
        s.say(0, MESSAGE);
        s.wait("durable item", |t| has(t, Role::Button, "Edit queued message · 1 · text durable-queue-item"));
        std::process::exit(0)
    }
    let shop = Workshop::new();
    for resume in [false, true] {
        let mut child = std::process::Command::new(std::env::current_exe().unwrap());
        child.env(FOLDER, &shop.0).arg("--test-threads=1");
        if resume {
            child.env("SYNTRA_QUEUE_RESUME", "1");
        }
        assert!(child.status().unwrap().success());
    }
    let mut s = Stage::open(false, 1280, 720, 1.);
    let tree = s.wait("recorded once", |t| has(t, Role::Text, MESSAGE));
    assert_eq!(count(&tree, Role::Text, MESSAGE), 1);
    assert!(!has(&tree, Role::Button, "Continue"));
    assert!(!has(&tree, Role::Button, "Edit queued message"));
    assert!(!has(&tree, Role::Button, "Stop"));
    s.close()
}
