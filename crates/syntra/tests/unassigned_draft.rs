#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod stage;
use stage::*;
use syntra_gfx::a11y::Role;
use syntra_gfx::input::{Event, Key, Mods};

const MESSAGE: &str = "Куда сохранить? 🦀";

fn open() -> Stage {
    let mut s = Stage::open(false, 960, 680, 1.);
    s.event(Event::ReducedMotion(true));
    s.wait("editor", |t| has(t, Role::Edit, "Write"));
    s
}

#[test]
fn draft_without_a_folder_survives_restart_and_moves_into_the_chosen_project_once() {
    let shop = Workshop::new();
    shop.use_provider_defaults();
    let mut s = open();
    s.select(0, "Codex");
    s.click(Role::Edit, "Write");
    s.text(MESSAGE);
    s.key(Key::Home, Mods::NONE);
    s.close();
    let data = shop.0.join("data/syntra.db");
    {
        let store = syntra_store::Store::open(&data).unwrap();
        let snapshot = store.snapshot().unwrap().wait().unwrap();
        assert!(snapshot.projects.is_empty() && snapshot.sessions.is_empty());
    }
    let mut s = open();
    s.wait("draft without a project", |t| nodes(t, Role::Edit).iter().any(|e| e.value.as_deref() == Some(MESSAGE)));
    s.node(Role::Button, "Model · Codex");
    s.shot("unassigned-recovered");
    s.text("1. ");
    let expected = format!("1. {MESSAGE}");
    assert_eq!(s.node(Role::Edit, "Write").value.as_deref(), Some(expected.as_str()));
    s.click(Role::Button, "Project");
    s.click(Role::MenuItem, "Add folder");
    let dir = shop.0.join("Orchard");
    std::fs::create_dir_all(&dir).unwrap();
    s.pick(vec![dir]);
    s.wait("selected project", |t| has(t, Role::Button, "Project · Orchard"));
    s.close();
    {
        let store = syntra_store::Store::open(&data).unwrap();
        let mut snapshot = store.snapshot().unwrap().wait().unwrap();
        assert_eq!(snapshot.sessions.len(), 1);
        assert_eq!(snapshot.sessions[0].draft.text, expected);
        assert_eq!(snapshot.sessions[0].blocks, 0);
        assert!(snapshot.layouts[0].1.take_drafts().is_empty());
    }
    let mut s = open();
    s.wait("project draft", |t| nodes(t, Role::Edit).iter().any(|e| e.value.as_deref() == Some(expected.as_str())));
    assert_eq!(nodes(&s.tree(), Role::Tab).len(), 1);
    s.close();
}
