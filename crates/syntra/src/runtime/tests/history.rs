use super::*;
use syntra_host::proto::{DirEntry, FileStat, Payload};
use syntra_core::history::Record;

const FILE: &str = "12345678-1000-4000-8000-000000000001.jsonl";
const CLAUDE: &[u8] = include_bytes!("../../../../syntra-providers/fixtures/claude/history.jsonl");
const ROOT: &str = "/home/mock/.claude/projects";

pub(super) fn reply(request: Request) -> Result<Reply> {
    let directory = format!("{ROOT}/-project");
    let file = format!("{directory}/{FILE}");
    Ok(match request {
        Request::Stat { path, base: None } if path == ROOT || path == directory || path == file => Reply::Stat(FileStat { directory: path != file, path, size: CLAUDE.len() as u64, modified_ms: 0 }),
        Request::List { path, .. } if path == ROOT || path == directory => {
            let folder = path == ROOT;
            let name = if folder { "-project" } else { FILE };
            Reply::Entries { entries: vec![DirEntry { name: name.into(), directory: folder, size: CLAUDE.len() as u64 }], truncated: false }
        }
        Request::Read { path, offset, .. } if path == file => {
            let start = offset as usize;
            Reply::Bytes { bytes: Payload(CLAUDE[start..(start + 57).min(CLAUDE.len())].to_vec()), total: CLAUDE.len() as u64 }
        }
        other => panic!("unexpected history access: {other:?}"),
    })
}

#[test]
fn wsl_import_stays_in_its_original_profile_and_ignores_stale_work() {
    let (mut e, log) = engine();
    let wsl = Target::wsl("fixture-history", "Test", "mock");
    let root = TargetPath { target: wsl.clone(), path: "/home/mock".into() };
    let roots = import::Roots::new(root, ProviderKind::Claude).unwrap();
    let cancel = Cancellation::default();
    let listing = roots.scan(log.as_ref(), &cancel).unwrap();
    assert_eq!(listing.rows.len(), 1);
    let entry = &listing.rows[0];
    assert_eq!(entry.file.target, wsl);
    assert_eq!(entry.count, Some(2));
    let archive = roots.load(log.as_ref(), &cancel, entry).unwrap();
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
