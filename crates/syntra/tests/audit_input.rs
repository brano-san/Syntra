#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod stage;
use stage::*;
use syntra_gfx::a11y::Role;
use syntra_gfx::input::{Key, Mods};
use syntra_gfx::input::ClipboardContent;
#[test]
fn undo_redo_and_rejected_draft() {
    let shop = Workshop::new();
    std::fs::remove_file(shop.0.join(format!(".local/bin/claude{}", std::env::consts::EXE_SUFFIX))).unwrap();
    let mut s = shop.start(false, 1366, 768, 1.);
    let draft = "Привет 👩‍💻";
    s.text(draft);
    s.ctrl('a');
    s.paste(ClipboardContent { text: Some("replacement".into()), ..Default::default() });
    s.ctrl('z');
    assert_eq!(s.node(Role::Edit, "Write").value.as_deref(), Some(draft));
    s.key(Key::Char('z'), Mods::CTRL_SHIFT);
    assert_eq!(s.node(Role::Edit, "Write").value.as_deref(), Some("replacement"));
    s.ctrl('z');
    s.ctrl('t');
    s.ctrl('y');
    assert_eq!(s.node(Role::Edit, "Write").value.as_deref(), Some(""));
    s.ctrl('1');
    s.key(Key::Enter, Mods::NONE);
    s.wait("rejected draft", |t| has(t, Role::Alert, "PATH") && has(t, Role::Button, "Reconnect") && nodes(t, Role::Edit).iter().any(|n| n.value.as_deref() == Some(draft)));
    s.shot("audit-rejected");
    let mut s = s.restart(false, 1.);
    s.wait("draft after restart", |t| has(t, Role::Text, draft) && nodes(t, Role::Edit).iter().any(|n| n.value.as_deref() == Some(draft)));
    assert_eq!(count(&s.tree(), Role::Text, draft), 1);
    s.close();
}
