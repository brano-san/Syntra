#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod stage;

use stage::*;
use syntra::owner::Owner;
use syntra::shell::Shell;
use syntra_gfx::a11y::Role;
use syntra_gfx::input::Event;

#[test]
fn closing_a_window_that_cannot_be_reopened_keeps_it_alive_with_its_chats() {
    let shop = Workshop::new();
    shop.use_provider_defaults();
    let owner = Owner::claim().unwrap().expect("single owner");
    let mut s = Stage::open_shell(Shell::new(false).with_owner(Some(owner)), false, 1280, 900, 1.);
    s.desk.cannot_reopen = true;
    s.wait("open", |t| has(t, Role::Edit, ""));
    shop.add(&mut s, "Orchard");
    s.say(0, "slow 60");
    s.wait("working", |t| has(t, Role::Button, "Stop"));
    s.event(Event::CloseRequested);
    assert!(s.desk.minimized == 1 && !s.desk.hidden && !s.desk.quit);
    s.wait("still drawn", |t| has(t, Role::Button, "Stop") && !has(t, Role::Dialog, "Stop all and quit?"));
    s.event(Event::Visible(false));
    s.event(Event::Visible(true));
    s.event(Event::CloseRequested);
    assert!(s.desk.minimized == 2 && !s.desk.hidden && !s.desk.quit);
    s.event(Event::CloseRequested);
    assert!(s.desk.minimized == 2 && !s.desk.hidden && !s.desk.quit);
    s.wait("an explicit choice", |t| has(t, Role::Dialog, "Stop all and quit?"));
    s.click(Role::Button, "Cancel");
    s.click(Role::Button, "Stop");
    s.wait("idle", |t| !has(t, Role::Button, "Stop"));
    s.close();
}
