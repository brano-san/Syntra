#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod stage;

use stage::*;
use syntra_gfx::a11y::Role;
use syntra_gfx::input::{Event, Key, Mods, MouseButton};

fn press(s: &mut Stage, (x, y): (f32, f32), clicks: u8) {
    s.event(Event::MouseDown { x, y, clicks, button: MouseButton::Left, mods: Mods::NONE });
}

fn select(s: &mut Stage, point: (f32, f32), clicks: u8) {
    s.move_to(point);
    for i in 1..=clicks {
        press(s, point, i);
        s.release(point, MouseButton::Left);
    }
}

fn copied(s: &mut Stage, expected: &str) {
    s.desk.clipboard = None;
    s.ctrl('c');
    assert_eq!(s.desk.clipboard.as_deref(), Some(expected));
}

fn start(s: &mut Stage, text: &str) -> (f32, f32) {
    let node = s.tree().nodes.into_iter().rev().find(|n| n.role == Role::Text && n.name == text && n.bounds.h > 0.).unwrap_or_else(|| panic!("missing {text:?}\n{}", describe(&s.tree())));
    (node.bounds.x + 3., center(node.bounds).1)
}

#[test]
fn native_text_gestures_copy_visible_words_blocks_and_logical_lines() {
    let workshop = Workshop::new();
    let docs = workshop.0.join("Orchard/docs");
    std::fs::create_dir_all(&docs).unwrap();
    std::fs::write(docs.join("guide.md"), "# Guide\n\nsource_identifier(value);\n").unwrap();
    let mut s = workshop.start(false, 1366, 880, 1.);
    s.event(Event::ReducedMotion(true));
    let code = "update_chat_status(provider.session.active_count);";
    let text = "Первое, слово и ещё";
    let mixed = "Unicode переменная";
    s.say(0, &format!("text {text}\n\n**Uni**code переменная\n\n[link_word](docs/guide.md)\n\n~~~rust\n{code}\nfinish();\n~~~\n\n| State | Count |\n| --- | --- |\n| Ready now | 42 |"));
    s.wait("rendered response", |tree| has(tree, Role::Text, "Ready now") && !has(tree, Role::Button, "Stop"));
    s.text("Keep this draft");
    let first = start(&mut s, text);
    let second = start(&mut s, mixed);
    let link = center(s.node(Role::Link, "link_word").bounds);
    select(&mut s, link, 2);
    copied(&mut s, "link_word");
    s.shot("selection-link-word");
    press(&mut s, second, 2);
    s.move_to(link);
    copied(&mut s, "Unicode переменная\nlink_word");
    s.move_to(first);
    s.release(first, MouseButton::Left);
    copied(&mut s, "Первое, слово и ещё\nUnicode");
    s.shot("selection-drag-reversed");
    select(&mut s, second, 3);
    copied(&mut s, mixed);
    let line = start(&mut s, code);
    select(&mut s, line, 2);
    copied(&mut s, "update_chat_status");
    select(&mut s, line, 3);
    copied(&mut s, code);
    s.shot("selection-code-line");
    s.click(Role::Button, "Expand table");
    s.node(Role::Dialog, "Table");
    let cell = start(&mut s, "Ready now");
    select(&mut s, cell, 3);
    copied(&mut s, "Ready now");
    s.shot("selection-expanded-cell");
    s.key(Key::Escape, Mods::NONE);
    s.resize(1190, 920, 1.25);
    s.settle();
    let first = start(&mut s, text);
    select(&mut s, first, 2);
    copied(&mut s, "Первое");
    s.shot("selection-word-125");
    assert_eq!(s.in_pane(0, Role::Edit, "").value.as_deref(), Some("Keep this draft"));
    s.click(Role::Link, "link_word");
    s.wait("single-click file options", |tree| has(tree, Role::MenuItem, "Preview"));
    s.click(Role::MenuItem, "Preview");
    s.wait("loaded guide", |tree| has(tree, Role::Heading, "Guide"));
    s.click(Role::Button, "Source");
    let source = s.node(Role::Text, "source_identifier(value);").bounds;
    let at = (source.x + 45., center(source).1);
    select(&mut s, at, 2);
    copied(&mut s, "source_identifier");
    select(&mut s, at, 3);
    copied(&mut s, "source_identifier(value);");
    s.shot("selection-source");
    s.close();
}
