#![allow(clippy::unwrap_used)]
use super::{usage::Cursor, *};
use serde_json::{json, Value};
use std::{
    path::{Path, PathBuf},
    sync::{
        Mutex, MutexGuard,
        atomic::{AtomicUsize, Ordering},
    },
};
use syntra_core::{
    ids::WorkspaceId,
    transcript::{Block, Body},
};
use syntra_host::proto::{DirEntry, HostError, Payload};
use syntra_store::Store;

type Writes = Arc<Mutex<Vec<(u64, Write)>>>;

struct Disk {
    root: PathBuf,
    home: Option<String>,
    writes: Writes,
    updates: Mutex<Vec<Update>>,
    requests: AtomicUsize,
}

struct Shared(Arc<Disk>);

impl Disk {
    fn new() -> Self {
        let root = std::env::temp_dir().join(format!("syntra-kimi-{}", NativeId::unique().as_str()));
        std::fs::create_dir(&root).unwrap();
        Self { root, home: Some("/kimi".into()), writes: Writes::default(), updates: Mutex::default(), requests: AtomicUsize::new(0) }
    }

    fn write(&self, name: &str, bytes: impl AsRef<[u8]>) {
        let path = self.root.join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, bytes).unwrap();
    }

    fn append(&self, name: &str, text: &str) {
        use std::io::Write as _;
        std::fs::OpenOptions::new().append(true).open(self.root.join(name)).unwrap().write_all(text.as_bytes()).unwrap();
    }

    fn written(&self) -> MutexGuard<'_, Vec<(u64, Write)>> {
        self.writes.lock().unwrap()
    }
}

impl Drop for Disk {
    fn drop(&mut self) {
        if self.root.parent() == Some(std::env::temp_dir().as_path()) {
            let _ = std::fs::remove_dir_all(&self.root);
        }
    }
}

fn missing() -> Error {
    Error::Host(HostError { kind: HostErrorKind::NotFound, message: String::new() })
}

impl WorkPort for Disk {
    fn request(&self, _: &Target, request: Request, _: &Cancellation) -> Result<Reply> {
        self.requests.fetch_add(1, Ordering::Relaxed);
        let local = |path: &str| self.root.join(path.trim_start_matches('/'));
        match request {
            Request::ProviderHome { .. } => Ok(Reply::ProviderHome(self.home.clone())),
            Request::Stat { path, .. } => {
                let meta = local(&path).metadata().map_err(|_| missing())?;
                let modified = meta.modified().unwrap().duration_since(std::time::UNIX_EPOCH).unwrap().as_millis() as i64;
                Ok(Reply::Stat(FileStat { directory: meta.is_dir(), size: if meta.is_dir() { 0 } else { meta.len() }, modified_ms: modified, path }))
            }
            Request::List { path, .. } => {
                let entry = |entry: std::io::Result<std::fs::DirEntry>| entry.map(|entry| DirEntry { name: entry.file_name().to_string_lossy().into(), directory: entry.path().is_dir(), size: 0 }).unwrap();
                Ok(Reply::Entries { entries: local(&path).read_dir().map_err(|_| missing())?.map(entry).collect(), truncated: false })
            }
            Request::Read { path, offset, limit } => {
                let bytes = std::fs::read(local(&path)).map_err(|_| missing())?;
                let end = bytes.len().min(offset as usize + limit as usize);
                Ok(Reply::Bytes { total: bytes.len() as u64, bytes: Payload(bytes[(offset as usize).min(end)..end].to_vec()) })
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
    fn page(&self, _: SessionId, _: &Scope, _: std::ops::Range<u32>, _: &Cancellation) -> Result<Vec<Arc<Block>>> {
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

impl HostPort for Shared {
    fn send(&mut self, _: HostCommand) -> Result<()> {
        Ok(())
    }
}

impl StorePort for Shared {
    fn send(&mut self, ticket: u64, write: Write) -> Result<()> {
        self.0.written().push((ticket, write));
        Ok(())
    }
}

impl AdapterFactory for Shared {
    fn create(&self, _: ConnectionId, _: &QuotaScope, _: Option<(SessionId, SessionSpec)>) -> Result<Box<dyn Adapter>> {
        Err(Error::Unsupported)
    }
}

impl UiSink for Shared {
    fn push(&mut self, update: Update) {
        self.0.updates.lock().unwrap().push(update);
    }
    fn wake(&self) {}
}

fn target() -> Target {
    Target::wsl("kimi-history", "Test", "mock")
}

fn home() -> TargetPath {
    TargetPath { target: target(), path: "/home/mock".into() }
}

fn place(path: &str) -> TargetPath {
    TargetPath { target: target(), path: path.into() }
}

fn engine(disk: &Arc<Disk>) -> Engine {
    let shared = || Box::new(Shared(disk.clone()));
    let pool = work::Pool::new(disk.clone()).unwrap();
    let ports = Ports { host: shared(), store: shared(), ui: shared(), adapters: shared(), work: disk.clone() };
    let mut engine = Engine::new(Startup::default(), ports, pool, Arc::default());
    if !engine.settings.enabled(ProviderKind::Kimi) {
        engine.settings.toggle_provider(ProviderKind::Kimi);
    }
    engine.targets.push(target());
    engine.connect(target());
    let generation = engine.hosts[&target()].generation;
    let facts = TargetFacts { os: "linux".into(), registration: Some("kimi-history".into()), user: "mock".into(), uid: Some(1), home: "/home/mock".into(), distro: Some("Test".into()), helper_version: "1".into() };
    engine.host_event(HostEvent::Ready { generation, facts });
    engine
}

const FOLDER: &str = "kimi/sessions/wd_work/session_a";
const PICTURE: &[u8] = b"\x89PNG picture";

fn event(at: i64, event: Value) -> Value {
    json!({"type":"context.append_loop_event","time":at,"event":event})
}

fn spent(id: &str, at: i64, input: u64) -> Value {
    event(at, json!({"type":"step.end","uuid":id,"finishReason":"end_turn","usage":{"inputOther":input,"inputCacheRead":0,"inputCacheCreation":0,"output":1}}))
}

fn said(step: &str, at: i64, text: &str) -> [Value; 2] {
    [event(at, json!({"type":"step.begin","uuid":step,"step":1})), event(at, json!({"type":"content.part","stepUuid":step,"block":0,"part":{"type":"text","text":text}}))]
}

fn exchange(turn: u64, at: i64, text: &str) -> Vec<Value> {
    let (id, step) = (format!("p{turn}"), format!("s{turn}"));
    let mut lines = vec![
        json!({"type":"turn.prompt","time":at,"input":[],"origin":{"kind":"user"},"promptId":id,"turnId":turn,"trigger":"normal"}),
        json!({"type":"context.append_message","time":at,"message":{"role":"user","id":id,"origin":{"kind":"user"},"content":[{"type":"text","text":text}]}}),
    ];
    lines.extend(said(&step, at + 10, &format!("answer {text}")));
    lines.push(spent(&step, at + 20, 100));
    lines.push(json!({"type":"turn.ended","time":at + 30,"turnId":turn,"reason":"completed","continuation":"none"}));
    lines
}

fn joined(lines: &[Value]) -> String {
    lines.iter().map(|line| format!("{line}\n")).collect()
}

fn header() -> Value {
    json!({"type":"metadata","protocol_version":"1.5","min_protocol_version":"1.4","created_at":1_767_261_600_000i64})
}

const START: i64 = 1_767_261_600_000;

fn hash(bytes: &[u8]) -> String {
    Sha256::digest(STANDARD.encode(bytes)).iter().map(|byte| format!("{byte:02x}")).collect()
}

fn sample(disk: &Disk) {
    let picture = json!({"type":"image_url","imageUrl":{"url":format!("blobref:image/png;{}", hash(PICTURE))}});
    let lost = json!({"type":"image_url","imageUrl":{"url":format!("blobref:image/png;{}", hash(b"lost"))}});
    let mut lines = vec![header()];
    lines.extend(exchange(0, START, "one"));
    lines.extend([
        json!({"type":"turn.prompt","time":START + 100,"input":[],"origin":{"kind":"user"},"promptId":"p1","turnId":1,"trigger":"normal"}),
        json!({"type":"context.append_message","time":START + 100,"message":{"role":"user","id":"p1","origin":{"kind":"user"},"content":[{"type":"text","text":"look"},picture,lost]}}),
        event(START + 110, json!({"type":"tool.call","uuid":"u1","toolCallId":"c1","name":"Agent","args":{"description":"Helper"}})),
        json!({"type":"subagent.spawned","time":START + 111,"subagentId":"agent-0","subagentName":"coder","parentToolCallId":"c1","description":"Helper"}),
        json!({"type":"subagent.completed","time":START + 130,"subagentId":"agent-0","resultSummary":"Found"}),
        event(START + 131, json!({"type":"tool.result","parentUuid":"u1","result":{"output":"Found"}})),
        json!({"type":"tools.update_store","time":START + 132,"key":"todo","value":[{"title":"First","status":"done"}]}),
        event(START + 133, json!({"type":"tool.call","uuid":"u2","toolCallId":"c2","name":"AskUserQuestion","args":{"questions":[{"question":"Which?","options":[{"label":"A"}]}]}})),
        event(START + 134, json!({"type":"tool.result","parentUuid":"u2","result":{"output":"{\"answers\":{\"Which?\":\"A\"}}"}})),
    ]);
    lines.extend(said("s1", START + 140, "done"));
    lines.push(spent("s1", START + 150, 200));
    lines.push(json!({"type":"turn.ended","time":START + 160,"turnId":1,"reason":"completed","continuation":"none"}));
    disk.write(&format!("{FOLDER}/agents/main/wire.jsonl"), joined(&lines));
    disk.write(&format!("{FOLDER}/agents/main/blobs/{}", hash(PICTURE)), PICTURE);
    let mut agent = vec![header()];
    agent.extend(said("a0", START + 115, "child text"));
    agent.push(spent("a0", START + 120, 1000));
    disk.write(&format!("{FOLDER}/agents/agent-0/wire.jsonl"), joined(&agent));
    disk.write(&format!("{FOLDER}/state.json"), json!({"id":"session_a","title":"Named chat","cwd":"/work","archived":true,"clientKind":"vscode"}).to_string());
}

fn roots(disk: &Disk) -> Roots {
    Roots::new(home(), ProviderKind::Kimi, disk, &Cancellation::default()).unwrap().for_project(Some(&place("/work")))
}

fn imported(disk: &Disk) -> Imported {
    let (roots, cancel) = (roots(disk), Cancellation::default());
    let listing = roots.scan(disk, &cancel).unwrap();
    let (archive, stamp) = roots.load(disk, &cancel, &listing.rows[0]).unwrap();
    Imported { request: 1, project: ProjectId(1), workspace: Workspace { id: WorkspaceId(1), root: place("/work") }, archive, stamp }
}

fn saved(disk: &Arc<Disk>) -> (Engine, Box<StoredSession>, Vec<syntra_core::session::Batch>) {
    let mut engine = engine(disk);
    engine.import_archive(imported(disk));
    let (session, batches) = disk.written().iter().find_map(|(_, write)| if let Write::Import { session, batches, .. } = write { Some((session.clone(), batches.clone())) } else { None }).unwrap();
    (engine, session, batches)
}

fn store(path: &Path) -> Store {
    let store = Store::open(path.join("history.sqlite")).unwrap();
    let workspaces = vec![Workspace { id: WorkspaceId(1), root: place("/work") }];
    store.create_project(syntra_core::records::Project { id: ProjectId(1), name: "p".into(), workspaces, icon_revision: 0, has_icon: false, collapsed: false, archived: false, order: 1 }).unwrap().wait().unwrap();
    store
}

#[test]
fn a_session_imports_with_turns_agents_media_and_answers_but_outside_the_totals() {
    let disk = Arc::new(Disk::new());
    sample(&disk);
    let original = std::fs::read(disk.root.join(format!("{FOLDER}/agents/main/wire.jsonl"))).unwrap();
    let (_, session, batches) = saved(&disk);
    assert_eq!((session.meta.title.as_str(), &session.meta.external_id, session.meta.history.import_stamp.as_ref().unwrap().grouped), ("Named chat", &None, true));
    let id = session.meta.id;
    let store = store(&disk.root);
    store.import_session(session.meta.clone(), batches).unwrap().wait().unwrap();
    let blocks = store.blocks(id, Scope::Foreground, 0..64).unwrap().wait().unwrap().blocks;
    let text = |block: &Arc<Block>| match &block.body {
        Body::User { text, .. } => Some(text.to_string()),
        Body::Assistant { text, .. } => Some(text.clone()),
        _ => None,
    };
    assert_eq!(blocks.iter().filter_map(text).collect::<Vec<_>>(), ["one", "answer one", "look", "done"]);
    assert!(blocks.iter().any(|block| matches!(&block.body, Body::Image { .. })));
    assert!(blocks.iter().any(|block| matches!(&block.body, Body::Plan { steps, .. } if steps.len() == 1)));
    assert!(blocks.iter().any(|block| matches!(&block.body, Body::Approval { resolution: Some(ApprovalResolution::Answered), answers: Some(reply), .. } if reply.pairs[0].answer == "A")));
    let replies: Vec<_> = blocks.iter().filter_map(|block| if let Body::Assistant { summary: Some(summary), .. } = &block.body { summary.usage } else { None }).collect();
    assert_eq!(replies.iter().map(|usage| usage.input).collect::<Vec<_>>(), [Some(100), Some(200)]);
    let worker = session.workers.all().iter().find(|worker| worker.id.as_str() == "archive/agent/session_a/agent-0").unwrap();
    assert_eq!((worker.title.as_str(), worker.role.as_deref(), worker.summary.as_deref(), worker.status), ("Helper", Some("coder"), Some("Found"), WorkerStatus::Completed));
    let child = store.blocks(id, Scope::Worker(worker.id.clone()), 0..8).unwrap().wait().unwrap().blocks;
    assert!(child.iter().filter_map(text).any(|text| text == "child text"));
    let query = syntra_core::statistics::Query { range: syntra_core::statistics::Range::All, ..Default::default() };
    let report = store.statistics(&query, &syntra_core::statistics::Task::Load, || false).unwrap();
    assert_eq!((report.sessions, report.history_count), (0, 0));
    assert_eq!(std::fs::read(disk.root.join(format!("{FOLDER}/agents/main/wire.jsonl"))).unwrap(), original);
}

#[test]
fn listing_shows_state_details_and_newer_sessions_do_not_hide_others() {
    let disk = Disk::new();
    sample(&disk);
    disk.write("kimi/sessions/wd_work/session_b/agents/main/wire.jsonl", joined(&[json!({"type":"metadata","protocol_version":"2.0","min_protocol_version":"2.0","created_at":START})]));
    disk.write("kimi/sessions/wd_work/session_b/state.json", json!({"id":"session_b","title":"Future","cwd":"/work"}).to_string());
    disk.write("kimi/sessions/wd_work/session_c/agents/main/wire.jsonl", joined(&[header()]));
    disk.write("kimi/sessions/wd_work/session_c/state.json", json!({"id":"session_c","cwd":"/work"}).to_string());
    let (roots, cancel) = (roots(&disk), Cancellation::default());
    let listing = roots.scan(&disk, &cancel).unwrap();
    assert_eq!((listing.rows.len(), listing.unreadable), (2, 0));
    let row = |id: &str| listing.rows.iter().find(|row| row.source.session.as_str() == id).unwrap();
    let known = row("session_a");
    assert_eq!((known.title.as_str(), known.source.directory.as_str(), known.count, known.damaged, known.lineage.archived, known.lineage.client.as_deref()), ("Named chat", "/work", Some(4), false, true, Some("vscode")));
    let newer = row("session_b");
    assert_eq!((newer.title.as_str(), newer.count, newer.damaged), ("Future", None, true));
    assert!(matches!(roots.load(&disk, &cancel, newer), Err(Error::Service(text)) if text == kimi::newer()));
}

#[test]
fn a_damaged_session_without_state_still_imports_its_readable_part() {
    let disk = Disk::new();
    sample(&disk);
    std::fs::remove_file(disk.root.join(format!("{FOLDER}/state.json"))).unwrap();
    let wire = format!("{FOLDER}/agents/main/wire.jsonl");
    disk.append(&wire, &format!("{{\"type\":\"junk\",\"data\":\"{}\"}}\n", "x".repeat(LINE_LIMIT)));
    disk.append(&wire, "{\"type\":\"context.append_mess");
    std::fs::remove_dir_all(disk.root.join(format!("{FOLDER}/agents/agent-0"))).unwrap();
    let loaded = imported(&disk).archive;
    assert_eq!(loaded.preview.count, Some(4));
    assert!(loaded.warnings >= 5 && loaded.preview.damaged);
    assert!(matches!(loaded.agents[0].records.as_slice(), [(_, Record::Notice(_))]));
}

#[test]
fn old_copies_without_a_folder_are_recognised_and_compared() {
    let disk = Arc::new(Disk::new());
    sample(&disk);
    let wire = format!("{FOLDER}/agents/main/wire.jsonl");
    let cancel = Cancellation::default();
    let Imported { archive, mut stamp, .. } = imported(&disk);
    let mut source = archive.preview.source.clone();
    let roots = roots(&disk);
    assert_eq!(roots.compare(&*disk, &cancel, SessionId(1), &source, Some(&stamp)).unwrap().difference, Difference::Identical);
    disk.append(&wire, &joined(&exchange(2, START + 500, "later")));
    let grown = roots.compare(&*disk, &cancel, SessionId(1), &source, Some(&stamp)).unwrap();
    assert_eq!((grown.difference, grown.messages.len()), (Difference::Appended, 2));
    source.directory.clear();
    (stamp.records, stamp.record_digest) = (4, Some([7; 32]));
    let grown = roots.compare(&*disk, &cancel, SessionId(1), &source, Some(&stamp)).unwrap();
    assert_eq!((grown.difference, grown.messages.iter().map(|message| message.text.as_str()).collect::<Vec<_>>()), (Difference::Appended, vec!["later", "answer later"]));

    let (mut engine, session, _) = saved(&disk);
    let mut meta = session.meta.clone();
    Arc::make_mut(&mut meta.history).source.as_mut().unwrap().directory.clear();
    engine.saved.insert(meta.id, (meta, Resume::default()));
    let before = disk.written().len();
    engine.import_archive(imported(&disk));
    assert_eq!(disk.written().len(), before);
    assert!(matches!(disk.updates.lock().unwrap().last(), Some(Update::Imported { session: None, .. })));
}

#[test]
fn continuing_links_the_copy_or_the_original_once() {
    for original in [false, true] {
        let disk = Arc::new(Disk::new());
        sample(&disk);
        let (mut engine, session, batches) = saved(&disk);
        let id = session.meta.id;
        let store = store(&disk.root);
        store.import_session(session.meta.clone(), batches).unwrap().wait().unwrap();
        engine.saved.insert(id, (session.meta.clone(), Resume::default()));
        engine.continue_import(id, original);
        let write = disk.written().pop();
        let Some((_, Write::History { meta, expected: None, boundary: None })) = write else { unreachable!() };
        let source = Some(NativeId::from("session_a"));
        assert_eq!((&meta.external_id, &meta.history.forked_from), if original { (&source, &None) } else { (&None, &source) });
        store.set_history(*meta, None, None).unwrap().wait().unwrap();
        let linked = store.load(id).unwrap().wait().unwrap().meta;
        assert_eq!(linked.external_id.is_some(), original);
        let before = disk.written().len();
        engine.continue_import(id, !original);
        assert_eq!(disk.written().len(), before);
        assert!(matches!(disk.updates.lock().unwrap().last(), Some(Update::Failure { .. })));
    }
}

#[test]
fn continuing_requires_the_recorded_folder() {
    let disk = Arc::new(Disk::new());
    sample(&disk);
    let (mut engine, session, _) = saved(&disk);
    for (folder, original, allowed) in [("/other", true, false), ("/other", false, false), ("", false, false), ("", true, true)] {
        let mut meta = session.meta.clone();
        Arc::make_mut(&mut meta.history).source.as_mut().unwrap().directory = folder.into();
        engine.saved.insert(meta.id, (meta.clone(), Resume::default()));
        let before = disk.written().len();
        engine.continue_import(meta.id, original);
        assert_eq!(disk.written().len() > before, allowed, "{folder} {original}");
    }
}

#[test]
fn project_skills_are_found_from_a_nested_folder_up_to_the_repository() {
    let disk = Disk::new();
    let find = |path: &str| skills::find(&disk, &place(path), &Cancellation::default()).unwrap();
    disk.write("work/.git", "gitdir: elsewhere");
    disk.write("work/inner/deep/file", "");
    assert_eq!(find("/work/inner/deep"), None);
    disk.write("work/.kimi-code/skills/deploy/SKILL.md", "");
    disk.write("work/.agents/skills/review.md", "");
    disk.write("work/.agents/skills/notes.txt", "");
    disk.write("other/.kimi-code/skills/alone/SKILL.md", "");
    for path in ["/work", "/work/inner/deep"] {
        let found = find(path).unwrap();
        assert_eq!((found.root, found.names), (place("/work"), vec!["deploy".to_owned(), "review".to_owned()]));
    }
    assert_eq!(find("/other").unwrap().names, ["alone"]);
    assert_eq!(find("/other/missing"), None);
}

#[test]
fn a_provider_with_a_long_history_does_not_hide_the_next_one() {
    let disk = Arc::new(Disk::new());
    sample(&disk);
    for index in 0..=MAX_FILES {
        std::fs::create_dir_all(disk.root.join(format!("home/mock/.claude/projects/p{index}"))).unwrap();
    }
    let mut engine = engine(&disk);
    engine.settings.discover_cli_history = true;
    engine.settings.codex = false;
    let workspaces = [Workspace { id: WorkspaceId(1), root: place("/work") }];
    let cancel = Cancellation::default();
    let found = engine.discovery(&workspaces).scan(disk.as_ref(), &cancel, &workspaces, &mut PreviewCache::default()).unwrap();
    assert_eq!(found.cut, [(ProviderKind::Claude, target())]);
    assert_eq!(found.groups.iter().map(|group| (group.provider, group.listing.rows.len(), group.listing.truncated)).collect::<Vec<_>>(), [(ProviderKind::Kimi, 1, false)]);
}

#[test]
fn opening_one_session_does_not_walk_the_others() {
    let disk = Disk::new();
    sample(&disk);
    for index in 0..200 {
        disk.write(&format!("kimi/sessions/wd_work/session_other{index}/agents/main/wire.jsonl"), joined(&[header()]));
    }
    let (roots, cancel) = (roots(&disk), Cancellation::default());
    disk.requests.store(0, Ordering::Relaxed);
    let (files, complete) = roots.session_files(&disk, &cancel, &"session_a".into()).unwrap();
    assert!(complete);
    assert_eq!(files, ["sessions/wd_work/session_a/agents/main/wire.jsonl"]);
    assert!(disk.requests.load(Ordering::Relaxed) < 30);
}

#[test]
fn live_usage_reads_only_new_lines_and_never_twice() {
    let disk = Disk::new();
    sample(&disk);
    let cancel = Cancellation::default();
    let wire = format!("{FOLDER}/agents/main/wire.jsonl");
    let mut cursor = Cursor::new(home(), "session_a".into());
    let totals = |cursor: &mut Cursor| cursor.collect(&disk, &cancel).unwrap().iter().map(|spend| (spend.usage.total, spend.usage.main_agent_tokens, spend.usage.partial)).collect::<Vec<_>>();
    assert_eq!(totals(&mut cursor), [(Some(101), Some(101), false), (Some(1202), Some(201), false)]);
    assert!(totals(&mut cursor).is_empty());

    let text = joined(&exchange(2, START + 500, "later"));
    let (ready, rest) = text.split_at(text.len() - 20);
    disk.append(&wire, ready);
    assert!(totals(&mut cursor).is_empty());
    disk.append(&wire, rest);
    disk.append(&format!("{FOLDER}/agents/agent-0/wire.jsonl"), &joined(&[spent("a1", START + 510, 50)]));
    assert_eq!(totals(&mut cursor), [(Some(152), Some(101), false)]);

    let mut resumed = Cursor::new(home(), "session_a".into());
    resumed.skip_existing(&disk, &cancel).unwrap();
    assert!(resumed.collect(&disk, &cancel).unwrap().iter().all(|spend| spend.last_turn.is_some_and(|turn| turn < 3)));
    assert!(totals(&mut resumed).is_empty());
    disk.append(&wire, &joined(&exchange(3, START + 900, "more")));
    assert_eq!(totals(&mut resumed), [(Some(101), Some(101), false)]);

    disk.write(&wire, joined(&[header()]));
    assert!(totals(&mut resumed).is_empty());
    disk.append(&wire, &joined(&exchange(4, START + 1200, "new")));
    assert_eq!(totals(&mut resumed), [(Some(101), Some(101), true)]);
}
