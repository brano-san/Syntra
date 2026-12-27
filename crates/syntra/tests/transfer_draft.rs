#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod stage;
use stage::*;
use syntra_core::command::PermissionMode;
use syntra_core::event::ProviderKind;
use syntra_gfx::a11y::Role;
use syntra_gfx::input::{Event, Key, Mods};

#[test]
fn transfer_creates_an_independent_local_draft_without_a_provider_thread() {
    let shop = Workshop::new();
    let mut s = shop.start(false, 1366, 880, 1.);
    s.event(Event::ReducedMotion(true));
    s.say(0, "text Rebuild the index");
    s.answer("Rebuild the index");
    s.text("Private unsent note");
    let reviewed = "Claude\nRebuild the index\nCheck the cache first";
    for cancel in [true, false] {
        s.key(Key::Char('k'), Mods::CTRL_SHIFT);
        s.click(Role::MenuItem, "Draft for Codex");
        s.click(Role::MenuItem, "+  Claude");
        s.key(Key::Enter, Mods::SHIFT);
        s.text("Check the cache first");
        assert_eq!(s.node(Role::Edit, "Review text for another provider").value.as_deref(), Some(reviewed));
        if cancel {
            s.key(Key::Escape, Mods::NONE);
            assert_eq!(nodes(&s.tree(), Role::TabList).len(), 1);
            assert_eq!(s.in_pane(0, Role::Edit, "Write").value.as_deref(), Some("Private unsent note"));
        } else {
            s.shot("transfer-preview");
            s.click(Role::MenuItem, "Create draft");
        }
    }
    s.wait("second pane", |t| nodes(t, Role::TabList).len() == 2);
    assert_eq!(s.in_pane(0, Role::Edit, "Write").value.as_deref(), Some("Private unsent note"));
    assert_eq!(s.in_pane(1, Role::Edit, "Write").value.as_deref(), Some(reviewed));
    s.in_pane(1, Role::Button, "Model · Codex");
    s.in_pane(1, Role::Button, "Permissions · Ask");
    assert!(!has(&s.tree(), Role::Button, "Stop"));
    s.shot("transfer-draft");
    s.close();
    let db = syntra_store::Store::open(shop.0.join("data/syntra.db")).unwrap();
    let snapshot = db.snapshot().unwrap().wait().unwrap();
    let recipient = snapshot.sessions.iter().find(|c| c.meta.provider == ProviderKind::Codex).unwrap();
    let source = snapshot.sessions.iter().find(|c| c.meta.provider == ProviderKind::Claude).unwrap();
    assert_eq!(recipient.meta.root, source.meta.root);
    assert_eq!(source.draft.text, "Private unsent note");
    assert_eq!(recipient.meta.settings.permissions, PermissionMode::Ask);
    assert_eq!(recipient.draft.text, reviewed);
    assert!(recipient.meta.external_id.is_none());
    assert_eq!(recipient.blocks, 0);
    assert!(recipient.draft.queued.is_empty() && recipient.draft.attachments.is_empty());
}
