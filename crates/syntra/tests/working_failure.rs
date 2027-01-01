mod stage;

use stage::*;
use syntra_gfx::a11y::Role;
use syntra_gfx::input::{Event, Key, Mods};

#[test]
fn opening_a_failed_chat_from_either_list_acknowledges_only_that_result() {
    let shop = Workshop::new();
    let mut s = shop.start(false, 1280, 900, 1.25);
    s.event(Event::ReducedMotion(true));
    s.select(0, "Claude");
    for role in [Role::TreeItem, Role::Button] {
        s.text("fail");
        s.event(Event::Key { key: Key::Enter, mods: Mods::NONE, pressed: true, repeat: false });
        s.event(Event::Focus(false));
        s.wait("background failure", |t| has(t, Role::Button, "fail · Failed"));
        s.ctrl('t');
        s.event(Event::Focus(true));
        let tree = s.wait("unread failure", |t| has(t, Role::Button, "fail · Failed") && has(t, Role::TreeItem, "fail · Failed"));
        assert!(!has(&tree, Role::Button, "Errors · 1"));
        s.shot("working-failure");
        s.click(role, "fail · Failed");
        s.wait_text("request failed");
        s.wait("viewed failure", |t| !has(t, Role::Button, "Working section options"));
        s.shot("working-failure-viewed");
        s.ctrl('w');
        s.wait("closed failure", |t| !has(t, Role::Tab, "fail · Failed"));
        s.click(Role::TreeItem, "fail · Failed");
        s.wait_text("request failed");
        assert!(!has(&s.tree(), Role::Button, "Working section options"));
    }
    s.ctrl('w');
    let mut s = s.restart(false, 1.25);
    s.wait("saved failure", |t| has(t, Role::TreeItem, "fail · Failed"));
    assert!(!has(&s.tree(), Role::Button, "Working section options"));
    s.close();
}
