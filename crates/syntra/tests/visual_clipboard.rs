#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod stage;
use stage::*;
use syntra_gfx::{
    a11y::Role,
    input::{ClipboardContent, Event, Key, Mods, MouseButton},
};

#[test]
fn editor_paste_in_either_direction() {
    let shop = Workshop::new();
    let mut s = shop.start(false, 1920, 1080, 1.);
    s.select(0, "Codex");
    let markdown = "Start here\n\n1. Review\n   - [x] Сборка\n   - [ ] Tests\n\n| File | Old | New |\n|---|---|---|\n| a.rs | | 10 |\n| b.rs | 4 | |\n\n```rust\nlet n = 10;\n    run(n);\n```\n\nEnd here";
    s.paste(ClipboardContent { text: Some(format!("text {markdown}")), ..Default::default() });
    s.key(Key::Enter, Mods::NONE);
    s.answer("End here");
    let find = |s: &mut Stage, name: &str| nodes(&s.tree(), Role::Text).into_iter().find(|n| n.name == name).unwrap().bounds;
    let a = find(&mut s, "Start here");
    let b = find(&mut s, "End here");
    let start = (a.x + 1., a.y + 8.);
    let end = (b.right() - 3., b.y + 8.);
    let expected = "Start here\n1. Review\n  - [x] Сборка\n  - [ ] Tests\nFile\tOld\tNew\na.rs\t\t10\nb.rs\t4\t\nlet n = 10;\n    run(n);\nEnd here";
    for (from, to) in [(start, end), (end, start)] {
        s.drag(from, to);
        s.ctrl('c');
        s.settle();
        assert_eq!(s.desk.clipboard.take().as_deref(), Some(expected));
    }
    s.shot("clipboard-selection");
    let first_line = (a.right() - 3., start.1);
    s.press(start, MouseButton::Left);
    assert!(s.desk.captured);
    s.release(first_line, MouseButton::Left);
    assert!(!s.desk.captured);
    s.ctrl('c');
    assert_eq!(s.desk.clipboard.take().as_deref(), Some("Start here"));
    let open = |s: &mut Stage| {
        s.press(start, MouseButton::Right);
        s.release(start, MouseButton::Right);
    };
    s.event(Event::ReducedMotion(true));
    open(&mut s);
    assert_eq!(count(&s.tree(), Role::Menu, "Context menu"), 1);
    assert_eq!(count(&s.tree(), Role::MenuItem, "Copy"), 1);
    s.shot("clipboard-menu");
    s.click(Role::MenuItem, "Copy");
    assert_eq!(s.desk.clipboard.take().as_deref(), Some("Start here"));
    s.key(Key::Escape, Mods::NONE);
    open(&mut s);
    assert_eq!(count(&s.tree(), Role::MenuItem, "Copy"), 0);
    s.click(Role::MenuItem, "Copy message");
    assert_eq!(s.desk.clipboard.take().as_deref(), Some(markdown));
    s.key(Key::F(10), Mods::SHIFT);
    s.click(Role::MenuItem, "Select all");
    s.ctrl('c');
    let all = s.desk.clipboard.take().unwrap();
    assert!(all.starts_with("text Start here") && all.ends_with(expected), "{all}");
    s.key(Key::Escape, Mods::NONE);
    let code = nodes(&s.tree(), Role::Button).into_iter().find(|n| n.name == "Copy").unwrap().bounds;
    s.hit(code);
    s.settle();
    assert_eq!(s.desk.clipboard.take().as_deref(), Some("let n = 10;\n    run(n);\n"));
    s.ctrl('l');
    s.say(0, "edit");
    s.answer("edited");
    s.click(Role::ToggleButton, "Edited 1 file");
    s.wait("the file row is visible", |tree| nodes(tree, Role::ToggleButton).iter().any(|node| node.name.contains("sample.txt") && node.focusable && node.bounds.h >= 26.));
    s.click(Role::ToggleButton, "sample.txt");
    s.wait_text("+gamma");
    s.key(Key::End, Mods::CTRL);
    s.move_to((40., 50.));
    s.shot("clipboard-diff");
    let a = find(&mut s, "End here");
    let b = find(&mut s, "+gamma");
    let start = (a.x + 1., a.y + 8.);
    let end = (b.right() - 3., b.y + 8.);
    for (from, to) in [(start, end), (end, start)] {
        s.drag(from, to);
        s.ctrl('c');
        s.settle();
        let copied = s.desk.clipboard.take().unwrap();
        assert_eq!(copied, "End here\nedit\nsample.txt\n@@ -1,2 +1,2 @@\n alpha\n-beta\n+gamma");
    }
    s.close();
}
