#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod stage;
use stage::*;
use syntra_gfx::a11y::Role;
use syntra_gfx::input::{Key, Mods};

use syntra_lab::seed::Seed;
use std::time::Instant;

#[test]
#[ignore = "generates a million words in a disposable database"]
fn indexed_million_and_four_active_chats() {
    let shop = Workshop::new();
    let data = shop.0.join("data");
    let start = Instant::now();
    Seed { words: 1_000_000, sessions: 24, large: 4 }.create(&data).unwrap();
    eprintln!("seed {:?}", start.elapsed());
    let start = Instant::now();
    let mut s = Stage::open(false, 1920, 1080, 1.);
    s.wait("four readable lists", |tree| {
        let lists = nodes(tree, Role::List);
        lists.len() == 4 && lists.iter().all(|list| tree.nodes.iter().any(|block| block.parent == Some(list.id) && block.role == Role::ListItem && tree.nodes.iter().any(|n| n.parent == Some(block.id) && !n.name.is_empty())))
    });
    eprintln!("four readable lists {:?}", start.elapsed());
    s.shot("audit-million");
    s.ctrl('2');
    s.wait("second tab", |t| has(t, Role::List, "Chat 004"));
    s.ctrl('1');
    s.wait("return", |t| has(t, Role::List, "Chat 000"));
    for i in 0..4 {
        s.say(i, "slow 20");
    }
    s.wait("four providers running", |tree| count(tree, Role::Button, "Stop") == 4 && nodes(tree, Role::Text).iter().filter(|n| n.name.contains("streaming")).count() == 4);
    s.shot("audit-four-streams");
    let list = s.in_pane(0, Role::List, "Chat 000");
    s.wheel(list.bounds, 500.);
    s.wait_text("Jump to latest");
    s.shot("audit-reading-while-streaming");
    for i in 0..4 {
        let stop = s.in_pane(i, Role::Button, "Stop");
        s.hit(stop.bounds);
    }
    s.wait("all stopped", |tree| !has(tree, Role::Button, "Stop"));
    s.key(Key::End, Mods::CTRL);
    s.close();
}
