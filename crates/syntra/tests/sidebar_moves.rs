#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod stage;
use stage::*;
use syntra_gfx::{
    a11y::Role,
    input::{Event, Key, Mods, MouseButton},
};
use std::time::Duration;

fn menu(s: &mut Stage, name: &str, action: &str) {
    let point = center(s.node(Role::TreeItem, name).bounds);
    s.press(point, MouseButton::Right);
    s.release(point, MouseButton::Right);
    s.click(Role::MenuItem, action);
}

fn order(s: &mut Stage, wanted: &[&str]) {
    s.wait("exact group and chat order", |tree| nodes(tree, Role::TreeItem).iter().map(|n| n.name.as_str()).eq(wanted.iter().copied()));
    std::thread::sleep(Duration::from_millis(170));
    s.settle();
}

fn movie(s: &mut Stage, from: (f32, f32), to: (f32, f32), frame: &mut usize) {
    s.press(from, MouseButton::Left);
    let folder = std::env::var_os("SYNTRA_DRAG_FRAMES").map(std::path::PathBuf::from);
    let count = if folder.is_some() { 30 } else { 1 };
    for i in 1..=count + 9 {
        if i <= count {
            let t = i as f32 / count as f32;
            s.event(Event::MouseMove { x: from.0 + (to.0 - from.0) * t, y: from.1 + (to.1 - from.1) * t, mods: Mods::NONE });
        } else if i == count + 1 {
            s.event(Event::MouseUp { x: to.0, y: to.1, button: MouseButton::Left, mods: Mods::NONE });
        }
        s.step(Duration::from_millis(12));
        if let Some(folder) = &folder {
            std::fs::write(folder.join(format!("frame-{frame:03}.rgba")), s.pixels()).unwrap();
            *frame += 1;
        }
    }
}

#[test]
fn chat_and_project_order_survive_real_shell_restart_and_followup() {
    let shop = Workshop::new();
    let mut s = shop.start(false, 1280, 800, 1.);
    s.say(0, "text one");
    s.answer("one");
    s.ctrl('t');
    shop.add(&mut s, "zapret-hub");
    s.say(0, "text two");
    s.answer("two");
    s.ctrl('t');
    s.click(Role::Button, "zapret-hub");
    s.click(Role::MenuItem, "Chat without a project");
    s.wait("isolated workspace", |t| has(t, Role::Button, "Chat without a project"));
    s.say(0, "text three");
    s.answer("three");
    let initial = ["Orchard", "text one", "zapret-hub", "text two", "No project", "text three"];
    order(&mut s, &initial);
    s.shot("no-project");
    let mut s = s.restart(false, 1.);
    order(&mut s, &initial);
    menu(&mut s, "text three", "Move to project");
    std::thread::sleep(Duration::from_millis(160));
    s.settle();
    s.shot("move-to-project");
    s.key(Key::Down, Mods::NONE);
    s.key(Key::Enter, Mods::NONE);
    let assigned = ["Orchard", "text one", "text three", "zapret-hub", "text two"];
    order(&mut s, &assigned);
    let from = center(s.node(Role::TreeItem, "text one").bounds);
    s.press(from, MouseButton::Left);
    s.move_to((from.0 + 25., from.1));
    let target = center(s.node(Role::TreeItem, "No project").bounds);
    s.move_to(target);
    std::thread::sleep(Duration::from_millis(160));
    s.settle();
    s.shot("temporary-target");
    s.key(Key::Escape, Mods::NONE);
    s.release(target, MouseButton::Left);
    order(&mut s, &assigned);
    let mut frame = 0;
    movie(&mut s, from, target, &mut frame);
    order(&mut s, &["Orchard", "text three", "zapret-hub", "text two", "No project", "text one"]);
    let from = center(s.node(Role::TreeItem, "text one").bounds);
    let r = s.node(Role::TreeItem, "text two").bounds;
    movie(&mut s, from, (r.x + r.w * 0.55, r.y + 4.), &mut frame);
    order(&mut s, &["Orchard", "text three", "zapret-hub", "text one", "text two"]);
    let from = center(s.node(Role::TreeItem, "zapret-hub").bounds);
    let r = s.node(Role::TreeItem, "Orchard").bounds;
    movie(&mut s, from, (r.x + r.w * 0.5, r.y + 4.), &mut frame);
    let reordered = ["zapret-hub", "text one", "text two", "Orchard", "text three"];
    order(&mut s, &reordered);
    s.close();
    let read = || {
        let db = syntra_store::Store::open(shop.0.join("data/syntra.db")).unwrap();
        let data = db.snapshot().unwrap().wait().unwrap();
        let mut ids = Vec::new();
        for p in &data.projects {
            ids.push(p.id.0);
            for chat in data.sessions.iter().filter(|c| c.meta.project == p.id) {
                ids.push(chat.meta.id.0);
                if chat.meta.title == "text one" {
                    assert!(chat.meta.root.path.ends_with("Orchard"));
                }
            }
        }
        assert_eq!(ids.len(), 5);
        ids
    };
    let ids = read();
    let mut s = Stage::open(false, 1280, 800, 1.);
    order(&mut s, &reordered);
    s.click(Role::TreeItem, "text one");
    s.answer("one");
    s.say(0, "text followup");
    s.answer("followup");
    order(&mut s, &reordered);
    s.close();
    assert_eq!(read(), ids);
    let mut s = Stage::open(false, 1280, 800, 1.);
    order(&mut s, &reordered);
    menu(&mut s, "text one", "Move to project");
    s.click(Role::MenuItem, "No project");
    order(&mut s, &["zapret-hub", "text two", "Orchard", "text three", "No project", "text one"]);
    menu(&mut s, "text one", "Archive chat");
    order(&mut s, &["zapret-hub", "text two", "Orchard", "text three"]);
    s.click(Role::Button, "Archive");
    order(&mut s, &["No project", "text one"]);
    menu(&mut s, "text one", "Restore from archive");
    s.click(Role::Button, "Archive");
    menu(&mut s, "text one", "Rename");
    s.text("Проанализируй что занимает память на диске C и проверь свободное место после обновления");
    s.key(Key::Enter, Mods::NONE);
    menu(&mut s, "Проанализируй", "Delete");
    s.event(Event::Focus(false));
    s.event(Event::Visible(false));
    s.event(Event::Visible(true));
    s.event(Event::Focus(true));
    s.settle();
    s.shot("delete-chat");
    s.click(Role::Button, "Delete chat");
    order(&mut s, &["zapret-hub", "text two", "Orchard", "text three"]);
    s.close();
}
