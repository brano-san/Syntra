#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod stage;

use stage::*;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use syntra_core::event::{AcpAgent, ProviderKind, Scope};
use syntra_core::target::Target;
use syntra_core::transcript::Body;
use syntra_gfx::a11y::Role;
use syntra_gfx::input::{Event, Key, Mods};
use syntra_store::Store;

fn start(shop: &Workshop, cli: &Path) -> Stage {
    shop.use_provider_defaults();
    {
        let store = Store::open(shop.0.join("data/syntra.db")).unwrap();
        let mut settings = store.snapshot().unwrap().wait().unwrap().settings;
        settings.claude = false;
        settings.codex = false;
        settings.acp.insert(AcpAgent::Qwen);
        settings.preferred = ProviderKind::Qwen;
        settings.provider_paths.push((ProviderKind::Qwen, Target::Local, cli.to_str().unwrap().into()));
        settings.auto_updates = false;
        settings.discover_cli_history = false;
        store.save_settings(settings).unwrap().wait().unwrap();
    }
    let mut stage = shop.start(false, 1366, 950, 1.);
    stage.event(Event::ReducedMotion(true));
    stage
}

fn wait(stage: &mut Stage, text: &str) {
    let deadline = Instant::now() + Duration::from_secs(45);
    loop {
        stage.step(Duration::from_millis(25));
        let tree = stage.tree();
        if tree.nodes.iter().any(|node| shows(node, text)) && !has(&tree, Role::Button, "Stop") {
            return;
        }
        if Instant::now() > deadline {
            stage.shot("qwen-import-timeout");
            panic!("timeout waiting for {text}\n{}", describe(&tree));
        }
    }
}

#[test]
#[ignore = "requires scripts/qwen-stage.py --history with a private npm CLI and a loopback model"]
fn qwen_http_history_preserves_source_and_live_chat() {
    let node = PathBuf::from(std::env::var_os("SYNTRA_TEST_NODE").unwrap());
    let cli = PathBuf::from(std::env::var_os("SYNTRA_TEST_QWEN_CLI").unwrap());
    assert!(node.is_absolute() && cli.is_absolute() && node.is_file() && cli.is_file());
    let base = std::env::var("OPENAI_BASE_URL").unwrap();
    assert!(base.strip_prefix("http://127.0.0.1:").and_then(|s| s.strip_suffix("/v1")).and_then(|s| s.parse::<u16>().ok()).is_some_and(|p| p > 0));
    let shop = Workshop::new();
    let profile = shop.0.join(".qwen");
    std::fs::create_dir(&profile).unwrap();
    let config = serde_json::json!({
        "security":{"auth":{"selectedType":"openai"}},
        "model":{"name":"local-test"},
        "telemetry":{"enabled":false},
        "modelProviders":{"openai":[{"id":"local-test","name":"Local test","baseUrl":base,"envKey":"OPENAI_API_KEY"}]}
    });
    std::fs::write(profile.join("settings.json"), serde_json::to_vec(&config).unwrap()).unwrap();
    let path = std::env::join_paths([shop.0.join(".local/bin").as_path(), node.parent().unwrap()]).unwrap();
    // SAFETY: This isolated single-test binary sets a disposable profile before starting the application.
    unsafe {
        std::env::set_var("PATH", path);
        std::env::set_var("QWEN_HOME", &profile);
        std::env::set_var("QWEN_RUNTIME_DIR", &profile);
        std::env::set_var("OPENAI_MODEL", "local-test");
        std::env::set_var("OPENAI_API_KEY", "local-only-test");
    }
    let mut first = start(&shop, &cli);
    for turn in 1..=51 {
        first.say(0, &format!("Archive proof {turn}"));
        wait(&mut first, &format!("Archive reply {turn}"));
    }
    first.close();
    let db = shop.0.join("data/syntra.db");
    let source = {
        let store = Store::open(&db).unwrap();
        let snapshot = store.snapshot().unwrap().wait().unwrap();
        snapshot.sessions.iter().find_map(|s| s.meta.external_id.clone()).unwrap()
    };
    let path = std::fs::read_dir(profile.join("projects")).unwrap().map(|dir| dir.unwrap().path().join("chats").join(format!("{}.jsonl", source.as_str()))).find(|p| p.is_file()).unwrap();
    let original = std::fs::read_to_string(&path).unwrap();
    assert!(original.lines().count() > 32);
    std::fs::rename(shop.0.join("data"), shop.0.join("original-data")).unwrap();
    let mut stage = start(&shop, &cli);
    stage.say(0, "Live proof");
    wait(&mut stage, "Archive reply 52");
    stage.click(Role::Button, "Settings");
    stage.click(Role::Tab, "Import");
    wait(&mut stage, "2 available");
    stage.click(Role::ListItem, "Archive proof");
    stage.wait_text("Read-only daemon history");
    stage.click(Role::ToggleButton, "Archive proof");
    stage.click(Role::ToggleButton, "Live proof");
    stage.shot("qwen-http-history");
    stage.click(Role::Button, "Import selected (2)");
    wait(&mut stage, "1 imported · 1 already present · 0 failed");
    stage.shot("qwen-http-imported");
    stage.click(Role::ToggleButton, "Archive proof");
    stage.click(Role::Button, "Import selected (1)");
    wait(&mut stage, "0 imported · 1 already present · 0 failed");
    stage.key(Key::Escape, Mods::NONE);
    stage.say(0, "Continue the live chat");
    wait(&mut stage, "Archive reply 53");
    stage.close();
    assert!(std::fs::read_to_string(&path).unwrap() == original);
    let store = Store::open(db).unwrap();
    let snapshot = store.snapshot().unwrap().wait().unwrap();
    let imported: Vec<_> = snapshot.sessions.iter().filter(|s| s.meta.history.source.is_some()).collect();
    let [copy] = imported.as_slice() else { panic!("expected exactly one imported copy") };
    let meta = &copy.meta;
    assert_eq!(meta.provider, ProviderKind::Qwen);
    assert!(meta.external_id.is_none() && !meta.history.qwen_native && meta.history.qwen_cursor.is_none());
    assert_eq!(meta.history.source.as_ref().unwrap().session, source);
    assert_eq!(Path::new(meta.root.path.as_ref()), shop.0.join("Orchard"));
    assert_eq!(meta.title, "Archive proof 1");
    assert_eq!(snapshot.sessions.iter().filter(|s| s.meta.external_id.is_some()).count(), 1);
    let stamp = meta.history.import_stamp.as_ref().unwrap();
    assert!(stamp.relative.starts_with("@qwen/"), "expected a daemon import");
    assert_eq!(stamp.records, 102);
    let page = store.blocks(meta.id, Scope::Foreground, 0..copy.blocks).unwrap().wait().unwrap();
    assert_eq!(page.blocks.len(), 103);
    let rows = original.lines().map(|line| serde_json::from_str::<serde_json::Value>(line).unwrap()).filter(|row| matches!(row["type"].as_str(), Some("user" | "assistant"))).collect::<Vec<_>>();
    assert_eq!(rows.len(), 102);
    for (index, row) in rows.iter().enumerate() {
        let block = &page.blocks[index];
        let turn = index / 2 + 1;
        let key = match &block.body {
            Body::User { key, text, .. } if index % 2 == 0 && text.as_ref() == format!("Archive proof {turn}") => key,
            Body::Assistant { key, text, complete: true, .. } if index % 2 == 1 && text == &format!("Archive reply {turn}") => key,
            _ => panic!("missing message {index}"),
        };
        assert!(key.as_str().contains(row["uuid"].as_str().unwrap()));
        assert_eq!(Some(block.at_ms), syntra_core::maintenance::timestamp(row["timestamp"].as_str().unwrap()));
    }
}
