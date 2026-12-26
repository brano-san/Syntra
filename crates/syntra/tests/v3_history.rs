#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod stage;

use stage::*;
use std::fs;
use syntra_core::command::PermissionMode;
use syntra_core::event::ProviderKind;
use syntra_gfx::a11y::Role;
use syntra_gfx::input::{Key, Mods, MouseButton};

const ID: &str = "12345678-1000-4000-8000-000000000001";

fn capture(s: &mut Stage, name: &str) {
    if std::env::var_os("SYNTRA_SHOTS").is_some() {
        let start = std::time::Instant::now();
        while start.elapsed() < std::time::Duration::from_millis(150) {
            s.step(std::time::Duration::from_millis(16));
        }
        s.shot(name);
    }
}

fn menu(s: &mut Stage) {
    let point = center(s.node(Role::TreeItem, "Orchard").bounds);
    s.press(point, MouseButton::Right);
    s.release(point, MouseButton::Right);
    s.click(Role::MenuItem, "Import conversations");
}

#[test]
fn selective_import_and_missing_thread_preserve_local_content() {
    let shop = Workshop::new();
    let codex = shop.0.join("profile/sessions/2026/01/01");
    let claude = shop.0.join("local/projects/-sandbox-project");
    fs::create_dir_all(&codex).unwrap();
    fs::create_dir_all(&claude).unwrap();
    let file = codex.join(format!("rollout-2026-01-01T10-00-00-{ID}.jsonl"));
    let archive = include_str!("../../syntra-providers/fixtures/codex/history.jsonl");
    fs::write(&file, archive).unwrap();
    let second = "12345678-1000-4000-8000-000000000002";
    fs::write(codex.join(format!("rollout-2026-01-01T10-00-00-{second}.jsonl")), archive.replace(ID, second)).unwrap();
    fs::write(claude.join(format!("{ID}.jsonl")), include_str!("../../syntra-providers/fixtures/claude/history.jsonl")).unwrap();
    // SAFETY: This test executable owns one disposable profile and sets its environment before starting the shell.
    unsafe {
        std::env::set_var("CODEX_HOME", shop.0.join("profile"));
        std::env::set_var("CLAUDE_CONFIG_DIR", shop.0.join("local"));
    }
    let mut s = shop.start(false, 1366, 900, 1.);
    s.select(0, "Codex");
    s.say(0, "text before");
    s.answer("before");
    menu(&mut s);
    s.click(Role::MenuItem, "Codex");
    s.wait("duplicate titles", |t| count(t, Role::MenuItem, "**Hello**") == 2);
    s.text("sandbox");
    s.click(Role::MenuItem, "**Hello**");
    capture(&mut s, "v3-selective-import");
    s.click(Role::MenuItem, "Import selected");
    s.wait_text("1 imported");
    s.click(Role::MenuItem, "Select filtered");
    s.click(Role::MenuItem, "Import selected");
    s.wait_text("1 duplicates");
    s.click(Role::MenuItem, "Claude");
    s.wait("Claude history", |t| count(t, Role::MenuItem, "**Hello**") == 1);
    s.click(Role::MenuItem, "Select filtered");
    s.click(Role::MenuItem, "Import selected");
    s.wait_text("1 imported");
    s.key(Key::Escape, Mods::NONE);
    assert_eq!(fs::read_to_string(file).unwrap(), archive);
    let marker = shop.0.join("Orchard/.syntra-lab-missing-rollout");
    fs::write(&marker, "").unwrap();
    s = s.restart(false, 1.);
    s.wait_text("before");
    s.say(0, "text after");
    s.wait_text("Recover conversation");
    assert_eq!(s.in_pane(0, Role::Edit, "").value.as_deref(), Some("text after"));
    assert_eq!(count(&s.tree(), Role::Text, "text after"), 0);
    assert!(!has(&s.tree(), Role::Button, "Reconnect"));
    capture(&mut s, "v3-missing-thread");
    s.click(Role::Button, "Recover conversation");
    capture(&mut s, "v3-recovery");
    s.click(Role::MenuItem, "Copy draft");
    assert_eq!(s.desk.clipboard.as_deref(), Some("text after"));
    s.key(Key::Escape, Mods::NONE);
    s = s.restart(false, 1.);
    s.wait_text("Recover conversation");
    s.click(Role::Button, "Recover conversation");
    s.click(Role::MenuItem, "Review summary");
    s.wait_text("+  You");
    s.click(Role::MenuItem, "+  You");
    capture(&mut s, "v3-context");
    s.key(Key::Escape, Mods::NONE);
    s.click(Role::Button, "Recover conversation");
    s.click(Role::MenuItem, "Start a clean Codex thread");
    s.wait_text("New thread");
    assert_eq!(count(&s.tree(), Role::Text, "text after"), 0);
    s.click(Role::Edit, "Write");
    s.key(Key::Enter, Mods::NONE);
    s.answer("after");
    assert_eq!(count(&s.tree(), Role::Text, "text after"), 1);
    capture(&mut s, "v3-continued");
    fs::remove_file(marker).unwrap();
    s.close();
    let db = syntra_store::Store::open(shop.0.join("data/syntra.db")).unwrap();
    let snapshot = db.snapshot().unwrap().wait().unwrap();
    let copies: Vec<_> = snapshot.sessions.iter().filter(|s| s.meta.history.source.is_some()).collect();
    assert_eq!(copies.len(), 3);
    assert_eq!(copies.iter().filter(|s| s.meta.provider == ProviderKind::Codex).count(), 2);
    for copy in copies {
        assert_eq!(copy.meta.settings.permissions, PermissionMode::Ask);
        assert!(copy.meta.external_id.is_none());
        let data = db.blocks(copy.meta.id, syntra_core::event::Scope::Foreground, 0..copy.blocks).unwrap().wait().unwrap();
        assert_eq!(data.blocks.len(), 4);
        assert!(matches!(data.blocks[1].body, syntra_core::transcript::Body::Work(_)));
        assert!(data.blocks[0].at_ms > 0);
        assert!(copy.draft.queued.is_empty());
    }
    let continued = snapshot.sessions.iter().find(|s| !s.meta.history.previous.is_empty()).unwrap();
    assert_eq!(continued.meta.history.previous.len(), 1);
    assert!(continued.meta.external_id.as_ref().is_some_and(|id| *id != continued.meta.history.previous[0].0));
    assert!(continued.draft.text.is_empty());
}
