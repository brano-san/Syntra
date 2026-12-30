#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod stage;

use serde_json::json;
use stage::*;
use std::fs;
use syntra_core::event::{Scope, WorkerStatus};
use syntra_core::records::SessionEdit;
use syntra_core::transcript::Body;
use syntra_gfx::a11y::Role;
use syntra_gfx::input::{Key, Mods, MouseButton};

const ROOT: &str = "12345678-1000-4000-8000-000000000001";
const OTHER: &str = "12345678-1000-4000-8000-000000000002";
const FORK: &str = "12345678-1000-4000-8000-000000000003";
const CHILD: &str = "12345678-1000-4000-8000-000000000004";

fn browse(s: &mut Stage) {
    let point = center(s.node(Role::TreeItem, "Orchard").bounds);
    s.press(point, MouseButton::Right);
    s.release(point, MouseButton::Right);
    s.click(Role::MenuItem, "Import conversations");
    s.import_provider("Codex");
    s.wait_text("3 available");
}

#[test]
fn grouped_codex_import_is_read_only_recoverable_and_idempotent_after_restart() {
    let shop = Workshop::new();
    let home = shop.0.join("profile");
    let dir = home.join("sessions/2026/01/01");
    let archived = home.join("archived_sessions");
    fs::create_dir_all(&dir).unwrap();
    fs::create_dir_all(&archived).unwrap();
    let name = |id: &str, hour| format!("rollout-2026-01-01T{hour:02}-00-00-{id}.jsonl");
    let text = |id: &str, prompt: &str, answer: &str, hour| {
        let time = format!("2026-01-01T{hour:02}:00:00.123Z");
        let source = if id == CHILD { json!({"subagent":{"thread_spawn":{"parent_thread_id":ROOT,"agent_nickname":"Scout"}}}) } else { json!("cli") };
        [
            json!({"timestamp":time,"type":"session_meta","payload":{"id":id,"cwd":"/sandbox/project","source":source,"thread_name":"none","forked_from_id":if id==FORK {Some(ROOT)} else {None}}}),
            json!({"timestamp":time,"type":"event_msg","payload":{"type":"user_message","message":prompt}}),
            json!({"timestamp":time,"type":"response_item","payload":{"type":"message","role":"user","content":[{"type":"input_text","text":prompt}]}}),
            json!({"timestamp":time,"type":"response_item","payload":{"type":"message","role":"assistant","content":[{"type":"output_text","text":answer}]}}),
            json!({"timestamp":time,"type":"event_msg","payload":{"type":"task_complete"}}),
        ]
        .map(|v| v.to_string())
        .join("\n")
    };
    let first = format!(
        "{}\n{}",
        text(ROOT, "Review password handling for <task-list>", "Initial answer", 10),
        json!({"timestamp":"2026-01-01T12:00:00.000Z","type":"response_item","payload":{"type":"message","role":"assistant","content":[{"type":"output_text","text":"Later answer"}]}})
    );
    fs::write(dir.join(name(ROOT, 10)), &first).unwrap();
    fs::write(archived.join(name(ROOT, 10)), &first).unwrap();
    fs::write(dir.join(name(ROOT, 11)), text(ROOT, "Check password=secretfixture again", "Final answer", 11)).unwrap();
    fs::write(dir.join(name(OTHER, 10)), text(OTHER, "Other chat", "Other answer", 10)).unwrap();
    fs::write(dir.join(name(FORK, 10)), text(FORK, "Separate branch", "Fork answer", 10)).unwrap();
    fs::write(dir.join(name(CHILD, 10)), text(CHILD, "Private worker prompt", "Agent answer", 10)).unwrap();
    // SAFETY: This test owns its disposable CLI profile and configures it before any shell starts.
    unsafe {
        std::env::set_var("CODEX_HOME", &home);
    }
    let mut s = shop.start(false, 1600, 1200, 1.);
    browse(&mut s);
    s.wait_text("1 agent");
    s.wait_text("Fork");
    assert!(!has(&s.tree(), Role::ListItem, "Private worker prompt"));
    s.click(Role::Button, "Select all matching");
    s.shot("history-lineage");
    s.click(Role::Button, "Import selected");
    s.wait_text("3 imported");
    s.key(Key::Escape, Mods::NONE);
    s = s.restart(false, 1.);
    s.wait_text("Review password handling");
    s.click(Role::TreeItem, "Review password handling");
    s.wait_text("Final answer");
    assert!(!has(&s.tree(), Role::Text, "Private worker prompt"));
    s.close();
    let path = shop.0.join("data/syntra.db");
    let db = syntra_store::Store::open(&path).unwrap();
    let snapshot = db.snapshot().unwrap().wait().unwrap();
    let root = snapshot.sessions.iter().find(|c| c.meta.history.source.as_ref().is_some_and(|s| s.session.as_str() == ROOT)).unwrap();
    let worker = root.workers.all().first().unwrap();
    assert_eq!(worker.title, "Scout");
    assert_eq!(worker.status, WorkerStatus::Completed);
    let child = db.blocks(root.meta.id, Scope::Worker(worker.id.clone()), 0..2).unwrap().wait().unwrap();
    assert_eq!(child.blocks.len(), 2);
    assert!(matches!(&child.blocks[1].body, Body::Assistant{text,..} if text=="Agent answer"));
    let data = db.blocks(root.meta.id, Scope::Foreground, 0..root.blocks).unwrap().wait().unwrap();
    let messages = data
        .blocks
        .iter()
        .filter_map(|b| match &b.body {
            Body::Assistant { text, .. } => Some(text.as_str()),
            Body::User { text, .. } => Some(text.as_ref()),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(messages, ["Review password handling for <task-list>", "Initial answer", "Check password=[Sensitive field omitted] again", "Final answer", "Later answer"]);
    db.edit_session(root.meta.id, SessionEdit::Title("Keep local changes".into())).unwrap().wait().unwrap();
    drop(db);
    let mut s = Stage::open(false, 1600, 1200, 1.);
    s.wait_text("Keep local changes");
    browse(&mut s);
    s.text("Review password");
    s.click(Role::Button, "Select all matching");
    s.click(Role::Button, "Import selected");
    s.wait_text("1 already present");
    s.click(Role::ListItem, "Review password");
    s.click(Role::Button, "Recover a separate copy");
    s.click(Role::Button, "Import selected");
    s.wait_text("1 imported");
    s.key(Key::Escape, Mods::NONE);
    s.close();
    let db = syntra_store::Store::open(path).unwrap();
    let snapshot = db.snapshot().unwrap().wait().unwrap();
    assert_eq!(snapshot.sessions.iter().filter(|s| s.meta.history.source.is_some()).count(), 4);
    assert!(snapshot.sessions.iter().any(|s| s.meta.title == "Keep local changes"));
    assert!(snapshot.sessions.iter().any(|s| s.meta.title.starts_with("Recovered copy")));
    assert_eq!(fs::read_to_string(dir.join(name(ROOT, 10))).unwrap(), first);
}
