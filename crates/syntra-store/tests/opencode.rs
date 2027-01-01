#![allow(clippy::unwrap_used)]
use serde_json::{json, Value};
use std::fs;
use syntra_core::{
    event::{AcpAgent, ProviderKind, Scope},
    ids::{NativeId, SessionId},
    records::{DefaultModel, OpenCodeServer, Settings},
    target::Target,
};
use syntra_store::Store;

#[test]
fn legacy_opencode_reopens_once_per_id_and_preserves_user_choices() {
    let provider = ProviderKind::Acp(AcpAgent::OpenCode);
    assert_eq!(serde_json::to_value(provider).unwrap(), "open_code");
    assert_eq!(postcard::to_stdvec(&provider).unwrap(), [2]);
    assert_eq!(ProviderKind::all_providers().filter(|p| p.is_opencode()).count(), 1);
    assert!(!provider.uses_acp());
    assert!(!Settings::default().enabled(provider));
    let dir = std::env::temp_dir().join(format!("syntra-oc-upgrade-{}", NativeId::unique().as_str()));
    fs::create_dir(&dir).unwrap();
    let path = dir.join("legacy.sqlite");
    fs::write(&path, include_bytes!("fixtures/v0.6.0.sqlite3")).unwrap();
    let sql = rusqlite::Connection::open(&path).unwrap();
    let bytes = sql.query_row("SELECT meta FROM sessions WHERE id=3", [], |row| row.get::<_, Vec<u8>>(0)).unwrap();
    let mut meta: Value = serde_json::from_slice(&bytes).unwrap();
    meta["provider"] = json!("open_code");
    meta["external_id"] = json!("ses_preview");
    meta["settings"]["model"] = json!("legacy/model");
    meta["pinned"] = json!(true);
    sql.execute("UPDATE sessions SET provider='OpenCode', external_id='ses_preview', meta=? WHERE id=3", [serde_json::to_vec(&meta).unwrap()]).unwrap();
    let settings = json!({
        "acp":["open_code","kimi"], "preferred":"open_code",
        "provider_paths":[["open_code","local","/opt/opencode"],["kimi","local","/opt/kimi"]],
        "provider_defaults":{"open_code":{"model":{"id":"backend/model"},"effort":null}}
    });
    sql.execute("INSERT INTO settings(id,data) VALUES(1,?)", [serde_json::to_vec(&settings).unwrap()]).unwrap();
    drop(sql);
    let backup = dir.join("pre-upgrade.sqlite");
    fs::copy(&path, &backup).unwrap();
    for mode in [OpenCodeServer::Auto, OpenCodeServer::Managed] {
        let (db, snapshot) = Store::open_catalog(&path).unwrap();
        assert!(snapshot.unreadable_sessions.is_empty() && !snapshot.recovered_settings);
        assert_eq!(snapshot.sessions.len(), 1);
        let mut settings = snapshot.settings;
        assert_eq!(settings.opencode_server, mode);
        assert_eq!(settings.preferred_provider(), Some(provider));
        assert_eq!(settings.provider_path(provider, &Target::Local), Some("/opt/opencode"));
        assert_eq!(settings.provider_path(ProviderKind::Acp(AcpAgent::Kimi), &Target::Local), Some("/opt/kimi"));
        assert_eq!(settings.defaults(provider).model, DefaultModel::Id("backend/model".into()));
        let chat = &snapshot.sessions[0];
        assert_eq!(chat.meta.provider, provider);
        assert_eq!(chat.meta.external_id.as_ref().unwrap().as_str(), "ses_preview");
        assert_eq!(chat.meta.settings.model.as_deref(), Some("legacy/model"));
        assert!(chat.meta.pinned);
        assert_eq!(chat.draft.text, "unsent");
        assert_eq!(chat.draft.queued.iter().map(|q| q.message.as_str()).collect::<Vec<_>>(), ["second", "first"]);
        assert_eq!(db.blocks(SessionId(3), Scope::Foreground, 0..chat.blocks).unwrap().wait().unwrap().blocks.len(), 6);
        settings.opencode_server = OpenCodeServer::Managed;
        db.save_settings(settings).unwrap().wait().unwrap();
    }
    let sql = rusqlite::Connection::open(&path).unwrap();
    use syntra_core::transcript::{Body, Delivery};
    let user = Body::User { key: "interrupted".into(), text: "example".into(), attachments: vec![], steering: false, delivery: Delivery::Accepted, answers: None };
    let partial = Body::Assistant { key: "oc:ses_preview:msg_a:prt_a".into(), text: "part".into(), complete: false, duration_ms: None, summary: None };
    sql.execute("DELETE FROM finished_turns WHERE session=3 AND next_block>3", []).unwrap();
    sql.execute("UPDATE sessions SET turn_open=1 WHERE id=3", []).unwrap();
    sql.execute("UPDATE blocks SET kind=0,body=? WHERE session=3 AND block=4", [postcard::to_stdvec(&(7u8, user)).unwrap()]).unwrap();
    sql.execute("UPDATE blocks SET kind=1,body=?,pending=1 WHERE session=3 AND block=5", [postcard::to_stdvec(&(7u8, partial)).unwrap()]).unwrap();
    drop(sql);
    let (db, snapshot) = Store::open_catalog(&path).unwrap();
    let interrupted = &snapshot.sessions[0];
    assert!(interrupted.interrupted);
    let resume = interrupted.meta.history.opencode_recovery.as_ref().unwrap();
    assert_eq!(resume.external.as_str(), "ses_preview");
    assert_eq!(resume.replies.len(), 1);
    assert_eq!(resume.message.as_str(), "interrupted");
    assert_eq!(resume.replies[0].block.0, 5);
    assert!(!resume.replies[0].complete);
    drop(db);
    let restored = dir.join("rollback.sqlite");
    fs::copy(&backup, &restored).unwrap();
    let sql = rusqlite::Connection::open_with_flags(&restored, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
    let settings: Vec<u8> = sql.query_row("SELECT data FROM settings WHERE id=1", [], |r| r.get(0)).unwrap();
    assert_eq!(serde_json::from_slice::<Value>(&settings).unwrap()["preferred"], "open_code");
    assert_eq!(sql.query_row("SELECT count(*) FROM finished_turns WHERE session=3", [], |r| r.get::<_, usize>(0)).unwrap(), 3);
    assert_eq!(sql.query_row("PRAGMA integrity_check", [], |r| r.get::<_, String>(0)).unwrap(), "ok");
    drop(sql);
    let (_db, snapshot) = Store::open_catalog(&restored).unwrap();
    assert_eq!(snapshot.settings.opencode_server, OpenCodeServer::Auto);
    assert!(snapshot.sessions[0].meta.history.opencode_recovery.is_none());
    drop(_db);
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn opencode_management_keeps_agent_text_and_memory_settings_in_their_environment() {
    use syntra_core::opencode::{Instruction, Local};
    let mut settings = Settings::default();
    let linux = Target::wsl("test-guid", "Ubuntu", "dev");
    settings.opencode.local.push(Local { target: linux.clone(), port: 19473, minutes: Some(0) });
    settings.opencode.instructions.push(Instruction { target: Target::Local, agent: "plan".into(), text: "Summarize first.".into() });
    let saved = serde_json::to_vec(&settings).unwrap();
    let restored: Settings = serde_json::from_slice(&saved).unwrap();
    assert_eq!(restored.opencode, settings.opencode);
    assert_eq!(restored.opencode.endpoint(&linux).minutes, Some(0));
    assert_eq!(restored.opencode.endpoint(&Target::Local).minutes, None);
    assert_eq!(restored.opencode.instruction(&linux, Some("plan")), None);
    assert_eq!(restored.opencode.instruction(&Target::Local, Some("build")), None);
    assert_eq!(restored.opencode.instruction(&Target::Local, Some("plan")), Some("Summarize first."));
}
