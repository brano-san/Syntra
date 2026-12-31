#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod stage;
use stage::*;
use syntra_core::quota::{LimitPolicy, LimitPhase};
use syntra_gfx::a11y::Role;
use syntra_gfx::input::{Key, Mods, Event};
use syntra_ui::app::notifications::Request;
use std::time::{SystemTime, UNIX_EPOCH};

fn choose(s: &mut Stage, policy: &str) {
    s.click(Role::Button, "Settings");
    s.click(Role::Tab, "Usage and limits");
    s.click(Role::MenuItem, "When a usage limit is reached");
    let tree = s.tree();
    for label in ["Always ask", "Automatically continue after reset", "Do nothing"] {
        assert!(has(&tree, Role::MenuItem, label), "{}", describe(&tree));
    }
    std::thread::sleep(std::time::Duration::from_millis(240));
    s.settle();
    s.shot("quota-policy");
    s.click(Role::MenuItem, policy);
    s.key(Key::Escape, Mods::NONE);
    s.settle();
}

#[test]
fn cancel_survives_restart_and_policy_changes_do_not_revive_declined_work() {
    let shop = Workshop::new();
    // SAFETY: Each integration binary runs one test and configures its environment before starting the shell.
    unsafe {
        std::env::set_var("CLAUDE_CONFIG_DIR", shop.0.join(".claude"));
        std::env::set_var("CODEX_HOME", shop.0.join(".codex"));
    }
    shop.use_provider_defaults();
    let mut s = Stage::open(false, 1570, 855, 1.);
    s.wait("initial tab", |t| has(t, Role::Edit, ""));
    shop.add(&mut s, "Syntra");
    let (tx, alerts) = crossbeam_channel::bounded(16);
    let (_clicks, rx) = crossbeam_channel::bounded(16);
    s.shell.connect_notifications(tx, rx);
    s.event(Event::ReducedMotion(true));
    s.pair();
    s.say(0, "text left");
    s.answer("left");
    s.say(1, "text right");
    s.answer("right");
    let reset = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_secs() + 1920;
    let message = format!("limit {reset}");
    choose(&mut s, "Automatically continue after reset");
    s.say(0, &message);
    s.event(Event::Focus(false));
    s.event(Event::Visible(false));
    s.wait_text("Scheduled for");
    let shown = alerts.try_iter().filter_map(|r| if let Request::Show(a) = r { Some(a) } else { None }).collect::<Vec<_>>();
    assert_eq!(shown.len(), 1, "{shown:?}");
    assert_eq!(shown[0].title, "text left");
    assert!(shown[0].body.starts_with("Syntra · Limit reached · Scheduled for"), "{shown:?}");
    s.event(Event::Visible(true));
    s.event(Event::Focus(true));
    s.click(Role::Button, "Cancel");
    s.wait_text("Continue now");
    s.say(1, &message);
    s.wait_text("Scheduled for");
    s.shot("quota-two-policies");
    let mut s = s.restart(false, 1.);
    s.wait_text("Scheduled for");
    s.wait_text("Continue now");
    choose(&mut s, "Always ask");
    s.wait("automatic wait cancelled", |t| count(t, Role::Button, "Continue now") == 2);
    s.say(0, &message);
    s.wait_text("Continue after reset");
    choose(&mut s, "Do nothing");
    s.wait("questions dismissed", |t| count(t, Role::Button, "Continue now") == 2);
    s.say(1, &message);
    s.wait("stays paused", |t| count(t, Role::Button, "Continue now") == 2 && has(t, Role::Text, "partial before limit"));
    s.close();
    let db = syntra_store::Store::open(shop.0.join("data/syntra.db")).unwrap();
    let saved = db.snapshot().unwrap().wait().unwrap();
    assert_eq!(saved.settings.limit_policy, LimitPolicy::Nothing);
    assert_eq!(saved.quota.continuations.len(), 2);
    assert!(saved.quota.continuations.iter().all(|w| w.phase == LimitPhase::Paused));
    assert!(!shop.0.join(".local/bin/.syntra-lab-claude-resumed").exists());
    assert!(!shop.0.join(".local/bin/.syntra-lab-codex-resumed").exists());
}
