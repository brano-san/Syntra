#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod stage;

use stage::*;
use syntra_core::event::ProviderKind;
use syntra_core::records::SessionMeta;
use syntra_gfx::a11y::Role;
use syntra_gfx::input::{Key, Mods};
use std::time::Instant;

fn saved(shop: &Workshop, provider: ProviderKind) -> SessionMeta {
    let store = syntra_store::Store::open(shop.0.join("data/syntra.db")).unwrap();
    let snapshot = store.snapshot().unwrap().wait().unwrap();
    assert_eq!(snapshot.sessions.len(), 2);
    snapshot.sessions.into_iter().find(|s| s.meta.provider == provider).unwrap().meta
}

#[test]
fn active_clear_and_immediate_follow_up_use_a_new_remote_session_and_survive_restart() {
    let shop = Workshop::new();
    let mut s = shop.start(false, 1536, 840, 1.);
    s.pair();
    s.say(1, "text Anchor");
    s.answer("Anchor");
    s.say(0, "text Prior");
    s.answer("Prior");
    s.close();
    let old = saved(&shop, ProviderKind::Claude);
    let anchor = saved(&shop, ProviderKind::Codex);
    assert!(old.external_id.is_some());
    let mut s = Stage::open(false, 1536, 840, 1.);
    s.wait_text("Prior");
    s.wait_text("Anchor");
    s.say(0, "slow 20");
    s.wait_text("streaming");
    s.say(0, "/clear");
    s.wait("confirmation", |tree| has(tree, Role::Button, "Clear chat"));
    s.shot("clear-streaming");
    let clear = s.node(Role::Button, "Clear chat");
    let start = Instant::now();
    s.hit(clear.bounds);
    let first = s.tree();
    assert_eq!(nodes(&first, Role::TabList).len(), 2);
    assert!(!has(&first, Role::Dialog, "Clear chat"));
    assert!(!has(&first, Role::Text, "Prior"));
    assert!(!has(&first, Role::Text, "streaming"));
    assert!(has(&first, Role::Text, "Anchor"));
    s.text("text Fresh");
    s.key(Key::Enter, Mods::NONE);
    s.wait("backend acknowledged", |tree| !has(tree, Role::Status, "Queued for the new conversation") && !has(tree, Role::Status, "Clearing conversation"));
    eprintln!("clear through runtime and store acknowledgment observed after {:?}", start.elapsed());
    s.answer("Fresh");
    s.shot("clear-fresh");
    s.close();
    let next = saved(&shop, ProviderKind::Claude);
    assert_eq!(next.title, "text Fresh");
    assert_eq!((next.id, next.project, next.workspace, &next.settings), (old.id, old.project, old.workspace, &old.settings));
    assert_ne!(next.title, old.title);
    assert!(!next.title.is_empty());
    assert!(next.external_id.is_some());
    assert_ne!(next.external_id, old.external_id);
    assert_eq!(saved(&shop, ProviderKind::Codex).external_id, anchor.external_id);
    let mut s = Stage::open(false, 1536, 840, 1.);
    s.wait_text("Anchor");
    s.answer("Fresh");
    let tree = s.tree();
    assert_eq!(count(&tree, Role::Text, "Fresh"), 1);
    assert!(!has(&tree, Role::Text, "Prior"));
    assert!(!has(&tree, Role::Text, "streaming"));
    assert_eq!(nodes(&tree, Role::TabList).len(), 2);
    s.close();
}
