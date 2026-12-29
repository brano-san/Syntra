#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod stage;

use stage::*;
use syntra_gfx::a11y::Role;
use syntra_gfx::input::{Event, Key, Mods};

#[test]
fn isolated_login_is_selected_for_new_chats_and_survives_restart() {
    let shop = Workshop::new();
    let mut s = shop.start(false, 1280, 820, 1.);
    s.event(Event::ReducedMotion(true));
    s.click(Role::Button, "Settings");
    s.click(Role::Tab, "Providers");
    s.shot("account-settings");
    s.click(Role::MenuItem, "Accounts");
    s.shot("account-list");
    let add = nodes(&s.tree(), Role::MenuItem).into_iter().find(|n| n.name == "Add account").unwrap().bounds;
    s.hit(add);
    s.shot("account-created");
    s.click(Role::MenuItem, "Rename");
    s.text("Studio");
    s.key(Key::Enter, Mods::NONE);
    s.click(Role::MenuItem, "Default for new chats");
    s.shot("account-default");
    s.click(Role::MenuItem, "Manage accounts");
    s.shot("account-saved");
    assert!(has(&s.tree(), Role::MenuItem, "Studio · Default"));
    s.key(Key::Escape, Mods::NONE);
    s.key(Key::Escape, Mods::NONE);
    s.select(0, "Claude");
    s.click(Role::Button, "Model ·");
    s.click(Role::Button, "Choose model");
    s.click(Role::MenuItem, "Accounts ·");
    s.shot("account-picker");
    s.click(Role::MenuItem, "Studio");
    s.key(Key::Escape, Mods::NONE);
    s.click(Role::Button, "Usage limits");
    s.shot("account-usage");
    s.close();
    let mut s = shop.start(false, 1280, 820, 1.);
    s.event(Event::ReducedMotion(true));
    s.click(Role::Button, "Settings");
    s.click(Role::Tab, "Providers");
    s.click(Role::MenuItem, "Accounts");
    assert!(has(&s.tree(), Role::MenuItem, "Studio · Default"));
    s.shot("account-reopen");
    s.close();
}
