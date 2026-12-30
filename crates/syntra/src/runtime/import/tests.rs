#![allow(clippy::unwrap_used)]
use super::*;
use serde_json::json;

#[test]
fn eight_hundred_entries_group_by_native_lineage_only() {
    let target = Target::wsl("isolated", "Example", "dev");
    let mut listing = Listing::default();
    for i in 0..800 {
        let id = format!("12345678-1000-4000-8000-{i:012}");
        let parent = format!("12345678-1000-4000-8000-{:012}", i / 4 * 4);
        let source = if i % 4 == 0 { json!("cli") } else { json!({"subagent":{"thread_spawn":{"parent_thread_id":parent}}}) };
        let name = format!("/home/dev/.codex/sessions/2026/01/01/rollout-2026-01-01T10-00-00-{id}.jsonl");
        let mut parser = Format::Codex.preview(TargetPath { target: target.clone(), path: name.into() }, 7, 512);
        parser.line(json!({"type":"session_meta","payload":{"id":id,"cwd":"/work","source":source}}).to_string().as_bytes()).unwrap();
        parser.line(br#"{"type":"event_msg","payload":{"type":"user_message","message":"Same title"}}"#).unwrap();
        listing.rows.push(Arc::new(parser.finish_preview(true).unwrap()));
    }
    lineage::group(&mut listing);
    assert_eq!(listing.rows.len(), 200);
    for row in listing.rows {
        assert_eq!(row.lineage.agents.len(), 3);
        assert!(row.lineage.agents.iter().all(|c| c.lineage.parent.as_ref() == Some(&row.source.session)));
    }
}

#[test]
fn windows_paths_do_not_fold_linux_profiles() {
    let path = r"C:\Actual\Sessions";
    assert_eq!(path_eq(&Target::Local, path, "c:/actual/sessions"), cfg!(windows));
    assert!(!path_eq(&Target::wsl("other", "Example", "dev"), "/work/Repo", "/work/repo"));
}

#[test]
fn import_last_activity_tracks_segments_and_children_without_changing_creation() {
    let mut listing = Listing::default();
    let root = "12345678-1000-4000-8000-000000000001";
    let child = "12345678-1000-4000-8000-000000000002";
    for (id, hour) in [(root, 10), (root, 13), (child, 14)] {
        let file = TargetPath { target: Target::Local, path: format!("sessions/2026/01/01/rollout-2026-01-01T{hour:02}-00-00-{id}.jsonl").into() };
        let mut parser = Format::Codex.preview(file, 1, 100);
        parser.line(json!({"timestamp":format!("2026-01-01T{hour:02}:00:00.123Z"),"type":"session_meta","payload":{"id":id,"source":{"subagent":{"parent_thread_id":if id==child{Some(root)}else{None}}}}}).to_string().as_bytes()).unwrap();
        parser.line(br#"{"type":"event_msg","payload":{"type":"user_message","message":"Title"}}"#).unwrap();
        listing.rows.push(Arc::new(parser.finish_preview(true).unwrap()));
    }
    let mut only_segments = listing.clone();
    only_segments.rows.pop();
    lineage::group(&mut only_segments);
    assert_eq!(only_segments.rows[0].last_activity_ms, 1767272400123);
    lineage::group(&mut listing);
    assert_eq!(listing.rows.len(), 1);
    assert_eq!(listing.rows[0].at_ms, 1767261600123);
    assert_eq!(listing.rows[0].last_activity_ms, 1767276000123);
}
