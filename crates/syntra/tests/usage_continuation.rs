#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod stage;
use stage::*;
use serde_json::{json, Value};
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

fn histories(shop: &Workshop) {
    std::fs::write(shop.0.join(".local/bin/.syntra-lab-history"), shop.0.to_str().unwrap()).unwrap();
    // SAFETY: Each integration binary runs one test and configures its environment before starting the shell.
    unsafe {
        std::env::set_var("CLAUDE_CONFIG_DIR", shop.0.join(".claude"));
        std::env::set_var("CODEX_HOME", shop.0.join(".codex"));
    }
}

fn policy(shop: &Workshop, policy: LimitPolicy) {
    let store = syntra_store::Store::open(shop.0.join("data/syntra.db")).unwrap();
    let mut settings = store.snapshot().unwrap().wait().unwrap().settings;
    settings.limit_policy = policy;
    store.save_settings(settings).unwrap().wait().unwrap();
}

#[test]
fn same_conversation_is_continued_once_after_a_real_refresh_and_never_over_the_terminal() {
    let shop = Workshop::new();
    histories(&shop);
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
    let reset = now() + 12;
    s.say(0, &format!("limit {reset}"));
    s.wait_text("Syntra will send");
    std::thread::sleep(std::time::Duration::from_secs(1));
    s.settle();
    s.close();
    let before = snapshot();
    assert_eq!(before.quota.continuations[0].phase, LimitPhase::Automatic);
    assert!(before.quota.continuations[0].mark.is_some());
    let mut s = Stage::open(false, 1600, 900, 1.);
    s.wait_text("Scheduled for");
    std::thread::sleep(std::time::Duration::from_secs(reset.saturating_sub(now())));
    s.wait("restart and revalidate", |t| count(t, Role::Text, "task resumed") == 3);
    s.close();
    assert_eq!(resumed(&shop, "claude").len(), 2);
    let after = snapshot();
    for old in before.sessions {
        assert_eq!(after.sessions.iter().find(|s| s.meta.id == old.meta.id).unwrap().meta.external_id, old.meta.external_id);
    }
    let mut s = Stage::open(false, 1600, 900, 1.);
    s.wait_text("task resumed");
    let reset = now() + 5;
    s.say(0, &format!("limit {reset}"));
    s.wait_text("Scheduled for");
    s.close();
    std::thread::sleep(std::time::Duration::from_secs(reset.saturating_sub(now()) + 1));
    let mut s = Stage::open(false, 1600, 900, 1.);
    s.wait("continued without a question", |_| resumed(&shop, "claude").len() == 3);
    s.wait("continuation finished", |t| !has(t, Role::Button, "Stop") && !has(t, Role::Button, "Cancel"));
    s.settle();
    s.shot("quota-passed-while-closed");
    let reset = now() + 5;
    s.say(0, &format!("limit {reset}"));
    s.wait_text("Scheduled for");
    std::thread::sleep(std::time::Duration::from_secs(1));
    s.settle();
    let folder = shop.0.join(".claude/projects/-lab");
    let file = std::fs::read_dir(folder).unwrap().map(|f| f.unwrap().path()).max_by_key(|f| f.metadata().unwrap().modified().unwrap()).unwrap();
    let mut history = std::fs::read_to_string(&file).unwrap();
    let last: Value = serde_json::from_str(history.lines().last().unwrap()).unwrap();
    for (role, text) in [("user", "Go on in the terminal"), ("assistant", "Done in the terminal")] {
        let mut row = last.clone();
        row["type"] = json!(role);
        row["uuid"] = json!(text);
        row["message"] = json!({"role":role,"stop_reason":"end_turn","content":[{"type":"text","text":text}]});
        history.push_str(&format!("{row}\n"));
    }
    std::fs::write(&file, history).unwrap();
    s.wait_text("Done in the terminal");
    s.wait_text("continued outside Syntra");
    s.settle();
    s.shot("quota-continued-elsewhere");
    assert!(!has(&s.tree(), Role::Button, "Cancel"));
    assert_eq!(resumed(&shop, "claude").len(), 3);
    s.say(0, "text after the terminal");
    s.answer("after the terminal");
    s.close();
    assert_eq!(resumed(&shop, "claude").len(), 3);
    assert!(snapshot().quota.continuations.is_empty());
    policy(&shop, LimitPolicy::Nothing);
    let mut s = Stage::open(false, 1600, 900, 1.);
    s.wait_text("task resumed");
    s.say(0, &format!("limit {}", now() + 3600));
    s.wait_text("Continue now");
    assert!(!has(&s.tree(), Role::Button, "Continue after reset"));
    s.close();
    assert_eq!(snapshot().quota.continuations[0].phase, LimitPhase::Paused);
}
