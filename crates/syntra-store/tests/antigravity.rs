#![allow(clippy::unwrap_used)]

use serde_json::{json, Value};
use std::fs;
use syntra_core::{
    event::{AcpAgent, ProviderKind, Scope},
    ids::SessionId,
    statistics::{Query, Range, Task},
    target::Target,
};
use syntra_store::Store;

#[test]
fn stored_provider_keys_and_statistics_discriminants_stay_stable() {
    let keys = ["claude", "codex", "open_code", "qwen", "kimi", "vibe", "antigravity", "devin", "grok", "mimo", "mini_max", "deep_seek", "muse", "zcode"];
    for (index, key) in keys.into_iter().enumerate() {
        let provider: ProviderKind = serde_json::from_value(json!(key)).unwrap();
        assert_eq!(postcard::to_stdvec(&provider).unwrap(), [index as u8]);
        assert_eq!(postcard::from_bytes::<ProviderKind>(&[index as u8]).unwrap(), provider);
        assert_eq!(serde_json::to_value(provider).unwrap(), key);
        assert_eq!(ProviderKind::all_providers().filter(|p| *p == provider).count(), 1);
    }
}

#[test]
fn antigravity_preview_catalog_and_usage_open_twice_with_unchanged_identity() {
    let dir = std::env::temp_dir().join(format!("syntra-upgrade-{}", SessionId::fresh().0));
    fs::create_dir(&dir).unwrap();
    let path = dir.join("legacy.sqlite");
    fs::write(&path, include_bytes!("fixtures/v0.6.0.sqlite3")).unwrap();
    let db = rusqlite::Connection::open(&path).unwrap();
    let bytes = db.query_row("SELECT meta FROM sessions WHERE id=3", [], |row| row.get::<_, Vec<u8>>(0)).unwrap();
    let mut meta: Value = serde_json::from_slice(&bytes).unwrap();
    meta["provider"] = json!("antigravity");
    meta["external_id"] = json!("stable-session");
    meta["titled_by_user"] = json!(true);
    meta["pinned"] = json!(true);
    meta["archived"] = json!(true);
    db.execute("UPDATE sessions SET provider='Antigravity CLI',external_id='stable-session',meta=? WHERE id=3", [serde_json::to_vec(&meta).unwrap()]).unwrap();
    let settings = json!({
        "acp":["antigravity","qwen"], "preferred":"codex","codex":true,
        "provider_paths":[["antigravity","local","/opt/agy"],["qwen","local","/custom/agy"]],
        "project_models":[{"provider":"antigravity","target":"local","project":1,"model":"saved-model","effort":null}],
        "last_import_provider":"antigravity"
    });
    db.execute("INSERT INTO settings(id,data) VALUES(1,?)", [serde_json::to_vec(&settings).unwrap()]).unwrap();
    for block in [2, 4, 5] {
        let bytes = db.query_row("SELECT data FROM statistics WHERE session=3 AND block=?", [block], |row| row.get::<_, Vec<u8>>(0)).unwrap();
        let ((prompt, session, project, index, provider), rest) = postcard::take_from_bytes::<(Option<bool>, u64, u64, u32, ProviderKind)>(&bytes).unwrap();
        assert_eq!(provider, ProviderKind::Claude);
        let mut legacy = postcard::to_stdvec(&(prompt, session, project, index, 6u8)).unwrap();
        legacy.extend_from_slice(rest);
        db.execute("UPDATE statistics SET data=? WHERE session=3 AND block=?", (legacy, block)).unwrap();
    }
    drop(db);
    for pass in 0..2 {
        let (db, snapshot) = Store::open_catalog(&path).unwrap();
        assert_eq!(snapshot.sessions.len(), 1);
        assert!(snapshot.unreadable_sessions.is_empty() && !snapshot.recovered_settings);
        let settings = snapshot.settings;
        let agy = ProviderKind::Antigravity;
        assert_eq!(postcard::to_stdvec(&agy).unwrap(), [6]);
        assert_eq!(serde_json::to_value(agy).unwrap(), "antigravity");
        assert_eq!(settings.enabled_providers().filter(|p| *p == agy).count(), 1);
        assert!(settings.antigravity);
        assert_eq!(settings.acp, [AcpAgent::Qwen].into());
        if pass == 0 {
            db.save_settings(settings.clone()).unwrap().wait().unwrap();
        }
        assert_eq!(settings.preferred, ProviderKind::Codex);
        assert_eq!(settings.last_import_provider, Some(agy));
        assert_eq!(settings.provider_path(agy, &Target::Local), Some("/opt/agy"));
        assert_eq!(settings.provider_path(ProviderKind::Acp(AcpAgent::Qwen), &Target::Local), Some("/custom/agy"));
        assert_eq!(settings.project_models[0].model, "saved-model");
        let chat = &snapshot.sessions[0];
        assert_eq!(chat.meta.provider, agy);
        assert_eq!(chat.meta.external_id.as_ref().unwrap().as_str(), "stable-session");
        assert!(chat.meta.titled_by_user && chat.meta.archived && chat.meta.pinned);
        assert_eq!(chat.meta.title, "Example chat");
        assert_eq!(chat.draft.text, "unsent");
        assert_eq!(chat.draft.queued.iter().map(|q| q.message.as_str()).collect::<Vec<_>>(), ["second", "first"]);
        assert_eq!(chat.draft.queued[0].draft.attachments[0], chat.draft.attachments[0]);
        assert_eq!(db.blocks(SessionId(3), Scope::Foreground, 0..chat.blocks).unwrap().wait().unwrap().blocks.len(), 6);
        let report = db.statistics(&Query { range: Range::All, ..Default::default() }, &Task::Load, || false).unwrap();
        assert_eq!((report.total.turns, report.total.failures, report.total.tokens), (3, 1, Some(1280)));
        assert_eq!(report.providers.len(), 1);
        assert!(report.providers.contains_key(agy.label()));
    }
    let db = rusqlite::Connection::open(&path).unwrap();
    let saved = db.query_row("SELECT data FROM settings WHERE id=1", [], |row| row.get::<_, Vec<u8>>(0)).unwrap();
    let saved: Value = serde_json::from_slice(&saved).unwrap();
    assert_eq!(saved["antigravity"], true);
    assert_eq!(saved["acp"], json!(["qwen"]));
    drop(db);
    fs::remove_dir_all(dir).unwrap();
}
