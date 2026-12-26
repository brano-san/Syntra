mod stage;
use stage::*;
use syntra_gfx::a11y::Role;
use syntra_gfx::input::{Event, Key, Mods};

#[test]
fn local_commands_use_the_composer_and_only_confirmed_terminals_stop() {
    let shop = Workshop::new();
    let mut s = shop.start(false, 1160, 720, 1.);
    s.event(Event::ReducedMotion(true));
    s.select(0, "Codex");
    s.say(0, "/local");
    s.node(Role::MenuItem, "Orchard");
    s.shot("native-local");
    s.key(Key::Escape, Mods::NONE);
    s.say(0, "text native reply");
    s.answer("native reply");
    s.say(0, "/raw");
    assert_eq!(s.desk.clipboard.as_deref(), Some("native reply"));
    s.say(0, "/export");
    assert!(s.desk.clipboard.as_deref().is_some_and(|text| text.contains("## You\n\ntext native reply") && text.contains("## Codex\n\nnative reply")));
    s.say(0, "/recap");
    s.node(Role::MenuItem, "native reply");
    s.shot("native-recap");
    s.key(Key::Escape, Mods::NONE);
    s.resize(500, 600, 1.);
    s.say(0, "/debug-config");
    s.node(Role::Heading, "Currently applied");
    s.node(Role::Heading, "Syntra chat settings");
    s.shot("native-configuration-narrow");
    s.key(Key::Escape, Mods::NONE);
    s.resize(1160, 720, 1.);
    s.say(0, "agents 1");
    s.wait("one agent", |t| has(t, Role::Button, "1 agent · 0 tasks") && !has(t, Role::Button, "Stop"));
    s.say(0, "tasks 2");
    s.wait("two terminals", |t| has(t, Role::Button, "1 agent · 2 tasks") && !has(t, Role::Button, "Stop"));
    s.click(Role::Button, "1 agent · 2 tasks");
    s.wait("terminable tasks", |t| t.nodes.iter().any(|n| n.role == Role::MenuItem && n.name == "Stop all tasks" && n.enabled));
    s.key(Key::Escape, Mods::NONE);
    s.say(0, "/stop");
    s.node(Role::MenuItem, "Confirm stop · 2 tasks");
    s.shot("native-stop");
    s.key(Key::Escape, Mods::NONE);
    s.node(Role::Button, "1 agent · 2 tasks");
    s.say(0, "/clean");
    s.click(Role::MenuItem, "Confirm stop · 2 tasks");
    s.wait("agent remains active", |t| has(t, Role::Button, "1 agent · 0 tasks"));
    s.close();
}
