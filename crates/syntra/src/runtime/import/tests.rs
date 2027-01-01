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

#[test]
fn qwen_prefers_scoped_paged_history_and_rejects_mixed_or_partial_replays() {
    let home = TargetPath { target: Target::wsl("isolated", "Example", "dev"), path: "/home/dev".into() };
    let port = Files::default();
    let cancel = Cancellation::default();
    let parent = "12345678-1000-4000-8000-000000000002";
    let user = "12345678-1000-4000-8000-000000000003";
    let assistant = "12345678-1000-4000-8000-000000000004";
    let next = "12345678-1000-4000-8000-000000000005";
    let entry = json!({"workspaceCwd":"/work","sessionId":SESSION,"createdAt":BEFORE,"updatedAt":AFTER,"displayName":"Managed title","parentSessionId":parent});
    let turns = |ordinal, id| json!({"v":1,"sessionId":SESSION,"startTime":BEFORE,"lastUpdated":AFTER,"snapshot":"snapshot","totalTurns":2,"start":ordinal,"turns":[{"ordinal":ordinal,"turnId":id,"timestamp":BEFORE}]});
    let event = |data: serde_json::Value| json!({"v":1,"type":"session_update","data":data});
    let message = |id, text, kind| event(json!({"sessionUpdate":kind,"_meta":{"qwenTranscript":{"sourceRecordIds":[id]}},"content":{"type":"text","text":text}}));
    let first = json!({"v":1,"sessionId":SESSION,"startTime":BEFORE,"lastUpdated":AFTER,"hasMore":true,"nextCursor":"cursor","events":[
        message(user,"Question","user_message_chunk"),
        event(json!({"sessionUpdate":"user_message_chunk","_meta":{"qwenTranscript":{"sourceRecordIds":[user]}},"content":{"type":"resource_link","name":"read me.md","uri":"file:///work/read%20me.md","mimeType":"text/markdown"}})),
        event(json!({"sessionUpdate":"tool_call","kind":"read","toolCallId":"call","title":"Read","timestamp":STOP}))
    ]});
    let end = json!({"v":1,"sessionId":SESSION,"startTime":BEFORE,"lastUpdated":AFTER,"hasMore":false,"events":[
        event(json!({"sessionUpdate":"tool_call_update","toolCallId":"call","status":"completed","content":[{"type":"content","content":{"type":"text","text":"ok"}}]})),
        message(assistant,"Answer","agent_message_chunk"),
        message(next,"Follow up","user_message_chunk"),
        event(json!({"sessionUpdate":"user_message_chunk","_meta":{"qwenTranscript":{"segmentId":format!("{next}:1")}},"content":{"type":"image","mimeType":"image/png","data":"eA=="}}))
    ]});
    let write = |name: &str, value: serde_json::Value| {
        port.files.lock().unwrap().insert(name.into(), value.to_string());
    };
    write(&format!("/home/dev/.qwen/projects/-work/chats/{SESSION}.jsonl"), json!({"type":"user","uuid":user,"sessionId":SESSION,"cwd":"/work","message":{"role":"user","parts":[{"text":"local"},{"inlineData":{"mimeType":"image/png","data":"eA=="}}]}}));
    write("workspaces", json!([{"workspace":"ws","cwd":"/work","generation":"generation/epoch"}]));
    write("/work/read me.md", json!("project file"));
    write("first", json!({"sessions":[],"nextCursor":"page2"}));
    write("second", json!({"sessions":[entry]}));
    write("archived", json!({"sessions":[]}));
    write("turns", turns(0, user));
    write("more", turns(1, next));
    write("replay", first.clone());
    write("end", end.clone());
    let launcher = Some("/opt/qwen".into());
    let listing = Roots::browse(home.clone(), ProviderKind::Qwen, launcher.clone(), &port, &cancel).unwrap();
    assert_eq!(listing.rows.len(), 1);
    let row = &listing.rows[0];
    assert_eq!(row.title, "Managed title");
    assert_eq!(row.lineage.parent.as_ref().unwrap().as_str(), parent);
    let project = TargetPath { target: home.target.clone(), path: "/work".into() };
    let roots = Roots::new(home, ProviderKind::Qwen, &port, &cancel).unwrap().with_launcher(launcher).for_project(Some(&project));
    let load = || roots.load(&port, &cancel, row);
    let (archive, stamp) = load().unwrap();
    assert_eq!(archive.records.len(), 6);
    assert_eq!(archive.records[0].0, STOP - 1000);
    let Record::User { key, text, attachments } = &archive.records[0].1 else { unreachable!() };
    assert!(key.as_str().ends_with(user) && text.as_ref() == "Question");
    assert_eq!(attachments.len(), 1);
    assert_eq!(attachments[0].source.target, project.target);
    assert_eq!(attachments[0].source.path.as_ref(), "/work/read me.md");
    assert_eq!(attachments[0].media_type, "text/markdown");
    let mut outside = first.clone();
    outside["events"][1]["data"]["content"]["uri"] = json!("file:///other/read%20me.md");
    write("/other/read me.md", json!("outside project"));
    write("replay", outside);
    let (filtered, _) = load().unwrap();
    assert!(matches!(&filtered.records[0].1,Record::User {attachments,text,..} if attachments.is_empty() && text.contains("Attachment unavailable")));
    write("replay", first.clone());
    assert!(matches!(&archive.records[1].1, Record::Tool { .. }));
    assert!(matches!(&archive.records[2].1,Record::Result {result,..} if result.output.as_deref()==Some("ok")));
    assert!(matches!(&archive.records[3].1,Record::Assistant {text,..} if text=="Answer"));
    assert!(matches!(&archive.records[5].1, Record::Image { .. }));
    assert_eq!(stamp.relative, format!("@qwen/ws/{SESSION}.jsonl"));
    for (field, value) in [("partial", json!(true)), ("lastUpdated", json!(BEFORE)), ("sessionId", json!(parent)), ("hasMore", json!(true))] {
        let mut bad = end.clone();
        bad[field] = value;
        write("end", bad);
        assert!(load().is_err());
    }
    for pointer in ["/events/0", "/events/0/data"] {
        let mut bad = end.clone();
        bad.pointer_mut(pointer).unwrap()["sessionId"] = json!(parent);
        write("end", bad);
        assert!(load().is_err());
    }
    let mut bad = end.clone();
    bad["workspaceCwd"] = json!("/other");
    write("end", bad);
    assert!(load().is_err());
    write("end", first);
    assert!(load().is_err());
    write("end", end);
    let mut stale = turns(1, next);
    stale["snapshot"] = json!("changed");
    write("more", stale);
    assert!(load().is_err());
    write("more", turns(1, next));
    write("end", json!("oversize"));
    let (fallback, stamp) = load().unwrap();
    assert!(stamp.relative.starts_with("projects/"));
    assert_eq!(fallback.preview.title, "Managed title");
    assert!(matches!(&fallback.records[1].1, Record::Image { .. }));
}

#[derive(Default)]
struct Files {
    zcode_reads: std::sync::atomic::AtomicUsize,
    files: std::sync::Mutex<std::collections::BTreeMap<String, String>>,
    late: std::sync::Mutex<std::collections::VecDeque<String>>,
    identities: std::sync::Mutex<std::collections::VecDeque<Option<u64>>>,
}

impl WorkPort for Files {
    fn request(&self, _: &Target, request: Request, _: &Cancellation) -> Result<Reply> {
        use syntra_host::proto::{DirEntry, Payload};
        let mut files = self.files.lock().unwrap();
        match request {
            Request::QwenHistory(request) => {
                use syntra_host::proto::{QwenHistory, QwenPage};
                let key = match request {
                    QwenHistory::Workspaces { launcher: Some(path) } if path == "/opt/qwen" => "workspaces",
                    QwenHistory::Page { scope, query } if scope.generation == "generation/epoch" && scope.workspace == "ws" && scope.cwd == "/work" => match query {
                        QwenPage::Sessions { cursor: None, archived: false } => "first",
                        QwenPage::Sessions { cursor: Some(token), archived: false } if token == "page2" => "second",
                        QwenPage::Sessions { cursor: None, archived: true } => "archived",
                        QwenPage::Turns { id, snapshot: None, start: 0 } if id == SESSION => "more",
                        QwenPage::Turns { id, snapshot: Some(token), start: 0 } if id == SESSION && token == "snapshot" => "turns",
                        QwenPage::Turns { id, snapshot: Some(token), start: 1 } if id == SESSION && token == "snapshot" => "more",
                        QwenPage::Transcript { id, cursor: None } if id == SESSION => "replay",
                        QwenPage::Transcript { id, cursor: Some(token) } if id == SESSION && token == "cursor" => "end",
                        _ => return Err(Error::InvalidData),
                    },
                    _ => return Err(Error::Unsupported),
                };
                if files[key] == r#""oversize""# {
                    return Err(Error::Host(syntra_host::proto::HostError { kind: HostErrorKind::TooLarge, message: String::new() }));
                }
                let bytes = files[key].as_bytes().to_vec();
                Ok(Reply::Bytes { total: bytes.len() as u64, bytes: Payload(bytes) })
            }
            Request::Resolve { launch } => {
                assert_eq!(launch.env, vec![("SYNTRA_AGY_PATH".into(), Some("/opt/agy".into()))]);
                Ok(Reply::Resolved { executable: "/opt/agy".into(), version: None })
            }
            Request::AntigravityIdentity { launch, executable } => {
                assert_eq!(executable, "/opt/agy");
                assert!(launch.args.is_empty());
                Ok(Reply::AntigravityIdentity(self.identities.lock().unwrap().pop_front().unwrap_or(Some(17))))
            }
            Request::AntigravityHistory { launcher, query } => {
                use syntra_host::proto::AntigravityHistory;
                assert_eq!(launcher.as_deref(), Some("/opt/agy"));
                let key = match query {
                    AntigravityHistory::List { cursor: None } => "first",
                    AntigravityHistory::List { cursor: Some(token) } if token == "opaque==" => "next",
                    AntigravityHistory::Load { id, cwd } if id == SESSION && cwd == "/work" => "replay",
                    _ => return Err(Error::InvalidData),
                };
                let bytes = files[key].as_bytes().to_vec();
                Ok(Reply::Bytes { total: bytes.len() as u64, bytes: Payload(bytes) })
            }
            Request::ZCodeHistory { launcher, query } => {
                use syntra_host::proto::ZCodeHistory;
                self.zcode_reads.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                assert_eq!(launcher.as_deref(), Some("/opt/zcode.cjs"));
                let key = match query {
                    ZCodeHistory::List { id } => {
                        assert!(id.is_none_or(|id| id == SESSION));
                        "listing"
                    }
                    ZCodeHistory::Messages { id, after: None, .. } if id == SESSION => "messages",
                    _ => return Err(Error::InvalidData),
                };
                let bytes = files[key].as_bytes().to_vec();
                Ok(Reply::Bytes { total: bytes.len() as u64, bytes: Payload(bytes) })
            }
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
    for provider in [ProviderKind::Claude, ProviderKind::Codex] {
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
    for provider in [ProviderKind::Claude, ProviderKind::Codex] {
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
    for provider in [ProviderKind::Claude, ProviderKind::Codex] {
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
    for provider in [ProviderKind::Claude, ProviderKind::Codex] {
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
    for provider in [ProviderKind::Claude, ProviderKind::Codex] {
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

#[test]
fn antigravity_import_follows_pages_and_rechecks_the_exact_environment_and_source() {
    let home = TargetPath { target: Target::wsl("isolated", "Example", "dev"), path: "/home/dev".into() };
    let files = Files::default();
    let cancel = Cancellation::default();
    let first = json!({"sessions":[{"sessionId":"unrelated","cwd":"/work","title":"Same title","updatedAt":BEFORE}],"nextCursor":"opaque=="});
    let next = json!({"sessions":[{"sessionId":SESSION,"cwd":"/work","title":"Same title","updatedAt":AFTER},{"sessionId":"unrelated","cwd":"/work"}]});
    files.files.lock().unwrap().extend([("first".into(), first.to_string()), ("next".into(), next.to_string())]);
    let roots = Roots::new(home.clone(), ProviderKind::Antigravity, &files, &cancel).unwrap().with_launcher(Some("/opt/agy".into()));
    let listing = roots.scan(&files, &cancel).unwrap();
    assert_eq!(listing.rows.len(), 2);
    assert_eq!(listing.unreadable, 1);
    let row = &listing.rows[0];
    assert_eq!(row.source.session.as_str(), SESSION);
    let replay = json!({"sessionId":SESSION,"update":{"sessionUpdate":"user_message_chunk","messageId":"m0","content":{"type":"text","text":"Hello"}}});
    files.files.lock().unwrap().insert("replay".into(), replay.to_string());
    let (archive, stamp) = roots.load(&files, &cancel, row).unwrap();
    assert_eq!(archive.preview.count, Some(1));
    assert_eq!(archive.preview.source, row.source);
    assert!(!stamp.recovered);
    assert_eq!(stamp.account, Some(17));
    files.identities.lock().unwrap().extend([Some(17), Some(18)]);
    assert!(matches!(roots.load(&files, &cancel, row), Err(Error::TargetMismatch)));
    files.identities.lock().unwrap().extend([None, None]);
    let (_, unverified) = roots.load(&files, &cancel, row).unwrap();
    assert_eq!(unverified.account, None);
    assert!(!roots.compare(&files, &cancel, SessionId(1), &row.source, Some(&unverified)).unwrap().account_verified);
    files.identities.lock().unwrap().push_back(Some(18));
    assert_eq!(roots.compare(&files, &cancel, SessionId(1), &row.source, Some(&stamp)), Err(syntra_core::history::ComparisonIssue::AccountChanged));
    files.identities.lock().unwrap().push_back(None);
    assert_eq!(roots.compare(&files, &cancel, SessionId(1), &row.source, Some(&stamp)), Err(syntra_core::history::ComparisonIssue::UnverifiedAccount));
    let mut missing = row.source.clone();
    missing.session = "missing".into();
    assert_eq!(roots.compare(&files, &cancel, SessionId(1), &missing, Some(&stamp)), Err(syntra_core::history::ComparisonIssue::Incomplete));
    let mut localized = row.as_ref().clone();
    localized.date = Some("1 янв. 2026 г. 13:00".into());
    localized.title = "Чат · 1 янв. 2026 г. 13:00".into();
    localized.lineage.recovered = true;
    let (copy, copy_stamp) = roots.load(&files, &cancel, &localized).unwrap();
    assert!(copy_stamp.recovered);
    assert_eq!(copy.preview.title, row.title);
    assert_eq!(copy.preview.date, row.date);
    assert_eq!(copy.preview.source, row.source);
    localized.last_activity_ms += 1;
    assert!(matches!(roots.load(&files, &cancel, &localized), Err(Error::Busy)));
    let comparison = roots.compare(&files, &cancel, SessionId(1), &row.source, Some(&stamp)).unwrap();
    assert_eq!(comparison.difference, syntra_core::history::Difference::Identical);
    let reply = json!({"sessionId":SESSION,"update":{"sessionUpdate":"agent_message_chunk","messageId":"m1","content":{"type":"text","text":"Added"}}});
    let appended = format!("{replay}\n{reply}");
    files.files.lock().unwrap().insert("replay".into(), appended.clone());
    let compare = || roots.compare(&files, &cancel, SessionId(1), &row.source, Some(&stamp)).unwrap();
    let comparison = compare();
    assert_eq!(comparison.difference, syntra_core::history::Difference::Appended);
    assert_eq!(comparison.messages, [syntra_core::history::ComparedMessage { user: false, text: "Added".into() }]);
    files.files.lock().unwrap().insert("replay".into(), appended.replace("Hello", "Other"));
    assert_eq!(compare().difference, syntra_core::history::Difference::Diverged);
    files.files.lock().unwrap().insert("replay".into(), replay.to_string().replace("Hello", "Other"));
    assert_eq!(compare().difference, syntra_core::history::Difference::Diverged);
    let other = Roots::new(home, ProviderKind::Antigravity, &files, &cancel).unwrap().with_launcher(Some("/another/agy".into()));
    assert!(matches!(other.load(&files, &cancel, row), Err(Error::TargetMismatch)));
    files.files.lock().unwrap().insert("next".into(), next.to_string().replace("/work", "/other"));
    assert!(matches!(roots.load(&files, &cancel, row), Err(Error::Busy)));
    files.files.lock().unwrap().insert("next".into(), first.to_string());
    assert!(matches!(roots.scan(&files, &cancel), Err(Error::InvalidData)));
}

#[test]
fn a_long_zcode_conversation_is_imported_with_one_read_and_one_recheck() {
    let home = TargetPath { target: Target::wsl("isolated", "Example", "dev"), path: "/home/dev".into() };
    let files = Files::default();
    let cancel = Cancellation::default();
    let listing = json!({"sessions":[{"sessionId":SESSION,"createdAt":1,"updatedAt":2,"workspace":{"workspacePath":"/test"},"title":"Test"}]});
    let messages: Vec<_> = (0..200).map(|n| json!({"info":{"sessionId":SESSION,"messageId":format!("m{n}"),"time":{"created":1},"role":"user"},"parts":[{"sessionId":SESSION,"messageId":format!("m{n}"),"partId":"p","type":"text","text":"Hello"}]})).collect();
    files.files.lock().unwrap().extend([("/home/dev/.zcode/cli".into(), String::new()), ("listing".into(), listing.to_string()), ("messages".into(), json!({"messages":messages}).to_string())]);
    let roots = Roots::new(home, ProviderKind::ZCode, &files, &cancel).unwrap().with_launcher(Some("/opt/zcode.cjs".into()));
    let row = roots.scan(&files, &cancel).unwrap().rows.remove(0);
    files.zcode_reads.store(0, std::sync::atomic::Ordering::Relaxed);
    let (archive, _) = roots.load(&files, &cancel, &row).unwrap();
    assert_eq!(archive.preview.count, Some(200));
    assert_eq!(files.zcode_reads.load(std::sync::atomic::Ordering::Relaxed), 2);
}

#[test]
fn zcode_history_stays_on_target_and_rechecks_source_before_import() {
    let home = TargetPath { target: Target::wsl("isolated", "Example", "dev"), path: "/home/dev".into() };
    let files = Files::default();
    let cancel = Cancellation::default();
    let listing = |stamp| json!({"sessions":[{"sessionId":SESSION,"createdAt":1,"updatedAt":stamp,"workspace":{"workspacePath":"/test"},"title":"Test"}]}).to_string();
    let messages = json!({"messages":[{"info":{"sessionId":SESSION,"messageId":"m1","time":{"created":1},"role":"user"},"parts":[{"sessionId":SESSION,"messageId":"m1","partId":"p1","type":"text","text":"Hello"}]}]});
    files.files.lock().unwrap().extend([("/home/dev/.zcode/cli".into(), String::new()), ("listing".into(), listing(2)), ("messages".into(), messages.to_string())]);
    let roots = Roots::new(home, ProviderKind::ZCode, &files, &cancel).unwrap().with_launcher(Some("/opt/zcode.cjs".into()));
    let mut cache = PreviewCache::default();
    let first = cache.recent_listing(&roots, &files, &cancel).unwrap();
    let row = roots.scan(&files, &cancel).unwrap().rows.remove(0);
    let (archive, stamp) = roots.load(&files, &cancel, &row).unwrap();
    assert_eq!(stamp.relative, format!("session/{SESSION}"));
    assert_eq!(archive.preview.source.directory, "/test");
    assert_eq!(archive.preview.count, Some(1));
    let comparison = roots.compare(&files, &cancel, SessionId(1), &archive.preview.source, Some(&stamp)).unwrap();
    assert_eq!(comparison.difference, syntra_core::history::Difference::Identical);
    files.files.lock().unwrap().insert("listing".into(), listing(3));
    assert_eq!(cache.recent_listing(&roots, &files, &cancel).unwrap(), first);
    assert_ne!(roots.scan(&files, &cancel).unwrap(), first);
    assert!(matches!(roots.load(&files, &cancel, &row), Err(Error::Busy)));
}
