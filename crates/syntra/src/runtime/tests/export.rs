use super::*;
use crate::library::Shelf;
use std::fs;
use syntra_core::history::Record;
use syntra_core::records::{Project, Workspace};
use syntra_ui::effect::{ExportChat, ExportResult};

#[test]
fn export_checks_every_page_and_never_replaces_a_concurrent_file() {
    let dir = std::env::temp_dir().join(format!("syntra-export-{}", NativeId::unique().as_str()));
    fs::create_dir(&dir).unwrap();
    let path = dir.join("chat.md");
    let store = syntra_store::Store::open(dir.join("db")).unwrap();
    let m = meta(A, ProviderKind::Codex);
    let p = Project { id: m.project, name: "Test".into(), workspaces: vec![Workspace { id: m.workspace, root: m.root.clone() }], collapsed: false, archived: false, order: 0, icon_revision: 0, has_icon: false };
    store.create_project(p).unwrap().wait().unwrap();
    store.create_session(m).unwrap().wait().unwrap();
    let mut state = SessionState::new(A, Default::default());
    for i in 0..140 {
        state.import_record(i, Record::User { key: format!("msg-{i}").into(), text: format!("Текст {i}").into(), attachments: vec![] });
    }
    let marker = r#"::browser-complete{title="Браузер проверен"}"#;
    state.import_record(141, Record::Assistant { key: "browser".into(), text: marker.into() });
    state.import_record(142, Record::User { key: "literal".into(), text: marker.into(), attachments: vec![] });
    let long = format!("{}\n::browser-complete{{title=\"Длинная проверка\"}}", "x".repeat(syntra_store::CHUNK_SIZE - 10));
    state.import_record(143, Record::Assistant { key: "long".into(), text: long });
    state.finish_import();
    store.commit(vec![state.take_batch().unwrap()], |_, _| {}).unwrap().wait().unwrap();
    let saved = store.load(A).unwrap().wait().unwrap();
    let spec = ExportChat { session: A, revision: saved.revision, blocks: saved.blocks, russian: true };
    let shelf = Shelf::new(&store);
    let mut at = 0;
    let cancelled = shelf.write_chat(spec, &path, || {
        at += 1;
        if at == 264 {
            Err(Error::Cancelled)
        } else {
            Ok(())
        }
    });
    assert_eq!(cancelled.unwrap_err().result(), ExportResult::Cancelled);
    assert!(!path.exists());
    assert_eq!(shelf.export_chat(ExportChat { blocks: 1, ..spec }, &path, &Cancellation::default()), ExportResult::Incomplete);
    assert!(!path.exists());
    assert_eq!(shelf.export_chat(spec, &dir.join("wrong.ext"), &Cancellation::default()), ExportResult::InvalidPath);
    assert_eq!(shelf.export_chat(spec, &dir.join("missing").join("export.md"), &Cancellation::default()), ExportResult::MissingDirectory);
    assert_eq!(shelf.export_chat(ExportChat { session: SessionId::fresh(), ..spec }, &path, &Cancellation::default()), ExportResult::HistoryRead);
    let mut calls = 0;
    let raced = shelf.write_chat(spec, &path, || {
        calls += 1;
        if calls == 4 {
            fs::write(&path, "other")?;
        }
        Ok(())
    });
    assert_eq!(raced.unwrap(), ExportResult::Exists);
    assert_eq!(fs::read_to_string(&path).unwrap(), "other");
    let readable = dir.join("readable.md");
    shelf.write_chat(spec, &readable, || Ok(())).unwrap();
    let rendered = fs::read_to_string(&readable).unwrap();
    assert_eq!(rendered.matches(marker).count(), 1);
    assert_eq!(rendered.matches("Браузер проверен").count(), 2);
    let hits = store.search("Браузер проверен", 10).unwrap().wait().unwrap();
    assert!(hits.iter().any(|h| h.excerpt == "Браузер проверен"));
    assert!(hits.iter().any(|h| h.excerpt == marker));
    let hits = store.search("Длинная проверка", 10).unwrap().wait().unwrap();
    assert!(hits.iter().any(|h| h.excerpt.contains("Длинная проверка") && !h.excerpt.contains("browser-complete")));
    let stale = dir.join("stale.md");
    let mut checks = 0;
    let changed = shelf.write_chat(spec, &stale, || {
        checks += 1;
        if checks == 5 {
            state.note(151, "changed");
            store.commit(vec![state.take_batch().unwrap()], |_, _| {}).unwrap().wait().unwrap();
        }
        Ok(())
    });
    assert_eq!(changed.unwrap(), ExportResult::Incomplete);
    assert!(!stale.exists());
    assert!(!fs::read_dir(&dir).unwrap().any(|e| e.unwrap().file_name().to_string_lossy().ends_with(".partial")));
    drop(shelf);
    drop(store);
    fs::remove_dir_all(dir).unwrap();
}
