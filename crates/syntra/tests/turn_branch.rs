#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod stage;
use stage::*;
use syntra_gfx::a11y::Role;
use syntra_gfx::input::{Event, Key, Mods, MouseButton};
use syntra_core::event::Scope;
use syntra_core::transcript::Body;

#[test]
fn branch_from_first_response_keeps_later_work_and_draft_in_parent() {
    for native in [false, true] {
        let shop = Workshop::new();
        let mut s = shop.start(false, 1280, 800, 1.);
        s.event(Event::ReducedMotion(true));
        if native {
            s.select(0, "Codex");
        }
        s.say(0, "text First answer");
        s.answer("First answer");
        s.say(0, "text Later answer");
        s.answer("Later answer");
        s.text("Do not touch this draft");
        let tree = s.wait("first response", |t| nodes(t, Role::Text).iter().any(|n| n.name == "First answer"));
        let rect = nodes(&tree, Role::Text).into_iter().find(|n| n.name == "First answer").unwrap().bounds;
        let inside = (rect.x + 10., rect.y + rect.h / 2.);
        s.press(inside, MouseButton::Right);
        s.release(inside, MouseButton::Right);
        s.click(Role::MenuItem, "Fork after this turn");
        s.wait_text("Create fork to the right");
        s.shot(if native { "branch-codex" } else { "branch-claude" });
        s.click(Role::MenuItem, "Create fork to the right");
        s.wait("second pane", |t| nodes(t, Role::TabList).len() == 2 && nodes(t, Role::Text).iter().filter(|n| n.name == "First answer").count() == 2);
        assert_eq!(s.in_pane(0, Role::Edit, "Write").value.as_deref(), Some("Do not touch this draft"));
        let editor = s.in_pane(1, Role::Edit, "Write");
        assert_eq!(editor.value.as_deref().is_some_and(|v| v.contains("First answer")), !native);
        assert!(!editor.value.as_deref().is_some_and(|v| v.contains("Later answer")));
        s.hit(editor.bounds);
        s.ctrl('a');
        s.text("text Different answer");
        s.key(Key::Enter, Mods::NONE);
        s.answer("Different answer");
        s.wait("both answers", |t| nodes(t, Role::Text).iter().any(|n| n.name == "Different answer"));
        s.shot(if native { "branch-codex-side" } else { "branch-claude-side" });
        s.close();
        let db = syntra_store::Store::open(shop.0.join("data/syntra.db")).unwrap();
        let snapshot = db.snapshot().unwrap().wait().unwrap();
        let child = snapshot.sessions.iter().find(|c| c.meta.history.branch.is_some()).unwrap();
        let point = child.meta.history.branch.as_ref().unwrap();
        let parent = snapshot.sessions.iter().find(|c| c.meta.id == point.parent).unwrap();
        assert_eq!(point.native, native);
        assert_eq!(child.meta.root, parent.meta.root);
        assert_eq!(child.meta.provider, parent.meta.provider);
        assert_ne!(child.meta.external_id, parent.meta.external_id);
        let page = db.blocks(child.meta.id, Scope::Foreground, 0..child.blocks).unwrap().wait().unwrap();
        let answers = page.blocks.iter().filter_map(|b| if let Body::Assistant { text, .. } = &b.body { Some(text.as_str()) } else { None }).collect::<Vec<_>>();
        assert_eq!(answers, ["First answer", "Different answer"]);
    }
}
