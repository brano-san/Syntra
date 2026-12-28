#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod stage;

use syntra_gfx::a11y::Role;
use stage::*;

#[test]
fn simultaneous_streams_and_rich_replies() {
    let shop = Workshop::new();
    let mut s = shop.start(false, 1920, 1080, 1.25);
    s.pair();
    s.say(0, "slow 20");
    s.say(1, "slow 20");
    s.wait("two streams", |t| nodes(t, Role::Text).iter().filter(|n| n.name.contains("streaming")).count() == 2);
    for i in [0, 1] {
        let field = s.in_pane(i, Role::Edit, "");
        s.hit(field.bounds);
        assert!(s.in_pane(i, Role::Button, "Stop").enabled);
    }
    let before = nodes(&s.tree(), Role::Text).iter().filter(|n| n.name.contains("streaming")).map(|n| n.name.len()).collect::<Vec<_>>();
    s.wait("both streams advance across focus changes", |t| {
        let lengths = nodes(t, Role::Text).iter().filter(|n| n.name.contains("streaming")).map(|n| n.name.len()).collect::<Vec<_>>();
        lengths.len() == 2 && lengths[0] > before[0] && lengths[1] > before[1]
    });
    s.shot("streams");
    for i in [0, 1] {
        let stop = s.in_pane(i, Role::Button, "Stop");
        s.hit(stop.bounds);
    }
    s.wait("both interrupted", |t| !has(t, Role::Button, "Stop"));
    s.say(0, "mixed");
    s.say(1, "edit");
    s.wait_text("value = 42");
    s.wait_text("edited");
    for cell in ["Stage", "Result", "Build", "OK", "rust", "let value = 42;"] {
        assert_eq!(count(&s.tree(), Role::Text, cell), 1);
    }
    s.click(Role::ToggleButton, "Ran git --version");
    s.wait_text("git version");
    s.shot("operations");
    s.click(Role::ToggleButton, "Ran git --version");
    s.wait("command collapsed", |tree| !has(tree, Role::Text, "git version"));
    s.click(Role::ToggleButton, "Edited");
    s.wait("edit expanded", |tree| has(tree, Role::ToggleButton, "sample.txt"));
    s.click(Role::ToggleButton, "sample.txt");
    s.wait_text("+gamma");
    assert_eq!(count(&s.tree(), Role::Text, "Changes"), 0);
    assert_eq!(count(&s.tree(), Role::Button, "Copy diff"), 1);
    assert_eq!(count(&s.tree(), Role::Text, "sample.txt"), 1);
    for line in ["-beta", "+gamma"] {
        assert_eq!(count(&s.tree(), Role::Text, line), 1);
    }
    s.shot("diff");
    s.click(Role::ToggleButton, "Edited");
    s.say(1, "plan");
    s.answer("Run tests");
    for step in ["✓", "●", "○", "Read sample.txt", "Replace beta with gamma"] {
        assert_eq!(count(&s.tree(), Role::Text, step), 1);
    }
    s.say(1, "image");
    s.wait("image", |t| has(t, Role::Image, ""));
    let transcript = s.in_pane(1, Role::List, "");
    s.event(syntra_gfx::input::Event::A11yFocus(transcript.id));
    s.key(syntra_gfx::input::Key::End, syntra_gfx::input::Mods::CTRL);
    s.wait("square PNG", |t| nodes(t, Role::Image).iter().any(|n| n.bounds.w == n.bounds.h));
    let image = s.node(Role::Image, "").bounds;
    let (x, y) = center(image);
    let frame = s.pixels();
    assert_eq!(s.sample(&frame, x, y), [0, 0, 0, 255]);
    s.shot("rich");

    s.close();
}
