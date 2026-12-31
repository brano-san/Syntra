#![allow(clippy::unwrap_used)]
use super::*;
use serde_json::json;
use syntra_providers::history::Turn;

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

const SESSION: &str = "12345678-1000-4000-8000-000000000001";
const STOP: i64 = 1_767_261_600_000;
const BEFORE: &str = "2026-01-01T09:59:59Z";
const AFTER: &str = "2026-01-01T10:00:01Z";

#[derive(Default)]
struct Files {
    files: std::sync::Mutex<std::collections::BTreeMap<String, String>>,
    late: std::sync::Mutex<std::collections::VecDeque<String>>,
}

impl WorkPort for Files {
    fn request(&self, _: &Target, request: Request, _: &Cancellation) -> Result<Reply> {
        use syntra_host::proto::{DirEntry, Payload};
        let mut files = self.files.lock().unwrap();
        match request {
            Request::Stat { path, .. } => {
                let folder = format!("{path}/");
                if !files.contains_key(&path) && !files.keys().any(|name| name.starts_with(&folder)) {
                    return Err(Error::Host(syntra_host::proto::HostError { kind: HostErrorKind::NotFound, message: String::new() }));
                }
                let size = files.get(&path).map_or(0, |text| text.len() as u64);
                Ok(Reply::Stat(FileStat { directory: !files.contains_key(&path), path, size, modified_ms: 0 }))
            }
            Request::List { path, .. } => {
                let folder = format!("{path}/");
                let mut entries: Vec<_> = files.keys().filter_map(|name| name.strip_prefix(&folder)).map(|rest| rest.split_once('/').map_or((rest, false), |(name, _)| (name, true))).collect();
                entries.dedup();
                Ok(Reply::Entries { entries: entries.into_iter().map(|(name, directory)| DirEntry { name: name.into(), directory, size: 0 }).collect(), truncated: false })
            }
            Request::Read { path, offset, .. } => {
                let text = files.get_mut(&path).unwrap();
                let reply = Reply::Bytes { bytes: Payload(text.as_bytes()[offset as usize..].to_vec()), total: text.len() as u64 };
                if let Some(line) = self.late.lock().unwrap().pop_front() {
                    text.push_str(&line);
                }
                Ok(reply)
            }
            _ => Err(Error::Unsupported),
        }
    }
    fn upload(&self, _: &TargetPath, _: &str, _: Vec<u8>, _: &Cancellation) -> Result<TargetPath> {
        Err(Error::Unsupported)
    }
    fn read(&self, _: Effect, _: &Cancellation) -> Result<Update> {
        Err(Error::Unsupported)
    }
    fn page(&self, _: SessionId, _: &Scope, _: std::ops::Range<u32>, _: &Cancellation) -> Result<Vec<Arc<syntra_core::transcript::Block>>> {
        Err(Error::Unsupported)
    }
    fn copy_text(&self) -> ports::CopyText {
        |_, _, _, _, _, _, _| {}
    }
    fn resource(&self, _: TargetPath, _: syntra_ui::effect::OpenAction, _: Option<u32>, _: Option<syntra_ui::effect::DecodedImage>, _: &Cancellation) -> Result<()> {
        Err(Error::Unsupported)
    }
    fn open_url(&self, _: &str, _: &Cancellation) -> Result<()> {
        Err(Error::Unsupported)
    }
}

struct Fixture {
    roots: Roots,
    port: Files,
    provider: ProviderKind,
}

impl Fixture {
    fn new(provider: ProviderKind, late: &[String]) -> Self {
        let home = TargetPath { target: Target::wsl("isolated", "Example", "dev"), path: "/home/dev".into() };
        let port = Files::default();
        let folder = if provider == ProviderKind::Claude { ".claude" } else { ".codex" };
        port.files.lock().unwrap().insert(format!("/home/dev/{folder}/settings"), String::new());
        let roots = Roots::new(home, provider, &port, &Cancellation::default()).unwrap();
        let fixture = Self { roots, port, provider };
        let start = match provider {
            ProviderKind::Claude => String::new(),
            _ => format!("{}\n", json!({"type":"session_meta","timestamp":BEFORE,"payload":{"id":SESSION,"cwd":"/work"}})),
        };
        fixture.write(fixture.path(0), start + &fixture.prompt(BEFORE));
        fixture.port.late.lock().unwrap().extend(late.iter().cloned());
        fixture
    }
    fn path(&self, copy: usize) -> String {
        match (self.provider, copy) {
            (ProviderKind::Claude, _) => format!("/home/dev/.claude/projects/-work{copy}/{SESSION}.jsonl"),
            (_, 2) => format!("/home/dev/.codex/archived_sessions/rollout-2026-01-01T09-00-00-{SESSION}.jsonl"),
            _ => format!("/home/dev/.codex/sessions/2026/01/0{}/rollout-2026-01-01T09-00-00-{SESSION}.jsonl", copy + 1),
        }
    }
    fn write(&self, path: String, text: String) {
        self.port.files.lock().unwrap().insert(path, text);
    }
    fn append(&self, line: &str) {
        self.port.files.lock().unwrap().get_mut(&self.path(0)).unwrap().push_str(line);
    }
    fn prompt(&self, at: &str) -> String {
        match self.provider {
            ProviderKind::Claude => format!("{}\n", json!({"type":"user","timestamp":at,"sessionId":SESSION,"cwd":"/work","message":{"role":"user","content":"Do it"}})),
            _ => format!("{}\n", json!({"type":"event_msg","timestamp":at,"payload":{"type":"user_message","message":"Do it"}})),
        }
    }
    fn answer(&self, at: &str) -> String {
        match self.provider {
            ProviderKind::Claude => format!("{}\n", json!({"type":"assistant","timestamp":at,"sessionId":SESSION,"message":{"role":"assistant","content":[{"type":"text","text":"Limit reached"}]}})),
            _ => format!("{}\n", json!({"type":"event_msg","timestamp":at,"payload":{"type":"task_complete"}})),
        }
    }
    fn mark(&self) -> Result<syntra_core::quota::SessionMark> {
        self.roots.mark(&self.port, &Cancellation::default(), &SESSION.into(), Instant::now(), STOP)
    }
    fn look(&self, mark: Option<&syntra_core::quota::SessionMark>) -> Look {
        self.roots.look(&self.port, &Cancellation::default(), &SESSION.into(), mark, STOP, &"wait".into()).unwrap()
    }
    fn size(&self) -> u64 {
        self.port.files.lock().unwrap()[&self.path(0)].len() as u64
    }
}

#[test]
fn a_session_is_marked_after_the_late_records_of_the_stopped_turn() {
    for provider in ProviderKind::ALL {
        let sample = Fixture::new(provider, &[]);
        let late = [sample.answer(BEFORE), sample.answer(AFTER)];
        let f = Fixture::new(provider, &late);
        let before = f.size();
        let mark = f.mark().unwrap();
        assert_eq!(mark.size, before + late.iter().map(String::len).sum::<usize>() as u64);
        f.append(&f.answer(AFTER));
        let look = f.look(Some(&mark));
        assert!(look.checked && !look.torn);
        assert_eq!((look.prompts, look.steps, look.turn), (0, 0, None));
        f.append(&f.prompt(BEFORE));
        let look = f.look(Some(&mark));
        assert_eq!((look.checked, look.prompts, look.turn), (true, 1, Some(Turn::Open)));
        assert!(matches!(look.records.as_slice(), [(_, Record::User { key, .. })] if key.as_str().ends_with("/wait")));
        let restless: Vec<_> = (0..64).map(|_| sample.answer(AFTER)).collect();
        assert!(Fixture::new(provider, &restless).mark().is_err());
    }
}

#[test]
fn a_prompt_while_marking_prevents_a_mark_and_is_found_by_its_time() {
    for provider in ProviderKind::ALL {
        let sample = Fixture::new(provider, &[]);
        for at in [BEFORE, AFTER] {
            let f = Fixture::new(provider, &[sample.prompt(at), sample.answer(at)]);
            assert!(f.mark().is_err());
            let look = f.look(None);
            assert_eq!((look.checked, look.prompts), (false, u32::from(at == AFTER)));
        }
    }
}

#[test]
fn a_changed_or_doubled_history_is_searched_by_time() {
    for provider in ProviderKind::ALL {
        let f = Fixture::new(provider, &[]);
        let mark = f.mark().unwrap();
        assert!(f.look(Some(&mark)).checked);
        for copy in [1, 2] {
            f.write(f.path(copy), f.prompt(BEFORE));
            let look = f.look(Some(&mark));
            assert_eq!((look.checked, look.prompts), (false, 0));
            assert!(f.mark().is_err());
            f.write(f.path(copy), f.prompt(AFTER));
            let look = f.look(Some(&mark));
            assert_eq!((look.checked, look.prompts, look.records.len()), (false, 1, 1));
            f.port.files.lock().unwrap().remove(&f.path(copy));
        }
        f.write(f.path(0), f.prompt(BEFORE).replace("Do it", "Do at") + "\n" + &f.answer(AFTER) + &f.prompt(AFTER));
        let look = f.look(Some(&mark));
        assert_eq!((look.checked, look.prompts, look.records.len()), (false, 1, 1));
    }
}

#[test]
fn a_file_that_changes_while_it_is_read_is_not_settled() {
    for provider in ProviderKind::ALL {
        let f = Fixture::new(provider, &[]);
        let mark = f.mark().unwrap();
        let before = f.look(Some(&mark)).stamp;
        f.port.late.lock().unwrap().push_back(f.answer(AFTER));
        assert!(f.look(Some(&mark)).torn);
        let look = f.look(Some(&mark));
        assert!(!look.torn && look.stamp != before);
        f.append("{\"type\":");
        assert!(f.look(Some(&mark)).torn);
    }
}

#[test]
fn more_than_can_be_read_after_the_stop_counts_as_continued() {
    for provider in ProviderKind::ALL {
        for (at, continued) in [(BEFORE, false), (AFTER, true)] {
            let f = Fixture::new(provider, &[]);
            let mark = f.mark().unwrap();
            while f.size() < 100 << 10 {
                f.append(&f.answer(at));
            }
            let look = f.look(None);
            assert_eq!((look.prompts > 0, look.records.len()), (continued, 0));
            assert!(f.look(Some(&mark)).prompts > 0);
        }
    }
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
