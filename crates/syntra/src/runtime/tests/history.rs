use super::*;
use syntra_host::proto::{DirEntry, FileStat, Payload};
use syntra_core::history::Record;

const FILE: &str = "12345678-1000-4000-8000-000000000001.jsonl";
const CLAUDE: &[u8] = include_bytes!("../../../../syntra-providers/fixtures/claude/history.jsonl");
const ROOT: &str = "/home/mock/.claude/projects";
const CODEX: &str = "/home/mock/.codex/archived_sessions";

#[test]
fn unchanged_legacy_copies_use_the_file_digest_and_appends_normalize_markers() {
    use syntra_core::history::Difference;
    let (_, log) = engine();
    let cancel = Cancellation::default();
    let roots = import::Roots::new(home(), ProviderKind::Claude, log.as_ref(), &cancel).unwrap();
    let first = r#"{"type":"user","uuid":"a","sessionId":"12345678-1000-4000-8000-000000000001","message":{"content":"first"}}"#;
    let second = r#"{"type":"assistant","uuid":"b","parentUuid":"a","message":{"content":"password=sample"}}"#;
    let rewind = r#"{"type":"assistant","uuid":"c","parentUuid":"a","message":{"content":"kept"}}"#;
    let extra = r#"{"type":"user","uuid":"d","parentUuid":"b","message":{"content":"more"}}"#;
    let mut differences = Vec::new();
    for lines in [vec![first], vec![first, second, rewind], vec![first, second]] {
        let data = lines.join("\n") + "\n";
        *log.history_file.lock().unwrap() = Some(Ok(data.as_bytes().to_vec()));
        let listing = roots.scan(log.as_ref(), &cancel).unwrap();
        let entry = &listing.rows[0];
        let (_, mut stamp) = roots.load(log.as_ref(), &cancel, entry).unwrap();
        stamp.record_digest = None;
        stamp.records = lines.len();
        let compare = || roots.compare(log.as_ref(), &cancel, A, &entry.source, Some(&stamp)).unwrap();
        differences.push(compare().difference);
        if lines.len() == 2 {
            for ru in [false, true] {
                let mut copy = SessionState::new(A, Resume::default());
                *log.history_file.lock().unwrap() = Some(Ok(data.as_bytes().to_vec()));
                let (archive, _) = roots.load(log.as_ref(), &cancel, entry).unwrap();
                for (at, mut record) in archive.records {
                    if let Record::Assistant { text, .. } = &mut record {
                        *text = syntra_core::phrase::pick(text, ru).into_owned();
                    }
                    copy.import_record(at, record);
                }
                copy.finish_import();
                copy.note(50, "Local copy");
                let transcript = copy.transcript();
                *log.history_blocks.lock().unwrap() = (0..transcript.len() as u32).map(|i| transcript.block(syntra_core::transcript::BlockId(i)).unwrap().clone()).collect();
                *log.history_file.lock().unwrap() = Some(Ok(format!("{data}{extra}").into_bytes()));
                differences.push(compare().difference);
            }
        }
    }
    assert_eq!(differences, [Difference::Identical, Difference::Identical, Difference::Identical, Difference::MessagesOnly, Difference::MessagesOnly]);
}

#[test]
fn appending_a_compaction_preserves_the_imported_prefix() {
    use syntra_core::history::Difference;
    let (_, log) = engine();
    let cancel = Cancellation::default();
    let roots = import::Roots::new(home(), ProviderKind::Claude, log.as_ref(), &cancel).unwrap();
    let start = br#"{"type":"user","uuid":"a","sessionId":"12345678-1000-4000-8000-000000000001","message":{"content":"first"}}
{"type":"assistant","uuid":"b","parentUuid":"a","message":{"content":"reply"}}
"#;
    let more = br#"{"type":"system","subtype":"compact_boundary","uuid":"boundary","parentUuid":null,"logicalParentUuid":"b"}
{"type":"user","uuid":"summary","parentUuid":"boundary","isCompactSummary":true,"message":{"content":"summary"}}
{"type":"assistant","uuid":"c","parentUuid":"summary","message":{"content":"later"}}"#;
    *log.history_file.lock().unwrap() = Some(Ok(start.to_vec()));
    let listing = roots.scan(log.as_ref(), &cancel).unwrap();
    let row = &listing.rows[0];
    let (_, stamp) = roots.load(log.as_ref(), &cancel, row).unwrap();
    *log.history_file.lock().unwrap() = Some(Ok([start.as_slice(), more.as_slice()].concat()));
    let result = roots.compare(log.as_ref(), &cancel, A, &row.source, Some(&stamp)).unwrap();
    assert_eq!(result.difference, Difference::Appended);
    assert_eq!(result.messages.len(), 2);
}

pub(super) fn reply(request: Request, fixture: Option<&Result<Vec<u8>>>, growing: bool) -> Result<Reply> {
    let content = match fixture {
        None => CLAUDE,
        Some(Ok(bytes)) => bytes.as_slice(),
        Some(Err(error)) => return Err(error.clone()),
    };
    let directory = format!("{ROOT}/-project");
    let file = format!("{directory}/{FILE}");
    let codex = format!("{CODEX}/rollout-{FILE}");
    Ok(match request {
        Request::Stat { path, base: None } if path == "/home/mock/.codex" || path == CODEX || path == codex => Reply::Stat(FileStat { directory: path != codex, path, size: content.len() as u64, modified_ms: 0 }),
        Request::Stat { path, base: None } if path == "/home/mock/.codex/sessions" => return Err(Error::Host(syntra_host::proto::HostError { kind: syntra_host::proto::HostErrorKind::NotFound, message: "mock".into() })),
        Request::List { path, .. } if path == CODEX => Reply::Entries { entries: vec![DirEntry { name: format!("rollout-{FILE}"), directory: false, size: content.len() as u64 }], truncated: false },
        Request::Stat { path, base: None } if path == "/linked/.claude" => Reply::Stat(FileStat { directory: true, path: "/home/mock/.claude".into(), size: 0, modified_ms: 0 }),
        Request::Stat { path, base: None } if path == format!("{ROOT}/-outside") => Reply::Stat(FileStat { directory: true, path: "/elsewhere".into(), size: 0, modified_ms: 0 }),
        Request::Stat { path, base: None } if path == format!("{ROOT}/-denied") => Reply::Stat(FileStat { directory: true, path, size: 0, modified_ms: 0 }),
        Request::List { path, .. } if path == format!("{ROOT}/-denied") => {
            return Err(match content {
                b"closed" => Error::Closed,
                b"cancelled" => Error::Cancelled,
                _ => Error::Host(syntra_host::proto::HostError { kind: syntra_host::proto::HostErrorKind::PermissionDenied, message: "mock".into() }),
            })
        }
        Request::Stat { path, base: None } if path == "/project/missing" => return Err(Error::InvalidData),
        Request::Stat { path, base: None } if path == "/project/link" => Reply::Stat(FileStat { directory: false, path: "/outside/media".into(), size: 1, modified_ms: 0 }),
        Request::Stat { path, base: None } if path.starts_with("/project/media-") && path != "/project/media-128" => Reply::Stat(FileStat { directory: false, path, size: 1, modified_ms: 0 }),
        Request::Stat { path, base: None } if path == "/home/mock/.claude" || path == ROOT || path == directory || path == file => Reply::Stat(FileStat { directory: path != file, path, size: content.len() as u64, modified_ms: 0 }),
        Request::List { path, .. } if path == ROOT || path == directory => {
            let folder = path == ROOT;
            let name = if folder { "-project" } else { FILE };
            let mut entries = vec![DirEntry { name: name.into(), directory: folder, size: content.len() as u64 }];
            if folder && (content.starts_with(b"denied") || matches!(content, b"closed" | b"cancelled")) {
                entries.push(DirEntry { name: "-denied".into(), directory: true, size: 0 });
            }
            if folder && content.starts_with(b"outside") {
                entries.push(DirEntry { name: "-outside".into(), directory: true, size: 0 });
            }
            Reply::Entries { entries, truncated: false }
        }
        Request::Read { path, offset, limit } if path == file || path == codex => {
            let start = offset as usize;
            let chunk = (limit as usize).min(if content.len() > 256 << 10 { 256 << 10 } else { 57 });
            Reply::Bytes { bytes: Payload(content[start..(start + chunk).min(content.len())].to_vec()), total: content.len() as u64 + u64::from(growing) }
        }
        other => panic!("unexpected history access: {other:?}"),
    })
}

fn home() -> TargetPath {
    TargetPath { target: Target::wsl("fixture-history", "Test", "mock"), path: "/home/mock".into() }
}

#[test]
fn linked_profile_is_resolved_but_a_link_inside_projects_is_not_followed() {
    let (_, log) = engine();
    let cancel = Cancellation::default();
    *log.history_file.lock().unwrap() = Some(Ok([b"outside\n", CLAUDE].concat()));
    let roots = import::Roots::new(TargetPath { path: "/linked".into(), ..home() }, ProviderKind::Claude, log.as_ref(), &cancel).unwrap();
    let listing = roots.scan(log.as_ref(), &cancel).unwrap();
    assert_eq!(listing.unreadable, 1);
    assert_eq!(listing.rows.len(), 1);
    assert!(listing.rows[0].file.path.starts_with(ROOT));
    roots.load(log.as_ref(), &cancel, &listing.rows[0]).unwrap();
}

#[test]
fn list_denial_is_partial_but_disconnect_and_cancellation_stop_scanning() {
    let (_, log) = engine();
    let cancel = Cancellation::default();
    let roots = import::Roots::new(home(), ProviderKind::Claude, log.as_ref(), &cancel).unwrap();
    *log.history_file.lock().unwrap() = Some(Ok([b"denied\n", CLAUDE].concat()));
    let listing = roots.scan(log.as_ref(), &cancel).unwrap();
    assert_eq!(listing.unreadable, 1);
    assert_eq!(listing.rows.len(), 1);
    *log.history_file.lock().unwrap() = Some(Ok(b"closed".to_vec()));
    assert!(matches!(roots.scan(log.as_ref(), &cancel), Err(Error::Closed)));
    *log.history_file.lock().unwrap() = Some(Ok(b"cancelled".to_vec()));
    assert!(matches!(roots.scan(log.as_ref(), &cancel), Err(Error::Cancelled)));
}

#[test]
fn large_first_claude_message_uses_provisional_filename_then_checks_session() {
    let (_, log) = engine();
    let cancel = Cancellation::default();
    let roots = import::Roots::new(home(), ProviderKind::Claude, log.as_ref(), &cancel).unwrap();
    let text = serde_json::json!({"sessionId":FILE.trim_end_matches(".jsonl"),"type":"user","message":{"content":[{"type":"image","source":{"type":"base64","media_type":"image/png","data":"eHh4".repeat(100*1024)}}]}}).to_string();
    *log.history_file.lock().unwrap() = Some(Ok(text.as_bytes().to_vec()));
    let listing = roots.scan(log.as_ref(), &cancel).unwrap();
    let row = &listing.rows[0];
    assert_eq!(row.count, None);
    let (archive, _) = roots.load(log.as_ref(), &cancel, row).unwrap();
    assert_eq!(archive.preview.count, Some(1));
    *log.history_file.lock().unwrap() = Some(Ok(text.replace("000000000001", "000000000003").into_bytes()));
    assert!(matches!(roots.load(log.as_ref(), &cancel, row), Err(Error::InvalidData)));
}

#[test]
fn codex_fork_uses_only_the_first_metadata_for_import_and_comparison() {
    use syntra_core::history::Difference;
    let (_, log) = engine();
    let cancel = Cancellation::default();
    let roots = import::Roots::new(home(), ProviderKind::Codex, log.as_ref(), &cancel).unwrap();
    let data = br#"{"type":"session_meta","payload":{"id":"12345678-1000-4000-8000-000000000001","cwd":"/work","forked_from_id":"12345678-1000-4000-8000-000000000002"}}
{"type":"session_meta","payload":{"id":"12345678-1000-4000-8000-000000000002","cwd":"/other","thread_name":"unrelated"}}
{"type":"event_msg","payload":{"type":"user_message","message":"First"}}
"#;
    *log.history_file.lock().unwrap() = Some(Ok(data.to_vec()));
    let listing = roots.scan(log.as_ref(), &cancel).unwrap();
    let row = &listing.rows[0];
    assert_eq!(row.source.directory, "/work");
    assert_eq!(row.title, "First");
    let (_, stamp) = roots.load(log.as_ref(), &cancel, row).unwrap();
    let compare = || roots.compare(log.as_ref(), &cancel, A, &row.source, Some(&stamp)).unwrap();
    assert_eq!(compare().difference, Difference::Identical);
    let extra = br#"{"type":"event_msg","payload":{"type":"agent_message","message":"Second"}}"#;
    *log.history_file.lock().unwrap() = Some(Ok([data.as_slice(), extra.as_slice()].concat()));
    assert_eq!(compare().difference, Difference::Appended);
    assert_eq!(compare().messages[0].text, "Second");
}

#[test]
fn claude_rewind_is_not_an_append_and_old_stamps_do_not_use_obsolete_indexes() {
    use syntra_core::history::Difference;
    let (_, log) = engine();
    let cancel = Cancellation::default();
    let roots = import::Roots::new(home(), ProviderKind::Claude, log.as_ref(), &cancel).unwrap();
    let data = br#"{"sessionId":"12345678-1000-4000-8000-000000000001","type":"user","uuid":"a","message":{"content":"first"}}
{"type":"assistant","uuid":"b","parentUuid":"a","message":{"content":"gone"}}
"#;
    *log.history_file.lock().unwrap() = Some(Ok(data.to_vec()));
    let listing = roots.scan(log.as_ref(), &cancel).unwrap();
    let row = &listing.rows[0];
    let (_, mut stamp) = roots.load(log.as_ref(), &cancel, row).unwrap();
    let extra = br#"{"type":"assistant","uuid":"c","parentUuid":"a","message":{"content":"kept"}}"#;
    *log.history_file.lock().unwrap() = Some(Ok([data.as_slice(), extra.as_slice()].concat()));
    let result = roots.compare(log.as_ref(), &cancel, A, &row.source, Some(&stamp)).unwrap();
    assert_eq!(result.difference, Difference::Diverged);
    assert_eq!(result.messages.last().unwrap().text, "kept");
    stamp.record_digest = None;
    let result = roots.compare(log.as_ref(), &cancel, A, &row.source, Some(&stamp)).unwrap();
    assert_eq!(result.difference, Difference::Unverified);
}

#[test]
fn discovery_stops_reading_at_a_foreign_directory() {
    use syntra_core::records::Workspace;
    let (mut e, log) = engine();
    let target = home().target;
    e.settings.discover_cli_history = true;
    e.settings.codex = false;
    e.targets.push(target.clone());
    e.connect(target.clone());
    let generation = e.hosts[&target].generation;
    e.host_event(HostEvent::Ready { generation, facts: TargetFacts { os: "linux".into(), registration: Some("fixture-history".into()), user: "mock".into(), home: "/home/mock".into(), distro: Some("Test".into()), ..facts() } });
    let workspaces = [Workspace { id: WorkspaceId(1), root: TargetPath { target, path: "/sandbox/project".into() } }];
    let cancel = Cancellation::default();
    let mut cache = import::PreviewCache::default();
    let header = serde_json::json!({"type":"user","uuid":"first","sessionId":FILE.trim_end_matches(".jsonl"),"cwd":"/foreign","message":{"content":"first"}});
    let body = serde_json::json!({"type":"assistant","uuid":"last","parentUuid":"first","message":{"content":"x".repeat(300<<10)}});
    *log.history_file.lock().unwrap() = Some(Ok(format!("{header}\n{body}\n").into_bytes()));
    let check = e.discovery(&workspaces);
    for _ in 0..2 {
        assert!(check.scan(log.as_ref(), &cancel, &workspaces, &mut cache).unwrap().groups.is_empty());
        assert_eq!(log.history_bytes.load(Ordering::Relaxed), 32 << 10);
    }
    let roots = import::Roots::new(home(), ProviderKind::Claude, log.as_ref(), &cancel).unwrap();
    let listing = roots.scan(log.as_ref(), &cancel).unwrap();
    assert_eq!(listing.rows.len(), 1);
    assert_eq!(log.history_bytes.load(Ordering::Relaxed), ((32 + 256) << 10) + body.to_string().len() + 1);
    let (archive, _) = roots.load(log.as_ref(), &cancel, &listing.rows[0]).unwrap();
    assert_eq!(archive.records.len(), 2);
}

#[test]
fn discovery_recovers_the_title_when_a_project_is_added() {
    use syntra_core::records::Workspace;
    let (mut e, log) = engine();
    let target = home().target;
    e.settings.discover_cli_history = true;
    e.settings.claude = false;
    e.settings.codex = true;
    e.targets.push(target.clone());
    e.connect(target.clone());
    let generation = e.hosts[&target].generation;
    e.host_event(HostEvent::Ready { generation, facts: TargetFacts { os: "linux".into(), registration: Some("fixture-history".into()), user: "mock".into(), home: "/home/mock".into(), distro: Some("Test".into()), ..facts() } });
    let mut workspaces = vec![Workspace { id: WorkspaceId(1), root: TargetPath { target: target.clone(), path: "/sandbox/project".into() } }];
    let cancel = Cancellation::default();
    let mut cache = import::PreviewCache::default();
    let header = serde_json::json!({"type":"session_meta","payload":{"id":FILE.trim_end_matches(".jsonl"),"cwd":"/foreign"}});
    let prompt = serde_json::json!({"type":"event_msg","payload":{"type":"user_message","message":"Real title"}});
    *log.history_file.lock().unwrap() = Some(Ok(format!("{header}\n{prompt}\n").into_bytes()));
    let scan = |workspaces: &[Workspace], cache: &mut import::PreviewCache| e.discovery(workspaces).scan(log.as_ref(), &cancel, workspaces, cache).unwrap().groups;
    assert!(scan(&workspaces, &mut cache).is_empty());
    let first = log.history_reads.load(Ordering::Relaxed);
    assert!(first > 0);
    assert!(scan(&workspaces, &mut cache).is_empty());
    assert_eq!(log.history_reads.load(Ordering::Relaxed), first);
    workspaces.push(Workspace { id: WorkspaceId(2), root: TargetPath { target, path: "/foreign".into() } });
    assert_eq!(scan(&workspaces, &mut cache)[0].listing.rows[0].title, "Real title");
    let refreshed = log.history_reads.load(Ordering::Relaxed);
    assert!(refreshed > first);
    assert_eq!(scan(&workspaces, &mut cache)[0].listing.rows[0].title, "Real title");
    assert_eq!(log.history_reads.load(Ordering::Relaxed), refreshed);
}

#[test]
fn discovery_reads_the_last_activity_again_when_the_project_of_a_titled_chat_is_added() {
    use syntra_core::records::Workspace;
    let (mut e, log) = engine();
    let target = home().target;
    e.settings.discover_cli_history = true;
    e.settings.codex = false;
    e.targets.push(target.clone());
    e.connect(target.clone());
    let generation = e.hosts[&target].generation;
    e.host_event(HostEvent::Ready { generation, facts: TargetFacts { os: "linux".into(), registration: Some("fixture-history".into()), user: "mock".into(), home: "/home/mock".into(), distro: Some("Test".into()), ..facts() } });
    let mut workspaces = vec![Workspace { id: WorkspaceId(1), root: TargetPath { target: target.clone(), path: "/sandbox/project".into() } }];
    let cancel = Cancellation::default();
    let mut cache = import::PreviewCache::default();
    let first = serde_json::json!({"type":"user","uuid":"first","sessionId":FILE.trim_end_matches(".jsonl"),"cwd":"/foreign","timestamp":"2026-01-01T00:00:00Z","message":{"content":"Known title"}});
    let last = serde_json::json!({"type":"assistant","uuid":"last","parentUuid":"first","timestamp":"2026-03-01T00:00:00Z","message":{"content":"done"}});
    *log.history_file.lock().unwrap() = Some(Ok(format!("{first}\n{last}\n").into_bytes()));
    let scan = |workspaces: &[Workspace], cache: &mut import::PreviewCache| e.discovery(workspaces).scan(log.as_ref(), &cancel, workspaces, cache).unwrap().groups;
    assert!(scan(&workspaces, &mut cache).is_empty());
    let skipped = log.history_reads.load(Ordering::Relaxed);
    assert!(scan(&workspaces, &mut cache).is_empty());
    assert_eq!(log.history_reads.load(Ordering::Relaxed), skipped);
    workspaces.push(Workspace { id: WorkspaceId(2), root: TargetPath { target, path: "/foreign".into() } });
    let expected = import::Roots::new(home(), ProviderKind::Claude, log.as_ref(), &cancel).unwrap().scan(log.as_ref(), &cancel).unwrap().rows[0].last_activity_ms;
    let row = scan(&workspaces, &mut cache)[0].listing.rows[0].clone();
    assert_eq!(row.title, "Known title");
    assert_eq!(row.last_activity_ms, expected);
    assert!(row.last_activity_ms > row.at_ms);
    let refreshed = log.history_reads.load(Ordering::Relaxed);
    scan(&workspaces, &mut cache);
    assert_eq!(log.history_reads.load(Ordering::Relaxed), refreshed);
}

#[test]
fn history_discovery_requires_consent_and_an_online_project_and_skips_known_sessions() {
    use syntra_core::records::{SessionHistory, Workspace};
    let (mut e, log) = engine();
    let target = home().target;
    let workspace = Workspace { id: WorkspaceId(1), root: TargetPath { target: target.clone(), path: "/sandbox/project".into() } };
    let workspaces = [workspace.clone()];
    let cancel = Cancellation::default();
    e.effect(Effect::DiscoverHistory { request: 1, workspaces: workspaces.to_vec() });
    assert_eq!(e.pool.depths(), [0; 4]);
    e.settings.discover_cli_history = true;
    e.settings.codex = false;
    let mut cache = import::PreviewCache::default();
    assert!(e.discovery(&workspaces).scan(log.as_ref(), &cancel, &workspaces, &mut cache).unwrap().groups.is_empty());
    assert!(log.host.lock().unwrap().is_empty());
    e.targets.push(target.clone());
    e.connect(target.clone());
    let generation = e.hosts[&target].generation;
    e.host_event(HostEvent::Ready { generation, facts: TargetFacts { os: "linux".into(), registration: Some("fixture-history".into()), user: "mock".into(), home: "/home/mock".into(), distro: Some("Test".into()), ..facts() } });
    let mut foreign = workspace;
    foreign.root.path = "/other".into();
    let groups = e.discovery(&workspaces);
    assert!(groups.scan(log.as_ref(), &cancel, &[foreign], &mut cache).unwrap().groups.is_empty());
    let first = log.history_reads.load(Ordering::Relaxed);
    assert!(first > 0);
    let found = groups.scan(log.as_ref(), &cancel, &workspaces, &mut cache).unwrap().groups;
    let complete = log.history_reads.load(Ordering::Relaxed);
    assert!(complete > first);
    groups.scan(log.as_ref(), &cancel, &workspaces, &mut cache).unwrap();
    assert_eq!(complete, log.history_reads.load(Ordering::Relaxed));
    log.history_modified.store(1, Ordering::Relaxed);
    groups.scan(log.as_ref(), &cancel, &workspaces, &mut cache).unwrap();
    let changed = log.history_reads.load(Ordering::Relaxed);
    assert!(changed > complete);
    *log.history_file.lock().unwrap() = Some(Ok([CLAUDE, b"\n"].concat()));
    groups.scan(log.as_ref(), &cancel, &workspaces, &mut cache).unwrap();
    let resized = log.history_reads.load(Ordering::Relaxed);
    assert!(resized > changed);
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].listing.rows.len(), 1);
    let row = &found[0].listing.rows[0];
    let mut stored = meta(A, ProviderKind::Claude);
    stored.root.target = target;
    let mut source = row.source.clone();
    source.profile = row.lineage.legacy_profiles[0];
    stored.history = Arc::new(SessionHistory { source: Some(source), ..Default::default() });
    e.saved.insert(A, (stored, Resume::default()));
    assert!(e.discovery(&workspaces).scan(log.as_ref(), &cancel, &workspaces, &mut cache).unwrap().groups.is_empty());
    assert_eq!(resized, log.history_reads.load(Ordering::Relaxed));
    assert!(log.commands.lock().unwrap().is_empty());
    for request in [2, 3] {
        for _ in 0..3 {
            e.effect(Effect::DiscoverHistory { request, workspaces: workspaces.to_vec() });
        }
        while !log.ui.lock().unwrap().iter().any(|u| matches!(u,Update::DiscoveredHistory {request:r,..} if *r == request)) {
            e.completed(e.pool.results.recv_timeout(Duration::from_secs(5)).unwrap());
        }
        assert!(log.history_worker.load(Ordering::Relaxed));
        assert_eq!(log.history_reads.load(Ordering::Relaxed), resized + (resized - changed));
    }
}

#[test]
fn import_and_comparison_keep_only_verified_project_attachments_within_the_lookup_budget() {
    let (_, log) = engine();
    let target = Target::wsl("fixture-history", "Test", "mock");
    let project = TargetPath { target: target.clone(), path: "/project".into() };
    let cancel = Cancellation::default();
    let roots = || import::Roots::new(TargetPath { target: target.clone(), path: "/home/mock".into() }, ProviderKind::Claude, log.as_ref(), &cancel).unwrap();
    let mut rows = Vec::new();
    for group in 0..3 {
        let content = (group * 64..((group + 1) * 64).min(129))
            .map(|n| {
                let path = match n {
                    0 => "/project-other/private".to_owned(),
                    1 => "/project/missing".to_owned(),
                    2 => "/project/link".to_owned(),
                    3 => "relative".to_owned(),
                    4 => "/project/../secret".to_owned(),
                    _ => format!("/project/media-{n}"),
                };
                serde_json::json!({"type":"document","source":{"path":path}})
            })
            .collect::<Vec<_>>();
        let row = serde_json::json!({"sessionId":"12345678-1000-4000-8000-000000000001","cwd":"/project-other","uuid":format!("u{group}"),"type":"user","message":{"role":"user","content":content}});
        rows.extend_from_slice(row.to_string().as_bytes());
        rows.push(b'\n');
    }
    *log.history_file.lock().unwrap() = Some(Ok(rows));
    let entry = roots().scan(log.as_ref(), &cancel).unwrap().rows.remove(0);
    let note = syntra_core::phrase!("[Attachment unavailable]", "[Вложение недоступно]");
    for (root, warnings, retained) in [(Some(&project), 6, 123), (None, 129, 0)] {
        let source = roots().for_project(root);
        let (archive, _) = source.load(log.as_ref(), &cancel, &entry).unwrap();
        assert_eq!(archive.warnings, warnings);
        let mut count = 0;
        for (_, record) in archive.records {
            let Record::User { attachments, .. } = record else { panic!("unexpected record") };
            count += attachments.len();
            assert!(attachments.iter().all(|a| a.source.path.starts_with("/project/media-") && a.source.path.as_ref() != "/project/media-128"));
        }
        assert_eq!(count, retained);
        let comparison = source.compare(log.as_ref(), &cancel, A, &entry.source, None).unwrap();
        assert_eq!(comparison.warnings, warnings);
        assert_eq!(comparison.messages.last().unwrap().text, note);
    }
}

#[test]
fn comparing_cli_history_distinguishes_appended_divergent_missing_and_denied_files() {
    use syntra_core::history::{ComparisonIssue as Problem, Difference};
    use syntra_host::proto::{HostError, HostErrorKind};
    let (_, log) = engine();
    let wsl = Target::wsl("fixture-history", "Test", "mock");
    let cancel = Cancellation::default();
    let roots = import::Roots::new(TargetPath { target: wsl, path: "/home/mock".into() }, ProviderKind::Claude, log.as_ref(), &cancel).unwrap();
    let listing = roots.scan(log.as_ref(), &cancel).unwrap();
    let entry = &listing.rows[0];
    let (archive, stamp) = roots.load(log.as_ref(), &cancel, entry).unwrap();
    let compare = || roots.compare(log.as_ref(), &cancel, A, &entry.source, Some(&stamp));
    let legacy = || roots.compare(log.as_ref(), &cancel, A, &entry.source, None);
    let same = compare().unwrap();
    assert_eq!(same.difference, Difference::Identical);
    let mut previous = entry.source.clone();
    previous.profile = entry.lineage.legacy_profiles[0];
    assert_eq!(roots.compare(log.as_ref(), &cancel, A, &previous, Some(&stamp)).unwrap().difference, Difference::Identical);
    assert!(same.messages.is_empty());
    log.history_growing.store(true, Ordering::Relaxed);
    assert_eq!(compare(), Err(Problem::ChangedWhileReading));
    log.history_growing.store(false, Ordering::Relaxed);
    assert_eq!(legacy().unwrap().difference, Difference::Unverified);
    let mut copy = SessionState::new(A, Resume::default());
    for (at, record) in archive.records {
        copy.import_record(at, record);
    }
    copy.finish_import();
    copy.note(50, "Local copy");
    let transcript = copy.transcript();
    *log.history_blocks.lock().unwrap() = (0..transcript.len() as u32).map(|i| transcript.block(syntra_core::transcript::BlockId(i)).unwrap().clone()).collect();
    let older = legacy().unwrap();
    assert_eq!(older.difference, Difference::MessagesOnly);
    assert!(older.messages.is_empty());
    let mut profile = entry.source.clone();
    profile.profile += 1;
    assert_eq!(roots.compare(log.as_ref(), &cancel, A, &profile, Some(&stamp)), Err(Problem::ProfileChanged));
    let extra = r#"{"type":"assistant","uuid":"a3","sessionId":"12345678-1000-4000-8000-000000000001","message":{"role":"assistant","content":"after"}}"#;
    let append = |text: &str| [CLAUDE, b"\n", text.as_bytes(), b"\n"].concat();
    *log.history_file.lock().unwrap() = Some(Ok(append(extra)));
    let more = compare().unwrap();
    assert_eq!(more.difference, Difference::Appended);
    assert_eq!(more.messages.len(), 1);
    assert_eq!(more.messages[0].text, "after");
    assert!(!more.messages[0].user);
    let older = legacy().unwrap();
    assert_eq!(older.difference, Difference::MessagesOnly);
    assert_eq!(older.messages, more.messages);
    let long = extra.replace("after", &"€🦀".repeat(4096));
    *log.history_file.lock().unwrap() = Some(Ok(append(&long)));
    let partial = compare().unwrap();
    assert!(partial.truncated);
    assert_eq!(partial.messages.len(), 1);
    assert!((24 * 1024 - 4..=24 * 1024).contains(&partial.messages[0].text.len()));
    let changed = String::from_utf8(CLAUDE.to_vec()).unwrap().replace("_Answer_", "_Edited_");
    assert_eq!(changed.len(), CLAUDE.len());
    *log.history_file.lock().unwrap() = Some(Ok(changed.into_bytes()));
    let other = compare().unwrap();
    assert_eq!(other.difference, Difference::Diverged);
    assert_eq!(legacy().unwrap().difference, Difference::Diverged);
    assert!(other.messages.iter().any(|m| m.text == "_Edited_"));
    *log.history_file.lock().unwrap() = Some(Ok(append(&extra.replace("000000000001", "000000000002"))));
    assert_eq!(compare(), Err(Problem::IdentityChanged));
    for (kind, expected) in [(HostErrorKind::NotFound, Problem::Missing), (HostErrorKind::PermissionDenied, Problem::Denied), (HostErrorKind::Io, Problem::Unreadable)] {
        *log.history_file.lock().unwrap() = Some(Err(Error::Host(HostError { kind, message: "mock".into() })));
        assert_eq!(compare(), Err(expected));
    }
    assert!(log.store.lock().unwrap().is_empty());
    assert!(log.commands.lock().unwrap().is_empty());
}

#[test]
fn comparing_is_read_only_rechecks_account_and_host_and_never_opens_wsl() {
    use syntra_core::history::ComparisonIssue as Problem;
    use syntra_core::records::SessionHistory;
    let (mut e, log) = engine();
    let target = Target::wsl("fixture-history", "Test", "mock");
    let provider = ProviderKind::Claude;
    let scope = QuotaScope { login: None, provider, target: target.clone() };
    let cancel = Cancellation::default();
    let roots = import::Roots::new(TargetPath { target: target.clone(), path: "/home/mock".into() }, provider, log.as_ref(), &cancel).unwrap();
    let listing = roots.scan(log.as_ref(), &cancel).unwrap();
    let entry = &listing.rows[0];
    let (_, mut stamp) = roots.load(log.as_ref(), &cancel, entry).unwrap();
    let quota = |account: &str| QuotaObservation { account: Some(account.into()), plan: None, availability: QuotaAvailability::Reported, buckets: vec![], coverage: QuotaCoverage::Patch, blocked: None };
    e.quota.observe(scope.clone(), 1, quota("original"));
    stamp.account = e.history_account(&scope);
    let profile = e.quota.profile(&scope);
    let mut stored = meta(A, provider);
    stored.history = Arc::new(SessionHistory { source: Some(entry.source.clone()), import_stamp: Some(stamp), ..Default::default() });
    stored.root.target = target.clone();
    e.saved.insert(A, (stored.clone(), Resume::default()));
    e.effect(Effect::CompareHistory { request: 17, session: A, profile });
    assert!(log.ui.lock().unwrap().iter().any(|u| matches!(u, Update::Compared { request: 17, result: Err(Problem::Offline) })));
    assert!(log.host.lock().unwrap().is_empty());
    e.targets.push(target.clone());
    e.connect(target.clone());
    let generation = e.hosts[&target].generation;
    e.host_event(HostEvent::Ready { generation, facts: TargetFacts { os: "linux".into(), registration: Some("fixture-history".into()), user: "mock".into(), home: "/home/mock".into(), distro: Some("Test".into()), ..facts() } });
    let count = log.store.lock().unwrap().len();
    let during = e.history_check(18, A, profile).unwrap();
    let result = during.compare(log.as_ref(), &cancel);
    assert!(result.as_ref().unwrap().account_verified);
    e.quota.observe(scope.clone(), 2, quota("different"));
    e.finish_comparison(*during, result);
    assert!(log.ui.lock().unwrap().iter().any(|u| matches!(u, Update::Compared { request: 18, result: Err(Problem::AccountChanged) })));
    assert!(matches!(e.history_check(19, A, e.quota.profile(&scope)), Err(Problem::AccountChanged)));
    assert_eq!(log.store.lock().unwrap().len(), count);
    assert_eq!(e.saved[&A].0, stored);
    assert!(log.commands.lock().unwrap().is_empty());
}

#[test]
fn wsl_import_stays_in_its_original_profile_and_ignores_stale_work() {
    let (mut e, log) = engine();
    let wsl = Target::wsl("fixture-history", "Test", "mock");
    let root = TargetPath { target: wsl.clone(), path: "/home/mock".into() };
    let cancel = Cancellation::default();
    let roots = import::Roots::new(root, ProviderKind::Claude, log.as_ref(), &cancel).unwrap();
    let listing = roots.scan(log.as_ref(), &cancel).unwrap();
    assert_eq!(listing.rows.len(), 1);
    let entry = &listing.rows[0];
    assert_eq!(entry.file.target, wsl);
    assert_eq!(entry.count, Some(2));
    let (archive, stamp) = roots.load(log.as_ref(), &cancel, entry).unwrap();
    assert_eq!(stamp.size, CLAUDE.len() as u64);
    assert!(matches!(archive.records[0].1, Record::User { .. }));
    let mut different = entry.as_ref().clone();
    different.file.target = Target::Local;
    assert!(matches!(roots.load(log.as_ref(), &cancel, &different), Err(Error::TargetMismatch)));
    e.effect(Effect::BrowseImport { request: 1, provider: ProviderKind::Claude, target: wsl.clone() });
    let generation = e.hosts[&wsl].generation;
    e.effect(Effect::CancelImport { request: 1 });
    e.lost(generation, DisconnectReason::TargetLost, "offline".into());
    assert!(!log.ui.lock().unwrap().iter().any(|u| matches!(u, Update::ImportFailed { .. } | Update::ImportListing { .. })));
    e.effect(Effect::BrowseImport { request: 2, provider: ProviderKind::Claude, target: wsl.clone() });
    let generation = e.hosts[&wsl].generation;
    e.lost(generation, DisconnectReason::TargetLost, "offline".into());
    assert!(log.ui.lock().unwrap().iter().any(|u| matches!(u, Update::ImportFailed { request: 2, .. })));
    e.settings.claude = false;
    e.effect(Effect::BrowseImport { request: 3, provider: ProviderKind::Claude, target: wsl.clone() });
    assert!(!e.hosts.contains_key(&wsl));
    assert!(log.commands.lock().unwrap().is_empty());
}

#[test]
fn feedback35_wsl_retry_while_saving_then_duplicate_after_commit_keeps_local_session_separate() {
    use syntra_core::records::{SessionHistory, Workspace};
    let (mut e, log) = engine();
    let target = Target::wsl("fixture-history", "Test", "mock");
    let provider = ProviderKind::Claude;
    let cancel = Cancellation::default();
    let roots = import::Roots::new(TargetPath { target: target.clone(), path: "/home/mock".into() }, provider, log.as_ref(), &cancel).unwrap();
    let listing = roots.scan(log.as_ref(), &cancel).unwrap();
    let entry = &listing.rows[0];
    let mut stored = meta(A, provider);
    stored.history = Arc::new(SessionHistory { source: Some(entry.source.clone()), ..Default::default() });
    e.saved.insert(A, (stored, Resume::default()));
    e.targets.push(target.clone());
    e.connect(target.clone());
    let generation = e.hosts[&target].generation;
    e.host_event(HostEvent::Ready { generation, facts: TargetFacts { os: "linux".into(), registration: Some("fixture-history".into()), user: "mock".into(), home: "/home/mock".into(), distro: Some("Test".into()), ..facts() } });
    let load = |request| {
        let (archive, stamp) = roots.load(log.as_ref(), &cancel, entry).unwrap();
        import::Imported { request, project: ProjectId(2), workspace: Workspace { id: WorkspaceId(2), root: TargetPath { target: target.clone(), path: "/home/mock/Мой проект".into() } }, archive, stamp }
    };
    e.import_archive(load(1));
    let ticket = log.ticket(|w| matches!(w, Write::Import { request: 1, .. }));
    e.import_archive(load(2));
    assert!(log.ui.lock().unwrap().iter().any(|u| matches!(u, Update::ImportFailed { request: 2, .. })));
    ack(&mut e, ticket);
    e.import_archive(load(3));
    let updates = log.ui.lock().unwrap();
    assert!(updates.iter().any(|u| matches!(u, Update::Imported{request:1,session:Some(s),..} if s.meta.root.target==target && s.meta.external_id.is_none())));
    assert!(updates.iter().any(|u| matches!(u, Update::Imported { request: 3, session: None, .. })));
    assert_eq!(log.store.lock().unwrap().iter().filter(|(_, w)| matches!(w, Write::Import { .. })).count(), 1);
    assert!(log.commands.lock().unwrap().is_empty());
}

#[test]
fn failed_storage_operations_retain_the_action_and_safe_reason_in_both_languages() {
    use syntra_core::phrase::pick;
    use syntra_ui::effect::StoredSession;
    let (mut e, log) = engine();
    e.write(Write::Icon { project: ProjectId(1), original: Some(vec![1]), source: None, icon: syntra_ui::effect::IconState::None, info: None });
    let ticket = log.ticket(|w| matches!(w, Write::Icon { .. }));
    e.ack(Ack { ticket, result: Err(Error::TooLarge) });
    let session = StoredSession { meta: meta(A, ProviderKind::Codex), revision: 1, blocks: 1, workers: Default::default(), draft: Default::default(), view: Default::default() };
    e.write(Write::Import { request: 91, session: Box::new(session), batches: vec![], warnings: 0 });
    let ticket = log.ticket(|w| matches!(w, Write::Import { .. }));
    let denial = std::io::Error::new(std::io::ErrorKind::PermissionDenied, "private-token");
    e.ack(Ack { ticket, result: Err(syntra_store::Error::from(denial).into()) });
    let updates = log.ui.lock().unwrap();
    assert!(updates.iter().any(|u| matches!(u, Update::Failure { message, .. } if pick(message, true).contains("сохранить значок проекта") && pick(message, false).contains("save the project icon"))));
    let message = updates
        .iter()
        .find_map(|u| match u {
            Update::ImportFailed { request: 91, message } => Some(message),
            _ => None,
        })
        .unwrap();
    assert!(!message.contains("private-token"));
    for (russian, action, reason) in [(true, "импортированный чат", "Нет доступа"), (false, "imported chat", "Access")] {
        let local = pick(message, russian);
        assert!(local.contains(action) && local.contains(reason), "{local}");
    }
}

#[test]
fn finished_agent_history_is_released_after_saving_and_stays_readable() {
    let (mut e, log) = engine();
    let connection = start(&mut e, &log, A, ProviderKind::Codex);
    let agent = |status| Worker { id: "agent".into(), run: 1, kind: WorkerKind::Agent, parent: None, operation: None, title: "agent".into(), role: None, status, started_ms: Some(1), ended_ms: None, summary: None, output_path: None, can_stop: false, can_message: false };
    let scope = || Scope::Worker("agent".into());
    let mut out = Outbox::default();
    out.emit(A, Scope::Foreground, AgentEvent::WorkerUpserted(agent(WorkerStatus::Running)));
    out.emit(A, scope(), AgentEvent::TurnStarted { turn: "t".into(), origin: TurnOrigin::Unknown });
    out.emit(A, scope(), AgentEvent::TextFinished { key: "text".into(), text: "agent result".into() });
    out.emit(A, scope(), AgentEvent::TextDelta { key: "late".into(), text: "par".into() });
    out.emit(A, scope(), AgentEvent::TurnEnded { turn: "t".into(), outcome: TurnOutcome::Completed });
    out.emit(A, Scope::Foreground, AgentEvent::WorkerUpserted(agent(WorkerStatus::Completed)));
    e.route(connection, out);
    advance(&mut e, 8);
    advance(&mut e, 250);
    let held = |e: &Engine| e.sessions[&A].state.stream(&"agent".into()).unwrap().live().count();
    assert_eq!(held(&e), 2);
    let settle = |e: &mut Engine, from: usize| {
        let pending: Vec<_> = log.store.lock().unwrap().iter().skip(from).filter(|(_, write)| matches!(write, Write::Commit(_))).map(|(ticket, _)| *ticket).collect();
        for ticket in pending {
            ack(e, ticket);
        }
        log.store.lock().unwrap().len()
    };
    let written = settle(&mut e, 0);
    assert_eq!(held(&e), 0);
    let mut out = Outbox::default();
    out.emit(A, scope(), AgentEvent::TextFinished { key: "late".into(), text: "partial and the rest".into() });
    e.route(connection, out);
    advance(&mut e, 8);
    advance(&mut e, 250);
    settle(&mut e, written);
    let batches: Vec<_> = log.store.lock().unwrap().iter().filter_map(|(_, write)| if let Write::Commit(batches) = write { Some(batches.clone()) } else { None }).flatten().collect();
    assert_eq!(held(&e), 0);
    let folder = std::env::temp_dir().join(NativeId::unique().as_str());
    std::fs::create_dir(&folder).unwrap();
    let store = syntra_store::Store::open(folder.join("history.sqlite")).unwrap();
    let meta = e.sessions[&A].meta.clone();
    let workspaces = vec![syntra_core::records::Workspace { id: meta.workspace, root: meta.root.clone() }];
    store.create_project(syntra_core::records::Project { id: meta.project, name: "p".into(), workspaces, icon_revision: 0, has_icon: false, collapsed: false, archived: false, order: 1 }).unwrap().wait().unwrap();
    store.create_session(meta).unwrap().wait().unwrap();
    for batch in batches {
        store.commit(vec![batch], |_, _| ()).unwrap().wait().unwrap();
    }
    let saved = store.blocks(A, scope(), 0..2).unwrap().wait().unwrap();
    assert!(matches!(&saved.blocks[0].body, Body::Assistant { text, .. } if text == "agent result"));
    assert!(matches!(&saved.blocks[1].body, Body::Assistant { text, complete: true, .. } if text == "partial and the rest"));
    drop(store);
    std::fs::remove_dir_all(folder).unwrap();
}

#[test]
fn import_last_activity_reads_only_metadata_from_the_tail_of_a_partial_preview() {
    let (_, log) = engine();
    let wsl = Target::wsl("fixture-history", "Test", "mock");
    let cancel = Cancellation::default();
    let roots = import::Roots::new(TargetPath { target: wsl, path: "/home/mock".into() }, ProviderKind::Claude, log.as_ref(), &cancel).unwrap();
    let mut bytes = CLAUDE.to_vec();
    bytes.extend_from_slice(b"\n");
    bytes.extend(std::iter::repeat_n(b' ', 600_000));
    bytes.extend_from_slice(
        br#"
{"type":"assistant","sessionId":"12345678-1000-4000-8000-000000000001","uuid":"last","timestamp":"2026-01-03T10:00:00.123Z","message":{"role":"assistant","content":"Tail answer"}}
"#,
    );
    *log.history_file.lock().unwrap() = Some(Ok(bytes));
    let listing = roots.scan(log.as_ref(), &cancel).unwrap();
    let row = &listing.rows[0];
    assert_eq!(row.count, None);
    assert_eq!(row.at_ms, 1767261600123);
    assert_eq!(row.last_activity_ms, 1767434400123);
    let (archive, _) = roots.load(log.as_ref(), &cancel, row).unwrap();
    assert_eq!(archive.preview.at_ms, row.at_ms);
    assert_eq!(archive.preview.last_activity_ms, row.last_activity_ms);
}
