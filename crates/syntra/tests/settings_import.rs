#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod stage;
use stage::*;
use std::fs;
use syntra_core::event::ProviderKind;
use syntra_core::records::Language;
use syntra_gfx::a11y::Role;
use syntra_gfx::input::{Key, Mods, MouseButton};
use serde_json::json;

fn shots(s: &mut Stage, lang: &str, scene: &str) {
    if std::env::var_os("SYNTRA_SHOTS").is_none() {
        return;
    }
    for (size, w, h) in [("narrow", 750, 800), ("wide", 1366, 920)] {
        s.resize(w, h, 1.);
        for _ in 0..10 {
            s.step(std::time::Duration::from_millis(17));
        }
        s.shot(&format!("import-{lang}-{size}-{scene}"));
    }
}
fn open(s: &mut Stage, ru: bool) {
    let pt = center(s.node(Role::TreeItem, "Orchard").bounds);
    s.press(pt, MouseButton::Right);
    s.release(pt, MouseButton::Right);
    s.click(Role::MenuItem, if ru { "Импортировать чаты" } else { "Import conversations" });
    let tree = s.tree();
    assert!(has(&tree, Role::Dialog, if ru { "Настройки" } else { "Settings" }));
    assert!(nodes(&tree, Role::Tab).iter().any(|n| n.name == if ru { "Импорт" } else { "Import" } && n.selected == Some(true)));
}
fn id(i: usize) -> String {
    format!("12345678-1000-4000-8000-{i:012}")
}
fn fill(shop: &Workshop) {
    let path = shop.0.join("profile/sessions/2026/01/01");
    fs::create_dir_all(&path).unwrap();
    for i in 0..101 {
        let id = id(i);
        let at = format!("2026-01-01T10:{:02}:{:02}.000Z", i / 60, i % 60);
        let folder = match i % 3 {
            0 => "Orchard",
            1 => "Studio",
            _ => "Orchard/child",
        };
        let cwd = format!("{}/", shop.0.join(folder).display());
        let title = if i == 97 || i == 98 {
            "Repeated session".to_owned()
        } else if i == 93 {
            format!("Чат {i} · Проверить обработку локальной истории и очень длинные русские заголовки при переходе между проектами и рабочими папками")
        } else {
            format!("Чат {i} · {folder}")
        };
        let row = if i >= 99 {
            json!({"type":"session_meta","payload":{"id":"invalid"}}).to_string()
        } else {
            [
                json!({"timestamp":at,"type":"session_meta","payload":{"id":id,"cwd":cwd}}),
                json!({"timestamp":at,"type":"event_msg","payload":{"type":"user_message","message":"<system-reminder>internal</system-reminder>"}}),
                json!({"timestamp":at,"type":"event_msg","payload":{"type":"user_message","message":title}}),
                json!({"timestamp":at,"type":"response_item","payload":{"type":"message","role":"assistant","content":[{"type":"output_text","text":"Answer"}]}}),
            ]
            .map(|v| v.to_string())
            .join("\n")
        };
        fs::write(path.join(format!("rollout-2026-01-01T10-00-00-{id}.jsonl")), row).unwrap();
    }
}

#[test]
fn import_settings_assignments_survive_filtered_selection_duplicates_and_restart() {
    let shop = Workshop::new();
    let db = shop.0.join("data/syntra.db");
    // SAFETY: The integration binary owns this disposable profile before the shell starts.
    unsafe {
        std::env::set_var("CODEX_HOME", shop.0.join("profile"));
        std::env::set_var("CLAUDE_CONFIG_DIR", shop.0.join("local"));
    }
    let mut s = shop.start(false, 1366, 920, 1.);
    shop.add(&mut s, "Studio");
    fill(&shop);
    for ru in [false, true] {
        let lang = if ru { "ru" } else { "en" };
        let say = |en, rus| if ru { rus } else { en };
        open(&mut s, ru);
        if ru {
            s.import_provider("Claude");
        }
        s.wait_text(say("No local conversations found", "Локальные чаты не найдены"));
        shots(&mut s, lang, "empty");
        s.import_provider("Codex");
        s.wait_text(say("99 available · 2 unreadable", "99 доступно · 2 не прочитано"));
        assert!(!has(&s.tree(), Role::ListItem, "<system-reminder>"));
        shots(&mut s, lang, "populated");
        s.click(Role::ToggleButton, "Чат 93 ·");
        let second = nodes(&s.tree(), Role::Button).into_iter().find(|n| n.name == "2").unwrap().bounds;
        s.hit(second);
        s.click(Role::ToggleButton, "Чат 73 ·");
        let third = nodes(&s.tree(), Role::Button).into_iter().find(|n| n.name == "3").unwrap().bounds;
        s.hit(third);
        s.click(Role::ToggleButton, "Чат 53 ·");
        s.click(Role::Edit, say("Search by title", "Поиск по названию"));
        s.text("Чат 53 ·");
        s.wait_text(say("2 hidden", "2 скрыто"));
        s.click(Role::Tab, say("Providers", "Провайдеры"));
        s.key(Key::Left, Mods { alt: true, ..Mods::NONE });
        s.wait_text(say("2 hidden", "2 скрыто"));
        s.key(Key::Right, Mods { alt: true, ..Mods::NONE });
        s.key(Key::Left, Mods { alt: true, ..Mods::NONE });
        s.wait_text(say("2 hidden", "2 скрыто"));
        s.click(Role::Button, say("Clear search", "Очистить поиск"));
        shots(&mut s, lang, "selected");
        if ru {
            let area = nodes(&s.tree(), Role::Button).into_iter().rfind(|n| n.name.contains("По папкам")).unwrap().bounds;
            s.hit(area);
            s.click(Role::MenuItem, "Без проекта");
        }
        s.click(Role::Button, say("Import selected (3)", "Импортировать выбранные (3)"));
        s.wait_text(say("3 imported", "3 уже есть"));
        shots(&mut s, lang, "completed");
        s.key(Key::Escape, Mods::NONE);
        s.close();
        let store = syntra_store::Store::open(&db).unwrap();
        let snapshot = store.snapshot().unwrap().wait().unwrap();
        assert_eq!(snapshot.settings.last_import_provider, Some(ProviderKind::Codex));
        let imported = snapshot.sessions.iter().filter(|v| v.meta.history.source.is_some()).collect::<Vec<_>>();
        assert_eq!(imported.len(), 3);
        for (i, dest) in [(93, Some("Orchard")), (73, Some("Studio")), (53, None)] {
            let chat = imported.iter().find(|c| c.meta.history.source.as_ref().unwrap().session.as_str() == id(i)).unwrap();
            assert_eq!(snapshot.projects.iter().find(|p| p.id == chat.meta.project).map(|p| p.name.as_str()), dest);
            assert_eq!(chat.meta.projectless(), dest.is_none());
            assert!(chat.meta.external_id.is_none());
        }
        assert!(!shop.0.join("data/chats").exists());
        let mut settings = snapshot.settings;
        settings.language = Language::Russian;
        store.save_settings(settings).unwrap().wait().unwrap();
        drop(store);
        s = Stage::open(true, 1366, 920, 1.);
        for i in [93, 73, 53] {
            s.wait("imported tree item", |t| has(t, Role::TreeItem, &format!("Чат {i} ·")));
        }
    }
    s.close();
}
