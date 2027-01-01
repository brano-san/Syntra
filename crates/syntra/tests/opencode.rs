#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod stage;
use stage::*;
use syntra_core::event::{ProviderKind, AcpAgent};
use syntra_core::records::DefaultModel;
use syntra_core::target::Target;
use syntra_store::Store;
use syntra_gfx::a11y::Role;
use syntra_gfx::input::{Key, Mods, Event};

fn wait_for_server(s: &mut Stage, restored: bool) {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    loop {
        s.step(std::time::Duration::from_millis(25));
        let tree = s.tree();
        let ready = if restored { has(&tree, Role::Button, "Модель · OpenCode · syntra · tiny") } else { nodes(&tree, Role::MenuItem).iter().any(|n| n.name == "OpenCode" && n.value.as_deref() == Some("Ready")) };
        if ready {
            return;
        }
        assert!(std::time::Instant::now() < deadline, "server startup timed out\n{}", describe(&tree));
    }
}

#[test]
#[ignore = "Requires a disposable OpenCode installation with the isolated syntra/tiny fixture"]
fn native_setup_stream_and_restore() {
    let cli = std::env::var("SYNTRA_OPENCODE_TEST_EXE").unwrap();
    let config = std::env::var("OPENCODE_CONFIG_CONTENT").unwrap();
    let config: serde_json::Value = serde_json::from_str(&config).unwrap();
    assert_eq!(config["enabled_providers"], serde_json::json!(["syntra"]));
    assert!(config["provider"]["syntra"]["options"]["baseURL"].as_str().unwrap().starts_with("http://127.0.0.1:"));
    let shop = Workshop::new();
    shop.use_provider_defaults();
    let provider = ProviderKind::Acp(AcpAgent::OpenCode);
    let db = shop.0.join("data/syntra.db");
    {
        let store = Store::open(&db).unwrap();
        let mut settings = store.snapshot().unwrap().wait().unwrap().settings;
        settings.claude = false;
        settings.codex = false;
        settings.acp.insert(AcpAgent::OpenCode);
        settings.preferred = provider;
        settings.provider_paths.push((provider, Target::Local, cli));
        settings.provider_defaults.get_mut(&provider).unwrap().model = DefaultModel::Id("syntra/tiny".into());
        store.save_settings(settings).unwrap().wait().unwrap();
    }
    let identity = || {
        let store = Store::open(&db).unwrap();
        let s = store.snapshot().unwrap().wait().unwrap();
        assert_eq!(s.settings.preferred, provider);
        let chat = s.sessions.iter().find(|r| r.meta.provider == provider && r.meta.external_id.is_some() && r.meta.history.forked_from.is_none() && r.meta.history.source.is_none()).unwrap();
        (chat.meta.id, chat.meta.external_id.clone().unwrap())
    };
    let owner = syntra::owner::Owner::claim().unwrap().unwrap();
    let mut s = Stage::open_shell(syntra::shell::Shell::new(false).with_owner(Some(owner)), false, 1280, 864, 1.);
    s.event(Event::ReducedMotion(true));
    s.wait("initial tab", |t| has(t, Role::Edit, ""));
    shop.add(&mut s, "Orchard");
    s.click(Role::Button, "Settings");
    s.click(Role::Tab, "Providers");
    wait_for_server(&mut s, false);
    s.shot("opencode-providers");
    s.click(Role::MenuItem, "OpenCode");
    s.shot("opencode-setup");
    s.key(Key::Escape, Mods::NONE);
    s.key(Key::Escape, Mods::NONE);
    s.say(0, "smoke-hello");
    s.wait_text("Local reply ✓");
    s.answer("Local reply ✓");
    s.wait_text("% free");
    s.shot("opencode-chat");
    let image = shop.0.join("Orchard/sample.png");
    png(std::fs::File::create_new(&image).unwrap(), 48, 48, &icons::BLUE.repeat(48 * 48));
    s.click(Role::Button, "Attach files");
    s.pick(vec![image]);
    s.wait_text("sample.png");
    s.say(0, "smoke-image");
    s.answer("Image reply ✓");
    s.shot("opencode-image");
    s.say(0, "smoke-deny");
    s.wait_text("Allow once");
    s.event(Event::CloseRequested);
    assert!(s.desk.hidden && s.desk.tray && !s.desk.quit);
    s.event(Event::TrayOpen);
    s.settle();
    s.wait_text("Allow once");
    s.shot("opencode-permission");
    s.click(Role::Button, "Deny");
    s.wait("idle after denial", |t| !has(t, Role::Button, "Stop"));
    assert!(!shop.0.join("Orchard/smoke-deny.txt").exists());
    s.say(0, "smoke-write");
    s.wait_text("Allow once");
    s.say(0, "smoke-queued");
    s.wait_text("Edit queued message");
    assert!(!has(&s.tree(), Role::Button, "Send now"));
    let queued_at = std::time::Instant::now();
    s.wait("queue animation", |_| queued_at.elapsed() >= std::time::Duration::from_millis(220));
    s.shot("opencode-queue");
    s.click(Role::Button, "Allow once");
    s.answer("Queued reply ✓");
    s.wait("idle after write", |t| !has(t, Role::Button, "Stop"));
    assert!(shop.0.join("Orchard/smoke-write.txt").exists());
    s.shot("opencode-write");
    s.say(0, "smoke-question");
    s.wait("question or permission", |t| has(t, Role::Button, "Allow once") || has(t, Role::ToggleButton, "Plain"));
    if has(&s.tree(), Role::Button, "Allow once") {
        assert!(describe(&s.tree()).contains("question ·"));
        s.click(Role::Button, "Allow once");
    }
    s.wait_text("Which format?");
    s.shot("opencode-question");
    s.click(Role::ToggleButton, "Plain");
    s.click(Role::Button, "Send");
    s.wait("idle after question", |t| !has(t, Role::Button, "Stop"));
    s.say(0, "smoke-stop");
    s.wait("started before interrupt", |t| has(t, Role::Button, "Stop") && has(t, Role::Text, "Pending"));
    s.click(Role::Button, "Stop");
    s.wait("stopped", |t| !has(t, Role::Button, "Stop"));
    s.event(Event::SessionEnding);
    s.close();
    let before = identity();
    let mut s = Stage::open(true, 1200, 920, 1.25);
    s.event(Event::ReducedMotion(true));
    s.wait_text("Local reply");
    wait_for_server(&mut s, true);
    s.say(0, "smoke-resume");
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    loop {
        s.step(std::time::Duration::from_millis(25));
        let tree = s.tree();
        if count(&tree, Role::Text, "Resumed reply ✓") > 0 && !has(&tree, Role::Button, "Остановить") && !has(&tree, Role::Button, "Stop") {
            break;
        }
        assert!(std::time::Instant::now() < deadline, "resumed turn did not finish\n{}", describe(&tree));
    }
    s.resize(800, 980, 1.25);
    s.shot("opencode-restored-ru");
    s.resize(1500, 1000, 1.);
    s.click(Role::Button, "Настройки");
    s.click(Role::Tab, "Импорт");
    s.import_provider("OpenCode");
    s.wait_text("1 доступно");
    s.shot("opencode-import-ru");
    s.click(Role::ToggleButton, "Выбрать страницу");
    s.click(Role::Button, "Импортировать выбранные (1)");
    s.wait("verified import", |t| t.nodes.iter().any(|node| shows(node, "1 уже есть")));
    s.key(Key::Escape, Mods::NONE);
    s.say(0, "/fork");
    s.wait("forked tab", |t| nodes(t, Role::Tab).len() == 2 && has(t, Role::Text, "Resumed reply"));
    s.say(0, "smoke-fork");
    s.answer("Forked reply ✓");
    s.shot("opencode-fork-ru");
    s.close();
    assert_eq!(before, identity());
    let store = Store::open(&db).unwrap();
    let snapshot = store.snapshot().unwrap().wait().unwrap();
    assert!(!snapshot.sessions.iter().any(|r| r.meta.provider == provider && r.meta.history.source.as_ref().is_some_and(|s| s.session == before.1)));
    let fork = snapshot.sessions.iter().find(|r| r.meta.history.forked_from.as_ref() == Some(&before.1)).unwrap();
    assert_ne!(fork.meta.external_id.as_ref().unwrap(), &before.1);
}
