#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod stage;
use stage::*;
use syntra_gfx::a11y::Role;
use syntra_gfx::input::{Event, Key, Mods};

#[test]
fn codex_separates_provider_notices_from_request_warnings() {
    for ru in [false, true] {
        let lab = Workshop::new();
        let mut s = lab.start(ru, 1440, 960, 1.);
        let say = |en, russian| if ru { russian } else { en };
        let lang = say("en", "ru");
        s.event(Event::ReducedMotion(true));
        s.click(Role::Button, say("Model ·", "Модель ·"));
        s.click(Role::Button, say("Choose model", "Выбрать модель"));
        s.click(Role::MenuItem, "Codex");
        s.key(Key::Escape, Mods::NONE);
        s.key(Key::Escape, Mods::NONE);
        s.say(0, "codex-warnings");
        s.answer("Request completed.");
        let summary = say("Some project instructions were skipped. Check which rules the agent loaded.", "Агент пропустил часть инструкций проекта. Проверьте, какие правила он загрузил.");
        let detail = "Review the instruction size limit.";
        let t = s.wait_text(summary);
        assert_eq!(count(&t, Role::Text, summary), 1);
        assert!(has(&t, Role::Text, say("line 18, column 3", "строка 18, столбец 3")));
        assert!(!has(&t, Role::Text, "/example"));
        assert!(!has(&t, Role::Text, detail));
        assert!(!has(&t, Role::Text, "deprecated"));
        assert!(!has(&t, Role::Text, "Under-development"));
        assert!(!has(&t, Role::Text, say("Experimental Codex", "Включены экспериментальные")));
        s.shot(&format!("{lang}-warning"));
        s.click(Role::ToggleButton, say("Details", "Подробнее"));
        assert!(!has(&s.wait_text(detail), Role::Text, "AGENTS.md"));
        s.shot(&format!("{lang}-details"));
        s.click(Role::Button, say("Settings", "Настройки"));
        s.click(Role::Tab, say("Providers", "Провайдеры"));
        s.click(Role::MenuItem, "Codex");
        let question = say("Interactive questions", "Интерактивные вопросы");
        let deprecated = say("Deprecated Codex setting", "Устаревшая настройка");
        let t = s.wait("Codex integration details", |t| t.nodes.iter().any(|n| n.name.starts_with(question)));
        assert_eq!(t.nodes.iter().filter(|n| n.name.starts_with(deprecated)).count(), 1);
        s.shot(&format!("{lang}-provider"));
        s.resize(1090, 1080, 1.5);
        s.shot(&format!("{lang}-compact"));
        s.close();
    }
}
