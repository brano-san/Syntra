#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod stage;

use stage::*;
use std::fs;
use syntra_gfx::a11y::Role;
use syntra_gfx::input::{Event, Key, Mods};

#[test]
fn focus_shows_only_new_chats_and_opens_the_ready_import_list() {
    let shop = Workshop::new();
    let profile = shop.0.join("profile");
    let folder = profile.join("projects/-orchard");
    fs::create_dir_all(&folder).unwrap();
    // SAFETY: This test binary owns the disposable profile and sets its environment before starting the shell.
    unsafe {
        std::env::set_var("CLAUDE_CONFIG_DIR", &profile);
        std::env::set_var("CODEX_HOME", shop.0.join("codex"));
    }
    let mut s = shop.start(false, 1366, 960, 1.);
    s.event(Event::ReducedMotion(true));
    s.click(Role::Button, "Settings");
    s.click(Role::Edit, "Search settings");
    s.text("new CLI chats");
    s.click(Role::MenuItem, "Check for new CLI chats");
    s.shot("discovery-settings");
    s.key(Key::Escape, Mods::NONE);
    if s.find(Role::Dialog, "Settings").is_some() {
        s.key(Key::Escape, Mods::NONE);
    }
    let id = "12345678-1000-4000-8000-000000000001";
    let path = folder.join(format!("{id}.jsonl"));
    let cwd = shop.0.join("Orchard");
    let data = serde_json::json!({"sessionId":id,"cwd":cwd,"type":"user","uuid":"first","message":{"content":"Terminal chat"}}).to_string();
    s.event(Event::Focus(false));
    fs::write(&path, &data).unwrap();
    s.event(Event::Focus(true));
    s.wait("one new conversation", |t| has(t, Role::Button, "1 new CLI chat"));
    assert!(!has(&s.tree(), Role::TreeItem, "Terminal chat"));
    s.shot("discovery-count");
    s.click(Role::Button, "1 new CLI chat");
    s.node(Role::ToggleButton, "Terminal chat");
    s.shot("discovery-list");
    s.click(Role::ToggleButton, "Terminal chat");
    s.click(Role::Button, "Import selected (1)");
    s.wait_text("1 imported");
    s.key(Key::Escape, Mods::NONE);
    assert!(!has(&s.tree(), Role::Button, "new CLI chat"));
    s.event(Event::Focus(false));
    let next = "12345678-1000-4000-8000-000000000002";
    fs::write(folder.join(format!("{next}.jsonl")), data.replace(id, next).replace("Terminal chat", "Another conversation")).unwrap();
    s.event(Event::Focus(true));
    s.wait("previous copy excluded", |t| has(t, Role::Button, "1 new CLI chat"));
    s.click(Role::Button, "1 new CLI chat");
    s.node(Role::ToggleButton, "Another conversation");
    assert!(!has(&s.tree(), Role::ToggleButton, "Terminal chat"));
    let stress = std::env::var_os("SYNTRA_HISTORY_STRESS").is_some();
    if stress {
        let payload = "fixture ".repeat(19200);
        let answer = serde_json::json!({"type":"assistant","uuid":"second","parentUuid":"first","message":{"content":payload}}).to_string();
        for i in 1..=2000 {
            let other = format!("12345678-1000-4000-8001-{i:012}");
            let first = data.replace(id, &other).replace("Orchard", "Unrelated").replace("Terminal chat", &payload);
            fs::write(folder.join(format!("{other}.jsonl")), format!("{first}\n{answer}\n")).unwrap();
        }
    }
    s = s.restart(true, 1.25);
    s.wait("restored project", |t| has(t, Role::TreeItem, "Orchard"));
    s.event(Event::Focus(false));
    let start = std::time::Instant::now();
    s.event(Event::Focus(true));
    s.settle();
    let frame = start.elapsed();
    if stress {
        for _ in 0..3 {
            s.event(Event::Focus(false));
            s.event(Event::Focus(true));
        }
        while !has(&s.tree(), Role::Button, "1 новый чат в CLI") && start.elapsed().as_secs() < 180 {
            s.step(std::time::Duration::from_millis(50));
        }
    }
    s.wait("saved preference", |t| has(t, Role::Button, "1 новый чат в CLI"));
    eprintln!("Focus and first frame {frame:?}, discovery {:?}", start.elapsed());
    s.shot("discovery-count-ru");
    s.click(Role::Button, "1 новый чат в CLI");
    s.resize(820, 730, 1.25);
    s.wait_text("Another conversation");
    s.shot("discovery-list-ru");
    if stress {
        s.key(Key::Escape, Mods::NONE);
        s.event(Event::Focus(false));
        let latest = "12345678-1000-4000-8000-000000000003";
        fs::write(folder.join(format!("{latest}.jsonl")), data.replace(id, latest)).unwrap();
        let start = std::time::Instant::now();
        s.event(Event::Focus(true));
        s.wait("one additional conversation", |t| has(t, Role::Button, "2 новых чата в CLI"));
        eprintln!("Cached discovery with one addition {:?}", start.elapsed());
    }
    s.close();
    assert_eq!(fs::read_to_string(path).unwrap(), data);
}
