#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod stage;
use stage::*;
use syntra_gfx::a11y::Role;
use syntra_gfx::input::{Key, Mods};

#[test]
fn keyboard_controls_follow_the_focused_pane() {
    let shop = Workshop::new();
    let mut s = shop.start(false, 1366, 768, 1.);
    let alt = Mods { alt: true, ..Mods::NONE };
    let text = |s: &mut Stage| s.node(Role::Edit, "Write").value.unwrap();
    s.text("alpha");
    s.ctrl('t');
    s.text("beta");
    s.key(Key::Left, alt);
    assert_eq!(text(&mut s), "alpha");
    s.key(Key::Right, alt);
    assert_eq!(text(&mut s), "beta");
    s.key(Key::Tab, Mods::CTRL);
    assert_eq!(text(&mut s), "alpha");
    s.key(Key::Tab, Mods::CTRL_SHIFT);
    s.key(Key::F(6), Mods::NONE);
    s.key(Key::PageUp, Mods::CTRL_SHIFT);
    s.ctrl('1');
    assert_eq!(text(&mut s), "beta");
    s.ctrl('d');
    s.text("gamma");
    s.key(Key::Left, Mods { ctrl: true, ..alt });
    s.key(Key::F(6), Mods::NONE);
    s.key(Key::Right, Mods::CTRL_SHIFT);
    assert_eq!(s.in_pane(1, Role::Edit, "").value.as_deref(), Some("beta"));
    s.ctrl('w');
    assert_eq!(s.in_pane(1, Role::Edit, "").value.as_deref(), Some("gamma"));
    s.key(Key::Char('t'), Mods::CTRL_SHIFT);
    assert_eq!(s.in_pane(1, Role::Edit, "").value.as_deref(), Some("beta"));
    s.key(Key::Char('d'), Mods::CTRL_SHIFT);
    assert_eq!(nodes(&s.tree(), Role::TabList).len(), 3);
    s.key(Key::F(1), Mods::NONE);
    s.wait_text("Keyboard shortcuts");
    s.shot("audit-keys");
    s.key(Key::End, Mods::NONE);
    assert!(has(&s.tree(), Role::Text, "Select all"));
    s.key(Key::Escape, Mods::NONE);
    s.shot("audit-keyboard-panes");
    let initial = s.pane(0);
    let mut found = false;
    for _ in 0..s.tree().nodes.len() {
        s.key(Key::Tab, Mods::NONE);
        let tree = s.tree();
        if nodes(&tree, Role::Splitter).iter().any(|n| Some(n.id) == tree.focus && n.bounds.x > initial.x && n.bounds.h > n.bounds.w) {
            found = true;
            break;
        }
    }
    assert!(found);
    s.key(Key::Right, Mods::NONE);
    assert!(s.pane(0).w > initial.w);
    s.close();
}
