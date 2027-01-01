#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod stage;
#[path = "stage/history_samples.rs"]
mod history_samples;
use std::fs;
use stage::*;
use syntra_core::event::{AcpAgent, ProviderKind};
use syntra_gfx::a11y::Role;
use syntra_gfx::input::{MouseButton, Key, Mods};

#[test]
fn feedback35_acp_histories_are_read_only_imported_without_cli_or_live_owner() {
    let shop = Workshop::new();
    let root = shop.0.join("Профиль CLI");
    let samples = history_samples::SAMPLES;
    for (_, path, text) in samples {
        let path = root.join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }
    // SAFETY: This single-test binary sets its own isolated CLI profile before starting any threads.
    unsafe {
        for name in ["QWEN_RUNTIME_DIR", "QWEN_HOME", "KIMI_CODE_HOME", "VIBE_HOME"] {
            std::env::set_var(name, &root);
        }
    }
    shop.use_provider_defaults();
    let db = shop.0.join("data/syntra.db");
    {
        let store = syntra_store::Store::open(&db).unwrap();
        let mut settings = store.snapshot().unwrap().wait().unwrap().settings;
        settings.acp.extend(samples.map(|(a, _, _)| a));
        store.save_settings(settings).unwrap().wait().unwrap();
    }
    let mut s = shop.start(false, 1366, 950, 1.);
    let point = center(s.node(Role::TreeItem, "Orchard").bounds);
    s.press(point, MouseButton::Right);
    s.release(point, MouseButton::Right);
    s.click(Role::MenuItem, "Import conversations");
    for (agent, path, data) in samples {
        s.import_provider(agent.label());
        let title = match agent {
            AcpAgent::Qwen => "Qwen example",
            AcpAgent::Kimi => "Kimi example",
            _ => "Vibe example",
        };
        s.wait("one saved chat", |t| count(t, Role::ToggleButton, title) == 1);
        s.click(Role::ToggleButton, title);
        if agent == AcpAgent::Qwen {
            s.shot("qwen-import-selected");
        }
        s.click(Role::Button, "Import selected");
        s.wait_text("1 imported");
        assert_eq!(fs::read_to_string(root.join(path)).unwrap(), data);
        if agent == AcpAgent::Kimi && std::env::var_os("SYNTRA_SHOTS").is_some() {
            s.shot("feedback35-kimi");
        }
    }
    s.key(Key::Escape, Mods::NONE);
    s.close();
    let store = syntra_store::Store::open(db).unwrap();
    let snapshot = store.snapshot().unwrap().wait().unwrap();
    for (agent, _, _) in samples {
        let cloned = snapshot.sessions.iter().find(|s| s.meta.provider == ProviderKind::Acp(agent) && s.meta.history.source.is_some()).unwrap();
        assert_eq!(cloned.blocks, 3);
        assert!(cloned.meta.external_id.is_none());
        assert_eq!(cloned.meta.settings.permissions, syntra_core::command::PermissionMode::Ask);
    }
}
