#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod stage;

use stage::*;
use std::fs;
use syntra_gfx::a11y::Role;
use syntra_gfx::input::{Event, Key, Mods, MouseButton};

const REPORT: &str = r#"# Проверки и ограничения

При **холодном запуске** проверяем время до первого кадра. Подробности в [методике](../method.MARKDOWN#результаты).

| Профиль | До видимого окна, мс |
| --- | ---: |
| Пустая база | 57,8–58,0 |
| Рабочий проект | 61,1–62,4 |

- [x] Windows. Выполнена команда `cargo fmt --all --check`
- [ ] Linux. Повторить измерение под нагрузкой

```rust
fn elapsed(start: Instant) -> Duration {
    start.elapsed()
}
```

![Измерения](../assets/figure%201.png)

[К разделу](#примечания)
"#;

fn history(s: &mut Stage, name: &str) {
    let node = s.tree().nodes.into_iter().rev().find(|n| n.role == Role::Button && n.name == name).unwrap();
    s.hit(node.bounds);
}

fn chart(s: &mut Stage) {
    let start = std::time::Instant::now();
    loop {
        s.step(std::time::Duration::from_millis(20));
        let frame = s.pixels();
        if frame.as_chunks::<4>().0.iter().filter(|pixel| pixel[0].abs_diff(65) < 5 && pixel[1].abs_diff(153) < 5 && pixel[2].abs_diff(212) < 5).take(1000).count() == 1000 {
            return;
        }
        if start.elapsed() > PATIENCE {
            s.shot("markdown-image-missing");
            panic!("Relative image was not rendered\n{}", describe(&s.tree()));
        }
    }
}

#[test]
fn markdown_preview_source_search_navigation_and_draft() {
    let shop = Workshop::new();
    let docs = shop.0.join("Orchard/docs");
    fs::create_dir_all(docs.join("design")).unwrap();
    fs::create_dir_all(docs.join("assets")).unwrap();
    let report = docs.join("design/activity.MD");
    let source = format!("{REPORT}\n{}\n## Примечания\n\nЗначения округлены.\n", "Серия измерений.\n\n".repeat(90));
    fs::write(&report, &source).unwrap();
    fs::write(docs.join("method.MARKDOWN"), format!("# Условия\n\n{}\n## Результаты\n\nВсе измерения выполнены локально.\n", "Протокол измерения.\n\n".repeat(70))).unwrap();
    let series = [28, 17, 26, 34, 24, 15, 31, 25, 30, 34, 20, 33];
    let pixels = (0..40).flat_map(|y| (0..240).map(move |x| if x % 20 < 16 && y > 39 - series[x / 20] { [65, 153, 212, 255] } else { [0, 0, 0, 0] })).flatten().collect::<Vec<u8>>();
    png(fs::File::create(docs.join("assets/figure 1.png")).unwrap(), 240, 40, &pixels);
    let mut s = shop.start(true, 1280, 720, 1.);
    s.event(Event::ReducedMotion(true));
    s.say(0, "text Откройте [отчёт](docs/design/activity.MD)");
    s.wait("report link", |tree| has(tree, Role::Link, "отчёт"));
    s.text("Сохранить черновик");
    let origin = s.node(Role::Link, "отчёт").bounds;
    s.hit(origin);
    s.wait("file options", |tree| has(tree, Role::MenuItem, "Просмотр"));
    s.click(Role::MenuItem, "Просмотр");
    s.wait("report heading", |tree| has(tree, Role::Heading, "Проверки и ограничения"));
    chart(&mut s);
    s.shot("markdown-preview");
    fs::remove_file(&report).unwrap();
    s.click(Role::Button, "Исходный код");
    s.node(Role::Text, "# Проверки и ограничения");
    s.shot("markdown-source");
    let dialog = s.node(Role::Dialog, "Просмотр").bounds;
    let x = dialog.right() - 8.;
    s.drag((x, dialog.y + 53.), (x, dialog.bottom() - 10.));
    s.node(Role::Text, "Значения округлены");
    s.key(Key::Home, Mods::NONE);
    s.node(Role::Text, "# Проверки и ограничения");
    s.ctrl('f');
    s.text("значения округлены");
    s.wait("search near end", |tree| has(tree, Role::Text, "Значения округлены"));
    s.key(Key::Escape, Mods::NONE);
    s.key(Key::Home, Mods::NONE);
    s.click(Role::Button, "Просмотр");
    s.click(Role::Link, "методике");
    s.wait("linked heading", |tree| has(tree, Role::Heading, "Результаты"));
    history(&mut s, "Назад");
    s.node(Role::Heading, "Проверки и ограничения");
    history(&mut s, "Вперёд");
    s.node(Role::Heading, "Результаты");
    for button in [MouseButton::Back, MouseButton::Forward, MouseButton::Back] {
        s.press((550., 410.), button);
        s.release((550., 410.), button);
        s.node(Role::Heading, if button == MouseButton::Back { "Проверки и ограничения" } else { "Результаты" });
    }
    for dpi in [125, 150, 200] {
        let scale = dpi as f32 / 100.;
        s.resize(1366, 768, scale);
        s.node(Role::Heading, "Проверки и ограничения");
        if dpi == 125 {
            chart(&mut s);
        }
        s.shot(&format!("markdown-{dpi}"));
    }
    s.resize(1280, 720, 1.);
    s.ctrl('f');
    s.text("проект");
    chart(&mut s);
    s.shot("markdown-find");
    s.key(Key::Escape, Mods::NONE);
    s.key(Key::Escape, Mods::NONE);
    assert_eq!(s.node(Role::Link, "отчёт").bounds, origin);
    assert!(s.in_pane(0, Role::Edit, "").value.as_deref().is_some_and(|s| s.contains("Сохранить черновик")));
    s.close();
}
