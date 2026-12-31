#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod stage;

use stage::*;
use syntra::owner::Owner;
use syntra::shell::Shell;
use syntra_gfx::input::Event;
use syntra_gfx::a11y::Role;
use std::time::{Duration, Instant};

fn open() -> Stage {
    let owner = Owner::claim().unwrap().expect("single owner");
    let mut stage = Stage::open_shell(Shell::new(false).with_owner(Some(owner)), false, 1680, 960, 1.);
    stage.wait("open", |t| has(t, Role::Edit, ""));
    stage
}

fn hidden(s: &mut Stage, done: impl Fn(&Stage) -> bool) {
    let until = Instant::now() + PATIENCE;
    while !done(s) && Instant::now() < until {
        s.wake_without_paint(Duration::from_millis(100));
    }
    assert!(done(s), "background activation or shutdown timed out");
}

fn close_and_restore(s: &mut Stage) {
    s.event(Event::CloseRequested);
    assert!(s.desk.hidden && !s.desk.quit && s.desk.tray);
    if cfg!(windows) {
        s.event(Event::Visible(true));
        assert!(s.desk.hidden && !s.desk.quit);
    }
    assert!(Owner::claim().unwrap().is_none());
    hidden(s, |s| !s.desk.hidden);
    s.settle();
}

#[test]
fn detached_work_keeps_its_original_approval_turn_and_queue() {
    let shop = Workshop::new();
    shop.use_provider_defaults();
    let mut s = open();
    shop.add(&mut s, "Orchard");
    s.pair();
    s.say(0, "child");
    s.wait_text("child pid");
    s.say(0, "approve-live");
    s.wait_text("Allow once");
    s.say(1, "slow 3");
    s.wait_text("streaming");
    s.say(1, "text preserved follow-up");
    s.wait_text("Edit queued message");
    s.desk.tray_failure = true;
    s.event(Event::CloseRequested);
    assert!(!s.desk.hidden && !s.desk.tray && !s.desk.quit);
    s.desk.tray_failure = false;
    close_and_restore(&mut s);
    s.wait_text("Allow once");
    s.wait_text("Edit queued message");
    s.event(Event::CloseRequested);
    let at = Instant::now();
    hidden(&mut s, |_| at.elapsed() >= Duration::from_secs(4));
    assert!(s.desk.hidden && !s.desk.quit);
    assert!(Owner::claim().unwrap().is_none());
    hidden(&mut s, |s| !s.desk.hidden);
    s.wait_text("Allow once");
    s.wait("one queued delivery", |t| count(t, Role::Text, "preserved follow-up") == 1);
    s.click(Role::Button, "Deny");
    s.wait_text("denied");
    s.say(0, "slow 1");
    s.wait("working again", |t| has(t, Role::Button, "Stop"));
    s.event(Event::CloseRequested);
    if cfg!(windows) {
        let start = Instant::now();
        hidden(&mut s, |_| start.elapsed() >= Duration::from_secs(2));
        assert!(s.desk.tray && s.desk.hidden && !s.desk.quit);
        s.event(Event::TrayOpen);
        assert!(!s.desk.hidden && !s.desk.tray);
        s.event(Event::SessionEnding);
    }
    hidden(&mut s, |s| s.desk.quit);
    drop(s);
    let mut s = open();
    s.wait_text("denied");
    s.wait("one durable reply", |t| count(t, Role::Text, "preserved follow-up") == 1);
    if cfg!(windows) {
        s.event(Event::SessionEnding);
        hidden(&mut s, |s| s.desk.quit);
    }
    s.close();
    let db = syntra::data_folder().unwrap().join("syntra.db");
    {
        let store = syntra_store::Store::open(db).unwrap();
        let mut prefs = store.snapshot().unwrap().wait().unwrap().settings;
        prefs.continue_in_background = false;
        store.save_settings(prefs).unwrap().wait().unwrap();
    }
    let mut s = open();
    s.say(0, "slow 60");
    s.wait("stop-on-close preference", |t| has(t, Role::Button, "Stop"));
    s.close();
    {
        let store = syntra_store::Store::open(syntra::data_folder().unwrap().join("syntra.db")).unwrap();
        let mut prefs = store.snapshot().unwrap().wait().unwrap().settings;
        prefs.continue_in_background = true;
        store.save_settings(prefs).unwrap().wait().unwrap();
    }
    let mut s = open();
    s.say(0, "slow 60");
    s.wait("explicit quit", |t| has(t, Role::Button, "Stop"));
    s.click(Role::Button, "Settings");
    s.wait_text("Stop all and quit…");
    s.click(Role::MenuItem, "Stop all and quit…");
    s.wait_text("All active Syntra chats");
    assert!(!s.desk.quit && !s.desk.hidden);
    s.click(Role::Button, "Cancel");
    s.wait("still working", |t| has(t, Role::Button, "Stop"));
    s.click(Role::Button, "Settings");
    s.click(Role::MenuItem, "Stop all and quit…");
    s.click(Role::Button, "Stop all and quit");
    hidden(&mut s, |s| s.desk.quit);
    drop(s);
    let mut s = open();
    s.say(0, "slow 60");
    s.wait("session shutdown", |t| has(t, Role::Button, "Stop"));
    s.event(Event::SessionEnding);
    hidden(&mut s, |s| s.desk.quit);
}
