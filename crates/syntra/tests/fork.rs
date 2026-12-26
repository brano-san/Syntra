#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod stage;
use stage::*;
use syntra_gfx::a11y::Role;
use syntra_gfx::input::Event;
use syntra_core::event::Scope;
use syntra_core::transcript::Body;

#[test]
fn claude_fork_background_and_restart_are_independent_and_survive_reopening() {
    let shop = Workshop::new();
    let mut s = shop.start(false, 1180, 720, 1.);
    s.event(Event::ReducedMotion(true));
    s.say(0, "text parent");
    s.answer("parent");
    s.say(0, "/branch Alternative");
    s.wait("named branch", |t| has(t, Role::Tab, "Alternative") && count(t, Role::Text, "parent") == 1);
    s.say(0, "text branch answer");
    s.answer("branch answer");
    s.say(0, "/background text parallel answer");
    s.wait("background tab", |t| nodes(t, Role::Tab).len() == 3 && has(t, Role::Tab, "Background") && count(t, Role::Text, "branch answer") == 1);
    assert_eq!(count(&s.tree(), Role::Text, "text parallel answer"), 0);
    s.shot("claude-fork-background");
    s.click(Role::Tab, "Background");
    s.answer("parallel answer");
    s.resize(520, 620, 1.);
    s.shot("claude-fork-narrow");
    s.resize(1180, 720, 1.);
    s.say(0, "/restart");
    s.wait("accepted restart", |t| nodes(t, Role::Edit).iter().any(|e| e.name.contains("Write") && e.value.as_deref().is_none_or(str::is_empty)));
    s.say(0, "text after restart");
    s.answer("after restart");
    s.say(0, "/fork text new answer");
    s.wait("fork tab", |t| nodes(t, Role::Tab).len() == 4);
    s.answer("new answer");
    s = s.restart(false, 1.);
    s.answer("new answer");
    s.say(0, "text reopened answer");
    s.answer("reopened answer");
    s.close();
    let db = syntra_store::Store::open(shop.0.join("data/syntra.db")).unwrap();
    let snapshot = db.snapshot().unwrap().wait().unwrap();
    let mut chats = snapshot.sessions.iter().filter(|s| s.meta.external_id.is_some()).collect::<Vec<_>>();
    chats.sort_by_key(|s| s.blocks);
    assert_eq!(chats.len(), 4);
    for (i, chat) in chats.iter().enumerate() {
        assert_eq!(chat.meta.history.forked_from, i.checked_sub(1).and_then(|p| chats[p].meta.external_id.clone()));
        assert_ne!(chat.meta.history.forked_from, chat.meta.external_id);
        let page = db.blocks(chat.meta.id, Scope::Foreground, 0..chat.blocks).unwrap().wait().unwrap();
        let requests = page
            .blocks
            .iter()
            .filter_map(|b| match &b.body {
                Body::User { text, .. } => Some(text.as_ref()),
                _ => None,
            })
            .collect::<Vec<_>>();
        let prompts = ["text parent", "text branch answer", "text parallel answer", "text after restart", "text new answer", "text reopened answer"];
        assert_eq!(requests, &prompts[..[1, 2, 4, 6][i]]);
        assert!(chat.draft.text.is_empty());
    }
}
