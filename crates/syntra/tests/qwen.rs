#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod stage;

use stage::*;
use std::path::PathBuf;
use std::time::{Duration, Instant};
use syntra::owner::Owner;
use syntra::shell::Shell;
use syntra_core::event::{AcpAgent, ProviderKind};
use syntra_core::target::Target;
use syntra_gfx::a11y::Role;
use syntra_gfx::input::{Event, Key, Mods, MouseButton};
use syntra_store::Store;

fn wait_for_qwen(stage: &mut Stage, what: &str, mut ready: impl FnMut(&syntra_gfx::a11y::Tree) -> bool) {
    let until = Instant::now() + Duration::from_secs(45);
    loop {
        stage.step(Duration::from_millis(25));
        let tree = stage.tree();
        if ready(&tree) {
            return;
        }
        if Instant::now() >= until {
            stage.shot("qwen-timeout");
            panic!("timeout waiting for {what}\n{}", describe(&tree));
        }
    }
}

#[test]
#[ignore = "requires an isolated Qwen npm CLI, Node.js and the non-billable loopback test model"]
fn qwen_managed_local_stream_tray_and_resume() {
    let node = PathBuf::from(std::env::var_os("SYNTRA_TEST_NODE").unwrap());
    let cli = PathBuf::from(std::env::var_os("SYNTRA_TEST_QWEN_CLI").unwrap());
    assert!(node.is_absolute() && cli.is_absolute() && node.is_file() && cli.is_file());
    let base = std::env::var("OPENAI_BASE_URL").unwrap();
    assert!(base.strip_prefix("http://127.0.0.1:").and_then(|s| s.strip_suffix("/v1")).and_then(|s| s.parse::<u16>().ok()).is_some_and(|p| p > 0));
    let shop = Workshop::new();
    let profile = shop.0.join(".qwen");
    std::fs::create_dir(&profile).unwrap();
    let media = std::env::var_os("SYNTRA_TEST_QWEN_MEDIA").is_some();
    let mut config = serde_json::json!({
        "security":{"auth":{"selectedType":"openai"}},
        "model":{"name":"local-test"},
        "telemetry":{"enabled":false},
        "modelProviders":{"openai":[{"id":"local-test","name":"Local test","baseUrl":base,"envKey":"OPENAI_API_KEY"}]}
    });
    if media {
        config["modelProviders"]["openai"][0]["generationConfig"] = serde_json::json!({"modalities":{"image":true,"audio":true,"video":true,"pdf":true}});
    }
    std::fs::write(profile.join("settings.json"), serde_json::to_vec(&config).unwrap()).unwrap();
    let path = std::env::join_paths([shop.0.join(".local/bin").as_path(), node.parent().unwrap()]).unwrap();
    // SAFETY: This integration binary runs one test and prepares its private environment before starting the shell.
    unsafe {
        std::env::set_var("PATH", path);
        std::env::set_var("QWEN_HOME", &profile);
        std::env::set_var("QWEN_RUNTIME_DIR", &profile);
        std::env::set_var("OPENAI_MODEL", "local-test");
        std::env::set_var("OPENAI_API_KEY", "local-only-test");
    }
    shop.use_provider_defaults();
    let db = shop.0.join("data/syntra.db");
    {
        let store = Store::open(&db).unwrap();
        let mut settings = store.snapshot().unwrap().wait().unwrap().settings;
        settings.claude = false;
        settings.codex = false;
        settings.acp.insert(AcpAgent::Qwen);
        settings.preferred = ProviderKind::Qwen;
        settings.provider_paths.push((ProviderKind::Qwen, Target::Local, cli.to_str().unwrap().into()));
        settings.auto_updates = false;
        store.save_settings(settings).unwrap().wait().unwrap();
    }
    let identity = || {
        let store = Store::open(&db).unwrap();
        let snapshot = store.snapshot().unwrap().wait().unwrap();
        let chats = snapshot.sessions.iter().filter(|s| s.meta.provider == ProviderKind::Qwen && s.meta.external_id.is_some()).collect::<Vec<_>>();
        assert_eq!(chats.len(), 1);
        let chat = chats[0];
        assert!(chat.meta.history.qwen_native);
        let cursor = chat.meta.history.qwen_cursor.as_ref().expect("durable cursor");
        assert_eq!(Some(&cursor.external), chat.meta.external_id.as_ref());
        assert!(!cursor.id.is_empty() && !cursor.generation.is_empty() && !cursor.workspace.is_empty());
        (chat.meta.id, chat.meta.external_id.clone().unwrap())
    };
    let owner = Owner::claim().unwrap().unwrap();
    let mut s = Stage::open_shell(Shell::new(false).with_owner(Some(owner)), false, 1280, 980, 1.);
    s.event(Event::ReducedMotion(true));
    s.wait("initial tab", |tree| has(tree, Role::Edit, ""));
    shop.add(&mut s, "Orchard");
    std::fs::write(shop.0.join("Orchard/QWEN.md"), "Use this disposable test folder.").unwrap();
    s.click(Role::Button, "Settings");
    s.click(Role::Tab, "Providers");
    wait_for_qwen(&mut s, "Qwen Code ready", |t| nodes(t, Role::MenuItem).iter().any(|n| n.name == "Qwen Code" && n.value.as_deref() == Some("Ready")));
    s.shot("qwen-providers-en");
    s.click(Role::MenuItem, "Qwen Code");
    s.shot("qwen-settings-en");
    s.key(Key::Escape, Mods::NONE);
    s.key(Key::Escape, Mods::NONE);
    if media {
        let root = shop.0.parent().unwrap();
        let folder = shop.0.join("Orchard");
        std::fs::write(folder.join("Тест файл.txt"), "fn main() {}").unwrap();
        for (i, (prompt, names)) in [("stage-media\nsecond line", &["sample.png", "Тест файл.txt"][..]), ("stage-audio", &["clip.wav"][..]), ("stage-docs", &["test.pdf", "sample.mp4"][..])].into_iter().enumerate() {
            let paths = names
                .iter()
                .map(|name| {
                    let path = folder.join(name);
                    if !path.exists() {
                        std::fs::copy(root.join(name), &path).unwrap();
                    }
                    path
                })
                .collect();
            s.click(Role::Button, "Attach files");
            s.pick(paths);
            for name in names {
                s.wait_text(name);
            }
            s.shot(&format!("qwen-attachments-{i}"));
            s.say(0, prompt);
            wait_for_qwen(&mut s, "media reply", |t| count(t, Role::Text, "Media verified") == i + 1 && !has(t, Role::Button, "Stop"));
        }
        s.say(0, "stage-async");
        wait_for_qwen(&mut s, "asynchronous form", |tree| has(tree, Role::ToggleButton, "Remote"));
        s.click(Role::ToggleButton, "Local");
        s.click(Role::ToggleButton, "Remote");
        s.shot("qwen-async-options");
        s.click(Role::Button, "Next");
        s.wait_text("Your answer · Other");
        s.click(Role::Edit, "Your answer · Other");
        s.text("Other <тест>");
        s.shot("qwen-async-other");
        s.click(Role::Button, "Send");
        wait_for_qwen(&mut s, "confirmed asynchronous reply", |tree| has(tree, Role::Text, "Answer verified") && !has(tree, Role::Button, "Stop"));
        let transcript = describe(&s.tree());
        assert!(!transcript.contains("ask_user_reply"));
        s.shot("qwen-async-reply");
        s.event(Event::SessionEnding);
        s.close();
        return;
    }
    s.say(0, "Reply with a short local greeting.");
    wait_for_qwen(&mut s, "running", |t| has(t, Role::Button, "Stop"));
    s.event(Event::CloseRequested);
    assert!(s.desk.hidden && s.desk.tray && !s.desk.quit);
    s.event(Event::TrayOpen);
    s.settle();
    assert!(!s.desk.hidden && !s.desk.quit);
    wait_for_qwen(&mut s, "local response", |tree| count(tree, Role::Text, "Local test") == 1 && !has(tree, Role::Button, "Stop"));
    s.shot("qwen-response-en");
    s.say(0, "/debug-config");
    s.node(Role::Heading, "Qwen Code in the working folder");
    assert_eq!(s.node(Role::Text, "Instruction files").value.as_deref(), Some("1"));
    assert!(s.node(Role::Text, "Tools").value.as_deref().is_some_and(|names| names.contains("read_file")));
    s.shot("qwen-config-en");
    s.key(Key::Escape, Mods::NONE);
    s.event(Event::SessionEnding);
    s.close();
    let saved = identity();
    {
        let store = Store::open(&db).unwrap();
        let usage = store.usage(saved.0, syntra_core::transcript::BlockId(0)).unwrap().wait().unwrap().expect("round usage");
        assert_eq!((usage.input, usage.output, usage.total, usage.cached_input), (Some(13000), Some(13), Some(13013), Some(30)));
    }
    if std::env::var_os("SYNTRA_TEST_QWEN_LEGACY").is_some() {
        let root = shop.0.parent().unwrap();
        std::fs::write(root.join("prepare-acp"), []).unwrap();
        let until = Instant::now() + Duration::from_secs(60);
        while !root.join("legacy.id").is_file() {
            assert!(Instant::now() < until);
            std::thread::sleep(Duration::from_millis(50));
        }
        let external = syntra_core::ids::NativeId::from(std::fs::read_to_string(root.join("legacy.id")).unwrap());
        assert_ne!(saved.1, external);
        {
            let store = Store::open(&db).unwrap();
            let original = store.load(saved.0).unwrap().wait().unwrap();
            let mut session = syntra_core::session::SessionState::new(saved.0, original.resume());
            session.note(original.meta.active_ms, "Legacy ACP session");
            let mut meta = original.meta;
            let history = std::sync::Arc::make_mut(&mut meta.history);
            history.qwen_native = false;
            history.previous.push((saved.1.clone(), None));
            meta.external_id = Some(external.clone());
            store.set_history(meta, Some(saved.1), session.take_batch()).unwrap().wait().unwrap();
            let candidate = store.load(saved.0).unwrap().wait().unwrap().meta;
            assert_eq!(candidate.history.qwen_legacy.as_ref().unwrap()[0], "Reply with a short local greeting.");
            assert!(candidate.history.qwen_cursor.is_none());
        }
        for n in 2..=3 {
            let mut chat = Stage::open(false, 1280, 980, 1.);
            chat.event(Event::ReducedMotion(true));
            chat.wait_text("Local test");
            chat.say(0, &format!("Continue the ACP conversation, turn {n}."));
            wait_for_qwen(&mut chat, "exact ACP chat", |t| count(t, Role::Text, "Local test") == n && !has(t, Role::Button, "Stop"));
            chat.shot("qwen-acp-promoted");
            chat.close();
            assert_eq!(identity(), (saved.0, external.clone()));
        }
        return;
    }
    let mut restored = Stage::open(true, 1150, 1000, 1.25);
    restored.event(Event::ReducedMotion(true));
    restored.wait_text("Local test");
    restored.shot("qwen-restored-ru");
    restored.resize(840, 990, 1.5);
    restored.wait_text("Local test");
    restored.shot("qwen-narrow-ru");
    restored.say(0, "Reply with another short local greeting.");
    wait_for_qwen(&mut restored, "resumed response", |tree| count(tree, Role::Text, "Local test") == 2 && !has(tree, Role::Button, "Остановить"));
    restored.shot("qwen-resumed-ru");
    restored.close();
    assert_eq!(identity(), saved);
    {
        let store = Store::open(&db).unwrap();
        let mut meta = store.load(saved.0).unwrap().wait().unwrap().meta;
        std::sync::Arc::make_mut(&mut meta.history).qwen_native = false;
        store.set_history(meta, Some(saved.1.clone()), None).unwrap().wait().unwrap();
        let legacy = store.load(saved.0).unwrap().wait().unwrap();
        let pair = legacy.meta.history.qwen_legacy.as_ref().expect("legacy candidate");
        assert_eq!(pair[0], "Reply with another short local greeting.");
        assert_eq!(pair[1], "Local test");
    }
    let mut migrated = Stage::open(false, 1360, 980, 1.);
    migrated.event(Event::ReducedMotion(true));
    migrated.wait_text("Local test");
    migrated.say(0, "Reply after verifying the legacy chat.");
    wait_for_qwen(&mut migrated, "verified legacy response", |tree| count(tree, Role::Text, "Local test") == 3 && !has(tree, Role::Button, "Stop"));
    let rewind = std::env::var_os("SYNTRA_TEST_QWEN_REWIND").is_some();
    if rewind {
        migrated.say(0, "/rewind");
        migrated.wait_text("Open earlier conversation with draft");
        migrated.key(Key::Escape, Mods::NONE);
    }
    let tree = migrated.tree();
    let mut replies = nodes(&tree, Role::Text).into_iter().filter(|n| n.name == "Local test").map(|n| n.bounds).collect::<Vec<_>>();
    replies.sort_by(|a, b| a.y.total_cmp(&b.y));
    let rect = replies[usize::from(rewind)];
    let inside = (rect.x + 10., rect.y + rect.h / 2.);
    migrated.press(inside, MouseButton::Right);
    migrated.release(inside, MouseButton::Right);
    migrated.click(Role::MenuItem, if rewind { "Rewind before this turn" } else { "Fork after this turn" });
    let confirm = if rewind { "Open earlier conversation with draft" } else { "Create fork to the right" };
    migrated.wait_text(confirm);
    migrated.shot(if rewind { "qwen-rewind-en" } else { "qwen-branch-en" });
    migrated.click(Role::MenuItem, confirm);
    migrated.wait("forked first response", |t| nodes(t, Role::TabList).len() == 2 && count(t, Role::Text, "Local test") == 4);
    let draft = migrated.in_pane(1, Role::Edit, "Write");
    if rewind {
        assert_eq!(draft.value.as_deref(), Some("Reply with another short local greeting."));
        migrated.shot("qwen-rewind-draft");
        migrated.hit(draft.bounds);
        migrated.ctrl('a');
        migrated.text("Reply in the new branch.");
        migrated.key(Key::Enter, Mods::NONE);
    } else {
        assert!(draft.value.as_deref().is_none_or(str::is_empty));
        migrated.say(1, "Reply in the new branch.");
    }
    wait_for_qwen(&mut migrated, "branched response", |tree| count(tree, Role::Text, "Local test") == 5 && !has(tree, Role::Button, "Stop"));
    migrated.shot("qwen-branched-en");
    migrated.resize(1480, 1200, 1.);
    let file = shop.0.join("Orchard/proof.txt");
    for (action, reply, label) in [("Deny", "Denied on this PC", "qwen-deny"), ("Allow once", "Write finished 2", "qwen-allow")] {
        migrated.say(1, "stage-write");
        wait_for_qwen(&mut migrated, "write approval", |t| has(t, Role::Button, "Allow once"));
        assert!(!file.exists());
        migrated.shot(label);
        migrated.click(Role::Button, action);
        wait_for_qwen(&mut migrated, reply, |t| has(t, Role::Text, reply) && !has(t, Role::Button, "Stop"));
        assert_eq!(file.exists(), action == "Allow once");
    }
    assert_eq!(std::fs::read_to_string(&file).unwrap().trim(), "permission verified");
    migrated.shot("qwen-written");
    migrated.click(Role::ToggleButton, "Edited 1 file");
    let edits = migrated.wait("edited file", |t| nodes(t, Role::ToggleButton).iter().any(|n| n.name == "proof.txt" && n.focusable && n.bounds.h >= 28.));
    let change = nodes(&edits, Role::ToggleButton).into_iter().find(|node| node.name == "proof.txt").unwrap();
    migrated.hit(change.bounds);
    migrated.settle();
    migrated.shot("qwen-diff");
    migrated.click(Role::ToggleButton, "Edited 1 file");
    migrated.say(1, "stage-read");
    wait_for_qwen(&mut migrated, "read result", |t| has(t, Role::Text, "Read verified") && !has(t, Role::Button, "Stop"));
    migrated.say(1, "stage-question");
    wait_for_qwen(&mut migrated, "user question", |t| has(t, Role::ToggleButton, "Oranges"));
    migrated.click(Role::ToggleButton, "Oranges");
    migrated.shot("qwen-question");
    let submit = migrated.in_pane(1, Role::Button, "Send");
    migrated.hit(submit.bounds);
    wait_for_qwen(&mut migrated, "user answer", |t| has(t, Role::Text, "Answer verified") && !has(t, Role::Button, "Stop"));
    let root = shop.0.parent().unwrap();
    migrated.say(1, "stage-gate");
    wait_for_qwen(&mut migrated, "open queue turn", |t| has(t, Role::Text, "Queue open") && has(t, Role::Button, "Stop"));
    let _frame = migrated.pixels();
    let painted = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let emitted = std::fs::read_to_string(root.join("emitted")).unwrap().parse::<u128>().unwrap();
    println!("Local model chunk to offscreen frame including GPU readback {} ms", painted.saturating_sub(emitted) / 1_000_000);
    migrated.say(1, "stage-later");
    wait_for_qwen(&mut migrated, "queued item", |t| has(t, Role::Button, "Edit queued message"));
    migrated.click(Role::Button, "Remove from queue");
    wait_for_qwen(&mut migrated, "removed item", |t| has(t, Role::Button, "Undo removal"));
    migrated.click(Role::Button, "Undo removal");
    wait_for_qwen(&mut migrated, "restored item", |t| has(t, Role::Button, "Edit queued message"));
    std::fs::write(root.join("queued"), []).unwrap();
    wait_for_qwen(&mut migrated, "queue delivery", |t| has(t, Role::Text, "Queue delivered") && !has(t, Role::Button, "Stop"));
    migrated.say(1, "stage-live");
    wait_for_qwen(&mut migrated, "steerable turn", |t| has(t, Role::Text, "Steer open") && has(t, Role::Button, "Stop"));
    migrated.say(1, "stage-now");
    wait_for_qwen(&mut migrated, "send now", |t| has(t, Role::Button, "Send now"));
    migrated.shot("qwen-steer");
    migrated.click(Role::Button, "Send now");
    wait_for_qwen(&mut migrated, "steer receipt", |t| has(t, Role::Text, "stage-now") && !has(t, Role::Button, "Edit queued message"));
    wait_for_qwen(&mut migrated, "steer result", |t| has(t, Role::Text, "Steer delivered") && !has(t, Role::Button, "Stop"));
    migrated.say(1, "stage-stop");
    wait_for_qwen(&mut migrated, "partial reply", |t| has(t, Role::Text, "Partial answer") && has(t, Role::Button, "Stop"));
    migrated.click(Role::Button, "Stop");
    wait_for_qwen(&mut migrated, "interrupted reply", |t| has(t, Role::Text, "Partial answer") && !has(t, Role::Button, "Stop"));
    migrated.shot("qwen-stopped");
    migrated.close();
    let store = Store::open(&db).unwrap();
    let snapshot = store.snapshot().unwrap().wait().unwrap();
    let parent = snapshot.sessions.iter().find(|s| s.meta.id == saved.0).unwrap();
    assert_eq!(parent.meta.external_id.as_ref(), Some(&saved.1));
    assert!(parent.meta.history.qwen_native);
    let child = snapshot.sessions.iter().find(|s| s.meta.history.branch.is_some()).unwrap();
    assert!(child.meta.history.branch.as_ref().unwrap().native && child.meta.history.qwen_native);
    assert!(child.meta.external_id.is_some() && child.meta.external_id != parent.meta.external_id);
}
