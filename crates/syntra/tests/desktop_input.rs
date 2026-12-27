#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod stage;

use stage::*;
use syntra_gfx::a11y::{Role, TextSelection};
use syntra_gfx::input::{Event, Key, Mods, Preedit};

#[test]
fn composition_selection_and_picker_survive_scale_changes_in_both_languages() {
    for (russian, language, prompt, attach, add) in [(false, "en", "Write a message…", "Attach files", "Add project"), (true, "ru", "Напишите сообщение…", "Прикрепить файлы", "Добавить проект")] {
        let shop = Workshop::new();
        let mut s = shop.start(russian, 1000, 660, 1.);
        s.event(Event::ReducedMotion(true));
        let edit = s.node(Role::Edit, prompt);
        let add_project = s.node(Role::Button, add).id;
        s.event(Event::A11yFocus(edit.id));
        s.event(Event::A11ySetValue { id: edit.id, value: "Я🙂Z".into() });
        s.key(Key::Left, Mods::NONE);
        s.key(Key::Left, Mods::SHIFT);
        for percent in [100, 150, 125, 200, 100] {
            let (width, height) = (10 * percent, 660 * percent / 100);
            s.resize(width, height, percent as f32 / 100.);
            let node = s.node(Role::Edit, prompt);
            assert_eq!(s.tree().focus, Some(node.id));
            assert_eq!(node.value.as_deref(), Some("Я🙂Z"));
            assert_eq!(node.text_selection, Some(TextSelection { anchor_byte: 6, caret_byte: 2 }));
            assert!(node.bounds.x >= 0. && node.bounds.y >= 0. && node.bounds.right() <= width as f32 && node.bounds.bottom() <= height as f32);
        }
        s.event(Event::Preedit(Preedit { text: "nihao".into(), cursor: Some(5) }));
        s.resize(1500, 990, 1.5);
        s.key(Key::Enter, Mods::NONE);
        assert_eq!(s.node(Role::Edit, prompt).value.as_deref(), Some("Я🙂Z"));
        assert!(nodes(&s.tree(), Role::Text).iter().all(|n| !n.name.contains("Я🙂Z")));
        s.event(Event::Preedit(Preedit::default()));
        s.text("你好");
        assert_eq!(s.node(Role::Edit, prompt).value.as_deref(), Some("Я你好Z"));
        s.shot(&format!("desktop-{language}-150"));
        s.resize(1000, 660, 1.);
        s.ctrl('t');
        assert_eq!(s.node(Role::Button, add).id, add_project);
        s.ctrl('1');
        for (button, folder) in [(attach, false), (add, true)] {
            let id = s.node(Role::Button, button).id;
            s.event(Event::A11yInvoke(id));
            s.settle();
            assert_eq!(s.desk.picks.last().map(|(_, folders)| *folders), Some(folder));
            s.pick(Vec::new());
            assert_eq!(s.node(Role::Edit, prompt).value.as_deref(), Some("Я你好Z"));
        }
        s.close();
    }
}
