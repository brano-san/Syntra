#![allow(clippy::unwrap_used, clippy::panic)]
mod stage;
use stage::*;
use syntra_gfx::a11y::Role;
use syntra_gfx::input::{Key, Mods, Event};

#[test]
fn configured_acp_runs_in_the_chosen_workspace_and_preserves_settings() {
    let shop = Workshop::new();
    let suffix = std::env::consts::EXE_SUFFIX;
    std::fs::copy(lab_dir().join(format!("fake-acp{suffix}")), shop.0.join(format!(".local/bin/opencode{suffix}"))).unwrap();
    let mut s = shop.start(false, 1280, 864, 1.);
    s.event(Event::ReducedMotion(true));
    s.click(Role::Button, "Settings");
    s.click(Role::Tab, "Providers");
    s.shot("agents-settings");
    s.click(Role::MenuItem, "Add provider");
    s.shot("agents-list");
    s.text("openc");
    assert!(s.find(Role::MenuItem, "Kimi").is_none());
    s.click(Role::MenuItem, "OpenCode");
    s.node(Role::Dialog, "Settings");
    s.click(Role::MenuItem, "OpenCode");
    s.shot("agents-check");
    s.click(Role::MenuItem, "Check installation · opencode");
    s.wait("ACP handshake", |tree| has(tree, Role::MenuItem, "OpenCode · Default model"));
    s.shot("agents-checked");
    s.key(Key::Escape, Mods::NONE);
    assert_eq!(s.node(Role::Edit, "Search settings").value.as_deref(), Some("openc"));
    s.key(Key::Escape, Mods::NONE);
    s.key(Key::Escape, Mods::NONE);
    s.click(Role::Button, "Model ·");
    s.click(Role::Button, "Choose model");
    s.click(Role::Button, "Providers ·");
    s.click(Role::MenuItem, "OpenCode");
    s.shot("agents-model");
    s.click(Role::MenuItem, "Ollama · test");
    s.say(0, "agent-warning");
    s.answer("Verified turn 1");
    assert_eq!(count(&s.tree(), Role::Text, "OpenCode · Some project instructions were skipped. Check which rules the agent loaded."), 1);
    s.click(Role::ToggleButton, "Details");
    assert!(!has(&s.wait_text("instructions exceed the size limit"), Role::Text, "/example"));
    s.shot("agents-notice");
    let editor = s.node(Role::Edit, "Write").bounds;
    s.hit(editor);
    s.text("/rev");
    s.node(Role::ListItem, "/review");
    s.key(Key::Tab, Mods::NONE);
    s.text("пример");
    s.key(Key::Enter, Mods::NONE);
    s.node(Role::Dialog, "Run agent command?");
    s.shot("agents-command");
    s.key(Key::Escape, Mods::NONE);
    assert_eq!(s.node(Role::Edit, "Write").value.as_deref(), Some("/review пример"));
    s.key(Key::Enter, Mods::NONE);
    s.click(Role::Button, "Run once");
    s.answer("Verified turn 2");
    s.shot("agents-chat");
    drop(s);
    let mut s = Stage::open(true, 1600, 1080, 1.25);
    s.event(Event::ReducedMotion(true));
    s.wait_text("Verified turn 2");
    s.say(0, "after restart");
    s.answer("Verified turn 3");
    s.click(Role::Button, "Настройки");
    s.click(Role::Tab, "Лимиты");
    s.click(Role::MenuItem, "Лимиты провайдеров");
    s.click(Role::MenuItem, "Автообновление лимитов");
    assert!(s.find(Role::Text, "Показывать время сброса").is_some());
    assert!(s.find(Role::Text, "Интервал обновления").is_some());
    s.shot("settings-disabled");
    if let Some(dir) = std::env::var_os("SYNTRA_SHOTS") {
        s.event(Event::ReducedMotion(false));
        s.settle();
        let start = std::time::Instant::now();
        let mut frames = vec![];
        for (i, t) in [0, 32, 63, 94, 142, 220].into_iter().enumerate() {
            std::thread::sleep(std::time::Duration::from_millis(t).saturating_sub(start.elapsed()));
            if matches!(i, 0 | 2) {
                s.click(Role::MenuItem, "Лимиты провайдеров");
            }
            let at = start.elapsed().as_millis();
            frames.push((at, s.pixels()));
        }
        for (i, (at, frame)) in frames.into_iter().enumerate() {
            stage::png(std::fs::File::create(std::path::Path::new(&dir).join(format!("switch-{i}-{at}ms.png"))).unwrap(), 1600, 1080, &frame);
        }
        s.event(Event::ReducedMotion(true));
    }
    s.click(Role::Tab, "О Syntra");
    s.shot("settings-about");
    s.resize(812, 1100, 2.);
    s.shot("settings-about-small");
}
