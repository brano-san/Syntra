#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod stage;
use stage::*;
use syntra_gfx::a11y::Role;

#[test]
fn claude_shows_the_reason_and_retry_details_without_sensitive_paths() {
    let lab = Workshop::new();
    let mut s = lab.start(true, 1320, 960, 1.25);
    s.say(0, "claude-warnings");
    s.answer("Request completed.");
    let t = s.wait_text("HTTP 529");
    assert_eq!(nodes(&t, Role::Text).iter().filter(|n| n.name.contains("часть настроек")).count(), 1);
    assert!(!has(&t, Role::Text, "Задержка 3 с"));
    let toggles = nodes(&t, Role::ToggleButton).into_iter().filter(|n| n.name == "Подробнее").map(|n| n.bounds).collect::<Vec<_>>();
    assert_eq!(toggles.len(), 2);
    for button in toggles.into_iter().rev() {
        s.hit(button);
    }
    let tree = s.wait_text("Задержка 3 с");
    assert!(!has(&tree, Role::Text, "/example"));
    s.shot("claude-retry");
    s.close();
}
