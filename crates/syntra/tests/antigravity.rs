#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod stage;

use stage::*;
use syntra::owner::Owner;
use syntra::shell::Shell;
use syntra_core::event::{AcpAgent, ProviderKind};
use syntra_gfx::a11y::Role;
use syntra_gfx::input::{Event, Key, Mods};
use syntra_store::Store;

fn reopen(s: &mut Stage) {
    s.event(Event::CloseRequested);
    assert!(s.desk.hidden && s.desk.tray && !s.desk.quit);
    s.event(Event::TrayOpen);
    s.settle();
    assert!(!s.desk.hidden && !s.desk.quit);
}

#[test]
fn antigravity_setup_approval_steering_queue_stop_and_reopen() {
    let shop = Workshop::new();
    let suffix = std::env::consts::EXE_SUFFIX;
    let cli = shop.0.join(format!(".local/bin/agy{suffix}"));
    std::fs::copy(lab_dir().join(format!("fake-acp{suffix}")), &cli).unwrap();
    shop.use_provider_defaults();
    let db = shop.0.join("data/syntra.db");
    {
        let store = Store::open(&db).unwrap();
        let mut settings = store.snapshot().unwrap().wait().unwrap().settings;
        settings.claude = false;
        settings.codex = false;
        settings.acp.insert(AcpAgent::Antigravity);
        settings.preferred = ProviderKind::ANTIGRAVITY;
        settings.provider_paths.push((ProviderKind::ANTIGRAVITY, syntra_core::target::Target::Local, cli.to_str().unwrap().into()));
        store.save_settings(settings).unwrap().wait().unwrap();
    }
    let identity = || {
        let store = Store::open(&db).unwrap();
        let snapshot = store.snapshot().unwrap().wait().unwrap();
        assert_eq!(snapshot.settings.preferred, ProviderKind::ANTIGRAVITY);
        let chat = snapshot.sessions.iter().find(|s| s.meta.provider == ProviderKind::ANTIGRAVITY && s.meta.external_id.is_some()).unwrap();
        (chat.meta.id, chat.meta.external_id.clone().unwrap())
    };
    let mut frame = 0;
    let mut capture = |s: &mut Stage, frames: usize| {
        if std::env::var_os("SYNTRA_AGY_FRAMES").is_some() && std::env::var_os("SYNTRA_SHOTS").is_some() {
            for _ in 0..frames {
                s.step(std::time::Duration::from_millis(70));
                s.shot(&format!("agy-frame-{frame:04}"));
                frame += 1;
            }
        }
    };
    let owner = Owner::claim().unwrap().unwrap();
    let mut s = Stage::open_shell(Shell::new(false).with_owner(Some(owner)), false, 1280, 864, 1.);
    s.event(Event::ReducedMotion(true));
    s.wait("initial tab", |t| has(t, Role::Edit, ""));
    shop.add(&mut s, "Orchard");
    s.click(Role::Button, "Settings");
    s.click(Role::Tab, "Providers");
    s.wait("native setup", |t| nodes(t, Role::MenuItem).iter().any(|n| n.name == "Antigravity" && n.value.as_deref() == Some("Ready")));
    capture(&mut s, 8);
    s.shot("agy-providers");
    s.click(Role::MenuItem, "Antigravity");
    s.wait_text("Signed in");
    assert!(!has(&s.tree(), Role::MenuItem, "Continue with Google"));
    s.click(Role::MenuItem, "Signed in");
    s.wait_text("Continue with Google");
    capture(&mut s, 10);
    s.shot("agy-setup");
    s.key(Key::Escape, Mods::NONE);
    s.key(Key::Escape, Mods::NONE);
    s.say(0, "deny edit");
    s.wait_text("Allow once");
    reopen(&mut s);
    s.wait_text("Allow once");
    capture(&mut s, 9);
    s.shot("agy-deny");
    s.click(Role::Button, "Deny");
    s.answer("Edit denied");
    capture(&mut s, 5);
    s.say(0, "approve edit");
    s.wait_text("Allow once");
    capture(&mut s, 10);
    s.shot("agy-approve");
    s.click(Role::Button, "Allow once");
    s.answer("Edit approved");
    capture(&mut s, 6);
    s.shot("agy-diff");
    s.click(Role::Button, "Permissions ·");
    s.wait_text("Auto");
    assert!(!has(&s.tree(), Role::MenuItem, "Full access"));
    capture(&mut s, 7);
    s.shot("agy-modes");
    s.key(Key::Escape, Mods::NONE);
    s.say(0, "long");
    s.wait("running", |t| has(t, Role::Button, "Stop"));
    s.say(0, "clarify");
    s.wait_text("Send now");
    s.say(0, "after steering");
    s.wait_text("Edit queued message · 2");
    reopen(&mut s);
    capture(&mut s, 12);
    s.shot("agy-queue");
    s.click(Role::Button, "Send now");
    capture(&mut s, 5);
    s.wait_text("Steered once");
    s.answer("Verified after steering");
    capture(&mut s, 9);
    s.shot("agy-steered");
    s.say(0, "long");
    s.wait("running", |t| has(t, Role::Button, "Stop"));
    capture(&mut s, 7);
    s.click(Role::Button, "Stop");
    s.wait("stopped", |t| !has(t, Role::Button, "Stop"));
    capture(&mut s, 8);
    s.shot("agy-stopped");
    s.event(Event::SessionEnding);
    s.close();
    let saved = identity();
    let mut s = Stage::open(true, 1150, 1000, 1.25);
    s.event(Event::ReducedMotion(true));
    s.wait_text("Verified after steering");
    s.say(0, "resume");
    s.answer(&format!("Resumed {} resume", saved.1.as_str()));
    capture(&mut s, 11);
    s.shot("agy-restored-ru");
    s.resize(840, 990, 1.5);
    s.wait_text("Resumed");
    capture(&mut s, 9);
    s.shot("agy-narrow-ru");
    s.close();
    assert_eq!(identity(), saved);
}
