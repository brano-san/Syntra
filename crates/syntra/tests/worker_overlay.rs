#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod stage;
use stage::*;
use syntra_gfx::a11y::Role;
use syntra_gfx::input::{Key, Mods};

#[test]
fn workers_completed_and_running_in_the_same_pane() {
    let matrix = std::env::var_os("SYNTRA_SHOTS").is_some();
    for (russian, scale, split) in [(false, 1., true), (true, 1.25, false), (false, 1.5, false), (true, 1.75, true), (true, 2., true)] {
        let shop = Workshop::new();
        let width = if split { 1920. } else { 1100. };
        let mut s = shop.start(russian, (width * scale) as u32, (720. * scale) as u32, scale);
        if split {
            s.ctrl('\\');
        }
        let pane = usize::from(split);
        s.say(pane, "agents 3");
        let (active, finished, summary) = if russian { ("3 агента · 0 задач", "Завершено · 3", "Завершённые агенты · 3") } else { ("3 agents · 0 tasks", "Completed · 3", "Finished agents · 3") };
        s.wait("agents", |t| has(t, Role::Button, active));
        let input = s.in_pane(pane, Role::Edit, "").bounds;
        s.click(Role::Button, active);
        let menu = s.node(Role::Menu, "").bounds;
        assert!(menu.bottom() <= input.y - 8. * scale);
        if matrix {
            let since = std::time::Instant::now();
            s.wait("open animation", |_| since.elapsed() >= std::time::Duration::from_millis(210));
        }
        s.shot(&format!("running-{scale}"));
        s.wait("finished", |t| has(t, Role::MenuItem, summary));
        s.key(Key::Escape, Mods::NONE);
        s.click(Role::Button, finished);
        let tree = s.tree();
        assert_eq!(nodes(&tree, Role::MenuItem).len(), 4);
        assert!(s.node(Role::Menu, "").bounds.bottom() <= input.y - 8. * scale);
        s.shot(&format!("finished-{scale}"));
        s.hit(input);
        assert!(nodes(&s.tree(), Role::Menu).is_empty());
        s.close();
        if !matrix {
            break;
        }
    }
}
