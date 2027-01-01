#![allow(clippy::unwrap_used)]

use serde_json::{json, Value};
use std::fs;
use syntra_core::{
    event::{AcpAgent, ProviderKind, Scope},
    ids::{NativeId, SessionId},
    layout::Layout,
    records::{DefaultModel, QwenDaemonMode},
    statistics::{Dataset, Dimension, Query, Range, Task},
    target::Target,
};
use syntra_store::Store;

const SESSION: SessionId = SessionId(3);
const EXTERNAL: &str = "12345678-1000-4000-8000-000000000001";

#[test]
fn qwen_native_keeps_the_acp_storage_key_and_does_not_change_fresh_defaults() {
    let provider = ProviderKind::Qwen;
    assert_eq!(provider, ProviderKind::Acp(AcpAgent::Qwen));
    assert_eq!(serde_json::to_value(provider).unwrap(), "qwen");
    assert_eq!(postcard::to_stdvec(&provider).unwrap(), [3]);
    assert_eq!(postcard::from_bytes::<ProviderKind>(&[3]).unwrap(), provider);
    assert!(!provider.uses_acp());
    assert_eq!(ProviderKind::all_providers().filter(|p| *p == provider).count(), 1);
    let settings = syntra_core::records::Settings::default();
    assert!(!settings.enabled(provider));
    assert_ne!(settings.preferred_provider(), Some(provider));
    assert_eq!(settings.qwen_daemon, QwenDaemonMode::Auto);
}

#[test]
fn qwen_legacy_catalog_reopens_without_losing_tabs_or_duplicating_usage_and_exports() {
    let dir = std::env::temp_dir().join(format!("syntra-qwen-upgrade-{}", NativeId::unique().as_str()));
    fs::create_dir(&dir).unwrap();
    let path = dir.join("legacy.sqlite");
    fs::write(&path, include_bytes!("fixtures/v0.6.0.sqlite3")).unwrap();
    let sql = rusqlite::Connection::open(&path).unwrap();
    let bytes = sql.query_row("SELECT meta FROM sessions WHERE id=3", [], |row| row.get::<_, Vec<u8>>(0)).unwrap();
    let mut meta: Value = serde_json::from_slice(&bytes).unwrap();
    meta["provider"] = json!("qwen");
    meta["external_id"] = json!(EXTERNAL);
    meta["settings"]["model"] = json!("session-model");
    meta["titled_by_user"] = json!(true);
    meta["archived"] = json!(true);
    meta["pinned"] = json!(true);
    sql.execute("UPDATE sessions SET provider='Qwen Code', external_id=?, meta=? WHERE id=3", (EXTERNAL, serde_json::to_vec(&meta).unwrap())).unwrap();
    let settings = json!({
        "acp":["qwen","kimi"], "preferred":"qwen", "last_import_provider":"qwen",
        "provider_paths":[["qwen","local","/opt/qwen"],["kimi","local","/custom/kimi"]],
        "provider_defaults":{"qwen":{"model":{"id":"user-model"},"effort":null}},
        "project_models":[{"provider":"qwen","target":"local","project":1,"model":"project-model","effort":null}]
    });
    sql.execute("INSERT INTO settings(id,data) VALUES(1,?)", [serde_json::to_vec(&settings).unwrap()]).unwrap();
    let mut layout = Layout::new();
    let tab = layout.open_tab(layout.focused(), 0).unwrap();
    layout.set_session(tab, Some(SESSION)).unwrap();
    layout.pin(tab, true).unwrap();
    sql.execute("INSERT INTO layouts(window,data) VALUES(9,?)", [serde_json::to_vec(&layout).unwrap()]).unwrap();
    for block in [2, 4, 5] {
        let bytes = sql.query_row("SELECT data FROM statistics WHERE session=3 AND block=?", [block], |row| row.get::<_, Vec<u8>>(0)).unwrap();
        let ((prompt, session, project, index, provider), rest) = postcard::take_from_bytes::<(Option<bool>, u64, u64, u32, ProviderKind)>(&bytes).unwrap();
        assert_eq!(provider, ProviderKind::Claude);
        let mut legacy = postcard::to_stdvec(&(prompt, session, project, index, 3u8)).unwrap();
        legacy.extend_from_slice(rest);
        sql.execute("UPDATE statistics SET data=? WHERE session=3 AND block=?", (legacy, block)).unwrap();
    }
    drop(sql);
    let qwen = ProviderKind::Qwen;
    for (pass, mode) in [QwenDaemonMode::Auto, QwenDaemonMode::Managed, QwenDaemonMode::Existing].into_iter().enumerate() {
        let (db, snapshot) = Store::open_catalog(&path).unwrap();
        assert!(snapshot.unreadable_sessions.is_empty() && !snapshot.recovered_settings);
        assert_eq!(snapshot.sessions.len(), 1);
        assert_eq!(snapshot.layouts[0].1.session_tab(SESSION), Some(tab));
        assert!(snapshot.layouts[0].1.tab(tab).unwrap().pinned);
        let mut settings = snapshot.settings;
        assert_eq!(settings.qwen_daemon, mode);
        assert_eq!(settings.preferred_provider(), Some(qwen));
        assert_eq!(settings.last_import_provider, Some(qwen));
        assert_eq!(settings.enabled_providers().filter(|p| *p == qwen).count(), 1);
        assert_eq!(settings.provider_path(qwen, &Target::Local), Some("/opt/qwen"));
        assert_eq!(settings.provider_path(ProviderKind::Acp(AcpAgent::Kimi), &Target::Local), Some("/custom/kimi"));
        assert_eq!(settings.defaults(qwen).model, DefaultModel::Id("user-model".into()));
        let chat = &snapshot.sessions[0];
        assert_eq!(settings.project_model(&chat.meta).unwrap().model, "project-model");
        assert_eq!(chat.meta.settings.model.as_deref(), Some("session-model"));
        assert_eq!(chat.meta.provider, qwen);
        assert!(!chat.meta.history.qwen_native);
        assert_eq!(chat.meta.external_id.as_ref().unwrap().as_str(), EXTERNAL);
        assert!(chat.meta.titled_by_user && chat.meta.archived && chat.meta.pinned);
        assert_eq!(chat.meta.title, "Example chat");
        assert_eq!(chat.draft.text, "unsent");
        assert_eq!(chat.draft.queued.iter().map(|q| q.message.as_str()).collect::<Vec<_>>(), ["second", "first"]);
        assert_eq!(chat.draft.queued[0].draft.attachments[0], chat.draft.attachments[0]);
        assert_eq!(chat.draft.queued[1].answers.as_ref().unwrap().pairs[0].answer, "Dark");
        assert_eq!(chat.failure, Some(syntra_core::failure::FailureKind::Quota));
        assert_eq!(db.blocks(SESSION, Scope::Foreground, 0..chat.blocks).unwrap().wait().unwrap().blocks.len(), 6);
        let mut query = Query { range: Range::All, ..Default::default() };
        query.filters.insert(Dimension::Provider, [qwen.label().to_string()].into());
        let report = db.statistics(&query, &Task::Load, || false).unwrap();
        assert_eq!(report.providers.len(), 1);
        assert_eq!(report.providers[qwen.label()].totals, report.total);
        let total = report.total;
        assert_eq!((total.turns, total.failures, total.tokens), (3, 1, Some(1280)));
        assert_eq!((total.input, total.output, total.cached, total.written), (Some(1200), Some(80), Some(300), Some(40)));
        let export = dir.join(format!("turns-{pass}.json"));
        db.statistics(&query, &Task::Export(export.clone(), Dataset::Turns), || false).unwrap();
        let data: Value = serde_json::from_slice(&fs::read(export).unwrap()).unwrap();
        let rows = data["rows"].as_array().unwrap();
        assert_eq!(rows.len(), 3);
        assert!(rows.iter().all(|row| row["provider"] == "qwen" && row["session"] == 3));
        assert_eq!(rows.iter().filter_map(|row| row["tokens"].as_u64()).collect::<Vec<_>>(), [1280]);
        settings.qwen_daemon = if pass == 0 { QwenDaemonMode::Managed } else { QwenDaemonMode::Existing };
        db.save_settings(settings).unwrap().wait().unwrap();
    }
    fs::remove_dir_all(dir).unwrap();
}
