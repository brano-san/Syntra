#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod stage;

use stage::*;
use std::time::{Duration, Instant};
use syntra_core::event::ProviderKind;
use syntra_core::records::{DefaultModel, ProviderDefaults};
use syntra_core::target::Target;
use syntra_gfx::a11y::{Role, Tree};
use syntra_gfx::input::Event;
use syntra_store::Store;

fn until(s: &mut Stage, what: &str, seconds: u64, mut ready: impl FnMut(&Tree) -> bool) {
    let start = Instant::now();
    loop {
        s.step(Duration::from_millis(50));
        if ready(&s.tree()) {
            println!("{what}: {} ms", start.elapsed().as_millis());
            return;
        }
        if start.elapsed().as_secs() >= seconds {
            s.shot("zcode-live-timeout");
            if let Some(name) = nodes(&s.tree(), Role::Button).iter().find(|n| n.name.starts_with("Model ·")).map(|n| n.name.clone()) {
                s.click(Role::Button, &name);
                s.step(Duration::from_millis(500));
                s.shot("zcode-live-menu");
            }
            panic!("{what} not reached\n{}", describe(&s.tree()));
        }
    }
}

fn answered(t: &Tree, text: &str) -> bool {
    !has(t, Role::Button, "Stop") && t.nodes.iter().any(|n| shows(n, text))
}

#[test]
#[ignore = "Needs Node 24, a ZCode CLI and either a model provider with an API key or a folder with a test account sign-in. Sends up to five short requests, two with an account."]
fn short_chat_with_a_configured_provider() {
    let var = |name: &str| std::env::var(name).unwrap();
    let (cli, node, model, effort) = (var("SYNTRA_TEST_ZCODE"), std::path::PathBuf::from(var("SYNTRA_TEST_NODE")), var("SYNTRA_LIVE_MODEL"), var("SYNTRA_LIVE_EFFORT"));
    let account = std::env::var_os("SYNTRA_LIVE_ACCOUNT").map(std::path::PathBuf::from);
    assert!(account.is_some() || std::path::Path::new(&var("ZCODE_PERSONAL_PROVIDER_CONFIG_FILE")).is_file());
    let offline = std::env::var_os("SYNTRA_LIVE_OFFLINE").is_some();
    let shop = Workshop::new();
    if let Some(source) = &account {
        let folder = shop.0.join(".syntra/zcode");
        std::fs::create_dir_all(&folder).unwrap();
        for name in ["secret", "credentials.json"] {
            std::fs::copy(source.join(name), folder.join(name)).unwrap();
        }
    }
    let path = std::env::join_paths([shop.0.join(".local/bin"), node.parent().unwrap().to_owned()]).unwrap();
    // SAFETY: This single-test binary configures its isolated profile before starting the desktop or any worker threads.
    unsafe {
        std::env::set_var("PATH", path);
        std::env::set_var("ZCODE_DATA_BASE_DIR", &shop.0);
        std::env::set_var("ZCODE_STORAGE_DIR", shop.0.join(".zcode"));
    }
    shop.use_provider_defaults();
    {
        let store = Store::open(shop.0.join("data/syntra.db")).unwrap();
        let mut settings = store.snapshot().unwrap().wait().unwrap().settings;
        settings.claude = false;
        settings.codex = false;
        settings.zcode = true;
        settings.preferred = ProviderKind::ZCode;
        settings.provider_paths.push((ProviderKind::ZCode, Target::Local, cli));
        settings.provider_defaults.insert(ProviderKind::ZCode, ProviderDefaults { model: DefaultModel::Id(model.clone()), effort: Some(effort.clone()) });
        store.save_settings(settings).unwrap().wait().unwrap();
    }
    let short = model.rsplit('/').next().unwrap().to_lowercase();
    let level = effort.to_lowercase();
    let selected = move |t: &Tree| nodes(t, Role::Button).iter().any(|n| n.name.to_lowercase().contains(&short) && n.name.to_lowercase().contains(&level) && !n.name.contains('⚠'));
    let mut s = Stage::open(false, 1280, 900, 1.25);
    s.wait("initial tab", |t| has(t, Role::Edit, ""));
    shop.add(&mut s, "Orchard");
    s.say(0, "What is 20 + 22? Reply only the number.");
    until(&mut s, "selected model", 25, &selected);
    if offline {
        until(&mut s, "failure shown", 60, |t| !has(t, Role::Button, "Stop") && t.nodes.iter().any(|n| shows(n, "API key")));
        s.shot("zcode-live-failure");
        println!("{}", describe(&s.tree()));
        s.event(Event::SessionEnding);
        s.close();
        return;
    }
    until(&mut s, "first answer", 90, |t| answered(t, "42"));
    s.shot("zcode-live-answer");
    assert!(selected(&s.tree()));
    if account.is_some() {
        s.event(Event::SessionEnding);
        s.close();
        let mut s = Stage::open(false, 1280, 900, 1.25);
        s.wait_text("42");
        until(&mut s, "model after restart", 45, &selected);
        s.say(0, "Double that answer. Reply only the number.");
        until(&mut s, "resumed answer", 90, |t| answered(t, "84"));
        s.shot("zcode-live-account");
        s.event(Event::SessionEnding);
        s.close();
        return;
    }
    s.say(0, "Use the Write tool once to create note.txt containing: hi. Then reply only the number 6 * 9.");
    until(&mut s, "approval", 90, |t| has(t, Role::Button, "Allow once"));
    s.shot("zcode-live-approval");
    assert!(!shop.0.join("Orchard/note.txt").exists());
    s.click(Role::Button, "Allow once");
    until(&mut s, "file turn", 90, |t| answered(t, "54"));
    assert_eq!(std::fs::read_to_string(shop.0.join("Orchard/note.txt")).unwrap().trim().trim_end_matches('.'), "hi");
    s.shot("zcode-live-file");
    s.event(Event::SessionEnding);
    s.close();
    let mut s = Stage::open(false, 1280, 900, 1.25);
    s.wait_text("54");
    until(&mut s, "model after restart", 45, &selected);
    s.say(0, "Double your first numeric answer. Reply only the number.");
    until(&mut s, "resumed answer", 90, |t| answered(t, "84"));
    s.shot("zcode-live-resumed");
    s.say(0, "Count from 1 to 300, one number per line.");
    until(&mut s, "streamed text", 60, |t| has(t, Role::Button, "Stop") && t.nodes.iter().any(|n| shows(n, "12")));
    s.click(Role::Button, "Stop");
    until(&mut s, "stopped", 30, |t| !has(t, Role::Button, "Stop"));
    s.shot("zcode-live-stopped");
    s.event(Event::SessionEnding);
    s.close();
}
