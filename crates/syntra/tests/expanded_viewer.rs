#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod stage;

use stage::*;
use syntra_gfx::a11y::Role;
use syntra_gfx::input::{Event, Key, Mods};

const TABLE: &str = r#"| Приоритет | Задача | Почему | Как проверить | Статус |
| :-- | :-- | :-- | :-- | --: |
| 1 | Синхронизация истории | После переподключения повторяются уже сохранённые события | Сравнить два запуска через `cargo test` | Готово |
| 2 | Обновление документации | В [руководстве](docs/manual.md) ещё используется старый формат настроек | Открыть локальную копию | Проверка |
| 3 | Работа с файлами | При перемещении проекта теряются относительные ссылки | Переместить проект на другой диск | В работе |
| 4 | Проверка очереди | Нужно сохранить исходные сообщения при смене вкладки | Восстановить три черновика | Готово |
| 5 | Тёмная тема | Текст на неактивных вкладках недостаточно контрастен | Сравнить тему Graphite при 125% | Готово |
| 6 | Быстрый поиск | Ускорить поиск по открытым документам | Замерить время на большой истории | В работе |"#;

#[test]
fn expanded_viewer_interactions_in_isolated_workspaces() {
    table_viewer_fits_content_and_scales_in_split();
    table_zoom_reopens_from_saved_preference();
    oversized_table_scrolls_inside_the_modal();
    expand_table_and_restore_document_without_losing_draft();
    nested_table_returns_to_open_file_and_preserves_links();
    expanded_command_and_file_changes_in_split();
    code_formula_diagram_and_patch_use_the_shared_viewer();
}

fn table_zoom_reopens_from_saved_preference() {
    let shop = Workshop::new();
    shop.use_provider_defaults();
    {
        let store = syntra_store::Store::open(shop.0.join("data/syntra.db")).unwrap();
        let mut settings = store.snapshot().unwrap().wait().unwrap().settings;
        assert_eq!(settings.table_zoom, 100);
        settings.table_zoom = 150;
        store.save_settings(settings).unwrap().wait().unwrap();
    }
    let mut s = shop.start(false, 1280, 820, 1.);
    s.event(Event::ReducedMotion(true));
    s.say(0, "text | First | Value |\n|---|---|\n| A | 1 |\n\n| Second | Value |\n|---|---|\n| B | 2 |");
    for i in [0, 0, 1, 1] {
        let tree = s.wait("two tables", |t| count(t, Role::Button, "Expand table") == 2 && !has(t, Role::Button, "Stop"));
        let button = nodes(&tree, Role::Button).into_iter().filter(|n| n.name == "Expand table").nth(i).unwrap().bounds;
        s.hit(button);
        assert_eq!(s.node(Role::Button, "Reset zoom").value.as_deref(), Some("150%"));
        s.click(Role::Button, "Zoom out");
        assert_eq!(s.node(Role::Button, "Reset zoom").value.as_deref(), Some("140%"));
        s.key(Key::Escape, Mods::NONE);
        if i == 1 {
            s = s.restart(false, 1.);
            s.event(Event::ReducedMotion(true));
        }
    }
    s.close();
}

fn expand_table_and_restore_document_without_losing_draft() {
    let shop = Workshop::new();
    let mut s = shop.start(true, 1366, 768, 1.);
    s.event(Event::ReducedMotion(true));
    s.say(0, &format!("text Список задач\n\n{TABLE}"));
    s.wait("table", |t| has(t, Role::Button, "Развернуть таблицу") && !has(t, Role::Button, "Остановить"));
    s.text("Черновик");
    let origin = s.node(Role::Button, "Развернуть таблицу").bounds;
    s.shot("expandable-table");
    s.hit(origin);
    s.node(Role::Button, "Найти в таблице");
    s.shot("expanded-table");
    let plus = s.node(Role::Button, "Увеличить").bounds;
    for (dy, value) in [(-1., "90%"), (1., "100%"), (1., "110%")] {
        s.event(Event::Wheel { x: 682., y: 380., dx: 0., dy, mods: Mods::CTRL, precise: false });
        s.settle();
        assert_eq!(s.node(Role::Button, "Сбросить масштаб").value.as_deref(), Some(value));
        assert_eq!(s.node(Role::Button, "Увеличить").bounds, plus);
    }
    s.ctrl('0');
    s.click(Role::Button, "Варианты копирования");
    s.key(Key::Down, Mods::NONE);
    s.key(Key::Escape, Mods::NONE);
    assert_eq!(s.node(Role::Button, "Увеличить").bounds, plus);
    let click_viewer = |s: &mut Stage, label: &str| {
        let control = nodes(&s.tree(), Role::Button).into_iter().rev().find(|n| n.name == label && n.focusable).unwrap().bounds;
        s.hit(control);
    };
    click_viewer(&mut s, "Копировать Markdown");
    assert_eq!(s.desk.clipboard.as_deref().unwrap().trim(), TABLE);
    s.click(Role::Button, "Варианты копирования");
    s.shot("table-menu");
    s.click(Role::MenuItem, "Копировать для таблиц");
    assert!(s.desk.clipboard.as_ref().unwrap().contains("Приоритет\tЗадача\tПочему"));
    assert!(s.desk.clipboard.as_ref().unwrap().contains("через cargo test\t"));
    s.key(Key::Tab, Mods::NONE);
    let focus = s.tree().focus;
    assert!(focus.is_some());
    s.event(Event::Focus(false));
    s.event(Event::Visible(false));
    s.event(Event::Visible(true));
    s.event(Event::Focus(true));
    s.settle();
    assert_eq!(s.tree().focus, focus);
    s.key(Key::Enter, Mods::NONE);
    s.ctrl('0');
    s.click(Role::Button, "Переносить длинные строки");
    assert_eq!(s.node(Role::Button, "Переносить длинные строки").selected, Some(false));
    s.click(Role::Button, "Переносить длинные строки");
    assert_eq!(s.node(Role::Button, "Переносить длинные строки").selected, Some(true));
    s.ctrl('f');
    s.text("проект");
    s.shot("expanded-table-find");
    s.key(Key::Escape, Mods::NONE);
    s.ctrl('+');
    s.ctrl('0');
    s.resize(980, 740, 1.25);
    s.shot("expanded-table-125");
    s.wheel(syntra_gfx::render::Rect::new(300., 200., 400., 400.), -220. / 82.5);
    s.shot("expanded-table-sticky");
    s.resize(1366, 768, 1.);
    s.key(Key::Escape, Mods::NONE);
    s.settle();
    let current = s.node(Role::Button, "Развернуть таблицу").bounds;
    assert!((current.x - origin.x).abs() <= 1. && (current.y - origin.y).abs() <= 1.);
    assert!(s.in_pane(0, Role::Edit, "").value.as_deref().is_some_and(|s| s.contains("Черновик")));
    s.close();
}

fn nested_table_returns_to_open_file_and_preserves_links() {
    let shop = Workshop::new();
    let docs = shop.0.join("Orchard/docs");
    std::fs::create_dir_all(&docs).unwrap();
    std::fs::write(docs.join("report.md"), "# Version report\n\n| Release | State |\n|---|---|\n| [Details](detail.md) | Published |\n").unwrap();
    std::fs::write(docs.join("detail.md"), "# Linked version").unwrap();
    let mut s = shop.start(false, 1280, 720, 1.);
    s.event(Event::ReducedMotion(true));
    s.say(0, "text See [report](docs/report.md)");
    s.wait("report", |tree| has(tree, Role::Link, "report"));
    s.click(Role::Link, "report");
    s.wait("preview", |tree| has(tree, Role::MenuItem, "Preview"));
    s.click(Role::MenuItem, "Preview");
    s.wait("table ready", |tree| has(tree, Role::Button, "Expand table"));
    let button = s.node(Role::Button, "Expand table").bounds;
    std::fs::remove_file(docs.join("report.md")).unwrap();
    s.hit(button);
    s.node(Role::Dialog, "Table");
    s.key(Key::Escape, Mods::NONE);
    assert_eq!(button, s.node(Role::Button, "Expand table").bounds);
    s.hit(button);
    s.click(Role::Link, "Details");
    s.wait("relative link", |tree| has(tree, Role::Heading, "Linked version"));
    s.key(Key::Left, Mods { alt: true, ..Mods::NONE });
    s.node(Role::Heading, "Version report");
    s.key(Key::Escape, Mods::NONE);
    s.close();
}

fn expanded_command_and_file_changes_in_split() {
    let shop = Workshop::new();
    let mut s = shop.start(false, 1920, 1080, 1.25);
    s.event(Event::ReducedMotion(true));
    s.pair();
    s.say(0, "mixed");
    s.say(1, "edit");
    s.wait_text("value = 42");
    s.wait_text("edited");
    s.click(Role::ToggleButton, "Ran git --version");
    s.wait_text("git version");
    let output = s.tree().nodes.into_iter().filter(|n| n.role == Role::Button && n.name == "Expand output").max_by(|a, b| a.bounds.y.total_cmp(&b.bounds.y)).unwrap();
    s.hit(output.bounds);
    s.node(Role::Button, "Zoom in");
    s.ctrl('a');
    s.ctrl('c');
    assert!(s.desk.clipboard.as_deref().is_some_and(|text| text.contains("git version")));
    s.shot("expanded-output");
    s.key(Key::Escape, Mods::NONE);
    s.node(Role::Text, "git version");
    s.click(Role::ToggleButton, "Edited");
    s.wait("edit expanded", |tree| has(tree, Role::ToggleButton, "sample.txt"));
    s.click(Role::ToggleButton, "sample.txt");
    s.wait_text("+gamma");
    s.click(Role::Button, "Expand diff");
    s.node(Role::Button, "Zoom in");
    s.ctrl('a');
    s.ctrl('c');
    let copied = s.desk.clipboard.as_deref().unwrap();
    assert!(copied.contains("-beta") && copied.contains("+gamma"));
    s.shot("expanded-file");
    s.key(Key::Escape, Mods::NONE);
    s.node(Role::Text, "+gamma");
    s.close();
}

fn code_formula_diagram_and_patch_use_the_shared_viewer() {
    let shop = Workshop::new();
    let mut s = shop.start(false, 1280, 900, 1.);
    s.event(Event::ReducedMotion(true));
    for (sample, label, name, needle) in [
        ("~~~rust\nfn main() {\n    println!(\"Hello\");\n}\n~~~", "Expand code", "code", "println!"),
        ("~~~diff\n@@ -1,2 +1,2 @@\n-old\n+new\n stable\n~~~", "Expand diff", "diff", "-old"),
        ("$$\nE=mc^2\n$$", "Expand equation", "equation", "mc^2"),
        ("~~~mermaid\nflowchart LR\nA[Start] --> B[End]\n~~~", "Expand diagram", "diagram", "A[Start]"),
    ] {
        s.say(0, &format!("text {sample}"));
        s.wait(label, |t| has(t, Role::Button, label) && !has(t, Role::Button, "Stop"));
        s.click(Role::Button, label);
        s.node(Role::Button, "Zoom in");
        s.ctrl('+');
        s.shot(&format!("expanded-{name}"));
        let toolbar = s.node(Role::Button, "Zoom in").bounds;
        let copy = s.tree().nodes.into_iter().find(|n| n.role == Role::Button && n.name == "Copy" && n.bounds.y == toolbar.y && n.bounds.x > toolbar.x).unwrap();
        s.hit(copy.bounds);
        assert!(s.desk.clipboard.as_deref().is_some_and(|text| text.contains(needle)), "{name}: {:?}", s.desk.clipboard);
        s.key(Key::Escape, Mods::NONE);
    }
    s.close();
}

fn table_viewer_fits_content_and_scales_in_split() {
    let shop = Workshop::new();
    let mut s = shop.start(false, 1920, 1040, 1.);
    s.event(Event::ReducedMotion(true));
    s.pair();
    let text = "| Review area | Result |\n| --- | --- |\n| Synchronization after reconnect | Checked in both views |\n| Project settings | Ready |\n| Drafts | Retained |\n| Working sessions | Verified |\n| CPU usage | Measured |\n| Desktop notifications | Available |";
    s.say(0, &format!("text {text}"));
    s.wait("short table", |t| has(t, Role::Button, "Expand table") && !has(t, Role::Button, "Stop"));
    s.click(Role::Button, "Expand table");
    for scale in [1., 1.25, 1.5, 1.75, 2.] {
        s.resize(1920, 1040, scale);
        let bounds = s.node(Role::Dialog, "Table").bounds;
        assert!((bounds.x * 2. + bounds.w - 1920.).abs() <= 1.);
        assert!((bounds.y * 2. + bounds.h - 1040.).abs() <= 1.);
        assert!((335.0..620.0).contains(&(bounds.w / scale)), "{bounds:?}");
        assert!((244.0..365.0).contains(&(bounds.h / scale)), "{bounds:?}");
        if scale == 1. || scale == 2. {
            s.shot(&format!("table-compact-{}", (scale * 100.) as usize));
        }
        s.ctrl('+');
        let zoomed = s.node(Role::Dialog, "Table").bounds;
        assert!(zoomed.w >= bounds.w && zoomed.h >= bounds.h);
        s.ctrl('0');
        assert_eq!(bounds, s.node(Role::Dialog, "Table").bounds);
    }
    s.resize(590, 790, 2.);
    s.click(Role::Button, "Copy options");
    let bounds = s.node(Role::Dialog, "Table").bounds;
    for name in ["Zoom out", "Zoom in", "Find in table", "Copy options"] {
        let control = s.node(Role::Button, name).bounds;
        assert!(control.x >= bounds.x && control.right() <= bounds.right() && control.bottom() <= bounds.bottom(), "{name} {control:?} {bounds:?}");
    }
    s.shot("table-narrow-actions");
    s.resize(450, 840, 2.);
    let zoom = s.node(Role::Button, "Zoom in").bounds;
    let copy = s.node(Role::Button, "Copy options").bounds;
    assert!(zoom.y > copy.y && zoom.x > 0. && copy.right() < 450.);
    s.click(Role::MenuItem, "Copy as plain text");
    assert!(s.desk.clipboard.as_deref().is_some_and(|s| s.contains("Drafts  |  Retained")));
    s.click_at(3., 80.);
    assert!(s.find(Role::Dialog, "Table").is_none());
    s.resize(1920, 1040, 1.);
    s.say(1, "text | A |\n|---|");
    s.wait("one cell", |t| count(t, Role::Button, "Expand table") == 2 && !has(t, Role::Button, "Stop"));
    let expand = s.in_pane(1, Role::Button, "Expand table").bounds;
    s.hit(expand);
    let bounds = s.node(Role::Dialog, "Table").bounds;
    assert!(bounds.w < 420. && bounds.h < 175., "{bounds:?}");
    s.shot("table-single");
    s.key(Key::Escape, Mods::NONE);
    s.close();
}

fn oversized_table_scrolls_inside_the_modal() {
    use std::fmt::Write as _;
    let shop = Workshop::new();
    let mut report = String::from("| Release | Build | Date | Channel | Repository | Test | Owner | Status | Notes |\n|---|---|---|---|---|---|---|---|---|\n");
    for i in 0..1100 {
        writeln!(report, "| v{i} | {i} | Jan | A | main | Sync | Team | Ready | {} |", if i == 1 { "project/docs/engineering/developers/testing/fixtures/platforms/windows/desktop/exports/target/cache/report.md" } else { "" }).unwrap();
    }
    let mut s = shop.start(false, 1280, 840, 1.5);
    std::fs::write(shop.0.join("Orchard/report.md"), report).unwrap();
    s.event(Event::ReducedMotion(true));
    s.say(0, "text See [report](report.md)");
    s.wait("report", |tree| has(tree, Role::Link, "report"));
    s.click(Role::Link, "report");
    s.wait("preview", |tree| has(tree, Role::MenuItem, "Preview"));
    s.click(Role::MenuItem, "Preview");
    s.wait("large table", |tree| has(tree, Role::Button, "Expand table"));
    s.click(Role::Button, "Expand table");
    let panel = s.node(Role::Dialog, "Table").bounds;
    assert!(panel.w < 1280. && panel.h < 840. && panel.h >= 700. && panel.w > 1100., "{panel:?}");
    s.shot("table-oversized");
    s.ctrl('f');
    s.text("v1095");
    s.wait_text("v1095");
    s.shot("table-oversized-find");
    s.key(Key::Escape, Mods::NONE);
    s.wheel(panel, 240. / 66.);
    assert_eq!(panel, s.node(Role::Dialog, "Table").bounds);
    s.key(Key::Escape, Mods::NONE);
    s.node(Role::Button, "Expand table");
    s.key(Key::Escape, Mods::NONE);
    s.close();
}
