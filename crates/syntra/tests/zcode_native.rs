#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod stage;

use serde_json::json;
use stage::*;
use std::io::{BufRead, BufReader};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use syntra::owner::Owner;
use syntra::shell::Shell;
use syntra_core::event::ProviderKind;
use syntra_core::records::{DefaultModel, ProviderDefaults};
use syntra_core::target::Target;
use syntra_gfx::a11y::Role;
use syntra_gfx::input::Event;
use syntra_store::Store;

fn wait_for_model(s: &mut Stage, effort: &str) {
    wait_for_models(s, effort, 1);
}

fn wait_for_models(s: &mut Stage, effort: &str, count: usize) {
    let start = std::time::Instant::now();
    loop {
        s.step(std::time::Duration::from_millis(50));
        if nodes(&s.tree(), Role::Button).iter().filter(|n| n.name.contains("glm-test") && n.name.contains(effort)).count() >= count {
            return;
        }
        assert!(start.elapsed().as_secs() < 45, "ZCode model catalog unavailable");
    }
}

fn wait_for_runtime(s: &mut Stage, expected: &str) {
    let start = std::time::Instant::now();
    loop {
        s.step(std::time::Duration::from_millis(50));
        if s.tree().nodes.iter().any(|n| shows(n, expected)) {
            return;
        }
        if start.elapsed().as_secs() >= 45 {
            s.shot("zcode-timeout");
            panic!("ZCode did not produce {expected}");
        }
    }
}

#[test]
#[ignore = "Needs Node 24 and a compatible ZCode CLI. Uses a loopback model and a fresh profile."]
fn native_permissions_and_exact_resume() {
    let cli = PathBuf::from(std::env::var_os("SYNTRA_TEST_ZCODE").unwrap());
    assert!(cli.is_absolute() && cli.is_file());
    let node = PathBuf::from(std::env::var_os("SYNTRA_TEST_NODE").unwrap());
    assert!(node.is_absolute() && node.is_file());
    let shop = Workshop::new();
    let path = std::env::join_paths([shop.0.join(".local/bin"), node.parent().unwrap().to_owned()]).unwrap();
    // SAFETY: This single-test binary configures its isolated profile before starting the desktop or any worker threads.
    unsafe {
        std::env::set_var("PATH", path);
        std::env::set_var("ZCODE_DATA_BASE_DIR", &shop.0);
        std::env::set_var("ZCODE_STORAGE_DIR", shop.0.join(".zcode"));
        for var in [
            "ZCODE_HOME",
            "ZCODE_CREDENTIALS_FILE",
            "ZCODE_PERSONAL_PROVIDER_CONFIG_FILE",
            "ZCODE_BUILTIN_PROVIDER_CONFIG_FILE",
            "ZCODE_BUILTIN_PROVIDER_BUNDLED_CONFIG_FILE",
            "ZAI_API_KEY",
            "ZHIPUAI_API_KEY",
            "OPENAI_API_KEY",
            "ANTHROPIC_API_KEY",
            "NODE_OPTIONS",
            "NODE_PATH",
        ] {
            std::env::remove_var(var);
        }
    }
    let mut server = Command::new(node).args(["-e", include_str!("zcode/model.cjs")]).current_dir(&shop.0).stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
    let mut port = String::new();
    BufReader::new(server.stdout.take().unwrap()).read_line(&mut port).unwrap();
    let port = port.trim().parse::<u16>().unwrap();
    let config = shop.0.join(".zcode/v2");
    std::fs::create_dir_all(&config).unwrap();
    let personal = json!({"schemaVersion":1,"config":{
        "providerConfigRules":{"providerRules":[{"providerId":"fixture","config":{"group":"standard-personal","personalModelIds":["glm-test"],
        "access":{"type":"api-key","apiKey":"loopback-only"},"api":{"type":"openai-chat-completions","baseUrl":format!("http://127.0.0.1:{port}/v1")}}}]},
        "modelConfigRules":{"providerModelRules":[],"manualProviderModelRules":[]},
        "defaultModelSelection":{"providerId":"fixture","modelId":"glm-test"}}});
    std::fs::write(config.join("provider_config.json"), personal.to_string()).unwrap();
    shop.use_provider_defaults();
    let db = shop.0.join("data/syntra.db");
    {
        let store = Store::open(&db).unwrap();
        let mut settings = store.snapshot().unwrap().wait().unwrap().settings;
        settings.claude = false;
        settings.codex = false;
        settings.zcode = true;
        settings.preferred = ProviderKind::ZCode;
        settings.provider_paths.push((ProviderKind::ZCode, Target::Local, cli.into_os_string().into_string().unwrap()));
        settings.provider_defaults.insert(ProviderKind::ZCode, ProviderDefaults { model: DefaultModel::Id("fixture/glm-test".into()), effort: None });
        store.save_settings(settings).unwrap().wait().unwrap();
    }
    let stored = || {
        let store = Store::open(&db).unwrap();
        let snapshot = store.snapshot().unwrap().wait().unwrap();
        assert_eq!(snapshot.sessions.len(), 1);
        let chat = &snapshot.sessions[0];
        assert_eq!(chat.meta.provider, ProviderKind::ZCode);
        assert!(!chat.meta.history.deferred_creation);
        assert!(chat.meta.history.zcode_turn.is_none());
        assert_eq!(chat.meta.settings.model.as_deref(), Some("fixture/glm-test"));
        (chat.meta.id, chat.meta.external_id.clone().unwrap())
    };
    let owner = Owner::claim().unwrap().unwrap();
    let mut s = Stage::open_shell(Shell::new(false).with_owner(Some(owner)), false, 1440, 1000, 1.25);
    s.wait("initial tab", |t| has(t, Role::Edit, ""));
    shop.add(&mut s, "Orchard");
    wait_for_model(&mut s, "Max");
    let file = shop.0.join("Orchard/proof.txt");
    for (action, reply) in [("Deny", "Local model reply 2"), ("Allow once", "Local model reply 4")] {
        s.say(0, "test write");
        wait_for_runtime(&mut s, "Allow once");
        if action == "Deny" {
            s.event(Event::CloseRequested);
            assert!(s.desk.hidden && s.desk.tray && !s.desk.quit);
            s.event(Event::TrayOpen);
            wait_for_runtime(&mut s, "Allow once");
        }
        assert!(!file.exists());
        s.shot(if action == "Deny" { "zcode-deny" } else { "zcode-allow" });
        s.click(Role::Button, action);
        s.wait_text(reply);
        s.wait("turn completed", |t| !has(t, Role::Button, "Stop"));
        assert_eq!(file.exists(), action == "Allow once");
    }
    assert_eq!(std::fs::read_to_string(file).unwrap(), "permission verified");
    s.wait_text("Edited 1 file");
    s.shot("zcode-completed");
    s.say(0, "test read");
    s.wait_text("Read verified");
    s.wait("read finished", |t| !has(t, Role::Button, "Stop"));
    let project = shop.0.join("Orchard");
    s.say(0, "test write reject");
    s.wait_text("Deny and stop");
    s.click(Role::Button, "Deny and stop");
    s.wait("denial completed", |t| !has(t, Role::Button, "Stop") && !has(t, Role::Button, "Allow once"));
    assert!(!project.join("reject.txt").exists());
    s.click(Role::Button, "Permissions · Ask");
    s.click(Role::MenuItem, "Full access");
    s.node(Role::Dialog, "Full access");
    s.click(Role::Button, "Enable for this chat");
    s.say(0, "test write full");
    s.wait_text("full complete");
    s.wait("full completed", |t| !has(t, Role::Button, "Stop"));
    assert_eq!(std::fs::read_to_string(project.join("full.txt")).unwrap(), "permission verified");
    s.click(Role::Button, "Permissions · Full access");
    s.click(Role::MenuItem, "Ask");
    s.say(0, "test write scoped");
    s.wait_text("Always allow in this project");
    s.click(Role::Button, "Always allow in this project");
    s.wait_text("Confirm");
    assert!(!project.join("scoped.txt").exists());
    s.click(Role::Button, "Confirm");
    s.wait_text("scoped complete");
    s.wait("rule completed", |t| !has(t, Role::Button, "Stop"));
    assert_eq!(std::fs::read_to_string(project.join("scoped.txt")).unwrap(), "permission verified");
    s.shot("zcode-modes");
    s.event(Event::SessionEnding);
    s.close();
    let identity = stored();
    let mut s = Stage::open(true, 1080, 960, 1.25);
    s.wait_text("scoped complete");
    wait_for_model(&mut s, "Максималь");
    s.say(0, "test resume");
    wait_for_runtime(&mut s, "Session resumed");
    s.wait("finished", |t| !has(t, Role::Button, "Остановить"));
    s.shot("zcode-resumed-ru");
    s.say(0, "test stop");
    s.wait_text("Stopping fixture");
    s.click(Role::Button, "Остановить");
    s.wait("stop confirmed", |t| !has(t, Role::Button, "Остановить"));
    s.event(Event::SessionEnding);
    s.close();
    assert_eq!(stored(), identity);
    parallel_chats(&shop, &db);
    drop(server.stdin.take());
    assert!(server.wait().unwrap().success());
}

fn parallel_chats(shop: &Workshop, db: &std::path::Path) {
    let mut s = Stage::open(false, 2400, 1000, 1.0);
    s.wait_text("Session resumed");
    wait_for_model(&mut s, "Max");
    s.say(0, "test stop independent");
    wait_for_runtime(&mut s, "Stopping fixture");
    s.ctrl('\\');
    shop.add(&mut s, "Meadow");
    wait_for_models(&mut s, "Max", 2);
    s.say(1, "test write full");
    wait_for_runtime(&mut s, "Allow once");
    s.ctrl('\\');
    let button = s.in_pane(2, Role::Button, "Project").bounds;
    s.hit(button);
    s.click(Role::MenuItem, "Meadow");
    wait_for_models(&mut s, "Max", 3);
    s.say(2, "test write reject");
    let start = std::time::Instant::now();
    while count(&s.tree(), Role::Button, "Allow once") != 2 {
        s.step(std::time::Duration::from_millis(50));
        assert!(start.elapsed().as_secs() < 45, "Missing parallel approvals");
    }
    let project = shop.0.join("Meadow");
    assert!(!project.join("full.txt").exists() && !project.join("reject.txt").exists());
    let stop = s.in_pane(0, Role::Button, "Stop").bounds;
    s.hit(stop);
    s.wait("only the first stopped", |t| count(t, Role::Button, "Stop") == 2 && count(t, Role::Button, "Allow once") == 2);
    let deny = s.in_pane(2, Role::Button, "Deny").bounds;
    s.hit(deny);
    s.wait("one outstanding approval", |t| count(t, Role::Button, "Allow once") == 1);
    let allow = s.in_pane(1, Role::Button, "Allow once").bounds;
    s.hit(allow);
    s.wait("all turns settled", |t| !has(t, Role::Button, "Stop"));
    assert_eq!(std::fs::read_to_string(project.join("full.txt")).unwrap(), "permission verified");
    assert!(!project.join("reject.txt").exists());
    s.event(Event::SessionEnding);
    s.close();
    let snapshot = Store::open(db).unwrap().snapshot().unwrap().wait().unwrap();
    assert_eq!(snapshot.sessions.len(), 3);
    let ids = snapshot.sessions.iter().map(|chat| chat.meta.external_id.clone().unwrap()).collect::<std::collections::HashSet<_>>();
    assert_eq!(ids.len(), 3);
}
