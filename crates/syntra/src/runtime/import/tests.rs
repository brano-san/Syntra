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
    let home = TargetPath { target: Target::Local, path: r"C:\Users\Mock".into() };
    let default = r"C:\Users\Mock/.codex";
    let configured = r"c:\users\mock\.codex";
    let canonical = r"C:\Users\Mock\.codex";
    assert_eq!(profile_id(&home, default) == profile_id(&home, configured), cfg!(windows));
    assert_ne!(profile_id(&home, default), profile_id(&home, r"C:\Users\Other\.codex"));
    if cfg!(windows) {
        let aliases = legacy_profiles(&home, configured, canonical, default);
        for path in [configured, default, canonical, "C:/Users/Mock/.codex"] {
            assert!(aliases.contains(&legacy_profile(&home, path)));
        }
        assert!(!aliases.contains(&legacy_profile(&home, "C:/Users/Other/.codex")));
    }
    let wsl = TargetPath { target: Target::wsl("other", "Example", "dev"), path: "/home/dev".into() };
    assert_ne!(profile_id(&wsl, "/work/Repo"), profile_id(&wsl, "/work/repo"));
}
