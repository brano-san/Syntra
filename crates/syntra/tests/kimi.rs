#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod stage;

use stage::*;
use syntra_core::event::{AcpAgent, ProviderKind};
use syntra_core::{target::Target, transcript::BlockId};
use syntra_gfx::a11y::Role;
use syntra_gfx::input::{Event, Key, Mods};
use syntra_store::Store;

fn choose(s: &mut Stage, pane: usize) {
    let model = s.in_pane(pane, Role::Button, "Model ·");
    s.hit(model.bounds);
    s.click(Role::Button, "Choose model");
    s.click(Role::Button, "Providers ·");
    s.click(Role::MenuItem, "Kimi");
    s.wait("Kimi models", |t| has(t, Role::MenuItem, "Kimi Fixture Fast"));
    s.shot("kimi-models");
    s.click(Role::MenuItem, "Kimi Fixture Fast");
    s.key(Key::Escape, Mods::NONE);
    s.key(Key::Escape, Mods::NONE);
}

#[test]
fn kimi_signs_in_chats_in_one_process_resumes_and_signs_out() {
    let shop = Workshop::new();
    let suffix = std::env::consts::EXE_SUFFIX;
    let cli = shop.0.join(format!(".local/bin/kimi{suffix}"));
    std::fs::copy(lab_dir().join(format!("fake-acp{suffix}")), &cli).unwrap();
    // SAFETY: This integration binary runs one test and prepares its private environment before starting the shell.
    unsafe { std::env::set_var("KIMI_CODE_HOME", shop.0.join("kimi-home")) };
    shop.use_provider_defaults();
    let db = shop.0.join("data/syntra.db");
    {
        let store = Store::open(&db).unwrap();
        let mut settings = store.snapshot().unwrap().wait().unwrap().settings;
        settings.acp.insert(AcpAgent::Kimi);
        settings.provider_paths.push((ProviderKind::Kimi, Target::Local, cli.to_str().unwrap().into()));
        store.save_settings(settings).unwrap().wait().unwrap();
    }
    let lab = shop.0.join("kimi-lab");
    let calls = |name: &str| std::fs::read_to_string(lab.join("calls")).unwrap_or_default().lines().filter(|line| *line == name).count();
    let mut s = Stage::open(false, 1280, 940, 1.);
    s.event(Event::ReducedMotion(true));
    s.wait("initial tab", |t| has(t, Role::Edit, ""));
    shop.add(&mut s, "Orchard");
    std::fs::create_dir_all(shop.0.join("Orchard/.kimi-code/skills/deploy")).unwrap();
    assert_eq!(calls("acp"), 0);

    s.click(Role::Button, "Settings");
    s.click(Role::Tab, "Providers");
    s.click(Role::MenuItem, "Kimi Code");
    s.wait("sign-in offer", |t| has(t, Role::MenuItem, "Sign in to Kimi"));
    s.shot("kimi-signed-out");
    s.click(Role::MenuItem, "Sign in to Kimi");
    s.wait("one-time code", |t| has(t, Role::MenuItem, "SYNT-2027") && has(t, Role::MenuItem, "Browser did not open?"));
    s.shot("kimi-code");
    std::fs::write(lab.join("approve"), []).unwrap();
    s.wait("payment source", |t| has(t, Role::Text, "Kimi account"));
    assert!(s.find(Role::MenuItem, "SYNT-2027").is_none());
    assert_eq!(calls("login"), 1);
    s.shot("kimi-ready");
    s.key(Key::Escape, Mods::NONE);
    s.key(Key::Escape, Mods::NONE);

    let started = calls("acp");
    choose(&mut s, 0);
    s.wait_text("check them before sending a message");
    s.shot("kimi-skills-draft");
    s.say(0, "first message");
    s.answer("Verified first message");
    s.wait_text("Check them if you do not trust this folder");
    s.shot("kimi-skills");
    s.say(0, "approve");
    s.wait_text("Allow this command?");
    s.shot("kimi-approval");
    s.click(Role::Button, "Allow once");
    s.answer("Decision approve_once");
    s.say(0, "ask");
    s.wait_text("Which fruit?");
    s.shot("kimi-question");
    s.click(Role::ToggleButton, "Apples");
    s.click(Role::Button, "Send");
    s.answer("Chosen Apples");
    s.say(0, "long");
    s.wait_text("Working on it.");
    s.say(0, "extra detail");
    s.wait_text("Send now");
    s.click(Role::Button, "Send now");
    s.wait_text("Steered with extra detail");
    s.wait("steered turn finished", |t| !has(t, Role::Button, "Stop"));
    assert_eq!(calls("_session/steering"), 1);
    s.shot("kimi-steered");
    s.say(0, "long");
    s.wait("running", |t| has(t, Role::Button, "Stop"));
    s.click(Role::Button, "Stop");
    s.wait("stopped", |t| !has(t, Role::Button, "Stop"));
    s.ctrl('\\');
    choose(&mut s, 1);
    s.say(1, "second chat");
    s.wait_text("Verified second chat");
    let counted = std::time::Instant::now();
    while counted.elapsed() < std::time::Duration::from_secs(1) {
        s.step(std::time::Duration::from_millis(50));
    }
    let metrics = s.in_pane(1, Role::Button, "Turn metrics");
    s.hit(metrics.bounds);
    s.wait("token split", |t| has(t, Role::Heading, "Tokens"));
    s.shot("kimi-usage");
    s.key(Key::Escape, Mods::NONE);
    assert_eq!(calls("acp"), started);
    s.shot("kimi-two-chats");
    s.close();

    let mut s = Stage::open(true, 1280, 940, 1.);
    s.event(Event::ReducedMotion(true));
    s.wait_text("Verified first message");
    let sent = calls("session/prompt");
    s.say(0, "after restart");
    s.wait_text("Verified after restart");
    assert_eq!(calls("session/prompt"), sent + 1);
    assert!(calls("session/resume") > 0);
    s.shot("kimi-restored-ru");

    s.click(Role::Button, "Настройки");
    s.click(Role::Tab, "Провайдеры");
    s.click(Role::MenuItem, "Kimi Code");
    s.click(Role::MenuItem, "Выйти из аккаунта…");
    s.click(Role::MenuItem, "Выйти");
    s.wait("signed out", |t| has(t, Role::MenuItem, "Войти в Kimi"));
    assert_eq!(calls("logout"), 1);
    assert!(!lab.join("signed-in").exists());
    s.shot("kimi-signed-out-ru");
    s.close();

    let store = Store::open(&db).unwrap();
    let chats = store.snapshot().unwrap().wait().unwrap().sessions;
    let spent: Vec<_> = chats
        .iter()
        .map(|chat| {
            let blocks = 0..64;
            let totals: std::collections::BTreeSet<_> = blocks.filter_map(|block| store.usage(chat.meta.id, BlockId(block)).unwrap().wait().unwrap()).map(|usage| usage.total).collect();
            totals
        })
        .collect();
    assert_eq!(spent.len(), 2);
    assert!(spent.iter().all(|totals| totals.iter().eq([&Some(1007)])), "{spent:?}");
}
