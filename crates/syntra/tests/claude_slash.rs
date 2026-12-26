#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod stage;
use stage::*;
use syntra_gfx::a11y::Role;
use syntra_gfx::input::{Key, Mods};

fn panel_shot(s: &mut Stage, name: &str) {
    if std::env::var_os("SYNTRA_SHOTS").is_some() {
        let start = std::time::Instant::now();
        s.wait("panel animation", |_| start.elapsed() >= std::time::Duration::from_millis(220));
        s.shot(name);
    }
}

#[test]
fn confirmed_claude_commands_follow_the_live_catalogue() {
    let shop = Workshop::new();
    let mut s = shop.start(false, 1280, 720, 1.);
    s.say(0, "text ready");
    s.answer("ready");
    s.say(0, "/rc");
    s.node(Role::MenuItem, "Enable for this session");
    panel_shot(&mut s, "claude-remote");
    s.click(Role::MenuItem, "Enable for this session");
    s.node(Role::Dialog, "Change Remote Control?");
    s.shot("claude-remote-confirm");
    s.click(Role::Button, "Enable");
    s.wait_text("Claude confirmed enabling");
    s.click(Role::MenuItem, "Disable for this session");
    s.click(Role::Button, "Disable");
    s.wait_text("Claude confirmed disabling");
    s.key(Key::Escape, Mods::NONE);
    s.say(0, "/rate-limit-options");
    s.wait_text("After a reset");
    panel_shot(&mut s, "claude-limits");
    s.key(Key::Escape, Mods::NONE);
    assert!(s.desk.urls.is_empty() && s.desk.clipboard.is_none());
    s.text("/orchard:");
    s.node(Role::ListItem, "/orchard:check");
    s.key(Key::Tab, Mods::NONE);
    s.text("\"имя файла\" --local");
    let request = "/orchard:check \"имя файла\" --local";
    assert_eq!(s.node(Role::Edit, "Write").value.as_deref(), Some(request));
    s.key(Key::Enter, Mods::NONE);
    s.node(Role::Dialog, "Run Claude command?");
    s.node(Role::Button, "Run once");
    s.shot("claude-command");
    s.key(Key::Enter, Mods::NONE);
    assert_eq!(s.node(Role::Edit, "Write").value.as_deref(), Some(request));
    assert!(!has(&s.tree(), Role::Dialog, "Run Claude command?"));
    s.key(Key::Enter, Mods::NONE);
    s.resize(520, 460, 1.);
    s.shot("claude-command-small");
    s.key(Key::Tab, Mods::NONE);
    s.key(Key::Enter, Mods::NONE);
    s.resize(1280, 720, 1.);
    s.answer("Command received /orchard:check \"имя файла\" --local");
    assert_eq!(count(&s.tree(), Role::Text, request), 1);
    assert!(s.node(Role::Edit, "Write").value.as_deref().unwrap_or_default().is_empty());
    s.say(0, "/reload-skills");
    s.click(Role::Button, "Run once");
    s.answer("Catalog updated");
    s.text("/orchard:");
    s.node(Role::ListItem, "/orchard:updated");
    assert!(!has(&s.tree(), Role::ListItem, "/orchard:check"));
    s.text("check");
    s.key(Key::Enter, Mods::NONE);
    assert_eq!(s.node(Role::Edit, "Write").value.as_deref(), Some("/orchard:check"));
    assert!(!has(&s.tree(), Role::Dialog, "Run Claude command?"));
    s.ctrl('a');
    s.text("/orchard:updated again");
    s.key(Key::Enter, Mods::NONE);
    s.click(Role::Button, "Run once");
    s.answer("Command received /orchard:updated again");
    let mut s = s.restart(true, 1.);
    s.wait("Russian composer", |t| has(t, Role::Edit, ""));
    s.say(0, "text ready again");
    s.answer("ready again");
    s.say(0, "/verify тест");
    s.node(Role::Button, "Выполнить один раз");
    s.shot("claude-command-ru");
    s.key(Key::Escape, Mods::NONE);
    assert_eq!(s.node(Role::Edit, "").value.as_deref(), Some("/verify тест"));
    s.close();
}
