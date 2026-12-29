#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod stage;
use stage::*;
use syntra_core::quota::{LimitPolicy, LimitPhase};
use syntra_gfx::a11y::Role;
use std::time::{SystemTime, UNIX_EPOCH};

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_secs()
}
fn resumed(shop: &Workshop, provider: &str) -> Vec<u64> {
    let file = shop.0.join(format!(".local/bin/.syntra-lab-{provider}-resumed"));
    if !file.exists() {
        return Vec::new();
    }
    std::fs::read_to_string(file).unwrap().lines().map(|s| s.parse().unwrap()).collect()
}

fn policy(shop: &Workshop, policy: LimitPolicy) {
    let store = syntra_store::Store::open(shop.0.join("data/syntra.db")).unwrap();
    let mut settings = store.snapshot().unwrap().wait().unwrap().settings;
    settings.limit_policy = policy;
    store.save_settings(settings).unwrap().wait().unwrap();
}

#[test]
fn same_conversation_is_continued_once_only_after_consent_and_real_refresh() {
    let shop = Workshop::new();
    let mut s = shop.start(false, 1600, 900, 1.);
    s.pair();
    s.say(0, "text first");
    s.answer("first");
    s.say(1, "text second");
    s.answer("second");
    let reset = now() + 6;
    let message = format!("limit {reset}");
    for i in [0, 1] {
        s.say(i, &message);
        s.wait("renewable limit question", |tree| count(tree, Role::Button, "Continue after reset") == i + 1);
    }
    std::thread::sleep(std::time::Duration::from_millis(250));
    s.settle();
    s.shot("quota-questions");
    for i in [0, 1] {
        let button = s.in_pane(i, Role::Button, "Continue after reset");
        s.hit(button.bounds);
        s.wait("consent", |tree| count(tree, Role::Button, "Continue after reset") == 1 - i);
    }
    s.wait_text("Scheduled for");
    let r = s.in_pane(1, Role::Edit, "").bounds;
    s.hit(r);
    s.text("preserve this draft");
    s.wait_text("preserve this draft");
    s.shot("quota-scheduled");
    s.wait("two independent continuations", |t| count(t, Role::Text, "task resumed") == 2);
    s.text(" and focus");
    s.wait_text("preserve this draft and focus");
    s.shot("quota-resumed");
    s.close();
    for agent in ["claude", "codex"] {
        let sent = resumed(&shop, agent);
        assert_eq!(sent.len(), 1);
        assert!(sent[0] >= reset * 1000);
    }
    let snapshot = || {
        let db = syntra_store::Store::open(shop.0.join("data/syntra.db")).unwrap();
        db.snapshot().unwrap().wait().unwrap()
    };
    let after = snapshot();
    assert!(after.quota.continuations.is_empty());
    assert_eq!(after.sessions.len(), 2);
    assert!(after.sessions.iter().any(|s| s.draft.text == "preserve this draft and focus"));
    let mut s = Stage::open(false, 1600, 900, 1.);
    s.wait("two restored sessions", |t| count(t, Role::Text, "task resumed") == 2);
    s.say(0, &format!("limit {}", now() + 3600));
    s.wait_text("Stay paused");
    s.click(Role::Button, "Stay paused");
    s.wait_text("Continue now");
    s.close();
    assert_eq!(snapshot().quota.continuations[0].phase, LimitPhase::Paused);
    policy(&shop, LimitPolicy::Automatic);
    let mut s = Stage::open(false, 1600, 900, 1.);
    s.wait_text("Continue now");
    s.say(0, &format!("limit {}", now() + 4));
    s.wait_text("Scheduled for");
    s.close();
    let before = snapshot();
    assert_eq!(before.quota.continuations[0].phase, LimitPhase::Automatic);
    let mut s = Stage::open(false, 1600, 900, 1.);
    s.wait("restart and revalidate", |t| count(t, Role::Text, "task resumed") == 3);
    s.close();
    assert_eq!(resumed(&shop, "claude").len(), 2);
    let after = snapshot();
    for old in before.sessions {
        assert_eq!(after.sessions.iter().find(|s| s.meta.id == old.meta.id).unwrap().meta.external_id, old.meta.external_id);
    }
    policy(&shop, LimitPolicy::Nothing);
    let mut s = Stage::open(false, 1600, 900, 1.);
    s.wait_text("task resumed");
    s.say(0, &format!("limit {}", now() + 3600));
    s.wait_text("Continue now");
    assert!(!has(&s.tree(), Role::Button, "Continue after reset"));
    s.close();
    assert_eq!(snapshot().quota.continuations[0].phase, LimitPhase::Paused);
}
