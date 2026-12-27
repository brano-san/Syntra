#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod stage;

use stage::*;
use std::fs;
use syntra_core::history::Record;
use syntra_core::session::SessionState;
use syntra_gfx::a11y::Role;
use syntra_gfx::input::{Key, Mods};

#[test]
fn export_reads_past_the_loaded_window_and_preserves_existing_files() {
    let shop = Workshop::new();
    let mut s = shop.start(false, 1160, 720, 1.);
    s.say(0, "text First response");
    s.answer("First response");
    s.close();
    let db = syntra_store::Store::open(shop.0.join("data/syntra.db")).unwrap();
    let id = db.snapshot().unwrap().wait().unwrap().sessions[0].meta.id;
    let mut state = SessionState::new(id, db.load(id).unwrap().wait().unwrap().resume());
    for i in 0..300 {
        let suffix = if i < 160 { "ю".repeat(16500) } else { String::new() };
        state.import_record(i, Record::User { key: format!("seed-{i}").into(), text: format!("Message {i} {suffix}").into(), attachments: vec![] });
        if i % 16 == 15 {
            db.commit(vec![state.take_batch().unwrap()], |_, _| {}).unwrap().wait().unwrap();
        }
    }
    state.import_record(305, Record::Notice("excluded notice".into()));
    state.finish_import();
    db.commit(vec![state.take_batch().unwrap()], |_, _| {}).unwrap().wait().unwrap();
    drop(db);
    let mut s = Stage::open(false, 1160, 720, 1.);
    s.wait("editor", |t| has(t, Role::Edit, ""));
    s.text("/export file");
    s.key(Key::Enter, Mods::NONE);
    s.wait_text("Choose file");
    s.shot("export-chat");
    s.click(Role::MenuItem, "Choose file…");
    s.pick(vec![]);
    let path = shop.0.join("messages и ответы.md");
    fs::write(&path, "unchanged").unwrap();
    let pick = |s: &mut Stage| {
        s.key(Key::Char('k'), Mods { shift: true, ..Mods::CTRL });
        s.click(Role::MenuItem, "Save chat as Markdown…");
        s.click(Role::MenuItem, "Choose file…");
        s.pick(vec![path.clone()]);
    };
    pick(&mut s);
    s.wait_text("File exists");
    assert_eq!(fs::read_to_string(&path).unwrap(), "unchanged");
    fs::remove_file(&path).unwrap();
    pick(&mut s);
    s.wait_text("Messages saved");
    let text = fs::read_to_string(&path).unwrap();
    assert!(text.contains("First response"));
    assert_eq!(text.matches("## You\n\nMessage ").count(), 300);
    assert!(text.contains("Message 299 "));
    assert!(!text.contains("excluded notice"));
    assert!(text.len() > syntra_store::PAGE_LIMIT);
    assert!(!fs::read_dir(&shop.0).unwrap().any(|e| e.unwrap().file_name().to_string_lossy().ends_with(".partial")));
    s.close();
}
